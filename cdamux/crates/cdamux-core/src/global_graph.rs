//! Global graph (#1011): every unfinished task and live agent of every project, one lane
//! per project, over a [`FocusGraph`]. Unfinished tasks of an ended run are hidden
//! (PLAN-1005). No drawing here.

use crate::focus_graph::{FocusGraph, FocusKind, FocusNode, FocusView};
use crate::task::is_terminal;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// What `f` cycles through.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GraphFilter {
    #[default]
    All,
    /// Unfinished only.
    Active,
    /// Blocked and asking only.
    Attention,
}

impl GraphFilter {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Active,
            Self::Active => Self::Attention,
            Self::Attention => Self::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Active => "active",
            Self::Attention => "blocked and asks",
        }
    }
}

/// One project and what it holds, collapsed and filtered nodes included.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lane {
    pub name: String,
    pub working: usize,
    pub asks: usize,
    pub blocked: usize,
    pub done: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalView {
    /// `focus` is 0 and means nothing here: the caller picks its root.
    pub view: FocusView,
    /// Lane of each node of `view`.
    pub lane_of: Vec<usize>,
    pub lanes: Vec<Lane>,
}

/// What [`FocusGraph::global`] keeps.
pub struct GlobalQuery<'a> {
    pub now_ms: u64,
    /// Hours a finished task stays; `0` hides them all.
    pub done_hours: u64,
    /// Agents whose tmux session is gone.
    pub gone: &'a HashSet<String>,
    pub filter: GraphFilter,
}

fn finished(n: &FocusNode) -> bool {
    match n.kind {
        FocusKind::Task => is_terminal(&n.status),
        FocusKind::Agent => matches!(n.status.as_str(), "done" | "error"),
    }
}

impl FocusGraph {
    /// `project` names the lane of a node: a path, shown by its last part. A group of
    /// finished nodes linked to each other and to nothing unfinished is only counted.
    pub fn global(&self, q: &GlobalQuery, mut project: impl FnMut(&FocusNode) -> String) -> GlobalView {
        let window = q.done_hours.saturating_mul(3_600_000);
        let alive = |status: &str, agent: &str| !matches!(status, "done" | "error") && !q.gone.contains(agent);
        // A holder of a live claim is on its task node, any other live agent on its own.
        let live: HashSet<&str> = self
            .nodes
            .iter()
            .filter_map(|n| {
                let status = match n.kind {
                    FocusKind::Agent => n.status.as_str(),
                    FocusKind::Task => n.holder.as_deref()?,
                };
                n.agent.as_deref().filter(|a| alive(status, a))
            })
            .collect();
        // Left unfinished by a run that is over: no live claim or owner, and the run ended
        // or the claim lapsed. A task never claimed of no ended run stays.
        let stale: HashSet<usize> = (0..self.nodes.len())
            .filter(|&i| {
                let n = &self.nodes[i];
                n.kind == FocusKind::Task
                    && !finished(n)
                    && (n.run_ended || n.lease_until.is_some())
                    && n.lease_until.is_none_or(|l| l <= q.now_ms)
                    && !n.agent.as_deref().is_some_and(|a| live.contains(a))
            })
            .collect();
        let shown: BTreeSet<usize> = (0..self.nodes.len())
            .filter(|&i| {
                let n = &self.nodes[i];
                match n.kind {
                    // Only live agents: a finished or dead one is not work.
                    FocusKind::Agent => !finished(n) && n.agent.as_ref().is_none_or(|a| !q.gone.contains(a)),
                    FocusKind::Task if finished(n) => {
                        n.finished_at.is_some_and(|t| q.now_ms.saturating_sub(t) < window)
                    }
                    FocusKind::Task => !stale.contains(&i),
                }
            })
            .collect();
        let edges: Vec<(usize, usize)> =
            self.edges.iter().copied().filter(|(a, b)| shown.contains(a) && shown.contains(b)).collect();
        // A hidden stale blocker still gates its waiter.
        let blocked: HashSet<usize> = self
            .edges
            .iter()
            .filter(|(before, _)| shown.contains(before) || stale.contains(before))
            .filter(|&&(before, after)| !finished(&self.nodes[before]) && self.nodes[after].status == "pending")
            .map(|e| e.1)
            .collect();
        let is_blocked = |i: usize| {
            let n = &self.nodes[i];
            !finished(n)
                && !n.asks()
                && (blocked.contains(&i)
                    || matches!(n.status.as_str(), "blocked" | "waiting")
                    || n.holder.as_deref() == Some("blocked"))
        };

        let keys: BTreeMap<usize, String> = shown.iter().map(|&i| (i, project(&self.nodes[i]))).collect();
        let names: BTreeSet<&String> = keys.values().collect();
        let lane_index: BTreeMap<&String, usize> = names.iter().enumerate().map(|(l, &k)| (k, l)).collect();
        let mut lanes: Vec<Lane> = names
            .iter()
            .map(|k| {
                let name = k.trim_end_matches('/').rsplit('/').next().filter(|n| !n.is_empty());
                Lane { name: name.unwrap_or("(no project)").to_string(), ..Lane::default() }
            })
            .collect();
        for &i in &shown {
            let (n, lane) = (&self.nodes[i], &mut lanes[lane_index[&keys[&i]]]);
            if finished(n) {
                lane.done += 1;
            } else if n.asks() {
                lane.asks += 1;
            } else if is_blocked(i) {
                lane.blocked += 1;
            } else if matches!(n.status.as_str(), "running" | "working") {
                lane.working += 1;
            }
        }

        let collapsed = self.collapsed(&shown, &edges);
        let nodes: Vec<usize> = shown
            .iter()
            .copied()
            .filter(|i| !collapsed.contains(i))
            .filter(|&i| match q.filter {
                GraphFilter::All => true,
                GraphFilter::Active => !finished(&self.nodes[i]),
                GraphFilter::Attention => self.nodes[i].asks() || is_blocked(i),
            })
            .collect();
        let pos: BTreeMap<usize, usize> = nodes.iter().enumerate().map(|(p, &i)| (i, p)).collect();
        GlobalView {
            lane_of: nodes.iter().map(|i| lane_index[&keys[i]]).collect(),
            view: FocusView {
                edges: edges.iter().filter_map(|(a, b)| Some((*pos.get(a)?, *pos.get(b)?))).collect(),
                focus: 0,
                dimmed: vec![false; nodes.len()],
                nodes,
            },
            lanes,
        }
    }

    /// Members of the linked groups (two or more) that are finished as a whole.
    fn collapsed(&self, shown: &BTreeSet<usize>, edges: &[(usize, usize)]) -> HashSet<usize> {
        let mut near: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &(a, b) in edges {
            near.entry(a).or_default().push(b);
            near.entry(b).or_default().push(a);
        }
        let (mut seen, mut out) = (HashSet::new(), HashSet::new());
        for &start in shown {
            if !seen.insert(start) {
                continue;
            }
            let (mut group, mut todo) = (vec![start], vec![start]);
            while let Some(i) = todo.pop() {
                for &j in near.get(&i).into_iter().flatten() {
                    if seen.insert(j) {
                        group.push(j);
                        todo.push(j);
                    }
                }
            }
            if group.len() > 1 && group.iter().all(|&i| finished(&self.nodes[i])) {
                out.extend(group);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus_graph::{check_layout, layout_lanes};
    use crate::task::Tasks;
    use serde_json::{json, Value};

    const HOUR: u64 = 3_600_000;
    const NOW: u64 = 100 * HOUR;

    fn task(id: &str, repo: &str, status: &str, ts: u64) -> Value {
        json!({"type": "task.create", "ts": ts, "repo": repo, "data": {"id": id, "title": id, "status": status}})
    }

    fn waits(from: &str, to: &str) -> Value {
        json!({"type": "task.edge", "data": {"from": from, "to": to}})
    }

    fn global(log: &[Value], agents: &[Value], done_hours: u64, filter: GraphFilter) -> (FocusGraph, GlobalView) {
        let g = FocusGraph::build(&Tasks::fold(log), agents, &[]);
        let gone = HashSet::from(["a-dead".to_string()]);
        let q = GlobalQuery { now_ms: NOW, done_hours, gone: &gone, filter };
        let v = g.global(&q, |n| n.repo.clone().unwrap_or_default());
        (g, v)
    }

    fn ids(g: &FocusGraph, v: &GlobalView) -> Vec<String> {
        v.view.nodes.iter().map(|&i| g.nodes[i].id.clone()).collect()
    }

    #[test]
    fn finished_tasks_stay_for_done_hours() {
        let log = [
            task("five", "/p", "done", NOW - 5 * HOUR),
            task("seven", "/p", "done", NOW - 7 * HOUR),
            task("old-open", "/p", "running", HOUR),
        ];
        let (g, v) = global(&log, &[], 6, GraphFilter::All);
        assert_eq!(ids(&g, &v), ["five", "old-open"]);
        assert_eq!((v.lanes[0].done, v.lanes[0].working), (1, 1));
        let (g, v) = global(&log, &[], 0, GraphFilter::All);
        assert_eq!(ids(&g, &v), ["old-open"]);
        assert_eq!(v.lanes[0].done, 0);
    }

    #[test]
    fn a_reopened_task_has_no_end_time_and_a_late_update_keeps_the_first() {
        let update = |status: &str, ts: u64| json!({"type": "task.update", "ts": ts, "data": {"id": "a", "status": status}});
        let at = |events: &[Value]| Tasks::fold(events).tasks["a"].finished_at;
        let mut log = vec![task("a", "/p", "running", 1), update("done", 10), update("done", 20)];
        assert_eq!(at(&log), Some(10));
        log.push(update("pending", 30));
        assert_eq!(at(&log), None);
    }

    #[test]
    fn only_live_agents_of_every_project_are_shown() {
        let agent = |id: &str, status: &str, repo: &str| json!({"id": id, "status": status, "repo": repo});
        let agents = [
            agent("a-live", "working", "/src/beta"),
            agent("a-ask", "needs_input", "/src/alpha"),
            agent("a-dead", "working", "/src/alpha"),
            agent("a-over", "done", "/src/alpha"),
        ];
        let (g, v) = global(&[], &agents, 6, GraphFilter::All);
        assert_eq!(ids(&g, &v), ["a-live", "a-ask"]);
        assert_eq!(v.lanes.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["alpha", "beta"]);
        assert_eq!(v.lane_of, [1, 0]);
    }

    #[test]
    fn a_finished_group_collapses_to_its_count_and_filters_keep_the_counts() {
        let log = [
            task("a", "/p", "done", NOW),
            task("b", "/p", "done", NOW),
            waits("b", "a"),
            task("c", "/p", "done", NOW),
            task("d", "/p", "pending", NOW),
            waits("d", "c"),
            task("e", "/p", "running", NOW),
            task("f", "/p", "pending", NOW),
            waits("f", "e"),
        ];
        let (g, v) = global(&log, &[], 6, GraphFilter::All);
        assert_eq!(ids(&g, &v), ["c", "d", "e", "f"], "a and b are finished as a group");
        assert_eq!(v.lanes[0], Lane { name: "p".into(), working: 1, asks: 0, blocked: 1, done: 3 });
        let (g, active) = global(&log, &[], 6, GraphFilter::Active);
        assert_eq!(ids(&g, &active), ["d", "e", "f"]);
        let (g, attention) = global(&log, &[], 6, GraphFilter::Attention);
        assert_eq!(ids(&g, &attention), ["f"]);
        assert_eq!(attention.lanes, v.lanes);
    }

    #[test]
    fn a_task_whose_holder_is_blocked_or_asking_is_not_working() {
        let log = [
            task("t", "/p", "running", NOW),
            json!({"type": "task.claim", "ts": NOW, "data": {"id": "t", "owner": "a-w", "lease_ms": u64::MAX / 2}}),
        ];
        let agents = [json!({"id": "a-w", "status": "blocked"})];
        let (g, v) = global(&log, &agents, 6, GraphFilter::Attention);
        assert_eq!(ids(&g, &v), ["t"]);
        assert_eq!((v.lanes[0].blocked, v.lanes[0].working), (1, 0));

        let mut g = FocusGraph::build(&Tasks::fold(&log), &agents, &[]);
        g.nodes[0].asking = true;
        let gone = HashSet::new();
        let q = GlobalQuery { now_ms: NOW, done_hours: 6, gone: &gone, filter: GraphFilter::Attention };
        let v = g.global(&q, |_| String::new());
        assert_eq!((v.view.nodes.len(), v.lanes[0].asks, v.lanes[0].blocked), (1, 1, 0));
    }

    #[test]
    fn unfinished_tasks_of_an_ended_run_are_hidden() {
        let run = |kind: &str, run: &str| json!({"type": kind, "run": run});
        let of = |id: &str, r: &str, status: &str| {
            let mut t = task(id, "/p", status, 1);
            t["run"] = json!(r);
            t
        };
        let claim = |id: &str, owner: &str, lease_ms: u64| {
            json!({"type": "task.claim", "ts": 1, "data": {"id": id, "owner": owner, "lease_ms": lease_ms}})
        };
        let log = [
            run("run.start", "r-over"),
            of("over", "r-over", "blocked"),
            run("run.end", "r-over"),
            // A batch run: one of its two issues is still running.
            run("run.start", "r-batch"),
            run("run.start", "r-batch"),
            of("batch", "r-batch", "blocked"),
            run("run.end", "r-batch"),
            task("lapsed", "/p", "running", 1),
            claim("lapsed", "a-dead", 1),
            task("kept", "/p", "running", 1),
            claim("kept", "a-live", 1),
            task("leased", "/p", "running", 1),
            claim("leased", "a-none", u64::MAX / 2),
            task("next", "/p", "pending", 1),
            waits("next", "over"),
        ];
        let agents = [json!({"id": "a-live", "status": "working"}), json!({"id": "a-dead", "status": "working"})];
        let (g, v) = global(&log, &agents, 6, GraphFilter::All);
        assert_eq!(ids(&g, &v), ["batch", "kept", "leased", "next", "a-live"]);
        // `batch`, and `next` which the hidden `over` still gates.
        assert_eq!(v.lanes.iter().map(|l| l.blocked).sum::<usize>(), 2);
    }

    #[test]
    fn a_dependency_between_two_projects_is_drawn() {
        let log = [
            task("a", "/alpha", "running", NOW),
            task("x", "/alpha", "running", NOW),
            task("b", "/beta", "pending", NOW),
            task("c", "/beta", "pending", NOW),
            waits("b", "a"),
            waits("c", "b"),
            // Spans two ranks and two lanes.
            waits("c", "x"),
        ];
        let (_, v) = global(&log, &[], 6, GraphFilter::All);
        for (w, h) in [(24, 5), (16, 3)] {
            let lay = layout_lanes(&v.view, &v.lane_of, v.lanes.len(), w, h);
            check_layout(&v.view, &lay);
            assert_eq!(lay.routes.len(), 3);
            for c in &lay.cards {
                let lane = v.lane_of[c.node];
                assert!(c.y > lay.lane_y[lane] && lay.lane_y.get(lane + 1).is_none_or(|&y| c.y + h <= y), "{c:?}");
            }
        }
    }

    #[test]
    fn a_lane_with_only_collapsed_work_keeps_its_header() {
        let log = [task("a", "/p", "done", NOW), task("b", "/p", "done", NOW), waits("b", "a")];
        let (_, v) = global(&log, &[], 6, GraphFilter::All);
        let lay = layout_lanes(&v.view, &v.lane_of, v.lanes.len(), 16, 3);
        assert_eq!((v.view.nodes.len(), lay.lane_y.as_slice(), lay.height), (0, &[0][..], 1));
    }

    #[test]
    fn a_hundred_and_fifty_nodes_in_five_projects_do_not_overlap() {
        let mut log = Vec::new();
        for i in 0..150 {
            log.push(task(&format!("t{i:03}"), &format!("/p{}", i % 5), "pending", NOW));
            if i >= 10 {
                log.push(waits(&format!("t{i:03}"), &format!("t{:03}", i - 10)));
            }
            // Across projects.
            if i % 7 == 0 && i >= 21 {
                log.push(waits(&format!("t{i:03}"), &format!("t{:03}", i - 21)));
            }
        }
        let g = FocusGraph::build(&Tasks::fold(&log), &[], &[]);
        let gone = HashSet::new();
        let q = GlobalQuery { now_ms: NOW, done_hours: 6, gone: &gone, filter: GraphFilter::All };
        let started = std::time::Instant::now();
        let v = g.global(&q, |n| n.repo.clone().unwrap_or_default());
        let lay = layout_lanes(&v.view, &v.lane_of, v.lanes.len(), 30, 5);
        eprintln!("global view and layout of 150 nodes: {:?}", started.elapsed());
        assert_eq!((lay.cards.len(), v.lanes.len()), (150, 5));
        check_layout(&v.view, &lay);
    }
}

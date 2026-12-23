//! Focus graph (#1010): tasks of the projection plus agent records, one node with what it
//! waits for on its left and what waits for it on its right. No drawing here: the layout
//! gives card rectangles and edge cells.

use crate::log;
use crate::orch_graph::OrchGraphFile;
use crate::orch_graph_layout::{junction, layers_of, Item, Layered, NodeState, D, L, R, U};
use crate::task::{is_terminal, Tasks};
use crate::Glyph;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Columns between two ranks: out stub, lane, in stub, arrow.
const GAP: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusKind {
    Task,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusNode {
    /// Task id, agent id, or `<run>/<node>` for a node of a `runs/*.json` file.
    pub id: String,
    pub kind: FocusKind,
    pub title: String,
    pub status: String,
    pub role: Option<String>,
    pub run: Option<String>,
    /// The agent working on it: the task owner, or the agent itself.
    pub agent: Option<String>,
    pub parent: Option<String>,
    pub repo: Option<String>,
    pub card: Option<String>,
    pub issue: Option<u64>,
    pub pr: Option<u64>,
    pub checks: Option<String>,
    /// Epoch ms a task reached its terminal status.
    pub finished_at: Option<u64>,
    /// Epoch ms the claim of a task lapses; `None` when unclaimed.
    pub lease_until: Option<u64>,
    /// The run of a task is over.
    pub run_ended: bool,
    /// Record status of the agent holding a task node (`msg ask` writes `blocked` there only).
    pub holder: Option<String>,
    /// An ask of the agent is unanswered; set by the caller, which reads the inboxes.
    pub asking: bool,
}

impl FocusNode {
    fn new(id: String, kind: FocusKind) -> Self {
        Self { id, kind, title: String::new(), status: String::new(), role: None, run: None, agent: None, parent: None, repo: None, card: None, issue: None, pr: None, checks: None, finished_at: None, lease_until: None, run_ended: false, holder: None, asking: false }
    }

    /// Waiting for a human.
    pub fn asks(&self) -> bool {
        self.asking
            || matches!(self.status.as_str(), "needs_input" | "needs-input")
            || (self.kind == FocusKind::Agent && self.status == "waiting")
    }

    pub fn state(&self) -> NodeState {
        match self.status.as_str() {
            "working" => NodeState::Running,
            "waiting" => NodeState::Blocked,
            "cancelled" => NodeState::Done,
            s => NodeState::from_status(s, false),
        }
    }
}

/// Every node known; `edges` are `(before, after)`: `after` waits for `before`.
#[derive(Debug, Default)]
pub struct FocusGraph {
    pub nodes: Vec<FocusNode>,
    pub edges: Vec<(usize, usize)>,
    /// The one node that stands for each agent: its task, else its own node.
    of_agent: HashMap<String, usize>,
}

/// The part of a [`FocusGraph`] around one node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusView {
    /// Indices into [`FocusGraph::nodes`].
    pub nodes: Vec<usize>,
    /// `(before, after)` as positions in `nodes`.
    pub edges: Vec<(usize, usize)>,
    /// Position of the focus node in `nodes`.
    pub focus: usize,
    /// Siblings: neither waited for nor waiting, drawn dimmed.
    pub dimmed: Vec<bool>,
}

impl FocusGraph {
    /// `agents` are `agents/<id>.json` records; `runs` are cache files, used only for a
    /// run that owns no task. An agent holding a task ([`Tasks::owned_by`]) is that
    /// task's node.
    pub fn build(tasks: &Tasks, agents: &[Value], runs: &[OrchGraphFile]) -> Self {
        let mut g = Self::default();
        let mut index: HashMap<String, usize> = HashMap::new();
        for t in tasks.tasks.values() {
            let mut n = FocusNode::new(t.id.clone(), FocusKind::Task);
            n.title = t.title.clone();
            n.status = t.status.clone();
            n.role = t.kind.clone();
            n.run = t.run.clone();
            n.agent = t.owner.clone();
            n.parent = t.parent.clone();
            n.repo = t.repo.clone();
            n.card = t.card.clone();
            n.issue = t.github_issue;
            n.pr = t.pr;
            n.checks = t.checks.clone();
            n.finished_at = t.finished_at;
            n.lease_until = t.lease_until;
            n.run_ended = t.run.as_deref().is_some_and(|r| tasks.run_ended(r));
            index.insert(n.id.clone(), g.nodes.len());
            g.nodes.push(n);
        }
        for owner in tasks.tasks.values().filter_map(|t| t.owner.as_deref()) {
            if let Some(held) = tasks.owned_by(owner) {
                g.of_agent.insert(owner.to_string(), index[&held.id]);
            }
        }
        for e in &tasks.edges {
            let (Some(&waiter), Some(on)) = (index.get(&e.from), tasks.resolve(&e.to)) else { continue };
            g.link(index[&on.id], waiter);
        }

        let text = |v: &Value, k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        let mut parents = Vec::new();
        for a in agents {
            let Some(id) = text(a, "id") else { continue };
            let i = *g.of_agent.entry(id.clone()).or_insert_with(|| {
                let mut n = FocusNode::new(id.clone(), FocusKind::Agent);
                n.title = text(a, "name").unwrap_or_else(|| id.clone());
                n.status = text(a, "status").unwrap_or_default();
                n.role = text(a, "role");
                n.run = text(a, "run");
                n.agent = Some(id.clone());
                n.parent = text(a, "parent");
                n.repo = text(a, "repo").or_else(|| text(a, "cwd"));
                g.nodes.push(n);
                g.nodes.len() - 1
            });
            if g.nodes[i].kind == FocusKind::Task {
                g.nodes[i].holder = text(a, "status");
            }
            if let Some(p) = text(a, "parent") {
                parents.push((i, p));
            }
        }
        for (child, parent) in parents {
            // An orchestrator waits for its workers.
            if let Some(&p) = g.of_agent.get(&parent) {
                g.link(child, p);
            }
        }

        for run in runs.iter().filter(|r| !tasks.tasks.values().any(|t| t.run.as_deref() == Some(r.run_id.as_str()))) {
            g.add_run(run);
        }
        g
    }

    fn link(&mut self, before: usize, after: usize) {
        if before != after && !self.edges.contains(&(before, after)) {
            self.edges.push((before, after));
        }
    }

    fn add_run(&mut self, run: &OrchGraphFile) {
        let mut local: HashMap<&str, usize> = HashMap::new();
        for f in &run.nodes {
            let known = self.of_agent.get(&f.id).copied().filter(|_| f.kind == "agent");
            let i = known.unwrap_or_else(|| {
                let mut n = FocusNode::new(format!("{}/{}", run.run_id, f.id), FocusKind::Task);
                n.title = if f.message.is_empty() { f.id.clone() } else { f.message.clone() };
                n.status = f.status.clone();
                n.role = Some(f.kind.clone());
                n.run = Some(run.run_id.clone());
                n.parent = f.parent.clone();
                n.repo = Some(run.repo.clone()).filter(|r| !r.is_empty());
                self.nodes.push(n);
                self.nodes.len() - 1
            });
            local.insert(&f.id, i);
        }
        let mut linked = BTreeSet::new();
        for e in &run.edges {
            let (Some(&a), Some(&b)) = (local.get(e.from.as_str()), local.get(e.to.as_str())) else { continue };
            // `step` and `feeds` are in execution order; `depends` and `aggregates`
            // point from the waiter.
            if matches!(e.edge_type.as_str(), "step" | "feeds") {
                self.link(a, b);
            } else {
                self.link(b, a);
            }
            linked.extend([a, b]);
        }
        for f in &run.nodes {
            let child = local[f.id.as_str()];
            if let Some(&p) = f.parent.as_deref().and_then(|p| local.get(p)) {
                if !linked.contains(&child) {
                    self.link(child, p);
                }
            }
        }
    }

    /// The node a session is about: the task its agent holds, else an open task of its
    /// run, else any task of the run, else its agent node, else any node of the run.
    pub fn root_for(&self, agent: Option<&str>, run: Option<&str>) -> Option<usize> {
        let open = |n: &FocusNode| !is_terminal(&n.status);
        let task = |n: &FocusNode| n.kind == FocusKind::Task;
        let own = agent.and_then(|a| self.of_agent.get(a).copied());
        let in_run = |n: &FocusNode| run.is_some() && n.run.as_deref() == run;
        let find = |f: &dyn Fn(&FocusNode) -> bool| self.nodes.iter().position(f);
        own.filter(|&i| task(&self.nodes[i]))
            .or_else(|| find(&|n| task(n) && in_run(n) && open(n)))
            .or_else(|| find(&|n| task(n) && in_run(n)))
            .or(own)
            .or_else(|| find(&in_run))
    }

    /// Everything `root` waits for and everything waiting for it, plus its siblings (same
    /// waiter, same blocker or same parent).
    pub fn view(&self, root: usize) -> FocusView {
        let next = |i: usize, down: bool| {
            self.edges.iter().filter_map(move |&(a, b)| match down {
                true => (a == i).then_some(b),
                false => (b == i).then_some(a),
            })
        };
        let mut core = BTreeSet::from([root]);
        for down in [false, true] {
            let mut todo = vec![root];
            let mut seen = BTreeSet::from([root]);
            while let Some(i) = todo.pop() {
                for j in next(i, down) {
                    if seen.insert(j) {
                        todo.push(j);
                        core.insert(j);
                    }
                }
            }
        }
        let parent = self.nodes[root].parent.as_deref();
        let siblings: BTreeSet<usize> = next(root, false)
            .flat_map(|p| next(p, true))
            .chain(next(root, true).flat_map(|s| next(s, false)))
            .chain((0..self.nodes.len()).filter(|&i| {
                parent.is_some() && self.nodes[i].parent.as_deref() == parent && self.nodes[i].run == self.nodes[root].run
            }))
            .filter(|i| !core.contains(i))
            .collect();
        let nodes: Vec<usize> = core.union(&siblings).copied().collect();
        let pos: BTreeMap<usize, usize> = nodes.iter().enumerate().map(|(p, &i)| (i, p)).collect();
        FocusView {
            edges: self.edges.iter().filter_map(|(a, b)| Some((*pos.get(a)?, *pos.get(b)?))).collect(),
            focus: pos[&root],
            dimmed: nodes.iter().map(|i| siblings.contains(i)).collect(),
            nodes,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// Position in [`FocusView::nodes`].
    pub node: usize,
    pub x: usize,
    pub y: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// Positions in [`FocusView::nodes`].
    pub from: usize,
    pub to: usize,
    /// From the column right of `from` to the column left of `to`.
    pub cells: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Default)]
pub struct FocusLayout {
    pub width: usize,
    pub height: usize,
    pub card_w: usize,
    pub card_h: usize,
    /// Rank by rank, top to bottom.
    pub cards: Vec<Card>,
    pub routes: Vec<Route>,
    /// Edge glyphs by `(x, y)`, junctions and arrow heads included.
    pub glyphs: BTreeMap<(usize, usize), char>,
    /// Edges closing a cycle: not drawn.
    pub undrawn: Vec<(usize, usize)>,
    /// Header row of each lane; empty without lanes.
    pub lane_y: Vec<usize>,
}

/// `edges` split into an acyclic set and the ones closing a cycle (depth-first).
fn split_cycles(n: usize, edges: &[(usize, usize)]) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    fn visit(i: usize, edges: &[(usize, usize)], mark: &mut [u8], back: &mut BTreeSet<(usize, usize)>) {
        mark[i] = 1;
        for &(a, b) in edges.iter().filter(|e| e.0 == i) {
            match mark[b] {
                0 => visit(b, edges, mark, back),
                1 => drop(back.insert((a, b))),
                _ => {}
            }
        }
        mark[i] = 2;
    }
    let (mut mark, mut back) = (vec![0u8; n], BTreeSet::new());
    for i in 0..n {
        if mark[i] == 0 {
            visit(i, edges, &mut mark, &mut back);
        }
    }
    edges.iter().partition(|e| !back.contains(e))
}

/// Ranks left to right, `card_w` x `card_h` cards; unbounded, the widget scrolls.
pub fn layout_focus(view: &FocusView, card_w: usize, card_h: usize) -> FocusLayout {
    layout_lanes(view, &[], 0, card_w, card_h)
}

/// [`layout_focus`] with `lanes` horizontal bands, one header row each: node `i` stays in
/// band `lane_of[i]`, whatever its rank. A long edge passes in the band of its target.
pub fn layout_lanes(view: &FocusView, lane_of: &[usize], lanes: usize, card_w: usize, card_h: usize) -> FocusLayout {
    let n = view.nodes.len();
    if n == 0 && lanes == 0 {
        return FocusLayout::default();
    }
    let (edges, undrawn) = split_cycles(n, &view.edges);
    let Layered { layers, segs, seg_edge } = layers_of(n, &edges, lane_of);
    let pitch = card_h + 1;
    let max_slots = layers.iter().map(Vec::len).max().unwrap_or(1);
    let col_x = |l: usize| l * (card_w + GAP);

    let lane = |item: &Item| match *item {
        Item::Node(i) => lane_of.get(i).copied().unwrap_or(0),
        Item::Dummy(e) => lane_of.get(edges[e].1).copied().unwrap_or(0),
    };
    // Slot of each item within its band, and the slots each band needs.
    let mut rows = vec![0usize; lanes];
    let mut within: Vec<Vec<usize>> = Vec::new();
    if lanes > 0 {
        for layer in &layers {
            let mut used = vec![0usize; lanes];
            let slots = layer.iter().map(|item| {
                let l = lane(item);
                used[l] += 1;
                used[l] - 1
            });
            within.push(slots.collect());
            rows.iter_mut().zip(used).for_each(|(r, u)| *r = (*r).max(u));
        }
    }
    let mut lane_y = Vec::new();
    let mut bottom = 0;
    for r in &rows {
        lane_y.push(bottom);
        bottom += 1 + r * pitch;
    }
    let slot_y = |l: usize, s: usize| match lanes {
        0 => (max_slots - layers[l].len()) * pitch / 2 + s * pitch,
        _ => lane_y[lane(&layers[l][s])] + 1 + within[l][s] * pitch,
    };

    let mut cards = Vec::new();
    for (l, layer) in layers.iter().enumerate() {
        for (s, item) in layer.iter().enumerate() {
            if let Item::Node(node) = *item {
                cards.push(Card { node, x: col_x(l), y: slot_y(l, s) });
            }
        }
    }

    let mut routes: Vec<Route> = edges.iter().map(|&(from, to)| Route { from, to, cells: Vec::new() }).collect();
    let mut mask: BTreeMap<(usize, usize), u8> = BTreeMap::new();
    let mut arrows = Vec::new();
    for (&((la, sa), (lb, sb)), &e) in segs.iter().zip(&seg_edge) {
        let (ya, yb) = (slot_y(la, sa) + card_h / 2, slot_y(lb, sb) + card_h / 2);
        let xs = col_x(la) + card_w;
        let (lane, xe) = (xs + GAP / 2, xs + GAP - 1);
        let mut path: Vec<(usize, usize)> = (xs..=lane).map(|x| (x, ya)).collect();
        if ya < yb {
            path.extend((ya + 1..=yb).map(|y| (lane, y)));
        } else {
            path.extend((yb..ya).rev().map(|y| (lane, y)));
        }
        path.extend((lane + 1..=xe).map(|x| (x, yb)));
        // A passing edge crosses the whole empty slot.
        let ends_on_card = matches!(layers[lb][sb], Item::Node(_));
        if ends_on_card {
            arrows.push((xe, yb));
        } else {
            path.extend((col_x(lb)..col_x(lb) + card_w).map(|x| (x, yb)));
        }
        *mask.entry(path[0]).or_default() |= L;
        *mask.entry(path[path.len() - 1]).or_default() |= R;
        for w in path.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (da, db) = if b.0 > a.0 {
                (R, L)
            } else if b.1 > a.1 {
                (D, U)
            } else {
                (U, D)
            };
            *mask.entry(a).or_default() |= da;
            *mask.entry(b).or_default() |= db;
        }
        routes[e].cells.extend(path);
    }
    let mut glyphs: BTreeMap<(usize, usize), char> = mask.into_iter().map(|(p, m)| (p, junction(m))).collect();
    glyphs.extend(arrows.into_iter().map(|p| (p, Glyph::ArrowHead.ch())));

    let height = match lanes {
        0 => max_slots * pitch - 1,
        // The blank row under the last card is not part of the graph.
        _ => bottom - usize::from(rows.last().is_some_and(|&r| r > 0)),
    };
    FocusLayout {
        width: (layers.len() * (card_w + GAP)).saturating_sub(GAP),
        height,
        card_w,
        card_h,
        cards,
        routes,
        glyphs,
        undrawn,
        lane_y,
    }
}

/// The `tasks` projection kept up to date from the last position of the log.
#[derive(Debug, Default)]
pub struct TaskFeed {
    pub tasks: Tasks,
    cursor: u64,
    /// Bytes of the live segment already folded.
    offset: u64,
}

impl TaskFeed {
    /// Fold what `dir` gained since the last call; true when something did.
    pub fn tick(&mut self, dir: &Path) -> bool {
        let last = log::last_seq(dir);
        let reset = last < self.cursor;
        if reset {
            *self = Self::default();
        }
        if last == self.cursor {
            return reset;
        }
        let live = dir.join("events.jsonl");
        let mut tail = Vec::new();
        if let Ok(mut f) = std::fs::File::open(&live) {
            if f.seek(SeekFrom::Start(self.offset)).is_ok() {
                let _ = f.read_to_end(&mut tail);
            }
        }
        // A line still being written waits for the next tick.
        let end = tail.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let mut new: Vec<Value> = String::from_utf8_lossy(&tail[..end]).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        if self.cursor > 0 && new.first().and_then(|v| v["seq"].as_u64()) == Some(self.cursor + 1) {
            self.offset += end as u64;
        } else {
            // First call, or the live segment was sealed: read across segments.
            new = log::read_since(dir, self.cursor);
            self.offset = std::fs::read(&live).map_or(0, |b| b.iter().rposition(|&c| c == b'\n').map_or(0, |i| i as u64 + 1));
        }
        let Some(seq) = new.iter().filter_map(|v| v["seq"].as_u64()).max() else { return reset };
        // Events appended between the two reads above are read again next tick.
        self.cursor = seq;
        self.tasks.apply_events(&new);
        true
    }
}

/// Ranks go left to right, cards do not overlap, every edge is drawn from one card to
/// another through cells that no card covers.
#[cfg(test)]
pub(crate) fn check_layout(v: &FocusView, lay: &FocusLayout) {
    let card = |node: usize| lay.cards.iter().find(|c| c.node == node).expect("card drawn");
    let inside = |c: &Card, (x, y): (usize, usize)| x >= c.x && x < c.x + lay.card_w && y >= c.y && y < c.y + lay.card_h;
    assert_eq!(lay.cards.len(), v.nodes.len());
    for (i, a) in lay.cards.iter().enumerate() {
        assert!(a.x + lay.card_w <= lay.width && a.y + lay.card_h <= lay.height);
        for b in &lay.cards[i + 1..] {
            let apart = a.x + lay.card_w <= b.x || b.x + lay.card_w <= a.x || a.y + lay.card_h <= b.y || b.y + lay.card_h <= a.y;
            assert!(apart, "{a:?} overlaps {b:?}");
        }
    }
    assert_eq!(lay.routes.len() + lay.undrawn.len(), v.edges.len());
    for r in &lay.routes {
        let (a, b) = (card(r.from), card(r.to));
        assert!(a.x < b.x, "rank order {r:?}");
        assert_eq!(r.cells.first(), Some(&(a.x + lay.card_w, a.y + lay.card_h / 2)), "{r:?}");
        assert_eq!(r.cells.last(), Some(&(b.x - 1, b.y + lay.card_h / 2)), "{r:?}");
        for w in r.cells.windows(2) {
            assert!(w[0].0.abs_diff(w[1].0) + w[0].1.abs_diff(w[1].1) <= 1, "gap in {r:?}");
        }
        for &p in &r.cells {
            assert!(!lay.cards.iter().any(|c| inside(c, p)), "{r:?} crosses a card at {p:?}");
            assert!(lay.glyphs.contains_key(&p));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{append_at, NewEvent};
    use serde_json::json;

    const BIG: u64 = 8 << 20;

    fn ev(kind: &str, run: Option<&str>, data: Value) -> Value {
        json!({"type": kind, "run": run, "data": data})
    }

    fn task(id: &str, run: &str) -> Value {
        ev("task.create", Some(run), json!({"id": id, "title": id}))
    }

    fn waits(from: &str, to: &str) -> Value {
        ev("task.edge", None, json!({"from": from, "to": to}))
    }

    /// A claim whose lease has not lapsed.
    fn claim(id: &str, owner: &str) -> Value {
        ev("task.claim", None, json!({"id": id, "owner": owner, "lease_ms": u64::MAX / 2}))
    }

    #[test]
    fn a_finished_task_does_not_stand_for_its_agent() {
        let log = [task("t1", "r-1"), claim("t1", "a-orch"), ev("task.update", None, json!({"id": "t1", "status": "done"}))];
        let agents = [agent("a-orch", None), agent("a-w1", Some("a-orch"))];
        let g = FocusGraph::build(&Tasks::fold(&log), &agents, &[]);
        assert_eq!(g.root_for(Some("a-orch"), None), Some(at(&g, "a-orch")));
        assert_eq!(g.edges, [(at(&g, "a-w1"), at(&g, "a-orch"))]);
    }

    #[test]
    fn an_agent_with_two_open_tasks_has_one_for_focus_and_links() {
        let log = [task("t1", "r-1"), task("t2", "r-1"), claim("t1", "a-orch"), claim("t2", "a-orch")];
        let agents = [agent("a-orch", None), agent("a-w1", Some("a-orch"))];
        let g = FocusGraph::build(&Tasks::fold(&log), &agents, &[]);
        let root = g.root_for(Some("a-orch"), None).unwrap();
        assert_eq!(root, at(&g, "t2"), "newest first, as Tasks::owned_by");
        assert_eq!(g.edges, [(at(&g, "a-w1"), root)]);
    }

    fn agent(id: &str, parent: Option<&str>) -> Value {
        json!({"id": id, "role": "worker", "status": "working", "parent": parent})
    }

    /// a ← b ← d, a ← c ← d, and `d` also waits for `a` directly (a long edge).
    fn dependencies() -> FocusGraph {
        let ids = ["a", "b", "c", "d"];
        let mut log: Vec<Value> = ids.iter().map(|i| task(i, "r-1")).collect();
        log.extend([waits("b", "a"), waits("c", "a"), waits("d", "b"), waits("d", "c"), waits("d", "a")]);
        FocusGraph::build(&Tasks::fold(&log), &[], &[])
    }

    fn workers_only() -> FocusGraph {
        let agents = [agent("a-orch", None), agent("a-w1", Some("a-orch")), agent("a-w2", Some("a-orch"))];
        FocusGraph::build(&Tasks::default(), &agents, &[])
    }

    fn file_run() -> FocusGraph {
        let run: OrchGraphFile = serde_json::from_value(json!({
            "run_id": "r-f",
            "nodes": [
                {"id": "integrator", "kind": "integrator", "status": "queued"},
                {"id": "worker-1", "kind": "worker", "status": "running"},
                {"id": "worker-1-agent", "kind": "agent", "status": "running", "parent": "worker-1"},
                {"id": "loose", "kind": "worker", "status": "queued", "parent": "integrator"}
            ],
            "edges": [
                {"from": "integrator", "to": "worker-1", "type": "aggregates"},
                {"from": "worker-1", "to": "worker-1-agent", "type": "step"},
                {"from": "worker-1-agent", "to": "loose", "type": "feeds"}
            ]
        }))
        .unwrap();
        FocusGraph::build(&Tasks::default(), &[], &[run])
    }

    fn cycle() -> FocusGraph {
        let mut log: Vec<Value> = ["a", "b", "c", "d"].iter().map(|i| task(i, "r-1")).collect();
        log.extend([waits("b", "a"), waits("c", "b"), waits("a", "c"), waits("d", "c")]);
        FocusGraph::build(&Tasks::fold(&log), &[], &[])
    }

    fn at(g: &FocusGraph, id: &str) -> usize {
        g.nodes.iter().position(|n| n.id == id).unwrap()
    }

    fn ids<'a>(g: &'a FocusGraph, v: &FocusView, dimmed: bool) -> Vec<&'a str> {
        v.nodes.iter().zip(&v.dimmed).filter(|(_, d)| **d == dimmed).map(|(&i, _)| g.nodes[i].id.as_str()).collect()
    }

    #[test]
    fn view_keeps_what_the_focus_waits_for_and_what_waits_for_it_and_dims_siblings() {
        let g = dependencies();
        let v = g.view(at(&g, "b"));
        assert_eq!((ids(&g, &v, false), ids(&g, &v, true)), (vec!["a", "b", "d"], vec!["c"]));
        assert_eq!(g.nodes[v.nodes[v.focus]].id, "b");
    }

    #[test]
    fn interactive_workers_are_agent_nodes_linked_to_their_parent() {
        let g = workers_only();
        assert!(g.nodes.iter().all(|n| n.kind == FocusKind::Agent && n.state() == NodeState::Running));
        let v = g.view(g.root_for(Some("a-w1"), None).unwrap());
        assert_eq!((ids(&g, &v, false), ids(&g, &v, true)), (vec!["a-orch", "a-w1"], vec!["a-w2"]));
        assert!(g.edges.contains(&(at(&g, "a-w1"), at(&g, "a-orch"))), "the parent waits for the worker");
    }

    #[test]
    fn a_session_finds_its_task_by_claim_then_run_and_without_either_nothing() {
        let log = [task("t1", "r-1"), task("t2", "r-1"), claim("t2", "a-w1")];
        let agents = [agent("a-orch", None), agent("a-w1", Some("a-orch"))];
        let g = FocusGraph::build(&Tasks::fold(&log), &agents, &[]);
        assert_eq!(g.nodes.len(), 3, "the owner is its task node");
        assert_eq!(g.root_for(Some("a-w1"), None), Some(at(&g, "t2")));
        assert_eq!(g.root_for(Some("a-orch"), Some("r-1")), Some(at(&g, "t1")));
        assert!(g.edges.contains(&(at(&g, "t2"), at(&g, "a-orch"))));
        assert_eq!(g.root_for(Some("a-none"), None), None);
        assert_eq!(g.root_for(None, None), None);
    }

    #[test]
    fn a_run_known_only_by_its_file_is_read_and_a_run_with_tasks_is_not() {
        let g = file_run();
        let has = |a: &str, b: &str| g.edges.contains(&(at(&g, &format!("r-f/{a}")), at(&g, &format!("r-f/{b}"))));
        // `loose` has an edge, so its `parent` adds none.
        assert!(has("worker-1", "integrator") && has("worker-1", "worker-1-agent") && has("worker-1-agent", "loose"));
        assert!(!has("loose", "integrator"));
        assert_eq!(g.root_for(None, Some("r-f")), Some(at(&g, "r-f/integrator")));

        let run: OrchGraphFile = serde_json::from_value(json!({"run_id": "r-1", "nodes": [{"id": "stale"}]})).unwrap();
        let g = FocusGraph::build(&Tasks::fold(&[task("t1", "r-1")]), &[], &[run]);
        assert_eq!(g.nodes.len(), 1);
    }

    #[test]
    fn a_cycle_ends_and_reports_the_edge_it_cannot_draw() {
        let g = cycle();
        let v = g.view(at(&g, "b"));
        assert_eq!(v.nodes.len(), 4);
        assert_eq!(layout_focus(&v, 12, 3).undrawn.len(), 1);
    }

    #[test]
    fn layout_holds_on_every_fixture_focus_and_card_size() {
        for g in [dependencies(), workers_only(), file_run(), cycle()] {
            for root in 0..g.nodes.len() {
                let v = g.view(root);
                for (w, h) in [(24, 5), (16, 3)] {
                    check_layout(&v, &layout_focus(&v, w, h));
                }
            }
        }
    }

    #[test]
    fn feed_reads_on_from_its_position_and_across_a_seal() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("log");
        let put = |id: &str, seal: u64| drop(append_at(&dir, NewEvent::new("task.create", json!({"id": id})), 1_000, seal).unwrap());
        let mut feed = TaskFeed::default();
        assert!(!feed.tick(&dir));
        put("t1", BIG);
        assert!(feed.tick(&dir) && !feed.tick(&dir));
        let first = feed.offset;
        put("t2", BIG);
        assert!(feed.tick(&dir));
        assert!(feed.offset > first);
        // A one-byte limit seals the live segment before each append.
        put("t3", 1);
        put("t4", 1);
        assert!(feed.tick(&dir));
        assert_eq!(feed.tasks.tasks.keys().map(String::as_str).collect::<Vec<_>>(), ["t1", "t2", "t3", "t4"]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(feed.tick(&dir) && feed.tasks.tasks.is_empty(), "a removed log is a change");
        assert!(!feed.tick(&dir));
    }
}

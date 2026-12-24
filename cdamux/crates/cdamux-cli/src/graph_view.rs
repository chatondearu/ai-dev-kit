//! Focus graph (#1010): the data behind the Graph tab and the full-screen view, the
//! `card()` widget, keys that walk the edges, and the worker step bar.

use crate::fleet_draw::node_state_color;
use crate::fleet_tree::GraphTarget;
use crate::refresh::Marks;
use crate::theme;
use cdamux_core::focus_graph::{layout_lanes, FocusGraph, FocusKind, FocusLayout, FocusNode, FocusView, TaskFeed};
use cdamux_core::global_graph::{GlobalQuery, GlobalView, GraphFilter, Lane};
use cdamux_core::task::is_terminal;
use cdamux_core::{
    find_orch_graph_from_cwd, find_orch_run_from_cwd, find_orch_run_status_from_cwd,
    load_orch_graph_at, worker_steps, Glyph, NodeState, OrchGraphFile, OrchWorkerStatus, Step,
};
use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph, Widget, Wrap},
    Frame,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Footer while the full-screen Graph view is open.
const GRAPH_FOOTER: &str =
    "h j k l move · Enter jump · e card · o PR · r log · v view · f filter · +/- size · p pin · g/Esc back · q quit";
/// Same keys in 80 columns, so none is dropped.
const GRAPH_FOOTER_NARROW: &str =
    "hjkl·Enter jump·e card·o PR·r log·v view·f filter·+/- size·p pin·g back·q quit";

pub(crate) fn graph_footer(width: u16) -> &'static str {
    if (width as usize) < GRAPH_FOOTER.chars().count() {
        GRAPH_FOOTER_NARROW
    } else {
        GRAPH_FOOTER
    }
}

/// Below this terminal width a card is one row.
pub(crate) const COMPACT_BELOW_COLS: u16 = 100;
const CARD_MIN_W: usize = 16;
const CARD_MAX_W: usize = 30;
const EMPTY: &str = "(no task or agent for this row)";
const EMPTY_GLOBAL: &str = "(no running task or live agent)";
/// Card sizes of `+` / `-`: min width, max width, height.
const SIZES: [(usize, usize, usize); 3] = [(CARD_MIN_W, CARD_MAX_W, 3), (CARD_MIN_W, CARD_MAX_W, 5), (30, 44, 5)];

/// What the global view adds to a scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GlobalScene {
    pub(crate) lane_of: Vec<usize>,
    pub(crate) lanes: Vec<Lane>,
    pub(crate) filter: GraphFilter,
    /// The selection has a node here: it gets the heavy border.
    pub(crate) rooted: bool,
}

/// Level `+` / `-` start from at this terminal width.
pub(crate) fn default_size(cols: u16) -> usize {
    usize::from(cols >= COMPACT_BELOW_COLS)
}

/// What is drawn: the part of the graph around the root, or all of it by project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GraphScene {
    /// In [`FocusView::nodes`] order: card and edge positions index this.
    pub(crate) nodes: Vec<FocusNode>,
    pub(crate) view: FocusView,
    pub(crate) pinned: bool,
    /// Repository of the pin, else of the selection: for a node that names none.
    pub(crate) repo: String,
    /// Workers of the repo's run (step bar source).
    pub(crate) workers: Vec<OrchWorkerStatus>,
    pub(crate) workers_run: Option<String>,
    pub(crate) global: Option<GlobalScene>,
    /// Card size picked with `+` / `-` (full screen only).
    pub(crate) size: Option<usize>,
    /// Stuck badges and costs of the agents.
    pub(crate) marks: Marks,
}

impl GraphScene {
    pub(crate) fn new(graph: &FocusGraph, root: usize) -> Self {
        Self::of(graph, graph.view(root))
    }

    fn of(graph: &FocusGraph, view: FocusView) -> Self {
        let nodes = view.nodes.iter().map(|&i| graph.nodes[i].clone()).collect();
        Self { nodes, view, pinned: false, repo: String::new(), workers: Vec::new(), workers_run: None, global: None, size: None, marks: Marks::default() }
    }

    /// All projects; `root` is the id of the selection's node.
    pub(crate) fn global(graph: &FocusGraph, global: GlobalView, filter: GraphFilter, root: Option<&str>) -> Self {
        let mut scene = Self::of(graph, global.view);
        let at = root.and_then(|id| scene.nodes.iter().position(|n| n.id == id));
        scene.view.focus = at.unwrap_or(0);
        scene.global = Some(GlobalScene { lane_of: global.lane_of, lanes: global.lanes, filter, rooted: at.is_some() });
        scene
    }

    fn layout(&self, card_w: usize, card_h: usize) -> FocusLayout {
        let (lane_of, lanes) = self.global.as_ref().map_or((&[][..], 0), |g| (&g.lane_of[..], g.lanes.len()));
        layout_lanes(&self.view, lane_of, lanes, card_w, card_h)
    }

    /// Directory `e` and `o` act in.
    pub(crate) fn repo_for<'a>(&'a self, node: &'a FocusNode) -> Option<&'a str> {
        let own = node.repo.as_deref().filter(|r| std::path::Path::new(r).is_dir());
        own.or(Some(self.repo.as_str()).filter(|r| !r.is_empty()))
    }

    /// `None` when the global view has no card.
    pub(crate) fn focus_node(&self) -> Option<&FocusNode> {
        self.nodes.get(self.view.focus)
    }

    /// Position of the node `id`, else of the focus.
    pub(crate) fn position(&self, id: Option<&str>) -> usize {
        id.and_then(|id| self.nodes.iter().position(|n| n.id == id)).unwrap_or(self.view.focus)
    }

    /// `h`/`l` follow an edge left or right, `j`/`k` stay in the rank.
    pub(crate) fn step_from(&self, from: usize, key: char) -> usize {
        let layout = self.layout(1, 1);
        let at = |node: usize| layout.cards.iter().find(|c| c.node == node).map_or((0, 0), |c| (c.x, c.y));
        let (x, y) = at(from);
        let near = |nodes: Vec<usize>| nodes.into_iter().min_by_key(|&n| at(n).1.abs_diff(y));
        let edges = &self.view.edges;
        let next = match key {
            'h' => near(edges.iter().filter(|e| e.1 == from).map(|e| e.0).collect()),
            'l' => near(edges.iter().filter(|e| e.0 == from).map(|e| e.1).collect()),
            _ => layout
                .cards
                .iter()
                .filter(|c| c.x == x && if key == 'j' { c.y > y } else { c.y < y })
                .min_by_key(|c| c.y.abs_diff(y))
                .map(|c| c.node),
        };
        next.unwrap_or(from)
    }

    /// The worker the node stands for, when the agent records know it.
    pub(crate) fn worker_of(&self, node: &FocusNode) -> Option<&OrchWorkerStatus> {
        // A run-file node is `<run>/<node>`; its worker is `worker-<id>`, or its parent is.
        let file_id = node.id.rsplit_once('/').map(|(_, n)| n);
        let file_worker = file_id
            .and_then(|n| n.strip_prefix("worker-"))
            .or_else(|| node.parent.as_deref().and_then(|p| p.strip_prefix("worker-")))
            .map(|w| w.split('-').next().unwrap_or(w));
        let same_run = node.run.is_some() && node.run == self.workers_run;
        let issue = node.issue.map(|n| n.to_string());
        self.workers.iter().find(|w| {
            (node.agent.is_some() && w.agent_id == node.agent)
                || (same_run && (file_worker == Some(w.id.as_str()) || issue.as_deref() == Some(w.id.as_str())))
        })
    }

    /// Pipeline steps of [`Self::worker_of`] the node.
    pub(crate) fn steps_for(&self, node: &FocusNode) -> Option<Vec<Step>> {
        let worker = self.worker_of(node)?;
        let parent = format!("worker-{}", worker.id);
        let verifier = self
            .nodes
            .iter()
            .find(|n| n.role.as_deref() == Some("verifier") && n.parent.as_deref() == Some(parent.as_str()));
        Some(worker_steps(worker, verifier.map(FocusNode::state), now_secs()))
    }
}

struct Pin {
    id: String,
    /// Of a pinned agent node: it becomes its task's node once it claims one.
    agent: Option<String>,
    run: Option<String>,
    cwd: String,
}

/// Keeps the scene of the Graph tab / view up to date; reads nothing while hidden.
pub(crate) struct GraphPane {
    log_dir: Option<PathBuf>,
    agents_dir: Option<PathBuf>,
    pub(crate) feed: TaskFeed,
    pin: Option<Pin>,
    pub(crate) scene: Option<GraphScene>,
    /// Selection the scene was built for; empty forces a rebuild.
    key: String,
    cwd: String,
    /// Repository of the selected row, for a target that names no directory.
    pub(crate) row_repo: String,
    /// Agent records, with the (file, mtime) list they were read at.
    agents: (Vec<(PathBuf, Option<SystemTime>)>, Vec<serde_json::Value>),
    /// `[graph] done_hours`.
    pub(crate) done_hours: u32,
    /// Live tmux sessions, asked by the global view only; `None` when unknown.
    pub(crate) list_hosts: fn() -> Option<HashSet<String>>,
    /// Whether the agent has an unanswered ask (inbox read).
    has_ask: fn(&str) -> bool,
    /// Its answers, kept while no inbox and no agent record moves.
    asks: (Vec<(PathBuf, Option<SystemTime>, u64)>, HashMap<String, bool>),
    /// Set by the caller from its status cache.
    pub(crate) marks: Marks,
    /// `v` against the default: `Some(true)` = global.
    forced_global: Option<bool>,
    /// The default for the current selection: nothing to focus.
    auto_global: bool,
    pub(crate) filter: GraphFilter,
    pub(crate) size: Option<usize>,
    /// Main checkout of each node directory (one `git` call each).
    roots: HashMap<String, String>,
}

impl GraphPane {
    pub(crate) fn new(log_dir: Option<PathBuf>, agents_dir: Option<PathBuf>) -> Self {
        Self {
            log_dir,
            agents_dir,
            feed: TaskFeed::default(),
            pin: None,
            scene: None,
            key: String::new(),
            cwd: String::new(),
            row_repo: String::new(),
            agents: Default::default(),
            done_hours: cdamux_core::GraphConfig::default().done_hours,
            list_hosts: || None,
            has_ask: |id| cdamux_core::pending_ask_of(id).is_some(),
            asks: Default::default(),
            marks: Marks::default(),
            forced_global: None,
            auto_global: false,
            filter: GraphFilter::default(),
            size: None,
            roots: HashMap::new(),
        }
    }

    /// `v`: all projects, or around the selection.
    pub(crate) fn toggle_mode(&mut self) -> &'static str {
        let global = self.scene.as_ref().is_none_or(|s| s.global.is_none());
        self.forced_global = (global != self.auto_global).then_some(global);
        self.key.clear();
        if global {
            "graph: all projects (v: focus)"
        } else {
            "graph: focus on the selection (v: all projects)"
        }
    }

    /// `f`: next filter of the global view.
    pub(crate) fn cycle_filter(&mut self) -> String {
        if self.scene.as_ref().is_none_or(|s| s.global.is_none()) {
            return "filter: all-projects view only (v)".into();
        }
        self.filter = self.filter.next();
        self.key.clear();
        format!("filter: {}", self.filter.label())
    }

    /// `+` / `-`: one card size up or down from the one on screen.
    pub(crate) fn resize(&mut self, delta: isize, cols: u16) {
        let now = self.size.unwrap_or_else(|| default_size(cols));
        self.size = Some(now.saturating_add_signed(delta).min(SIZES.len() - 1));
        self.key.clear();
    }

    /// Rebuild when visible and the selection changed or the interval is `due`; true when
    /// the screen changes. Built even when the log did not move: a claim lease lapses with
    /// time alone.
    pub(crate) fn update(&mut self, visible: bool, due: bool, target: &GraphTarget, agent: Option<&str>) -> bool {
        if !visible {
            return false;
        }
        let key = format!("{target:?} {agent:?} {}", self.done_hours);
        if !due && key == self.key {
            return false;
        }
        self.key = key;
        if let Some(dir) = &self.log_dir {
            self.feed.tick(dir);
        }
        let scene = self.build(target, agent);
        let changed = scene != self.scene;
        self.scene = scene;
        changed
    }

    fn build(&mut self, target: &GraphTarget, agent: Option<&str>) -> Option<GraphScene> {
        let (cwd, run_file) = match target {
            GraphTarget::Runs { cwd, runs } => (cwd.as_str(), runs.first().and_then(|r| load_run(cwd, r))),
            GraphTarget::Latest(cwd) if !cwd.is_empty() => {
                (cwd.as_str(), find_orch_graph_from_cwd(cwd).ok().map(|(g, _)| g))
            }
            _ => ("", None),
        };
        let run = match target {
            GraphTarget::Runs { runs, .. } => runs.first().cloned(),
            _ => run_file.as_ref().map(|g| g.run_id.clone()),
        };
        self.cwd = if cwd.is_empty() { self.row_repo.clone() } else { cwd.to_string() };
        let mut runs: Vec<OrchGraphFile> = run_file.into_iter().collect();
        if let Some(Pin { run: Some(r), cwd, .. }) = &self.pin {
            if !runs.iter().any(|g| &g.run_id == r) {
                runs.extend(load_run(cwd, r));
            }
        }
        self.read_agents();
        self.check_inboxes();
        let graph = self.graph_of(&runs, &HashSet::new());
        let pinned = self.pin.as_ref().and_then(|p| {
            let same = graph.nodes.iter().position(|n| n.id == p.id);
            same.or_else(|| {
                let agent = p.agent.as_deref()?;
                // Record gone: no run either, so another task of it cannot take the pin.
                let known = self.agents.1.iter().any(|a| a["id"].as_str() == Some(agent));
                graph.root_for(Some(agent), p.run.as_deref().filter(|_| known))
            })
        });
        // The pinned node is gone: follow the selection again.
        if pinned.is_none() {
            self.pin = None;
        }
        let root = pinned.or_else(|| graph.root_for(agent, run.as_deref()));
        self.auto_global = root.is_none();
        let mut scene = if self.forced_global.unwrap_or(self.auto_global) {
            self.global_scene(root.map(|i| &graph.nodes[i]))
        } else {
            GraphScene::new(&graph, root?)
        };
        scene.size = self.size;
        scene.marks = self.marks.clone();
        let repo = self.pin.as_ref().map_or(self.cwd.as_str(), |p| p.cwd.as_str());
        let status = (!repo.is_empty()).then(|| find_orch_run_status_from_cwd(repo)).flatten();
        scene.pinned = pinned.is_some();
        scene.repo = repo.to_string();
        if let Some(status) = status {
            (scene.workers, scene.workers_run) = (status.workers, status.run_id);
        }
        Some(scene)
    }

    /// Forget the cached asks when an inbox or an agent record changed.
    fn check_inboxes(&mut self) {
        let inbox = self.agents_dir.as_ref().map(|d| d.with_file_name("inbox"));
        let mut stamp: Vec<(PathBuf, Option<SystemTime>, u64)> = inbox
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| {
                let meta = e.metadata().ok();
                let at = meta.as_ref().and_then(|m| m.modified().ok());
                (e.path(), at, meta.map_or(0, |m| m.len()))
            })
            .collect();
        stamp.extend(self.agents.0.iter().map(|(p, at)| (p.clone(), *at, 0)));
        stamp.sort();
        if stamp != self.asks.0 {
            self.asks = (stamp, HashMap::new());
        }
    }

    /// Tasks, agents and `runs`; a task without a directory takes its agent's. `live` agents
    /// stay on their task after the claim lapsed.
    fn graph_of(&mut self, runs: &[OrchGraphFile], live: &HashSet<String>) -> FocusGraph {
        let mut graph = FocusGraph::build_held(&self.feed.tasks, &self.agents.1, runs, |a| live.contains(a));
        for node in graph.nodes.iter_mut().filter(|n| n.repo.is_none()) {
            let record = self.agents.1.iter().find(|a| node.agent.is_some() && a["id"].as_str() == node.agent.as_deref());
            node.repo = record.and_then(|a| a["repo"].as_str().or(a["cwd"].as_str())).map(str::to_string);
        }
        // `msg ask` leaves the record `blocked`: only those are worth an inbox read.
        for node in &mut graph.nodes {
            let Some(id) = node.agent.as_deref() else { continue };
            let blocked = node.holder.as_deref() == Some("blocked")
                || (node.kind == FocusKind::Agent && node.status == "blocked");
            let has_ask = self.has_ask;
            node.asking = blocked && *self.asks.1.entry(id.to_string()).or_insert_with(|| has_ask(id));
        }
        graph
    }

    /// Every project, one lane each; `root` is the selection's node.
    fn global_scene(&mut self, root: Option<&FocusNode>) -> GraphScene {
        let hosts = (self.list_hosts)();
        // An agent without a tmux session cannot be told alive: only its task shows it.
        let dead = |a: &serde_json::Value| {
            let host = a["host"].as_str().filter(|h| !h.is_empty());
            let live = host.is_some_and(|h| hosts.as_ref().is_none_or(|live| live.contains(h)));
            (!live).then(|| a["id"].as_str().map(str::to_string)).flatten()
        };
        let gone: HashSet<String> = self.agents.1.iter().filter_map(dead).collect();
        let live: HashSet<String> = self
            .agents
            .1
            .iter()
            .filter(|a| !matches!(a["status"].as_str(), Some("done" | "error")))
            .filter_map(|a| a["id"].as_str().map(str::to_string))
            .filter(|id| !gone.contains(id))
            .collect();
        let graph = self.graph_of(&[], &live);
        // An agent whose claim lapsed is on its task here, not on a card of its own.
        let root = root.and_then(|r| {
            let same = graph.nodes.iter().position(|n| n.id == r.id);
            same.or_else(|| graph.root_for(r.agent.as_deref(), None)).map(|i| graph.nodes[i].id.clone())
        });
        let query = GlobalQuery {
            now_ms: cdamux_core::log::now_millis(),
            done_hours: self.done_hours.into(),
            gone: &gone,
            filter: self.filter,
        };
        // Called for shown nodes only: `git` never runs for hidden ones.
        let roots = &mut self.roots;
        let global = graph.global(&query, |n| {
            let Some(repo) = &n.repo else { return String::new() };
            let root = || cdamux_core::merge::repo_root(repo.as_ref()).display().to_string();
            roots.entry(repo.clone()).or_insert_with(root).clone()
        });
        GraphScene::global(&graph, global, self.filter, root.as_deref())
    }

    /// Parse the records again only when a file came, went or was rewritten.
    fn read_agents(&mut self) {
        let entries = self.agents_dir.as_ref().and_then(|d| std::fs::read_dir(d).ok());
        let mut stamp: Vec<(PathBuf, Option<SystemTime>)> = entries
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .map(|e| (e.path(), e.metadata().ok().and_then(|m| m.modified().ok())))
            .collect();
        stamp.sort();
        if stamp != self.agents.0 {
            let read = |p: &PathBuf| serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok();
            self.agents = (stamp.clone(), stamp.iter().filter_map(|(p, _)| read(p)).collect());
        }
    }

    /// `p`: keep the current focus whatever is selected, or follow the selection again.
    pub(crate) fn toggle_pin(&mut self) -> &'static str {
        self.key.clear();
        if self.pin.take().is_some() {
            return "graph: focus follows the selection";
        }
        if self.scene.as_ref().is_some_and(|s| s.global.is_some()) {
            return "graph: pin works in the focus view (v)";
        }
        let Some(node) = self.scene.as_ref().and_then(GraphScene::focus_node) else {
            return "graph: nothing to pin";
        };
        let agent = node.agent.clone().filter(|_| node.kind == FocusKind::Agent);
        self.pin = Some(Pin { id: node.id.clone(), agent, run: node.run.clone(), cwd: self.cwd.clone() });
        "graph: focus pinned (p to release)"
    }
}

fn load_run(cwd: &str, run: &str) -> Option<OrchGraphFile> {
    load_orch_graph_at(&find_orch_run_from_cwd(cwd, run)?).ok().map(|(g, _)| g)
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Vertical step list for a Worker row's sidecar (its width is unknown here, so no bar).
pub(crate) fn worker_steps_text(worker: Option<&OrchWorkerStatus>) -> String {
    worker
        .map(|w| {
            let steps = worker_steps(w, None, now_secs()).iter().map(Step::text).collect::<Vec<_>>();
            // Agent line (cli·tier model effort) first, when CDAMUX agents carries it.
            w.agent_detail().into_iter().chain(steps).collect::<Vec<_>>().join("\n")
        })
        .unwrap_or_default()
}

/// The stuck badge of a card. A finished task keeps its owner, who may be stuck elsewhere.
fn stuck_of(node: &FocusNode, marks: &Marks) -> Option<String> {
    marks.stuck(node.agent.as_deref()).filter(|_| !is_terminal(&node.status))
}

fn badges(node: &FocusNode, marks: &Marks) -> Line<'static> {
    let mut spans = Vec::new();
    if let Some(stuck) = stuck_of(node, marks) {
        // Instead of the status: the card is narrow, and stuck means working.
        spans.push(theme::badge(&stuck, theme::warn(), false));
    } else if !node.status.is_empty() {
        spans.push(theme::badge(&node.status, node_state_color(node.state()), false));
    }
    if let Some(pr) = node.pr {
        let (mark, color) = match node.checks.as_deref() {
            Some("green") => (format!(" {}", Glyph::Done.ch()), theme::ok()),
            Some("red") => (format!(" {}", Glyph::Error.ch()), theme::bad()),
            Some("pending") => (format!(" {}", Glyph::Pending.ch()), theme::warn()),
            _ => (String::new(), theme::ok()),
        };
        spans.push(Span::styled(format!(" PR#{pr}{mark}"), Style::default().fg(color)));
    }
    if let Some(n) = node.issue {
        spans.push(Span::styled(format!(" #{n}"), Style::default().fg(theme::accent())));
    }
    Line::from(spans)
}

/// One node: title, meta and badge rows (title only when `area` is three rows high).
/// Heavy border for the focus root only.
pub(crate) fn card(buf: &mut Buffer, area: Rect, node: &FocusNode, marks: &Marks, root: bool, selected: bool, dimmed: bool) {
    let border = if root {
        theme::accent()
    } else if node.asks() {
        theme::warn()
    } else {
        theme::muted()
    };
    let mut base = Style::default();
    if selected {
        base = base.bg(theme::sel()).add_modifier(Modifier::BOLD);
    }
    if dimmed {
        base = base.add_modifier(Modifier::DIM);
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(if root { BorderType::Thick } else { BorderType::Rounded })
        .border_style(Style::default().fg(border))
        .style(base);
    let inner = block.inner(area);
    block.render(area, buf);
    let title = if node.title.is_empty() { &node.id } else { &node.title };
    let state = node.state();
    let mut head = Line::from(vec![Span::styled(format!("{} ", state.icon()), Style::default().fg(node_state_color(state)))]);
    // A one-row card has no badge line: the stuck badge leads its title.
    if let Some(stuck) = stuck_of(node, marks).filter(|_| inner.height == 1) {
        head.push_span(Span::styled(format!("{stuck} "), Style::default().fg(theme::warn())));
    }
    head.push_span(Span::styled(title.clone(), Style::default().fg(theme::text())));
    // A run-file node is `<run>/<node>`: name the node, its title is only a message.
    let name = node.id.rsplit_once('/').map(|(_, n)| n);
    // Cost first: a narrow card cuts the end of the line.
    let cost = marks.cost(node.agent.as_deref());
    let meta = [cost, node.role.as_deref(), node.agent.as_deref().or(name).or(node.run.as_deref())]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let meta = Line::styled(meta, Style::default().fg(theme::muted()));
    for (y, line) in [head, meta, badges(node, marks)].iter().take(inner.height as usize).enumerate() {
        buf.set_line(inner.x, inner.y + y as u16, line, inner.width);
    }
}

/// Offset that centres `[at, at + len)` in `view` cells out of `total`.
fn scroll(at: usize, len: usize, total: usize, view: usize) -> usize {
    (at + len / 2).saturating_sub(view / 2).min(total.saturating_sub(view))
}

/// Project name and what it holds, zero counts left out.
fn lane_header(lane: &Lane) -> Line<'static> {
    let mut spans =
        vec![Span::styled(lane.name.clone(), Style::default().fg(theme::proj()).add_modifier(Modifier::BOLD))];
    let counts = [
        (lane.working, Glyph::Working, "working", theme::ok()),
        (lane.asks, Glyph::NeedsInput, "ask", theme::warn()),
        (lane.blocked, Glyph::Blocked, "blocked", node_state_color(NodeState::Blocked)),
        (lane.done, Glyph::Done, "done", node_state_color(NodeState::Done)),
    ];
    for (n, glyph, word, color) in counts.into_iter().filter(|c| c.0 > 0) {
        spans.push(Span::styled(format!("  {} {n} {word}", glyph.ch()), Style::default().fg(color)));
    }
    Line::from(spans)
}

/// The cards and edges, scrolled to keep `anchor` in view.
struct FocusWidget<'a> {
    scene: &'a GraphScene,
    cursor: Option<usize>,
    compact: bool,
}

/// Where the cards are for one area: shared by drawing and clicks.
struct Geometry {
    layout: FocusLayout,
    card_w: usize,
    card_h: usize,
    /// Scroll of the graph.
    left: usize,
    top: usize,
}

impl FocusWidget<'_> {
    fn geometry(&self, area: Rect) -> Geometry {
        let ranks = ((self.scene.layout(1, 1).width + 4) / 5).max(1);
        let level = self.scene.size.filter(|_| self.cursor.is_some()).unwrap_or(usize::from(!self.compact));
        let (min_w, max_w, card_h) = SIZES[level.min(SIZES.len() - 1)];
        let card_w = ((area.width as usize).saturating_sub((ranks - 1) * 4) / ranks).clamp(min_w, max_w);
        let layout = self.scene.layout(card_w, card_h);
        let anchor = self.cursor.unwrap_or(self.scene.view.focus);
        let (ax, ay) = layout.cards.iter().find(|c| c.node == anchor).map_or((0, 0), |c| (c.x, c.y));
        let left = scroll(ax, card_w, layout.width, area.width as usize);
        let top = scroll(ay, card_h, layout.height, area.height as usize);
        Geometry { layout, card_w, card_h, left, top }
    }
}

impl Widget for FocusWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let view = &self.scene.view;
        let rooted = self.scene.global.as_ref().is_none_or(|g| g.rooted);
        let Geometry { layout, card_w, card_h, left, top } = self.geometry(area);
        // Screen position of the graph cell `(x, y)`, when it is in view.
        let place = |x: usize, y: usize| {
            let (x, y) = (x.checked_sub(left)?, y.checked_sub(top)?);
            (x < area.width as usize && y < area.height as usize).then(|| (area.x + x as u16, area.y + y as u16))
        };
        for (&(x, y), &ch) in &layout.glyphs {
            if let Some(cell) = place(x, y).and_then(|p| buf.cell_mut(p)) {
                cell.set_char(ch).set_fg(theme::muted());
            }
        }
        // Headers stay at the left edge, over the cross-project edges that pass them.
        if let Some(global) = &self.scene.global {
            for (lane, &y) in global.lanes.iter().zip(&layout.lane_y) {
                if let Some(row) = y.checked_sub(top).filter(|&r| r < area.height as usize) {
                    buf.set_line(area.x, area.y + row as u16, &lane_header(lane), area.width);
                }
            }
        }
        // One small buffer per card: a whole-graph one is capped at u16::MAX cells.
        let size = Rect::new(0, 0, card_w as u16, card_h as u16);
        for c in &layout.cards {
            let visible = c.x < left + area.width as usize
                && c.x + card_w > left
                && c.y < top + area.height as usize
                && c.y + card_h > top;
            if !visible {
                continue;
            }
            let mut one = Buffer::empty(size);
            let node = &self.scene.nodes[c.node];
            let root = rooted && c.node == view.focus;
            card(&mut one, size, node, &self.scene.marks, root, self.cursor == Some(c.node), view.dimmed[c.node]);
            for y in 0..size.height {
                for x in 0..size.width {
                    if let Some(to) = place(c.x + x as usize, c.y + y as usize).and_then(|p| buf.cell_mut(p)) {
                        *to = one[(x, y)].clone();
                    }
                }
            }
        }
    }
}

/// Header rows, then the graph.
fn panel_parts(area: Rect) -> [Rect; 2] {
    Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).areas(area)
}

/// Card under `(column, row)` in a [`draw_graph_panel`] drawn in `area`, on a screen of at
/// least [`COMPACT_BELOW_COLS`] columns.
pub(crate) fn card_at(scene: &GraphScene, cursor: Option<usize>, area: Rect, column: u16, row: u16) -> Option<usize> {
    let [_, graph] = panel_parts(area);
    if !graph.contains((column, row).into()) {
        return None;
    }
    let g = FocusWidget { scene, cursor, compact: false }.geometry(graph);
    let (x, y) = ((column - graph.x) as usize + g.left, (row - graph.y) as usize + g.top);
    let under = |c: &&cdamux_core::focus_graph::Card| {
        (c.x..c.x + g.card_w).contains(&x) && (c.y..c.y + g.card_h).contains(&y)
    };
    g.layout.cards.iter().find(under).map(|c| c.node)
}

/// Header line + focus graph. `cursor` is the selected card of the full-screen view.
pub(crate) fn draw_graph_panel(f: &mut Frame, area: Rect, scene: Option<&GraphScene>, cursor: Option<usize>) {
    let muted = Style::default().fg(theme::muted());
    let Some(scene) = scene else {
        f.render_widget(Paragraph::new(EMPTY).style(muted).wrap(Wrap { trim: false }), area);
        return;
    };
    let mut header = match (&scene.global, scene.focus_node()) {
        (Some(g), _) => format!("all projects · filter: {}", g.filter.label()),
        (None, Some(n)) => format!("focus: {}", if n.title.is_empty() { &n.id } else { &n.title }),
        (None, None) => String::new(),
    };
    if scene.pinned {
        header.push_str(" · pinned");
    }
    let undrawn = scene.layout(1, 1).undrawn.len();
    if undrawn > 0 {
        header.push_str(&format!(" · cycle: {undrawn} edge not drawn"));
    }
    let parts = panel_parts(area);
    f.render_widget(Paragraph::new(header).style(muted), parts[0]);
    if scene.global.as_ref().is_some_and(|g| g.lanes.is_empty()) {
        f.render_widget(Paragraph::new(EMPTY_GLOBAL).style(muted), parts[1]);
        return;
    }
    let compact = f.area().width < COMPACT_BELOW_COLS;
    f.render_widget(FocusWidget { scene, cursor, compact }, parts[1]);
}

fn node_detail_text(node: &FocusNode) -> String {
    let state = node.state();
    let kind = node.role.as_deref().unwrap_or(match node.kind {
        FocusKind::Task => "task",
        FocusKind::Agent => "agent",
    });
    let mut lines = vec![format!("{} {} · {kind} · status {}", state.icon(), node.id, node.status)];
    lines.push(node.title.clone());
    let who = [node.agent.as_ref().map(|a| format!("agent {a}")), node.run.as_ref().map(|r| format!("run {r}"))];
    let what = [
        node.card.as_ref().map(|c| format!("card {c}")),
        node.pr.map(|n| format!("PR #{n}")),
        node.issue.map(|n| format!("issue #{n}")),
    ];
    for part in [who.into_iter().flatten().collect::<Vec<_>>(), what.into_iter().flatten().collect()] {
        if !part.is_empty() {
            lines.push(part.join(" · "));
        }
    }
    lines.join("\n")
}

/// Step bar: one line when it fits `width`, else a vertical list. Colours follow the node map.
pub(crate) fn step_bar_lines(steps: &[Step], width: usize) -> Vec<Line<'static>> {
    let span = |s: &Step| Span::styled(s.text(), Style::default().fg(node_state_color(s.state)));
    let one_line = steps.iter().map(|s| s.text().chars().count()).sum::<usize>()
        + steps.len().saturating_sub(1) * 3;
    if one_line <= width {
        let mut spans = Vec::new();
        for (i, s) in steps.iter().enumerate() {
            if i > 0 {
                let arrow = format!(" {} ", Glyph::Arrow.ch());
                spans.push(Span::styled(arrow, Style::default().fg(theme::muted())));
            }
            spans.push(span(s));
        }
        return vec![Line::from(spans)];
    }
    steps.iter().map(|s| Line::from(span(s))).collect()
}

/// Full-screen Graph view: the graph with a selection, the node detail, and the
/// selected worker's step bar under it.
pub(crate) fn draw_graph_screen(f: &mut Frame, area: Rect, scene: Option<&GraphScene>, cursor: usize) {
    let node = scene.and_then(|s| s.nodes.get(cursor));
    let bar = node
        .and_then(|n| scene?.steps_for(n))
        .map(|steps| step_bar_lines(&steps, area.width as usize))
        .unwrap_or_default();
    let bar_h = (bar.len() as u16).min(area.height.saturating_sub(10));
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(4), Constraint::Length(6), Constraint::Length(bar_h)])
        .split(area);
    draw_graph_panel(f, parts[0], scene, Some(cursor));
    let detail = node.map(node_detail_text).unwrap_or_else(|| "(no node selected)".into());
    let block = Block::default()
        .borders(Borders::TOP)
        .border_style(Style::default().fg(theme::muted()))
        .title(" node ");
    f.render_widget(
        Paragraph::new(detail)
            .style(Style::default().fg(theme::text()))
            .wrap(Wrap { trim: false })
            .block(block),
        parts[1],
    );
    f.render_widget(Paragraph::new(bar), parts[2]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cdamux_core::log::{append_at, now_millis, NewEvent};
    use serde_json::json;
    use std::path::Path;

    fn buffer_text(term: &ratatui::Terminal<ratatui::backend::TestBackend>) -> String {
        let buf = term.backend().buffer();
        (0..buf.area.height)
            .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn screen(w: u16, h: u16, scene: &GraphScene, cursor: usize) -> String {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw_graph_screen(f, f.area(), Some(scene), cursor)).unwrap();
        buffer_text(&term)
    }

    fn put(dir: &Path, kind: &str, data: serde_json::Value) {
        append_at(dir, NewEvent::new(kind, data), now_millis(), 8 << 20).unwrap();
    }

    /// `a` ← `b` in the log, one orchestrator record with a worker.
    fn lab() -> (tempfile::TempDir, GraphPane) {
        let tmp = tempfile::tempdir().unwrap();
        let (log, agents) = (tmp.path().join("log"), tmp.path().join("agents"));
        std::fs::create_dir_all(&agents).unwrap();
        for id in ["a", "b"] {
            put(&log, "task.create", json!({"id": id, "title": format!("task {id}")}));
        }
        put(&log, "task.edge", json!({"from": "b", "to": "a"}));
        for (id, parent) in [("a-orch", None), ("a-w1", Some("a-orch"))] {
            let record = json!({"id": id, "role": "worker", "status": "working", "parent": parent, "host": format!("c-{id}")});
            std::fs::write(agents.join(format!("{id}.json")), record.to_string()).unwrap();
        }
        let pane = GraphPane::new(Some(log), Some(agents));
        (tmp, pane)
    }

    fn focus(pane: &GraphPane) -> &str {
        &pane.scene.as_ref().expect("scene").focus_node().expect("node").id
    }

    #[test]
    fn hidden_reads_nothing() {
        let (_tmp, mut pane) = lab();
        assert!(!pane.update(false, true, &GraphTarget::None, Some("a-w1")));
        assert!(pane.feed.tasks.tasks.is_empty() && pane.scene.is_none());
    }

    #[test]
    fn selection_changes_the_focus_and_a_pinned_focus_stays() {
        let (_tmp, mut pane) = lab();
        assert!(pane.update(true, false, &GraphTarget::NoRun, Some("a-w1")));
        assert_eq!(focus(&pane), "a-w1");
        pane.update(true, false, &GraphTarget::NoRun, Some("a-orch"));
        assert_eq!(focus(&pane), "a-orch");
        pane.toggle_pin();
        pane.update(true, false, &GraphTarget::NoRun, Some("a-w1"));
        assert_eq!(focus(&pane), "a-orch");
        assert!(pane.scene.as_ref().unwrap().pinned);
        pane.toggle_pin();
        pane.update(true, false, &GraphTarget::NoRun, Some("a-w1"));
        assert_eq!(focus(&pane), "a-w1");
    }

    #[test]
    fn a_pinned_agent_stays_pinned_when_it_claims_a_task() {
        let (tmp, mut pane) = lab();
        pane.row_repo = "/pinned".into();
        pane.update(true, false, &GraphTarget::NoRun, Some("a-w1"));
        pane.toggle_pin();
        put(&tmp.path().join("log"), "task.claim", json!({"id": "a", "owner": "a-w1", "lease_ms": 600_000}));
        pane.row_repo = "/elsewhere".into();
        pane.update(true, true, &GraphTarget::NoRun, Some("a-orch"));
        assert_eq!(focus(&pane), "a");
        let scene = pane.scene.as_ref().unwrap();
        assert!(scene.pinned);
        assert_eq!(scene.repo_for(scene.focus_node().unwrap()), Some("/pinned"));
    }

    #[test]
    fn a_pin_releases_when_its_agent_record_is_gone() {
        let (tmp, mut pane) = lab();
        let run_of = |id: &str| json!({"id": id, "title": id, "run": "r-1"});
        put(&tmp.path().join("log"), "task.create", run_of("other"));
        pane.update(true, false, &GraphTarget::NoRun, Some("a-w1"));
        pane.toggle_pin();
        std::fs::remove_file(tmp.path().join("agents/a-w1.json")).unwrap();
        pane.update(true, true, &GraphTarget::NoRun, Some("a-orch"));
        assert_eq!(focus(&pane), "a-orch");
        assert!(!pane.scene.as_ref().unwrap().pinned);
    }

    #[test]
    fn nothing_selected_shows_every_project_and_v_switches() {
        let (_tmp, mut pane) = lab();
        let global = |p: &GraphPane| p.scene.as_ref().is_some_and(|s| s.global.is_some());
        pane.update(true, false, &GraphTarget::None, None);
        assert!(global(&pane));
        assert_eq!(pane.scene.as_ref().unwrap().nodes.len(), 4);
        pane.toggle_mode();
        pane.update(true, false, &GraphTarget::None, None);
        assert!(pane.scene.is_none(), "focus with nothing selected");
        pane.toggle_mode();
        pane.update(true, false, &GraphTarget::None, None);
        assert!(global(&pane));
        pane.update(true, false, &GraphTarget::NoRun, Some("a-w1"));
        assert!(!global(&pane), "a selection is focused by default");
        pane.toggle_mode();
        pane.update(true, false, &GraphTarget::NoRun, Some("a-w1"));
        assert!(global(&pane));
        assert_eq!(focus(&pane), "a-w1", "the selection stays marked");
    }

    #[test]
    fn filter_cycles_in_the_global_view_only_and_size_is_clamped() {
        let (_tmp, mut pane) = lab();
        pane.update(true, false, &GraphTarget::NoRun, Some("a-w1"));
        assert!(pane.cycle_filter().contains("all-projects view only"));
        assert_eq!(pane.filter, GraphFilter::All);
        pane.update(true, false, &GraphTarget::None, None);
        assert_eq!(pane.cycle_filter(), "filter: active");
        assert_eq!(pane.cycle_filter(), "filter: blocked and asks");
        assert_eq!(pane.cycle_filter(), "filter: all");
        pane.resize(1, 80);
        assert_eq!(pane.size, Some(1));
        pane.resize(5, 80);
        assert_eq!(pane.size, Some(2));
        pane.resize(-9, 120);
        assert_eq!(pane.size, Some(0));
    }

    #[test]
    fn a_worker_whose_tmux_session_is_gone_leaves_the_global_view() {
        let (tmp, mut pane) = lab();
        let record = json!({"id": "a-w1", "status": "working", "host": "c-w1"});
        std::fs::write(tmp.path().join("agents/a-w1.json"), record.to_string()).unwrap();
        std::fs::write(tmp.path().join("agents/a-none.json"), json!({"id": "a-none", "status": "working"}).to_string())
            .unwrap();
        pane.list_hosts = || Some(HashSet::from(["c-a-orch".to_string()]));
        pane.update(true, false, &GraphTarget::None, None);
        let ids: Vec<&str> = pane.scene.as_ref().unwrap().nodes.iter().map(|n| n.id.as_str()).collect();
        assert!(!ids.contains(&"a-w1") && !ids.contains(&"a-none") && ids.contains(&"a-orch"), "{ids:?}");
    }

    #[test]
    fn a_worker_with_a_claim_and_an_open_ask_counts_as_an_ask() {
        let (tmp, mut pane) = lab();
        let record = json!({"id": "a-w1", "status": "blocked", "host": "c-w1"});
        std::fs::write(tmp.path().join("agents/a-w1.json"), record.to_string()).unwrap();
        put(&tmp.path().join("log"), "task.claim", json!({"id": "a", "owner": "a-w1", "lease_ms": 600_000}));
        pane.has_ask = |id| id == "a-w1";
        pane.filter = GraphFilter::Attention;
        pane.update(true, false, &GraphTarget::None, None);
        let scene = pane.scene.as_ref().unwrap();
        // `b` waits for `a`: blocked. `a` itself asks.
        assert!(scene.nodes.iter().any(|n| n.id == "a" && n.asks()), "{:?}", scene.nodes);
        assert_eq!(scene.global.as_ref().unwrap().lanes.iter().map(|l| l.asks).sum::<usize>(), 1);
    }

    #[test]
    fn a_live_owner_of_a_lapsed_claim_is_counted_once_and_its_ask_is_read_once() {
        static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let (tmp, mut pane) = lab();
        let record = json!({"id": "a-w1", "status": "blocked", "host": "c-w1"});
        std::fs::write(tmp.path().join("agents/a-w1.json"), record.to_string()).unwrap();
        put(&tmp.path().join("log"), "task.claim", json!({"id": "a", "owner": "a-w1", "lease_ms": 0}));
        pane.has_ask = |_| {
            READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            true
        };
        pane.update(true, false, &GraphTarget::None, None);
        pane.update(true, true, &GraphTarget::None, None);
        let scene = pane.scene.as_ref().unwrap();
        assert!(!scene.nodes.iter().any(|n| n.id == "a-w1"), "no card of its own: {:?}", scene.nodes);
        assert_eq!(scene.global.as_ref().unwrap().lanes.iter().map(|l| l.asks).sum::<usize>(), 1);
        assert_eq!(READS.load(std::sync::atomic::Ordering::SeqCst), 1, "cached across ticks");
    }

    #[test]
    fn cards_show_the_stuck_badge_and_the_cost_of_their_agent() {
        let mut s = scene();
        let open = s.position(Some("b"));
        s.nodes[open].agent = Some("a-1".into());
        s.marks.stuck.insert("a-1".into(), "15m".into());
        s.marks.cost.insert("a-1".into(), "1.5000 usd".into());
        let wide = screen(120, 24, &s, open);
        assert!(wide.contains("stuck 15m") && wide.contains("1.5000 usd"), "{wide}");
        assert!(screen(80, 24, &s, open).contains("stuck 15m"));
        assert!(GRAPH_FOOTER_NARROW.chars().count() <= 80, "{GRAPH_FOOTER_NARROW}");
        let short = crate::keymap::fit_footer(GRAPH_FOOTER_NARROW, 60);
        assert!(short.chars().count() <= 60 && short.ends_with("g back·q quit"), "{short}");
    }

    #[test]
    fn a_finished_task_shows_no_stuck_badge() {
        let mut s = scene();
        let done = s.position(Some("a"));
        s.nodes[done].agent = Some("a-1".into());
        s.marks.stuck.insert("a-1".into(), "15m".into());
        for width in [80, 120] {
            let text = screen(width, 24, &s, done);
            assert!(!text.contains("stuck"), "{text}");
        }
    }

    #[test]
    fn a_task_holder_waiting_for_input_counts_as_an_ask() {
        for (status, lease_ms) in [("needs_input", 0), ("waiting", 0), ("needs_input", 600_000)] {
            let (tmp, mut pane) = lab();
            let record = json!({"id": "a-w1", "status": status, "host": "c-w1"});
            std::fs::write(tmp.path().join("agents/a-w1.json"), record.to_string()).unwrap();
            put(&tmp.path().join("log"), "task.claim", json!({"id": "a", "owner": "a-w1", "lease_ms": lease_ms}));
            pane.filter = GraphFilter::Attention;
            pane.update(true, false, &GraphTarget::None, None);
            let scene = pane.scene.as_ref().unwrap();
            assert!(scene.nodes.iter().any(|n| n.id == "a" && n.asks()), "{status} {lease_ms}: {:?}", scene.nodes);
            assert_eq!(scene.global.as_ref().unwrap().lanes.iter().map(|l| l.asks).sum::<usize>(), 1);
        }
    }

    /// Every card of a scrolled global view can be selected and is drawn inside the pane.
    #[test]
    fn the_selected_card_of_a_large_global_view_is_always_visible() {
        let mut log = Vec::new();
        for i in 0..40 {
            let (id, repo) = (format!("n{i:02}"), format!("/p{}", i % 4));
            log.push(json!({"type": "task.create", "repo": repo, "data": {"id": id, "title": id}}));
            if i >= 8 {
                log.push(json!({"type": "task.edge", "data": {"from": id, "to": format!("n{:02}", i - 8)}}));
            }
        }
        let graph = FocusGraph::build(&cdamux_core::task::Tasks::fold(&log), &[], &[]);
        let gone = HashSet::new();
        let q = GlobalQuery { now_ms: 0, done_hours: 6, gone: &gone, filter: GraphFilter::All };
        let v = graph.global(&q, |n| n.repo.clone().unwrap_or_default());
        let mut s = GraphScene::global(&graph, v, GraphFilter::All, None);
        for level in 0..SIZES.len() {
            s.size = Some(level);
            for (i, node) in s.nodes.iter().enumerate() {
                let text = screen(60, 20, &s, i);
                // The title is also in the detail panel: look above it.
                let graph_part = text.split(" node ").next().unwrap();
                assert!(graph_part.contains(&node.title), "size {level} {}\n{text}", node.title);
            }
        }
    }

    #[test]
    fn a_lapsed_lease_moves_the_focus_without_a_new_event() {
        let (tmp, mut pane) = lab();
        put(&tmp.path().join("log"), "task.claim", json!({"id": "a", "owner": "a-w1", "lease_ms": 1500}));
        pane.update(true, false, &GraphTarget::NoRun, Some("a-w1"));
        assert_eq!(focus(&pane), "a");
        assert!(!pane.update(true, true, &GraphTarget::NoRun, Some("a-w1")), "nothing moved");
        std::thread::sleep(std::time::Duration::from_millis(1600));
        assert!(pane.update(true, true, &GraphTarget::NoRun, Some("a-w1")));
        assert_eq!(focus(&pane), "a-w1");
    }

    fn scene() -> GraphScene {
        let log = [
            json!({"type": "task.create", "data": {"id": "a", "title": "parser", "status": "done", "pr": 7, "checks": "green"}}),
            json!({"type": "task.create", "data": {"id": "b", "title": "render"}}),
            json!({"type": "task.create", "data": {"id": "c", "title": "docs"}}),
            json!({"type": "task.edge", "data": {"from": "b", "to": "a"}}),
            json!({"type": "task.edge", "data": {"from": "c", "to": "a"}}),
        ];
        let graph = FocusGraph::build(&cdamux_core::task::Tasks::fold(&log), &[], &[]);
        GraphScene::new(&graph, 0)
    }

    #[test]
    fn keys_walk_edges_and_ranks() {
        let s = scene();
        let id = |p: usize| s.nodes[p].id.as_str();
        let a = s.position(Some("a"));
        let right = s.step_from(a, 'l');
        assert!(["b", "c"].contains(&id(right)));
        assert_eq!(s.step_from(right, 'h'), a);
        let top = s.position(Some("b"));
        assert_eq!(id(s.step_from(top, 'j')), "c");
        assert_eq!(s.step_from(s.step_from(top, 'j'), 'k'), top);
        assert_eq!(s.step_from(a, 'h'), a, "nothing to the left");
    }

    #[test]
    fn cards_are_heavy_for_the_root_only_and_one_row_under_100_columns() {
        let s = scene();
        let wide = screen(120, 24, &s, 0);
        assert_eq!(wide.matches('┏').count(), 1, "{wide}");
        assert_eq!(wide.matches('╭').count(), 2, "{wide}");
        assert!(wide.contains("[ done ] PR#7 ✓"), "{wide}");
        let narrow = screen(80, 24, &s, 0);
        assert!(narrow.contains("parser") && !narrow.contains("[ done ]"), "{narrow}");
    }

    #[test]
    fn a_graph_larger_than_a_ratatui_buffer_still_draws() {
        let mut log = vec![json!({"type": "task.create", "data": {"id": "root", "title": "root"}})];
        for i in 0..600 {
            let id = format!("w{i:03}");
            log.push(json!({"type": "task.create", "data": {"id": id, "title": id}}));
            log.push(json!({"type": "task.edge", "data": {"from": "root", "to": id}}));
        }
        let graph = FocusGraph::build(&cdamux_core::task::Tasks::fold(&log), &[], &[]);
        let s = GraphScene::new(&graph, 0);
        let text = screen(120, 40, &s, s.position(Some("w599")));
        assert!(text.contains("w599"), "{text}");
    }

    #[test]
    fn step_bar_of_the_selected_worker_is_shown() {
        let mut s = scene();
        s.nodes[0].agent = Some("a-7".into());
        s.workers = vec![serde_json::from_value(json!({"id": "7", "agent_id": "a-7", "phase": "ci",
            "phases": [{"phase": "agent", "started_at": 100}, {"phase": "verify", "started_at": 220},
                {"phase": "ci", "started_at": 230}]}))
        .unwrap()];
        let text = screen(100, 24, &s, 0);
        assert!(text.contains("✓ implement 2m00s → ✓ verify 10s → ✓ review → ◎ CI"), "{text}");
        assert_eq!(step_bar_lines(&s.steps_for(&s.nodes[0]).unwrap(), 24).len(), 5);
        assert!(s.steps_for(&s.nodes[1]).is_none());
    }

    #[test]
    fn worker_sidecar_lists_steps() {
        let mut w: OrchWorkerStatus = serde_json::from_value(json!({"id": "1", "phase": "ci",
            "phases": [{"phase": "agent", "started_at": 100}, {"phase": "verify", "started_at": 220},
                {"phase": "ci", "started_at": 230}]}))
        .unwrap();
        let text = worker_steps_text(Some(&w));
        assert!(text.starts_with("✓ implement 2m00s\n✓ verify 10s\n✓ review"), "{text}");
        assert!(text.contains("\n◎ CI ") && text.ends_with("· PR"), "{text}");
        assert_eq!(worker_steps_text(None), "");
        w.cli = Some("claude".into());
        w.model = Some("opus".into());
        assert!(worker_steps_text(Some(&w)).starts_with("claude opus\n✓ implement"));
    }

    #[test]
    fn scroll_keeps_the_anchor_visible() {
        assert_eq!(scroll(40, 3, 30, 50), 0);
        assert_eq!(scroll(0, 3, 100, 20), 0);
        assert_eq!(scroll(50, 3, 100, 20), 41);
        assert_eq!(scroll(96, 3, 100, 20), 80);
    }
}

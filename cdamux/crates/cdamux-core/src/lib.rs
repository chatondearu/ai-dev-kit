//! Shared configuration and domain types for cdamux.

mod account;
pub mod acp;
pub mod acp_run;
pub mod adapter;
mod client_sandbox;
pub mod collect;
mod agent_status;
mod agents_util;
mod board_index;
pub mod board_archive;
pub mod board_reconcile;
pub mod preamble;
pub mod progress;
mod live_board;
mod client_name;
mod daemon;
mod diff;
mod digest;
mod escalation;
mod events;
pub mod fold;
mod foam;
mod glyphs;
pub use glyphs::{set_ascii_icons, Glyph};
pub mod hermetic;
mod home_migrate;
mod hooklog;
mod markdown;
mod notes;
mod open;
pub use open::{foam_doc_at, open_doc, run_opener, OpenApp, OpenConfig, OpenTargetDoc, OPEN_WAIT};
mod issue_ref;
mod links;
pub mod lock;
pub mod log;
pub mod measures;
mod measures_prs;
pub mod merge;
pub mod merge_background;
pub mod pr_watch;
mod pr_checks;
pub use pr_checks::{CheckState, PrChecks};
mod elevate;
pub mod usage;
mod msg;
mod liveness;
pub use liveness::{kick as kick_watch, run_watch as run_liveness_watch};
pub mod proj;
pub mod queue;
pub mod run_drain;
pub mod task;
mod orch;
mod orch_graph;
mod orch_graph_layout;
pub mod focus_graph;
pub mod global_graph;
mod orch_status;
mod orch_steps;
mod paths;
mod project_tree;
mod restore;
mod say;
mod send;
mod session;
mod session_chrome;
mod session_links;
mod session_manage;
mod sidebar;
pub mod session_registry;
mod spawn;
mod state;
mod state_finalize;
mod state_gc;
mod stuck;
pub use stuck::verdicts as stuck_verdicts;
pub mod event_tail;
mod subagent_ledger;
mod wip;
mod worktree;
mod worktree_clean;
mod worktree_prune;
pub use worktree_prune::prune_worktrees;
pub mod orch_dir;
pub mod disk_report;
mod worker;
mod worker_archive;
pub use worker_archive::{agent_record_any, archived_agents, remove_worktree, RemovedWorktree};
pub mod worker_git;
mod worker_optin;
pub mod worker_gh;
pub mod worker_note;
pub mod nix_cache;
mod dev_shell;
pub use worker_optin::{check_config, ConfigCheck};
pub mod sandbox_proxy;
pub mod sandbox_profile;
pub mod sandbox_broker;
pub mod sandbox_bwrap;
pub mod exec_view;
pub mod sandbox_fwd;
pub mod worker_sandbox;
pub mod boundary;
mod tiers;
mod tailnet_api;
mod tmux;
pub mod trust;
pub mod heavy;
pub mod secrets;
pub mod gate_batch;
pub mod launch;
pub mod model_guard;
pub mod grounding;
pub mod run_cleanup;
pub mod run_graph_plan;
mod run_agent;
pub mod run_headless;
pub mod run_issue;
pub mod run_issue_host;
pub mod run_loop;
pub mod run_pr_fix;
pub mod run_pr_fix_host;
pub mod run_prep;
pub mod run_steer;
pub mod run_watch;
pub mod task_pick;
pub mod run_review;
pub mod run_review_pr;
pub mod run_ship;
pub mod verify;
pub mod watchdog;
mod capture;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

pub use daemon::{grouped_for_list, grouped_for_list_ex};
pub use events::{
    emit_board_scope, last_turn_reply, parse_cursor, read_events, record_reply, EventFilter,
    EventTail, EventsError, EVENTS_SCHEMA_VERSION, EXIT_CURSOR_REFUSED, MAX_REPLY_BYTES,
};
pub use digest::{digest, DIGEST_MAX_BYTES};
pub use escalation::{decide as decide_tier, REASON_CLASSES};
pub use diff::{
    format_review_prompt, git_diff_unified, parse_unified_diff, DiffError, DiffHunk,
};
pub use project_tree::{
    build_project_session_tree, build_project_session_tree_ex, project_for_path, project_key,
    state_icon, ProjectSessionTree,
    ProjectTreeNode,
};
pub use session_links::{
    session_forest, tail_lines, tree_roots, ChildKind, ChildRow, PreviewSource, SessionForest,
};
pub use subagent_ledger::{session_subagents, subagent_ledger_path, transcript_tail};
pub use session_chrome::{session_agent_label, SessionChrome, AGENT_LABEL_MISSING};
pub use agent_status::{
    heuristic_applies, load_reported_status, may_overwrite, parse_reported_status,
    resolve_display_status,
    DEFAULT_WORKING_WARN_SECONDS,
};
pub use session::{
    classify_session, classify_session_ex, enrich_sessions, enrich_sessions_ex, group_sessions,
    parse_hook_session_state, EnrichedSession, GroupedSessions, SessionGroup, SessionState,
};
pub use tailnet_api::{
    check_tailnet_token, decode_path_segment, dispatch_tailnet_request, resolve_tailnet_bind_ip,
    resolve_tailnet_token, tailnet_token_mode_warning, tailnet_token_path,
    LiveTailnetBackend, TailnetApiBackend, TailnetIpError, TailnetResponse, TAILNET_TOKEN_HEADER,
};
pub use board_index::{
    board_index_file, refresh_board_index, BoardIndex, RefreshOptions, BOARD_INDEX_FILE,
};
pub use live_board::{
    emit_board_diffs, emit_on_agent_status, emit_refresh_foam_changes, parse_scope,
    snapshot_for_projects, BoardCardView, BoardCounts, BoardError, BoardLive, BoardScope,
    BoardSnapshot, BOARD_COLUMNS, DONE_CAP,
};
pub use foam::extract_foam_path_from_text;
pub use markdown::render_markdown_terminal;
pub use notes::{ensure_note_file, note_refs_for_projects, resolve_note_path, NoteRef};
pub use orch_graph_layout::{
    graph_node_order, layout_orch_graph, CellClass, GraphCell, GraphLayout, NodeBox, NodeState, BOX_H,
};
pub use orch_graph::{
    find_orch_graph_for_session, find_orch_graph_for_session_from_cwd, find_orch_graph_from_cwd,
    find_orch_run, find_orch_run_from_cwd, is_live_run_status, orch_graph_is_stale, orch_graph_header,
    format_orch_graph_panel, format_orch_graph_panel_ex, format_orch_graph_panel_with_history,
    list_live_orch_runs, list_orch_graph_runs, load_orch_graph, load_orch_graph_at, orch_graph_live_dir,
    orch_graph_path, orch_graph_runs_dir, run_repo_matches, OrchGraphError, OrchGraphFile, OrchGraphNode,
    OrchGraphRunSummary,
};
pub use issue_ref::{issue_from_branch_or_path, parse_issue_number};
pub use links::{
    agent_cwd, clear_links, parse_link_ref, refresh_links, set_link_override, AgentLinks, LinkRef,
    LINK_TTL_SECS,
};
pub use orch_status::{
    find_orch_run_status_from_cwd, load_orch_run_status, orch_agents_dir, project_has_orch_artifacts,
    OrchRunStatusFile, OrchWorkerStatus, PhaseMark,
};
pub use orch_steps::{step_worker_id, worker_steps, Step};
pub use agents_util::{
    command_on_path, preferred_spawn_agent, preferred_spawn_agent_index,
};
pub use client_name::{is_product_client, normalize_client_name};
pub use home_migrate::{
    apply_home_migration, legacy_home, plan_home_migration, HomeMigration,
};
pub use paths::{cdamux_home, explicit_cdamux_home, cdamux_state_dir, env_lock, TempHome};
pub use orch::{
    agent_scope_is_global, find_live_global_orchestrator, global_orch_cwd, orch_boot_prompt,
    orch_boot_prompt_child, orch_boot_prompt_for, orch_boot_prompt_global, spawn_orchestrator,
    OrchError, OrchNewRequest, OrchNewResult, ORCHESTRATOR_SKILL, ORCH_SCOPE_GLOBAL,
};
pub use orch::{list_orchestrators, orch_scope_of_agent, OrchEntry, ORCH_SCOPE_PROJECT};
pub use capture::{capture_session, CaptureError, PaneCapture, CAPTURE_MAX_LINES};
pub use state::{
    agent_state_path, generate_agent_id, generate_run_id, initial_agent_value, state_append,
    state_append_sticky, state_get, state_list, state_set, state_update, valid_state_id,
    StateKind,
};
pub use state_finalize::{
    agent_subtree, apply_dismiss, finalize_session_host, kill_agent_permanent, kill_permanent, orphan_agent_eligible, orphan_run_eligible,
    plan_dismiss_agent, plan_dismiss_run, sweep_orphans, DismissPlan, DismissReject, FinalizeReport,
};
pub use state_gc::{
    agent_eligible, agent_has_no_host, apply_fixture_purge, archive_agent, archive_run,
    is_fixture_path, is_gc_agent_status, is_gc_run_status, is_resumable_dormant,
    plan_fixture_purge, run_eligible, run_gc, run_gc_agents_only, FixturePurgePlan, GcReport,
    DEFAULT_RETENTION_DAYS,
};
pub use restore::{
    dormant, is_busy_state, is_done_record, last_global_orch_record, login_targets, parents_first,
    pick_global_orch_record, reap_dead_agent_panes, alert_long_blocked, tick_long_blocked, BLOCKED_ALERT_SECS, restart_plan, restore_one, restore_subtree,
    restore_targets, resume_command, RestoreError, RestoreOutcome, DEAD_AGENT_PANE_SECS,
};
pub use restore::{fresh_start, handoff_path, restore_fresh, FreshStart};
pub use msg::{
    agent_parent_id, append_message, ask_answered, enable_background_waker, find_message,
    format_unread_digest, generate_msg_id, has_pending_ask, inbox_badges, inbox_due_in, msg_send,
    WakePolicy, DEFAULT_WAKE_DONE_SECS, DEFAULT_WAKE_PRESENCE_SECS, DEFAULT_WAKE_REPORT_SECS,
    presence_hold, wake_presence_secs,
    pending_ask_of, reply_to_ask_ref, PendingAsk,
    read_inbox_all, read_messages, read_messages_max, reply_to_ask, resolve_agent_id, run_waker, unread_count,
    valid_kind, wake_once, wake_plan, wake_quiet_secs, wake_text, Delivery, Message, MsgError,
    SendOutcome, WakePlan, DEFAULT_NUDGE_QUIET_SECS, DEFAULT_WAKE_QUIET_SECS, MAX_MSG_BYTES,
};
pub use elevate::{
    ElevateOutcome, ElevateReply, ElevateRequest, ELEVATE_ANSWER_MAX_BYTES, ELEVATE_OUTPUT_MAX,
};
pub use say::{answer_ask, answer_elevate, escalate_ask, run_drain_retry, say, say_drain, AnswerResult, SayOutcome, SayResult};
pub use wip::WipHandoff;
pub use sidebar::{
    client_session, default_client, find_sidebar, focus_main_pane, follow_session, spawn_sidebar,
    SidebarSide, DEFAULT_SIDEBAR_WIDTH,
};
pub use send::{send_input, send_to_session, SendError, InputOutcome, SEND_KEYS, tmux_has_session};
pub use session_manage::{
    current_tmux_session, ensure_home_session, ensure_nav_session, home_session_new_argv,
    is_home_session, is_nav_session, kill_tmux_session, leave_nav_to_session,
    mark_session_cdamux_return, nav_return_or_home, neutralize_detach_on_destroy,
    rename_tmux_session,
    should_ensure_home_before_kill, switch_client_to_session, toggle_nav_client,
    unique_session_name,
};
pub use spawn::{
    agent_enabled, configured_agent_ids, default_agent_name, default_shell_command,
    resolve_agent_command, AGENT_IDS,
    session_name_for_path, spawn_tmux_session_ex, spawn_tmux_session_with_layout, PaneLayout,
    SpawnError, SpawnExtra, SpawnOutcome,
};
pub use account::{account_add, account_list_lines, find_hooks_script, resolve_account, with_account, Account};
pub use tiers::{
    agent_tier, escalate, launch_flags, resolve_tier, tier_at_least, tier_rank,with_launch_flags, Escalation,
    Launch, TIERS,
};
pub use worker::{
    count_live_workers, default_guard, ensure_orch_run, kill_worker, kit_root, list_workers, worker_client,
    peek_worker, reap_verdict, reap_workers, KilledAgent, ReapItem,
    shell_single_quote, spawn_worker, with_first_prompt, worker_ls_line, worker_settings_json_with,
    SettingsExtra, WorkerError, WorkerRow,
    WorkerSpawnRequest, WorkerSpawnResult,
};
// The Linux git mounts of a sandboxed worker (tests/bwrap_commit.rs).
pub use worker::{bwrap_git_sets, codex_git_entries, worker_branch};
pub use worktree::{
    current_branch, git_toplevel, list_local_branches, list_worktrees, resolve_worktree_dest,
    worktree_add_new_branch, SpawnBase, WorktreeEntry, WorktreeError,
};
pub use worktree_clean::{
    check_free_space, checkout_bytes, clean_verdict, clean_worktrees, format_bytes, gh_pr_state,
    mark_managed, registry_paths, CleanItem, PrState, MANAGED_MARKER,
    Verdict, DEFAULT_DISPOSABLE, DEFAULT_MIN_FREE_GIB,
};
pub use tmux::{
    capture_pane_text, classify_pane_heuristics, is_hidden_fleet_session, list_panes_all,
    list_tmux_sessions, list_tmux_sessions_or_none_running, list_tmux_sessions_strict, parse_list_panes_all, parse_list_sessions, send_line_to_session,
    session_owner, tmux_user_option,
    SessionPaneInfo, HOME_SESSION_NAME, NAV_SESSION_NAME, TmuxError, TmuxSession,
};

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("read config: {0}")]
    Read(String),
    #[error("parse config: {0}")]
    Parse(String),
    #[error("write config: {0}")]
    Write(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub schema_version: u32,
    #[serde(default)]
    pub projects: ProjectsConfig,
    #[serde(default)]
    pub sessions: SessionsConfig,
    #[serde(default)]
    pub daemon: DaemonConfig,
    #[serde(default)]
    pub agents: AgentsConfig,
    #[serde(default)]
    pub ui: UiConfig,
    #[serde(default)]
    pub notes: NotesConfig,
    /// External app for foam documents (PRD-1005).
    #[serde(default)]
    pub open: OpenConfig,
    #[serde(default)]
    pub graph: GraphConfig,
    #[serde(default)]
    pub worktrees: WorktreesConfig,
    /// Retention for `cdamux state gc` (ADR-011 / PRD-239).
    #[serde(default)]
    pub state: StateConfig,
    /// Machine-wide orchestrator policy (ADR-015 / PRD-357).
    #[serde(default)]
    pub orchestrator: OrchestratorConfig,
    /// `cdamux run` knobs: `[run.watchdog]` silence bounds (PLAN-679 slice 8).
    #[serde(default, skip_serializing_if = "watchdog::RunConfig::is_default")]
    pub run: watchdog::RunConfig,
    /// Per-project worker allowlist opt-ins (ADR-019 amendment 2026-12-10).
    #[serde(default, skip_serializing_if = "WorkerConfig::is_empty")]
    pub worker: WorkerConfig,
    /// Secret check before publication and merge (factory slice 1.3).
    #[serde(default, skip_serializing_if = "secrets::SecretsConfig::is_default")]
    pub secrets: secrets::SecretsConfig,
}

/// `[graph]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphConfig {
    /// Hours a finished task stays on the global graph (`0` hides them). Default 6.
    #[serde(default = "default_done_hours")]
    pub done_hours: u32,
}

fn default_done_hours() -> u32 {
    6
}

impl Default for GraphConfig {
    fn default() -> Self {
        Self { done_hours: default_done_hours() }
    }
}

/// `[worker]`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkerConfig {
    /// `[worker.projects."<main checkout path>"]` (`~` expanded).
    #[serde(default)]
    pub projects: std::collections::BTreeMap<String, WorkerProject>,
    /// Cap of a sandboxed worker's private Nix cache ([`nix_cache`], `0` = no cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nix_cache_max_mib: Option<u64>,
    /// Default of `worker spawn --guard` ([`default_guard`]); unset: `sandbox`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<boundary::Guard>,
}

impl WorkerConfig {
    fn is_empty(&self) -> bool {
        self.projects.is_empty() && self.nix_cache_max_mib.is_none() && self.guard.is_none()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkerProject {
    /// Extra command prefixes this project's Claude workers may run ([`worker_optin`]).
    #[serde(default)]
    pub allow: Vec<String>,
    /// Remote flake refs its text-guarded Claude workers may name in `nix flake
    /// metadata|show` ([`worker_optin`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flake_refs: Vec<String>,
    /// Sandboxed workers of this project write `~/.cache/nix` instead of a private cache.
    #[serde(default)]
    pub default_nix_cache: bool,
    /// Sandboxed workers get the flake's dev shell `PATH`, computed on the host ([`dev_shell`]).
    #[serde(default)]
    pub dev_shell: bool,
    /// Sandboxed workers read their own GitHub repo through the broker ([`worker_gh`]).
    #[serde(default)]
    pub github_read: bool,
    /// Sandboxed workers read and edit this project's notes through the broker
    /// ([`worker_note`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluffmind: Option<FluffmindGrant>,
}

/// `fluffmind = { vault = "…", folder = "…" }` of a [`WorkerProject`]: what its workers reach.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FluffmindGrant {
    /// Vault id.
    pub vault: String,
    /// Folder of the vault (`""`: all of it).
    pub folder: String,
    /// Server origin; else the one the stored token of the vault names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
}

/// The `[worker]` config for a request of a worker: a parse error would quote the offending
/// line of the user config, so only its kind is given back.
pub(crate) fn worker_config() -> Result<WorkerConfig, String> {
    load_config().map(|c| c.worker).map_err(|e| match e {
        ConfigError::Parse(_) => "the user config does not parse: ask your parent".into(),
        _ => "the user config cannot be read: ask your parent".into(),
    })
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: 1,
            projects: ProjectsConfig::default(),
            sessions: SessionsConfig::default(),
            daemon: DaemonConfig::default(),
            agents: AgentsConfig::default(),
            ui: UiConfig::default(),
            notes: NotesConfig::default(),
            open: OpenConfig::default(),
            graph: GraphConfig::default(),
            worktrees: WorktreesConfig::default(),
            state: StateConfig::default(),
            orchestrator: OrchestratorConfig::default(),
            run: watchdog::RunConfig::default(),
            worker: WorkerConfig::default(),
            secrets: secrets::SecretsConfig::default(),
        }
    }
}

/// `[orchestrator]` — machine-wide caps for `cdamux worker spawn` (ADR-015).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchestratorConfig {
    /// Cap on live workers across all projects (`0` = no cap). Default 6.
    #[serde(default = "default_max_workers")]
    pub max_workers: u32,
    /// Seconds an unread `done` waits before it wakes its recipient, so a batch arrives
    /// as one wake (`0` = at once). Default 300 (ADR-018 amendment 2026-12-07).
    #[serde(default = "default_done_wake_secs")]
    pub done_wake_secs: u32,
    /// Ceiling for an unread `report`: it never wakes on its own before that (`0` = at
    /// once). Default 1800.
    #[serde(default = "default_report_wake_secs")]
    pub report_wake_secs: u32,
    /// A keystroke of a tmux client attached to the host session holds any typed paste
    /// (wake line, `say`, turn-end drain) this long (`0` = off). Default 30 (ADR-023).
    #[serde(default = "default_wake_presence_secs")]
    pub wake_presence_secs: u32,
    /// `msg send` refuses a sender's line once it has this many unread lines in one inbox
    /// (`0` = no cap). Default 20 (ADR-023 guard 6a).
    #[serde(default = "default_sender_max_unread")]
    pub sender_max_unread: u32,
    /// A `working` worker repeating one tool call this many times in a row gets its parent
    /// one `error` (`0` = off). Default 5 (ADR-023 guard 6b).
    #[serde(default = "default_stuck_repeat_calls")]
    pub stuck_repeat_calls: u32,
    /// Same, for a pane tail unchanged this many minutes while the turn runs (`0` = off).
    /// Default 20.
    #[serde(default = "default_stuck_quiet_mins")]
    pub stuck_quiet_mins: u32,
    /// A repeat run whose mean gap between calls is longer than this is a poll, not a
    /// loop (`0` = any pace). Default 60.
    #[serde(default = "default_stuck_repeat_max_gap_secs")]
    pub stuck_repeat_max_gap_secs: u32,
    /// An inbox due this long and unread is woken once more, then after the same delay its
    /// recipient's parent gets one `error` (`0` = off). Default 10.
    #[serde(default = "default_unread_delay_mins")]
    pub unread_delay_mins: u32,
    /// A worker without `done`, outside a turn, on a pane quiet this long gets its parent
    /// one `error` (`0` = off). Default 15.
    #[serde(default = "default_idle_delay_mins")]
    pub idle_delay_mins: u32,
}

fn default_unread_delay_mins() -> u32 {
    liveness::DEFAULT_UNREAD_DELAY_MINS
}

fn default_idle_delay_mins() -> u32 {
    liveness::DEFAULT_IDLE_DELAY_MINS
}

fn default_max_workers() -> u32 {
    6
}

fn default_done_wake_secs() -> u32 {
    msg::DEFAULT_WAKE_DONE_SECS
}

fn default_report_wake_secs() -> u32 {
    msg::DEFAULT_WAKE_REPORT_SECS
}

fn default_wake_presence_secs() -> u32 {
    msg::DEFAULT_WAKE_PRESENCE_SECS
}

fn default_sender_max_unread() -> u32 {
    msg::DEFAULT_SENDER_MAX_UNREAD
}

fn default_stuck_repeat_calls() -> u32 {
    stuck::DEFAULT_STUCK_REPEAT_CALLS
}

fn default_stuck_quiet_mins() -> u32 {
    stuck::DEFAULT_STUCK_QUIET_MINS
}

fn default_stuck_repeat_max_gap_secs() -> u32 {
    stuck::DEFAULT_STUCK_REPEAT_MAX_GAP_SECS
}

impl Default for OrchestratorConfig {
    fn default() -> Self {
        Self {
            max_workers: default_max_workers(),
            done_wake_secs: default_done_wake_secs(),
            report_wake_secs: default_report_wake_secs(),
            wake_presence_secs: default_wake_presence_secs(),
            sender_max_unread: default_sender_max_unread(),
            stuck_repeat_calls: default_stuck_repeat_calls(),
            stuck_quiet_mins: default_stuck_quiet_mins(),
            stuck_repeat_max_gap_secs: default_stuck_repeat_max_gap_secs(),
            unread_delay_mins: default_unread_delay_mins(),
            idle_delay_mins: default_idle_delay_mins(),
        }
    }
}

/// `$CDAMUX_HOME` retention policy (`cdamux state gc`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateConfig {
    /// Days before done/error agents and finished runs (no host) are archived.
    #[serde(default = "default_retention_days")]
    pub retention_days: u32,
}

fn default_retention_days() -> u32 {
    DEFAULT_RETENTION_DAYS
}

impl Default for StateConfig {
    fn default() -> Self {
        Self {
            retention_days: default_retention_days(),
        }
    }
}

/// Optional parent directory for spawn-time `git worktree add` (ADR-003: not the Ready watcher),
/// plus build-cache cleanup and the spawn disk guard (ADR-017).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorktreesConfig {
    #[serde(default)]
    pub root: Option<PathBuf>,
    /// Git-ignored dirs `cdamux worker clean` may delete in finished worktrees.
    #[serde(
        default = "default_disposable",
        deserialize_with = "deserialize_disposable"
    )]
    pub disposable: Vec<String>,
    /// What `worker clean` removes: `auto` (dry runs the first week), `dry-run` or `off`.
    #[serde(default)]
    pub collect: collect::CollectMode,
    /// `worker spawn` refuses below this free space on the worktree filesystem (`0` = off).
    #[serde(default = "default_min_free_gib")]
    pub min_free_gib: u64,
}

fn default_disposable() -> Vec<String> {
    worktree_clean::DEFAULT_DISPOSABLE
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn default_min_free_gib() -> u64 {
    worktree_clean::DEFAULT_MIN_FREE_GIB
}

fn deserialize_disposable<'de, D>(d: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = Vec::<String>::deserialize(d)?;
    for e in &v {
        worktree_clean::validate_disposable(e).map_err(serde::de::Error::custom)?;
    }
    Ok(v)
}

impl Default for WorktreesConfig {
    fn default() -> Self {
        Self {
            root: None,
            disposable: default_disposable(),
            collect: collect::CollectMode::default(),
            min_free_gib: default_min_free_gib(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectsConfig {
    #[serde(default = "default_discover")]
    pub discover: DiscoverMode,
    #[serde(default = "default_max_depth")]
    pub max_depth: u32,
    #[serde(default)]
    pub roots: Vec<ProjectRoot>,
}

fn default_discover() -> DiscoverMode {
    DiscoverMode::GitOnly
}

fn default_max_depth() -> u32 {
    6
}

impl Default for ProjectsConfig {
    fn default() -> Self {
        Self {
            discover: DiscoverMode::GitOnly,
            max_depth: 6,
            roots: Vec::new(),
        }
    }
}

impl ProjectsConfig {
    /// Canonical `path` when it exists under a configured root, else `None`. Both sides
    /// are canonicalized so `..` and symlinks cannot escape a root.
    pub fn resolve_under_roots(&self, path: &Path) -> Option<PathBuf> {
        let path = std::fs::canonicalize(path).ok()?;
        self.roots
            .iter()
            .filter_map(|r| std::fs::canonicalize(&r.path).ok())
            .any(|root| path.starts_with(&root))
            .then_some(path)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRoot {
    pub path: PathBuf,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverMode {
    Flat,
    GitOnly,
    Depth,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionsConfig {
    #[serde(default)]
    pub attach_mode: AttachMode,
    #[serde(default)]
    pub group_by: GroupBy,
}

impl Default for SessionsConfig {
    fn default() -> Self {
        Self {
            attach_mode: AttachMode::Mirror,
            group_by: GroupBy::Project,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AttachMode {
    #[default]
    Mirror,
    Exclusive,
}

/// Dynamic session list grouping (epilande ccmux parity target).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    #[default]
    Project,
    Cwd,
    Agent,
    GroupPath,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonConfig {
    #[serde(default = "default_poll")]
    pub poll_interval_seconds: u32,
    #[serde(default = "default_idle")]
    pub idle_seconds_for_needs_input: u32,
    /// Quiet `working` pane (seconds) before Fleet shows `working ⚠` (ADR-011 §3).
    #[serde(default = "default_working_warn")]
    pub working_warn_seconds: u32,
    #[serde(default)]
    pub listen_tailnet: bool,
    #[serde(default = "default_port")]
    pub tailnet_port: u16,
}

fn default_poll() -> u32 {
    2
}
fn default_idle() -> u32 {
    3
}
fn default_working_warn() -> u32 {
    agent_status::DEFAULT_WORKING_WARN_SECONDS
}
fn default_port() -> u16 {
    7480
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            poll_interval_seconds: 2,
            idle_seconds_for_needs_input: 3,
            working_warn_seconds: default_working_warn(),
            listen_tailnet: false,
            tailnet_port: 7480,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentsConfig {
    #[serde(default = "default_agent")]
    pub default: String,
    #[serde(default)]
    pub cursor: Option<AgentEntry>,
    #[serde(default)]
    pub opencode: Option<AgentEntry>,
    #[serde(default)]
    pub claude: Option<AgentEntry>,
    #[serde(default)]
    pub pi: Option<AgentEntry>,
    #[serde(default)]
    pub antigravity: Option<AgentEntry>,
    #[serde(default)]
    pub codex: Option<AgentEntry>,
    /// Grok Build (`grok`), run only under the cdamux OS sandbox (ADR-019 amendment
    /// 2026-12-08 (c)).
    #[serde(default)]
    pub grok: Option<AgentEntry>,
    /// Factory `droid` (ADR-030).
    #[serde(default)]
    pub factory: Option<AgentEntry>,
    /// Gemini CLI (`gemini`), native adapter (ADR-030); Antigravity keeps its own slot.
    #[serde(default)]
    pub gemini: Option<AgentEntry>,
    /// Any other `[agents.<name>]` block: a generic client (`client = "acp"`, ADR-030) run
    /// from its `command`, no Rust change per CLI.
    #[serde(flatten)]
    pub custom: std::collections::BTreeMap<String, AgentEntry>,
}

/// Claude: the default client of a spawn that names no agent.
fn default_agent() -> String {
    "claude".to_string()
}

impl Default for AgentsConfig {
    fn default() -> Self {
        Self {
            default: default_agent(),
            cursor: None,
            opencode: None,
            claude: None,
            pi: None,
            antigravity: None,
            codex: None,
            grok: None,
            custom: Default::default(),
            factory: None,
            gemini: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentEntry {
    /// Generic client of a custom `[agents.<name>]` block: `"acp"` (ADR-030). Unset on the
    /// built-in slots, whose name is their client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    /// Hosts a sandboxed `acp` worker reaches (`*.domain` or `host`). Empty: any host, the
    /// writes stay confined to the worktree.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<String>,
    /// When empty, spawn uses the agent id as the executable name (ccmux parity).
    #[serde(default)]
    pub command: String,
    /// Resume command template with `{id}` (the agent conversation id), used by
    /// `cdamux restore`. Unset → built-in default per agent; `""` → never resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    /// `false` hides the kind from the agent pickers only; explicit `--agent`
    /// and restore still resolve it (ADR-022). Written only when `false`.
    #[serde(default = "enabled_default", skip_serializing_if = "is_enabled_default")]
    pub enabled: bool,
    /// `[agents.claude.accounts]`: label → Claude config dir (`~` expanded), PRD-513. A
    /// worker started with `--account <label>` runs with `CLAUDE_CONFIG_DIR=<dir>`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub accounts: std::collections::BTreeMap<String, String>,
    /// Label used when neither `--account` nor the caller names one. A sibling key of
    /// `accounts`, so no label can collide with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_account: Option<String>,
}

impl Default for AgentEntry {
    fn default() -> Self {
        Self {
            client: None,
            domains: Vec::new(),
            command: String::new(),
            resume: None,
            enabled: true,
            accounts: Default::default(),
            default_account: None,
        }
    }
}

fn enabled_default() -> bool {
    true
}

fn is_enabled_default(enabled: &bool) -> bool {
    *enabled
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    #[serde(default = "default_ui_mode")]
    pub default_mode: UiMode,
    /// Max lines for dashboard pane preview (tmux capture-pane).
    #[serde(default = "default_preview_max_lines")]
    pub preview_max_lines: u32,
    /// Draw status and node glyphs in ASCII, for fonts without them.
    #[serde(default)]
    pub ascii_icons: bool,
}

fn default_ui_mode() -> UiMode {
    UiMode::Dashboard
}

fn default_preview_max_lines() -> u32 {
    80
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            default_mode: UiMode::Dashboard,
            preview_max_lines: default_preview_max_lines(),
            ascii_icons: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UiMode {
    Dashboard,
    Pick,
}

/// Markdown notes: per-project file or optional central directory (ADR-004 local only).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotesConfig {
    /// When set, notes live here as `{slug}.md` derived from the project path.
    #[serde(default)]
    pub central_root: Option<PathBuf>,
    /// Relative path under each project when `central_root` is unset.
    #[serde(default = "default_notes_relative")]
    pub relative_path: PathBuf,
    /// External editor command; empty uses `$EDITOR` then `vi`.
    #[serde(default)]
    pub editor: String,
}

fn default_notes_relative() -> PathBuf {
    PathBuf::from(".cdamux/notes.md")
}

impl Default for NotesConfig {
    fn default() -> Self {
        Self {
            central_root: None,
            relative_path: default_notes_relative(),
            editor: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub path: PathBuf,
    pub root_label: String,
}

pub fn config_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CDAMUX_CONFIG").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|p| p.join("cdamux").join("config.toml"))
}

pub fn load_config() -> Result<Config, ConfigError> {
    let path = config_path().ok_or_else(|| ConfigError::Read("no config path".into()))?;
    load_config_from(&path)
}

/// Load config from an explicit path (missing file → defaults).
pub fn load_config_from(path: &std::path::Path) -> Result<Config, ConfigError> {
    if !path.exists() {
        return Ok(Config::default());
    }
    let raw = std::fs::read_to_string(path).map_err(|e| ConfigError::Read(e.to_string()))?;
    toml::from_str(&raw).map_err(|e| ConfigError::Parse(e.to_string()))
}

/// Persist config to the XDG `config.toml` (creates parent dir if needed).
pub fn save_config(cfg: &Config) -> Result<(), ConfigError> {
    let path = config_path().ok_or_else(|| ConfigError::Write("no config path".into()))?;
    save_config_to(cfg, &path)
}

/// Persist config to an explicit path (creates parent dir if needed).
///
/// An existing file is patched in place: only keys whose value differs from
/// what the file loads to today are written, so comments, ordering and keys
/// cdamux does not know survive. The write is atomic (temp file + rename).
pub fn save_config_to(cfg: &Config, path: &std::path::Path) -> Result<(), ConfigError> {
    let werr = |e: &dyn std::fmt::Display| ConfigError::Write(e.to_string());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| werr(&e))?;
    }
    let new = toml::to_string_pretty(cfg).map_err(|e| werr(&e))?;
    let raw = match std::fs::read_to_string(path) {
        Ok(old) => patch_config_text(&old, &new)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => new,
        Err(e) => return Err(ConfigError::Read(e.to_string())),
    };
    // Rename over the symlink target, not the link (e.g. a dotfiles checkout).
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut tmp = target.clone().into_os_string();
    tmp.push(".tmp");
    let written = std::fs::write(&tmp, raw).and_then(|()| {
        // The new inode would otherwise take the umask mode (e.g. 0600 → 0644).
        if let Ok(meta) = std::fs::metadata(&target) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, &target)
    });
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        werr(&e)
    })
}

/// Apply the diff between what `old` loads to and `new` onto `old`'s text.
fn patch_config_text(old: &str, new: &str) -> Result<String, ConfigError> {
    let perr = |e: &dyn std::fmt::Display| ConfigError::Parse(e.to_string());
    let mut doc: toml_edit::DocumentMut = old.parse().map_err(|e| perr(&e))?;
    let old_cfg: Config = toml::from_str(old).map_err(|e| perr(&e))?;
    let base = toml::to_string_pretty(&old_cfg).map_err(|e| ConfigError::Write(e.to_string()))?;
    let base: toml_edit::DocumentMut = base.parse().map_err(|e| perr(&e))?;
    let new: toml_edit::DocumentMut = new.parse().map_err(|e| perr(&e))?;
    patch_table(doc.as_table_mut(), base.as_table(), new.as_table());
    Ok(doc.to_string())
}

/// Keys gone from `new` are removed from `file`, changed or added ones are
/// written; keys absent from both (unknown to cdamux) are never touched.
fn patch_table(
    file: &mut dyn toml_edit::TableLike,
    base: &dyn toml_edit::TableLike,
    new: &dyn toml_edit::TableLike,
) {
    let empty = toml_edit::Table::new();
    for (key, _) in base.iter().filter(|(k, _)| !new.contains_key(k)) {
        file.remove(key);
    }
    for (key, new_item) in new.iter() {
        let base_item = base.get(key);
        let changed = base_item.map(ToString::to_string) != Some(new_item.to_string());
        match file.get_mut(key) {
            // A table the file lacks gets only its changed keys, not every default.
            None if new_item.is_table() => {
                let mut t = toml_edit::Table::new();
                let b = base_item.and_then(toml_edit::Item::as_table_like).unwrap_or(&empty);
                patch_table(&mut t, b, new_item.as_table_like().unwrap());
                if !t.is_empty() {
                    file.insert(key, toml_edit::Item::Table(t));
                }
            }
            None if changed => {
                file.insert(key, unpositioned(new_item));
            }
            None => {}
            Some(file_item) => match (file_item.as_table_like_mut(), new_item.as_table_like()) {
                (Some(f), Some(n)) => {
                    let b = base_item.and_then(toml_edit::Item::as_table_like).unwrap_or(&empty);
                    patch_table(f, b, n);
                }
                _ if changed => replace_item(file_item, new_item),
                _ => {}
            },
        }
    }
}

/// Overwrite a value, keeping the file's spacing and trailing comment.
fn replace_item(file: &mut toml_edit::Item, new: &toml_edit::Item) {
    match (&mut *file, unpositioned(new).into_value()) {
        (toml_edit::Item::Value(fv), Ok(mut nv)) => {
            *nv.decor_mut() = fv.decor().clone();
            *fv = nv;
        }
        _ => *file = unpositioned(new),
    }
}

/// Copy without the source document's table positions, so an inserted table
/// prints after its parent instead of at its index in the other document.
fn unpositioned(item: &toml_edit::Item) -> toml_edit::Item {
    use toml_edit::{ArrayOfTables, Item, Table};
    let table = |t: &Table| {
        let mut out = Table::new();
        for (k, v) in t.iter() {
            out.insert(k, unpositioned(v));
        }
        out
    };
    match item {
        Item::Table(t) => Item::Table(table(t)),
        Item::ArrayOfTables(a) => {
            let mut out = ArrayOfTables::new();
            for t in a.iter() {
                out.push(table(t));
            }
            Item::ArrayOfTables(out)
        }
        other => other.clone(),
    }
}

/// Discover projects under configured roots (v0: flat + git_only).
pub fn discover_projects(cfg: &ProjectsConfig) -> Vec<Project> {
    let mut out = Vec::new();
    for root in &cfg.roots {
        let label = if root.label.is_empty() {
            root.path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
        } else {
            root.label.clone()
        };
        match cfg.discover {
            DiscoverMode::Flat => discover_flat(&root.path, &label, &mut out),
            DiscoverMode::GitOnly | DiscoverMode::Depth => {
                discover_git(&root.path, &label, cfg.max_depth, &mut out);
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

/// Resolve `worker spawn --repo <path|project>` to a git toplevel.
///
/// Existing directory → `git_toplevel` (or [`ResolveSpawnRepoError::NotGit`]).
/// Otherwise match `Project.name` from [`discover_projects`]: one hit → its path;
/// zero → unknown; several → ambiguous with `root_label/name` candidates.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ResolveSpawnRepoError {
    #[error("path is not inside a git repository")]
    NotGit,
    #[error("unknown project '{0}'")]
    Unknown(String),
    #[error("ambiguous project '{name}': {candidates}")]
    Ambiguous { name: String, candidates: String },
}

pub fn resolve_spawn_repo(
    cfg: &ProjectsConfig,
    value: &str,
) -> Result<PathBuf, ResolveSpawnRepoError> {
    let path = Path::new(value);
    if path.is_dir() {
        return git_toplevel(path).ok_or(ResolveSpawnRepoError::NotGit);
    }
    let found = discover_projects(cfg);
    let matches: Vec<&Project> = found.iter().filter(|p| p.name == value).collect();
    match matches.as_slice() {
        [] => Err(ResolveSpawnRepoError::Unknown(value.to_string())),
        [one] => Ok(one.path.clone()),
        many => Err(ResolveSpawnRepoError::Ambiguous {
            name: value.to_string(),
            candidates: many
                .iter()
                .map(|p| format!("{}/{}", p.root_label, p.name))
                .collect::<Vec<_>>()
                .join(", "),
        }),
    }
}

fn discover_flat(root: &Path, label: &str, out: &mut Vec<Project>) {
    let entries = match std::fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        out.push(Project {
            name,
            path,
            root_label: label.to_string(),
        });
    }
}

fn discover_git(root: &Path, label: &str, max_depth: u32, out: &mut Vec<Project>) {
    walk_git(root, label, max_depth, 0, out);
}

fn walk_git(dir: &Path, label: &str, max_depth: u32, depth: u32, out: &mut Vec<Project>) {
    if depth > max_depth {
        return;
    }
    if dir.join(".git").exists() {
        let name = dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| dir.to_string_lossy().to_string());
        out.push(Project {
            name,
            path: dir.to_path_buf(),
            root_label: label.to_string(),
        });
        // Do not descend into submodules/repos inside a repo for v0.
        return;
    }
    if depth == max_depth {
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        walk_git(&path, label, max_depth, depth + 1, out);
    }
}

#[cfg(test)]
pub(crate) use hermetic::write_exe;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn resolve_under_roots_refuses_symlink_escape_and_sibling_prefix() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("root");
        let evil = tmp.path().join("root-evil");
        fs::create_dir_all(root.join("proj")).unwrap();
        fs::create_dir(&evil).unwrap();
        std::os::unix::fs::symlink(&evil, root.join("link")).unwrap();
        let projects = ProjectsConfig {
            roots: vec![ProjectRoot { path: root.clone(), label: String::new() }],
            ..Default::default()
        };
        assert!(projects.resolve_under_roots(&root.join("proj")).is_some());
        assert_eq!(projects.resolve_under_roots(&root.join("link")), None);
        assert_eq!(projects.resolve_under_roots(&evil), None);
    }

    #[test]
    fn config_parses_notes_section() {
        let raw = r#"
schema_version = 1
[notes]
central_root = "/tmp/notes"
relative_path = "notes.md"
editor = "nvim"
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        assert_eq!(cfg.notes.central_root.as_deref(), Some(Path::new("/tmp/notes")));
        assert_eq!(cfg.notes.relative_path, PathBuf::from("notes.md"));
        assert_eq!(cfg.notes.editor, "nvim");
    }

    #[test]
    fn default_agent_is_claude_and_config_overrides_it() {
        let cfg: Config = toml::from_str("schema_version = 1\n").unwrap();
        assert_eq!(cfg.agents.default, "claude");
        assert_eq!(AgentsConfig::default().default, "claude");
        let raw = "schema_version = 1\n[agents]\ndefault = \"cursor\"\n[agents.opencode]\nunguarded = true\n";
        let cfg: Config = toml::from_str(raw).unwrap();
        assert_eq!(cfg.agents.default, "cursor");
        // The removed `unguarded` key of an old config is ignored on read, not an error.
        assert!(cfg.agents.opencode.as_ref().is_some_and(|e| e.enabled));
    }

    #[test]
    fn config_parses_state_retention_default_fourteen() {
        let cfg: Config = toml::from_str("schema_version = 1\n").unwrap();
        assert_eq!(cfg.state.retention_days, 14);

        let raw = r#"
schema_version = 1
[state]
retention_days = 7
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        assert_eq!(cfg.state.retention_days, 7);
    }

    #[test]
    fn claude_accounts_parse_and_default_to_none() {
        let none: Config = toml::from_str("schema_version = 1\n[agents.claude]\ncommand = \"claude\"\n").unwrap();
        let entry = none.agents.claude.unwrap();
        assert!(entry.accounts.is_empty() && entry.default_account.is_none());
        let raw = "schema_version = 1\n[agents.claude]\ndefault_account = \"work\"\n\
                   [agents.claude.accounts]\nwork = \"~/.claude\"\nperso = \"~/.claude-perso\"\n";
        let entry = toml::from_str::<Config>(raw).unwrap().agents.claude.unwrap();
        assert_eq!(entry.default_account.as_deref(), Some("work"));
        assert_eq!(entry.accounts["perso"], "~/.claude-perso");
    }

    #[test]
    fn config_parses_orchestrator_max_workers_default_six() {
        let cfg: Config = toml::from_str("schema_version = 1\n").unwrap();
        assert_eq!(cfg.orchestrator.max_workers, 6);
        assert_eq!((cfg.orchestrator.done_wake_secs, cfg.orchestrator.report_wake_secs), (300, 1800));
        assert_eq!(cfg.orchestrator.wake_presence_secs, 30);
        assert_eq!((cfg.orchestrator.stuck_repeat_calls, cfg.orchestrator.stuck_quiet_mins), (5, 20));
        assert_eq!(cfg.orchestrator.stuck_repeat_max_gap_secs, 60);

        let raw = r#"
schema_version = 1
[orchestrator]
max_workers = 0
done_wake_secs = 0
wake_presence_secs = 0
stuck_repeat_calls = 0
stuck_quiet_mins = 45
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        assert_eq!(cfg.orchestrator.max_workers, 0);
        assert_eq!((cfg.orchestrator.done_wake_secs, cfg.orchestrator.report_wake_secs), (0, 1800));
        assert_eq!(cfg.orchestrator.wake_presence_secs, 0);
        assert_eq!((cfg.orchestrator.stuck_repeat_calls, cfg.orchestrator.stuck_quiet_mins), (0, 45));
    }

    #[test]
    fn config_parses_worktrees_disposable_and_guard() {
        let cfg: Config = toml::from_str("schema_version = 1\n").unwrap();
        assert_eq!(cfg.worktrees.disposable, vec!["target", "node_modules", ".nuxt", ".output"]);
        assert_eq!(cfg.worktrees.min_free_gib, 40);

        let raw = r#"
schema_version = 1
[worktrees]
disposable = ["cdamux/target", "dist"]
min_free_gib = 0
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        assert_eq!(cfg.worktrees.disposable, vec!["cdamux/target", "dist"]);
        assert_eq!(cfg.worktrees.min_free_gib, 0);

        for bad in ["/tmp", "../up", "a/../b", ""] {
            let raw = format!("schema_version = 1\n[worktrees]\ndisposable = [\"{bad}\"]\n");
            assert!(toml::from_str::<Config>(&raw).is_err(), "{bad:?}");
        }
    }

    const COMMENTED: &str = r#"# cdamux config — hand-written
schema_version = 1
my_unknown_top = "keep me"

[sessions]
# how Fleet groups sessions
group_by = "project"   # trailing note
future_key = 3

[agents]
default = "cursor"

[agents.cursor]
command = "cursor-agent" # my binary
enabled = false

[ui]
# lines kept in preview
preview_max_lines = 200
"#;

    fn save_then_read(raw: &str, edit: impl FnOnce(&mut Config)) -> String {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        fs::write(&path, raw).unwrap();
        let mut cfg = load_config_from(&path).unwrap();
        edit(&mut cfg);
        save_config_to(&cfg, &path).unwrap();
        assert!(!tmp.path().join("config.toml.tmp").exists());
        fs::read_to_string(&path).unwrap()
    }

    #[test]
    fn save_unchanged_config_is_byte_identical() {
        assert_eq!(save_then_read(COMMENTED, |_| {}), COMMENTED);
    }

    #[test]
    fn save_keeps_comments_and_unknown_keys_and_updates_value() {
        let out = save_then_read(COMMENTED, |c| {
            c.sessions.group_by = GroupBy::Cwd;
            c.ui.preview_max_lines = 50;
        });
        let want = COMMENTED
            .replace(r#"group_by = "project""#, r#"group_by = "cwd""#)
            .replace("preview_max_lines = 200", "preview_max_lines = 50");
        assert_eq!(out, want);
    }

    #[test]
    fn save_removing_an_override_deletes_only_that_key() {
        let out = save_then_read(COMMENTED, |c| c.agents.cursor.as_mut().unwrap().enabled = true);
        assert_eq!(out, COMMENTED.replace("enabled = false\n", ""));
    }

    #[test]
    fn save_adds_a_new_table_next_to_its_parent() {
        let out = save_then_read(COMMENTED, |c| {
            c.agents.claude = Some(AgentEntry::default());
            c.projects.max_depth = 3;
        });
        // A table the file lacks gets only the changed key, not every default.
        let want = COMMENTED.replace(
            "enabled = false\n",
            "enabled = false\n\n[agents.claude]\ncommand = \"\"\n",
        ) + "\n[projects]\nmax_depth = 3\n";
        assert_eq!(out, want);
        let cfg: Config = toml::from_str(&out).unwrap();
        assert!(cfg.agents.claude.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn save_keeps_file_mode() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        fs::write(&path, COMMENTED).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let mut cfg = load_config_from(&path).unwrap();
        cfg.ui.preview_max_lines = 7;
        save_config_to(&cfg, &path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn save_creates_a_missing_file() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("sub").join("config.toml");
        save_config_to(&Config::default(), &path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert_eq!(raw, toml::to_string_pretty(&Config::default()).unwrap());
    }

    #[test]
    fn discover_git_finds_nested_repo() {
        let tmp = tempdir().unwrap();
        let org = tmp.path().join("org");
        let repo = org.join("my-app");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let cfg = ProjectsConfig {
            discover: DiscoverMode::GitOnly,
            max_depth: 4,
            roots: vec![ProjectRoot {
                path: tmp.path().to_path_buf(),
                label: "t".into(),
            }],
        };
        let found = discover_projects(&cfg);
        assert_eq!(found.len(), 1);
        assert!(found[0].path.ends_with("my-app"));
    }

    fn init_git_repo(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        assert!(crate::hermetic::Command::new("git")
            .args(["-C", dir.to_str().unwrap(), "init", "-b", "main"])
            .status()
            .unwrap()
            .success());
    }

    #[test]
    fn resolve_spawn_repo_path_and_name() {
        let tmp = tempdir().unwrap();
        let root_a = tmp.path().join("a");
        let root_b = tmp.path().join("b");
        let repo_a = root_a.join("app");
        let repo_b = root_b.join("app");
        let alone = root_a.join("solo");
        init_git_repo(&repo_a);
        init_git_repo(&repo_b);
        init_git_repo(&alone);
        let not_git = tmp.path().join("plain");
        fs::create_dir_all(&not_git).unwrap();

        let cfg = ProjectsConfig {
            discover: DiscoverMode::GitOnly,
            max_depth: 4,
            roots: vec![
                ProjectRoot {
                    path: root_a.clone(),
                    label: "alpha".into(),
                },
                ProjectRoot {
                    path: root_b.clone(),
                    label: "beta".into(),
                },
            ],
        };

        assert_eq!(
            resolve_spawn_repo(&cfg, alone.to_str().unwrap()).unwrap(),
            git_toplevel(&alone).unwrap()
        );
        assert_eq!(
            resolve_spawn_repo(&cfg, "solo").unwrap(),
            alone
        );
        assert_eq!(
            resolve_spawn_repo(&cfg, not_git.to_str().unwrap()),
            Err(ResolveSpawnRepoError::NotGit)
        );
        assert_eq!(
            resolve_spawn_repo(&cfg, "missing"),
            Err(ResolveSpawnRepoError::Unknown("missing".into()))
        );
        match resolve_spawn_repo(&cfg, "app") {
            Err(ResolveSpawnRepoError::Ambiguous { name, candidates }) => {
                assert_eq!(name, "app");
                assert!(candidates.contains("alpha/app"));
                assert!(candidates.contains("beta/app"));
            }
            other => panic!("expected Ambiguous, got {other:?}"),
        }
    }
}

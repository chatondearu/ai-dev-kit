//! cdamux — CLI for agent session orchestration on tmux.

mod app_tabs;
mod dismiss;
mod fleet_draw;
mod fleet_tree;
mod graph_view;
mod installed;
mod keymap;
mod link_ui;
mod measures_cmd;
mod refresh;
mod review_tui;
mod settings_form;
mod nav;
mod sidebar;
mod spawn_modal;
mod theme;
#[cfg(test)]
mod test_render;
mod tui;
mod widgets;
mod worktree_prune_cmd;

use cdamux_core::{
    agent_enabled, board_index_file, cdamux_home, command_on_path, config_path, configured_agent_ids, default_agent_name,
    discover_projects, emit_refresh_foam_changes, ensure_home_session, ensure_note_file, format_unread_digest, git_diff_unified,
    snapshot_for_projects, BoardIndex,
    git_toplevel, home_session_new_argv, list_tmux_sessions, list_worktrees, list_workers, load_config,
    refresh_board_index, resolve_spawn_repo, RefreshOptions,
    note_refs_for_projects, current_tmux_session, kill_tmux_session, list_panes_all, msg_send,
    parents_first, peek_worker, parse_unified_diff, resolve_agent_command,
    is_done_record, last_global_orch_record, login_targets, restore_one, restore_targets, reap_dead_agent_panes, restart_plan, session_registry, resolve_note_path, send_input,
    find_live_global_orchestrator, run_gc_agents_only,
    session_name_for_path, spawn_orchestrator, spawn_tmux_session_ex, spawn_worker,
    worker_ls_line,
    agent_cwd, clear_links, parse_link_ref, refresh_links, resolve_agent_id, set_link_override,
    state_append, state_get, state_set, run_gc, sweep_orphans, unique_session_name,
    valid_kind,
    AttachMode, DEFAULT_NUDGE_QUIET_SECS, DiffError, GroupBy, OrchNewRequest, PaneLayout,
    SendError, SidebarSide, SpawnError, SpawnExtra, StateKind, WorkerError, WorkerSpawnRequest, ORCHESTRATOR_SKILL,
};
use clap::{Parser, Subcommand};
use skim::prelude::*;
use std::io::{self, BufRead, Cursor, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const CUSTOM_PATH_ITEM: &str = "[custom path…]";

#[derive(Parser)]
#[command(name = "cdamux", version = installed::VERSION, about = "AI agent sessions on tmux")]
struct Cli {
    /// Minimal picker: switch-client then exit (for tmux display-popup -E).
    #[arg(long, global = true)]
    pick: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Health check for tmux and config.
    Doctor,
    /// Inspect the user config (`$CDAMUX_CONFIG`, else XDG `cdamux/config.toml`).
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },
    /// List tmux sessions (read directly from tmux). `--json`: `{"v":1,"group_by","groups"}`.
    List {
        #[arg(long)]
        json: bool,
        #[arg(long, value_enum, default_value_t = GroupByArg::Project)]
        group_by: GroupByArg,
    },
    /// Discover configured project roots on disk.
    Projects,
    /// Foam-board resume index (`$CDAMUX_HOME/board-index.json`, ADR-016). Cache, not SoT.
    #[command(after_help = "Read:\n  cat \"$CDAMUX_HOME/board-index.json\"\n  cdamux board\n\nLive projection (no write):\n  cdamux board snapshot [--scope global|project:<name>|orch:<id>|session:<id>]\n\nRebuild (no TUI):\n  cdamux board refresh\n\nDefault refresh: git fetch + local foam/board. --pull runs git pull --ff-only.")]
    Board {
        #[command(subcommand)]
        command: Option<BoardCommands>,
    },
    /// Attach to a tmux session name.
    Attach {
        session: String,
    },
    /// Rename a live session (tmux and its restore record; the agent `host` follows).
    Rename {
        old: String,
        new: String,
        /// Print `{"v":1,"old","new","id","outcome":"renamed"}`.
        #[arg(long)]
        json: bool,
    },
    /// Spawn agent session in a project directory.
    Spawn {
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        path: Option<String>,
        /// Pick project path and agent interactively (skim).
        #[arg(long, short)]
        interactive: bool,
        /// Claude account (label of `[agents.claude.accounts]`); default:
        /// `[agents.claude] default_account`. Codex accounts apply to workers only.
        #[arg(long)]
        account: Option<String>,
        /// Remote callers: print `{"v":1,"session","id","agent","outcome":"spawned"}`.
        /// Needs `--path` under a configured project root; never picks, prompts or switches.
        #[arg(long, conflicts_with = "interactive")]
        json: bool,
    },
    /// Recreate recorded sessions that are not live, resuming their agent conversation.
    /// An orchestrator name also restores its workers (parents first).
    #[command(group = clap::ArgGroup::new("target").required(true).args(["name", "all", "last_orch"]))]
    Restore {
        /// Recorded session name (see the restore registry, ADR-009).
        name: Option<String>,
        /// Every recorded session that is not live, parents before children.
        #[arg(long)]
        all: bool,
        /// Last recorded global orchestrator and every in-flight (working / needs_input) session,
        /// with the sessions above them (reboot path).
        #[arg(long)]
        last_orch: bool,
    },
    /// Kill then restore live recorded agent sessions on their conversation (e.g. after a kit update).
    #[command(group = clap::ArgGroup::new("target").required(true).args(["name", "all"]))]
    Restart {
        /// Recorded session name.
        name: Option<String>,
        /// Every live recorded agent session; the current client's session goes last.
        #[arg(long)]
        all: bool,
        /// Also restart sessions whose `@cdamux_state` says the agent is working.
        #[arg(long)]
        force: bool,
        /// Orchestrator session only: same agent id, session, workers and inbox, on a new
        /// conversation (no resume). First prompt: the boot prompt plus the handoff file
        /// `$CDAMUX_HOME/handoff/<agent id>.md` when it exists.
        #[arg(long, conflicts_with = "all")]
        fresh: bool,
        /// Handoff file to use instead of the default one (left in place).
        #[arg(long, requires = "fresh")]
        handoff: Option<PathBuf>,
    },
    /// Send text to a session pane without attaching (tmux bracketed paste; keys via send-keys).
    #[command(after_help = "Examples:\n  cdamux send t1 \"echo hi\" --enter\n  cdamux send --enter t1 echo hi\n  cdamux send t1 --key C-c --json\n  cdamux send t1 y --key Enter\n\nOrder: text, then each --key, then --enter.\nText starting with '-' needs `--` first: cdamux send t1 --enter -- -la")]
    Send {
        /// tmux session name (targets active window + active pane).
        session: String,
        /// Literal text (bracketed paste; no control chars but \n/\t); words are joined with spaces.
        message: Vec<String>,
        /// Append Enter after the message.
        #[arg(long)]
        enter: bool,
        /// Named key to press after the text (repeatable; allow-list only).
        #[arg(long = "key", value_name = "NAME", value_parser = clap::builder::PossibleValuesParser::new(cdamux_core::SEND_KEYS.iter().copied()))]
        keys: Vec<String>,
        /// Pane id (`%N`) of the session to write to (default: active pane).
        #[arg(long)]
        pane: Option<String>,
        /// Print `{"v":1,"session","pane","sent_bytes","keys","outcome"}` on stdout.
        #[arg(long)]
        json: bool,
    },
    /// Inspect git diff hunks and send a review prompt to an agent session.
    Review {
        /// tmux session that receives the composed prompt (send-keys + Enter).
        session: String,
        /// Repo path for `git diff` (default: tmux session_path for `session`).
        #[arg(long)]
        path: Option<String>,
        /// Lead sentence prepended to the hunk payload.
        #[arg(long, default_value = "Please review these diff hunks and suggest fixes.")]
        instruction: String,
    },
    /// Dedicated Fleet navigator session (`cdamux-nav`); toggles via switch-client (no join-pane).
    Nav {
        /// tmux client to switch; binds pass '#{client_name}' (default: tmux's current client).
        #[arg(long)]
        client: Option<String>,
        /// Run the Fleet loop inside the navigator session (set by ensure_nav_session).
        #[arg(long, hide = true)]
        in_session: bool,
    },
    /// Deprecated: prints redirect to `cdamux nav` (join-pane sidebar retired, #337).
    Sidebar {
        /// Put the pane left of the window (default: right).
        #[arg(long, conflicts_with = "right")]
        left: bool,
        #[arg(long)]
        right: bool,
        /// Pane width in columns.
        #[arg(long, default_value_t = cdamux_core::DEFAULT_SIDEBAR_WIDTH)]
        width: u16,
        /// tmux client to follow; binds pass '#{client_name}' (default: tmux's current client).
        #[arg(long)]
        client: Option<String>,
        /// Run the sidebar loop in this pane (set by the launcher).
        #[arg(long, hide = true)]
        in_pane: bool,
    },
    /// Per-project markdown notes (local files).
    Notes {
        #[command(subcommand)]
        command: NotesCommands,
    },
    /// Git worktrees for a repository (explicit opt-in; not orch `.orch/worktrees/`).
    Worktree {
        #[command(subcommand)]
        command: WorktreeCommands,
    },
    /// Model/effort tier of a role (ADR-024).
    Tier {
        #[command(subcommand)]
        command: TierCommands,
    },
    /// Resolve and run a repo's verify command (ADR-031).
    #[command(
        args_conflicts_with_subcommands = true,
        after_help = "Resolution: ORCH_VERIFY > AGENTS.md verify-<level>: > .cda/verify.toml > AGENTS.md \
Verify block / verify: > heuristics > fail closed (ADR-006; ORCH_ALLOW_NO_VERIFY=1 keeps `true`).\n\
Writes verify.start / verify.end (level, rc, class ok|product|hostlab|infra) to the event log.\n\
Exit: the command's code; 1 when refused (no command, not allowlisted when untrusted)."
    )]
    Verify {
        #[command(subcommand)]
        command: Option<VerifyCommands>,
        /// `slice` (worker), `pr` or `gate` (merge).
        #[arg(long, value_enum, default_value = "slice")]
        level: VerifyLevel,
        /// Repository (default: current directory).
        #[arg(long)]
        repo: Option<String>,
        /// `untrusted` runs only allowlisted commands (default: ORCH_VERIFY_TRUST, else trusted).
        #[arg(long, value_parser = ["trusted", "untrusted"])]
        trust: Option<String>,
        /// Print `verify[worker|pr|gate]: <cmd>` instead of running (`orch_print_verify`).
        #[arg(long)]
        print: bool,
        /// Log of the run (default: `$CDAMUX_HOME/verify/<level>-<ms>.log`).
        #[arg(long)]
        log: Option<String>,
    },
    /// Run one issue from a worktree to a pull request (ADR-031).
    #[command(
        args_conflicts_with_subcommands = true,
        subcommand_negates_reqs = true,
        after_help = "`--issue N`: worktree and branch from origin/<default>, the implement/verify/fix loop \
(ORCH_MAX_ITER, default 10), one agent step to open the PR when the green loop left none (through the worker \
helpers), then the grounding verifier, review by diff class, `verify-gate` when declared, the CI watch and, for an \
ADR-016 meta PR only, the merge; run.* and task.* events, and with CDAMUX_AGENT_ID a heartbeat \
(ORCH_HEARTBEAT_SECS, default 300) and a done/error notice to the parent. Exit 0 done, 1 cap, no PR or blocked \
by review, gate, CI or merge, 4 stopped, 5 blocked, 6 silent agent. See cdamux/docs/run.md. \
`--dry-run` prints the plan (context, client, tier, verify command) and spawns no agent;\n\
with claude it asks the CLI which model the tier's alias resolves to and warns on a mismatch.\n\
`--watch` is the Ready pickup tick: it lists the Ready cards, skips an open PR, an open \
blocker, a missing spec and a card another watcher claimed (lease), claims up to `$ORCH_MAX_PARALLEL` (default 1) \
in priority order, queues them as ready-pickup jobs and drains the queue. Each skip is on stderr with its reason; \
`--dry-run` prints the ids that would start. `--once` ends after one tick, else it repeats every \
`$ORCH_WATCH_POLL_SECS` (60). Needs an agent (`--agent` or `$ORCH_AGENT`, exit 2 without).\n\
`--mode pr-fix --pr N` fixes an open same-repo PR: it refuses a fork, a head on the default branch, a merged or \
closed PR and a diverged head; feeds the agent only the trusted change requests (quoted data); verifies the tree \
as untrusted (allowlisted commands only); pushes through the worker helpers and posts the summary the agent wrote \
to `<worktree>/.orch/pr-fix-summary.md`; then the review gate, the CI watch and the mergeable check. It refuses \
an empty prompt and a worktree with uncommitted files; it stops before verify when the agent leaves some, or a \
stopped rebase, or says why it gave up in `<worktree>/.orch/pr-fix-blocked.md`. It never \
merges. Exit 0 done, 1 blocked, 2 usage, 4 steered twice. The agent is `--agent`, `$ORCH_AGENT_PR_FIX`, \
`$ORCH_AGENT`, the parent session's CLI, else the first on PATH.\n\
`--mode review --pr N` records the review verdict `cdamux merge` needs on a PR no run opened: a fresh reviewer on a \
throwaway checkout of the head, or `skipped` for a small low-risk diff. The reviewer only reads: nothing of the PR \
runs (verify and CI are the merge's job), whatever ORCH_GUARD says. Claude only. It refuses workers, a fork and a PR \
that is not open, has no fix step, takes no run lock and never pushes or merges; it prints the verdict and the \
findings file. Exit 0 approved or skipped, 1 otherwise, 2 refused before the review. The reviewer is `--agent`, \
`$ORCH_AGENT_REVIEWER`, `$ORCH_AGENT`, the parent session's CLI, else the first on PATH.\n\
A run takes the per-repo run lock: held by another run, it exits 75 with `orch: lock held by \
run <id> (<path>)` on stderr and starts no worker. `--queue` queues the job for the holder instead and prints \
`queued for run <id> (job <job>)` (a failed enqueue waits for the lock, `ORCH_QUEUE_WAIT_SECS`, never a third try). \
The holder drains queued jobs into its pool while its own run goes on (`--max-parallel` covers both); \
`cdamux run drain` runs what is left."
    )]
    Run {
        #[command(subcommand)]
        command: Option<RunCommands>,
        /// Repository (default: current directory).
        #[arg(long)]
        repo: Option<String>,
        /// Queue the job for the holder when the run lock is held (default: exit 75).
        #[arg(long)]
        queue: bool,
        /// Workers the lock holder runs at once, its own and queued ones together
        /// (default `$ORCH_MAX_PARALLEL`, else 3; `--watch`: else 1).
        #[arg(long)]
        max_parallel: Option<usize>,
        /// Internal: this worker runs under the lock of the holder run `<id>`.
        #[arg(long, hide = true)]
        under_run: Option<String>,
        /// Issue number, or the slug of a foam card; repeat it to run several (`--max-parallel` at once).
        #[arg(long, required_unless_present_any = ["mode", "watch"])]
        issue: Vec<String>,
        /// `pr-fix`: fix the PR given by `--pr`. `review`: review it and record the verdict. `headless`:
        /// one agent + verify loop on `--repo`, no issue or PR.
        #[arg(long, value_parser = ["pr-fix", "review", "headless"], conflicts_with_all = ["issue", "watch"])]
        mode: Option<String>,
        /// `--mode headless`: the task prompt.
        #[arg(long, requires = "mode", conflicts_with = "prompt_file")]
        prompt: Option<String>,
        /// `--mode headless`: read the task prompt from this file.
        #[arg(long, requires = "mode")]
        prompt_file: Option<String>,
        /// `--mode headless`: verify retries (default `$ORCH_MAX_ITER`, else 10).
        #[arg(long, requires = "mode")]
        max_iter: Option<u32>,
        /// Not supported (see `cdamux/docs/run.md`, ADR-033 decision 8); refused with exit 2.
        #[arg(long)]
        sandbox: bool,
        /// `--issue`: with several issues, stop starting new ones after the first failure (exit 1).
        /// No effect with `--mode pr-fix` (one PR).
        #[arg(long, conflicts_with = "watch")]
        fail_fast: bool,
        /// `--issue`, `--mode pr-fix`: remove the worktree of a run that ended done (also
        /// `ORCH_FORCE_CLEAN=1`).
        #[arg(long, conflicts_with = "watch")]
        force_clean: bool,
        /// `--issue`: run the tasks of this graph plan (JSON) in the worktree first, then ship the issue.
        #[arg(long, value_name = "FILE", requires = "issue", conflicts_with_all = ["mode", "watch"])]
        graph_plan: Option<String>,
        /// Ready pickup: each tick starts the eligible Ready cards up to `$ORCH_MAX_PARALLEL` (default 1).
        #[arg(long, conflicts_with_all = ["issue", "queue"])]
        watch: bool,
        /// `--watch`: one tick, then exit (the timer or the orchestrator pane calls it again).
        #[arg(long, requires = "watch")]
        once: bool,
        /// Pull request number (`--mode pr-fix`, `--mode review`).
        #[arg(long, requires = "mode", required_if_eq_any([("mode", "pr-fix"), ("mode", "review")]))]
        pr: Option<u64>,
        /// Agent command of the run (default `$ORCH_AGENT`).
        #[arg(long)]
        agent: Option<String>,
        /// Print the resolved plan and exit.
        #[arg(long)]
        dry_run: bool,
    },
    /// Merge a PR under the per-repo merge lock, or run a command under it (ADR-032).
    #[command(
        after_help = "Rebase merges only, \
mergeable gate, `gh pr merge --rebase --match-head-commit`; CI must be green (ORCH_ALLOW_NO_CHECKS=1 or \
`orch: allow-no-checks` accepts no checks): pending checks are refused. A PR behind origin/<base> is rebased, \
verified with the command origin/<base> declares (ORCH_MERGE_REBASE_VERIFY overrides it, ORCH_MERGE_VERIFY_TIMEOUT bounds it), pushed with a lease and merged once CI on the new head is green. By default only ADR-016 foam paths merge (not foam/out-of-scope.md or foam/features/**), \
--allow-paths any lifts that path limit only.\n\
Every merge needs an `approved` or `skipped` review verdict for the PR head (ADR-033). `cdamux run` records one; \
for any other PR run `cdamux run --mode review --pr N`. The rebase above keeps the verdict. \
--no-verdict \"<reason>\" merges without one: logged as a human decision, refused to workers.\n\
After a successful merge the lock is released, then `cdamux board reconcile --pr` runs once (a failing \
reconcile stays exit 0; ORCH_BOARD_RECONCILE=0 skips it).\n\
--background returns at once (exit 0: started, not merged) and sends $CDAMUX_AGENT_ID one message from \
merge-pr<N>: `done` when merged, else `error`, also when the merge is signalled or killed.\n\
Exit: 0 merged, 1 refused, 2 usage, 75 lock still held after ORCH_MERGE_LOCK_WAIT; with `-- CMD`, CMD's status."
    )]
    Merge {
        /// `<pr>`, or `<repo> <pr>` (repo: default `--repo`, else the current directory).
        #[arg(num_args = 0..=2)]
        target: Vec<String>,
        /// Repository (default: current directory).
        #[arg(long)]
        repo: Option<String>,
        /// Refuse a PR behind origin/<base> instead of rebasing it.
        #[arg(long)]
        no_rebase: bool,
        /// Paths a PR may touch: ADR-016 `foam` allowlist (default) or `any`.
        #[arg(long, value_parser = ["foam", "any"], default_value = "foam")]
        allow_paths: String,
        /// Merge without a review verdict, for this reason (logged; refused to workers).
        #[arg(long, value_name = "REASON", conflicts_with = "cmd")]
        no_verdict: Option<String>,
        /// Return at once; the merge goes on detached and sends its caller one result message.
        #[arg(long, conflicts_with = "cmd")]
        background: bool,
        /// The detached process of `--background`, writing to this log.
        #[arg(long, value_name = "LOG", hide = true, conflicts_with_all = ["cmd", "background"])]
        supervise: Option<PathBuf>,
        /// Run CMD in the repo under the merge lock instead of merging.
        #[arg(last = true)]
        cmd: Vec<String>,
    },
    /// PR watch: CI, mergeable and merged state as `pr` events.
    Pr {
        #[command(subcommand)]
        command: PrCommands,
    },
    /// Claude accounts: one config dir per login (PRD-513).
    Account {
        #[command(subcommand)]
        command: AccountCommands,
    },
    /// Read/write agent and run state under `CDAMUX_HOME` (ADR-011).
    State {
        #[command(subcommand)]
        command: StateCommands,
    },
    /// Show, set or clear the PR and source issue linked to an agent.
    #[command(after_help = "No flag: detect from the agent's branch (needs `gh`).\nA --pr / --issue pins the link; detection no longer replaces it.")]
    Link {
        /// Agent id (`a-xxxxx`) or tmux session name.
        target: String,
        /// Pin the PR: number or URL.
        #[arg(long)]
        pr: Option<String>,
        /// Pin the source issue: number or URL.
        #[arg(long)]
        issue: Option<String>,
        /// Drop the pin and the cached links.
        #[arg(long, conflicts_with_all = ["pr", "issue"])]
        clear: bool,
    },
    /// Inbox send/read under `$CDAMUX_HOME/inbox/` (ADR-011 §4).
    Msg {
        #[command(subcommand)]
        command: MsgCommands,
    },
    /// Deliver a labelled human prompt to an orchestrator, worker or agent: pasted when
    /// idle, else queued until its next turn end. A worker or agent target is refused
    /// inside an agent. Prints `<msg-id> delivered|queued`. See `docs/say.md`.
    #[command(after_help = "Examples:\n  cdamux say a-xxxxx --from alice \"status of the PR?\"\n  cdamux say c-orch --from alice --json -- \"-v please\"\n  printf %s \"$TEXT\" | cdamux say a-xxxxx --from alice -\n\nExit 2: worker / agent target from inside an agent (use `msg send`), other role, unknown or ambiguous.")]
    Say {
        /// Orchestrator agent id (`a-xxxxx`) or its tmux session name.
        target: String,
        /// Who is talking; the prompt is pasted as `[<from>] text`.
        #[arg(long)]
        from: String,
        /// Print `{"v":1,"id","target","outcome"}`.
        #[arg(long)]
        json: bool,
        /// Prompt text (words joined with spaces); `-`: read it from stdin.
        text: Vec<String>,
    },
    /// Read-only events feed: orchestrator inbox msgs, status changes, orchestrator replies.
    /// Schema `v: 1` in `docs/events.md`; never moves an inbox ack cursor.
    #[command(
        args_conflicts_with_subcommands = true,
        after_help = "Exit 3: --since refused (expired, or ahead of a reset journal); stderr starts with `events: cursor refused: `.\nExit 2: invalid cursor. Exit 1: I/O error."
    )]
    Events {
        #[command(subcommand)]
        command: Option<EventsCommands>,
        /// Keep streaming new items until killed.
        #[arg(long)]
        follow: bool,
        /// Replay items strictly after this cursor (`0`: every retained item).
        #[arg(long, default_value = "0")]
        since: String,
        /// Only this agent's items, its inbox traffic and its workers' status.
        #[arg(long, conflicts_with = "orchestrators")]
        agent: Option<String>,
        /// Only msg / reply / human items and orchestrators' status.
        #[arg(long)]
        orchestrators: bool,
        /// With `--agent`: the agent must be archived (`cdamux archive ls`); exit 1 if not.
        #[arg(long, requires = "agent")]
        archived: bool,
        /// One JSON object per line (default: a short human line).
        #[arg(long)]
        json: bool,
        /// Read the `v: 1` feed as a view of the event log (cursor = event `seq`) instead of `events.jsonl`.
        #[arg(long)]
        v1: bool,
    },
    /// Archived agent records (`worker kill --archive`, dismiss, `state gc`).
    Archive {
        #[command(subcommand)]
        command: ArchiveCommands,
    },
    /// Event log v2 (ADR-027): the one append path for hooks and shell writers.
    Log {
        #[command(subcommand)]
        command: LogCommands,
    },
    /// Agent client streams (ADR-030).
    Adapter {
        #[command(subcommand)]
        command: AdapterCommands,
    },
    /// ACP workers (ADR-030).
    Acp {
        #[command(subcommand)]
        command: AcpCommands,
    },
    /// Task graph (ADR-029): tasks and edges are `task.*` events in the log.
    Task {
        #[command(subcommand)]
        command: TaskCommands,
    },
    /// Cost report from the `usage` events of the log: tokens and amount per unit.
    Cost(CostArgs),
    /// Weekly factory measures since a date: merged PRs, interventions, cost, delay, reviews. Read-only.
    Measures(measures_cmd::MeasuresArgs),
    /// Fold the event log (ADR-027). Bare: update `proj/snapshot.json` and write the missing
    /// `agents/`, `inbox/` and `runs/` cache files. Subcommands read a projection: `tasks`, `board`, `cost`.
    Proj {
        #[command(subcommand)]
        command: Option<ProjCommands>,
    },
    /// One ≤ 1 KB read for an orchestrator (ADR-023 rule 4): due asks, unread counts by
    /// kind, one line per recorded worker (status, live|dormant, age, last message, intent,
    /// PR + checks, cost, awaiting ask). Reads `agents/`, `inbox/` and the task projection;
    /// acks and writes nothing.
    Digest {
        /// Orchestrator agent id (default: `$CDAMUX_AGENT_ID`).
        #[arg(long)]
        agent: Option<String>,
    },
    /// Interactive workers under the caller's orchestrator (ADR-011).
    Worker {
        #[command(subcommand)]
        command: WorkerCommands,
    },
    /// Long-lived orchestrator session (ADR-011).
    Orch {
        #[command(subcommand)]
        command: OrchCommands,
    },
    /// Print a session's active pane text (read-only `tmux capture-pane -p -J`; never sends keys).
    #[command(after_help = "Prints the last N non-blank-trailing lines; --json `lines` is the count returned (≤ N).\nExit 2: unknown session (not in `cdamux list`, or not a tmux session with --any), or --lines outside 1..=500.\nExit 1: tmux missing or a tmux read failed.")]
    Capture {
        /// Session name as `cdamux list` shows it.
        session: String,
        /// Lines from the bottom of the pane (1..=500).
        #[arg(long, default_value_t = 40, value_parser = clap::value_parser!(u16).range(1..=cdamux_core::CAPTURE_MAX_LINES as i64))]
        lines: u16,
        /// Print `{"v":1,"session","pane","lines","text"}`.
        #[arg(long)]
        json: bool,
        /// Accept any tmux session, not only those `cdamux list` shows.
        #[arg(long)]
        any: bool,
    },
}

#[derive(Subcommand)]
enum ConfigCommands {
    /// Load the config and validate `[worker.projects]` allow entries. Writes nothing.
    #[command(after_help = "Without flags: every entry of the config. --allow: only those given. --project: that \
project's entries (plus --allow), and `root\\t<path>` when a [[projects.roots]] entry holds it.\n\
Stdout: `ok\\t<entry>` per accepted entry. Exit 1: an entry is refused. Exit 2: the config does not load.")]
    Check {
        /// Candidate `[worker.projects]` allow entry (repeatable).
        #[arg(long = "allow", value_name = "ENTRY", allow_hyphen_values = true)]
        allow: Vec<String>,
        /// Project directory (any checkout or worktree of the repo).
        #[arg(long)]
        project: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum BoardCommands {
    /// Rebuild `$CDAMUX_HOME/board-index.json` from discovered projects (no TUI).
    Refresh {
        /// Fast-forward each project (`git pull --ff-only`). Off by default.
        #[arg(long)]
        pull: bool,
    },
    /// Print the live Board projection JSON (read-only; does not write foam or the index).
    Snapshot {
        /// `global` (default), `project:<name>`, `orch:<id>`, or `session:<id>`.
        #[arg(long)]
        scope: Option<String>,
    },
    /// Cards whose PR merged: report them (default), mark them done in the work tree, or land
    /// one foam-only commit through a PR under the merge lock (ADR-016 §3b). Idempotent.
    /// Also lists scoped backlog cards whose blockers are done; their status is not changed.
    Reconcile {
        /// Mark the drifted cards done in the work tree.
        #[arg(long, conflicts_with = "pr")]
        write: bool,
        /// One commit of status lines on a `board/reconcile-*` branch, a PR, merged under the lock.
        #[arg(long)]
        pr: bool,
        /// List the drifted cards and the archive moves, change nothing (the default).
        #[arg(long, conflicts_with_all = ["write", "pr"])]
        dry_run: bool,
        /// Keep finished plans and their PRD where they are (default: move to `foam/archive/`).
        #[arg(long)]
        no_archive: bool,
        /// Repo to reconcile (default: the current directory).
        #[arg(long)]
        repo: Option<PathBuf>,
    },
}

/// Model / effort choice of `worker spawn` and `orch new` (ADR-010 amendment 2026-12-07).
/// The flags are kept on the agent record: `restore` / `restart` reuse them.
#[derive(clap::Args)]
struct LaunchArgs {
    /// Model/effort tier of the kit tier table (`small`|`medium`|`large`|`xxl`, or a tier of
    /// `ORCH_TIERS_FILE`) for the client. Default: the configured command as is.
    #[arg(long, conflicts_with = "model")]
    tier: Option<String>,
    /// One model id instead of a tier (escape hatch; the maintainer's call).
    #[arg(long)]
    model: Option<String>,
}

impl LaunchArgs {
    fn launch(&self) -> Option<cdamux_core::Launch<'_>> {
        match (&self.tier, &self.model) {
            (Some(t), _) => Some(cdamux_core::Launch::Tier(t)),
            (None, Some(m)) => Some(cdamux_core::Launch::Model(m)),
            (None, None) => None,
        }
    }
}

#[derive(Subcommand)]
enum OrchCommands {
    /// Start a client with `role=orchestrator`, a fresh run, and skill `cda-orchestrator`.
    New {
        /// Product client (`claude`|`cursor`|`opencode`|`codex`|`antigravity`); default: config `agents.default`.
        #[arg(long)]
        agent: Option<String>,
        /// Working directory or discovered project name (default: cwd). Incompatible with `--global`.
        #[arg(long)]
        path: Option<String>,
        /// Cross-project orchestrator (`scope=global`, cwd `$CDAMUX_HOME/global`).
        #[arg(long)]
        global: bool,
        /// Nest under the caller's global orchestrator (`$CDAMUX_AGENT_ID`, ADR-015).
        #[arg(long)]
        child: bool,
        #[command(flatten)]
        launch: LaunchArgs,
    },
    /// List every recorded orchestrator (global, nested, stale) with scope and liveness.
    Ls {
        /// `{"v":1,"orchestrators":[{id, host, scope, repo?, status, live, parent?}, …]}`.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum WorkerCommands {
    /// Spawn a worker (worktree+branch by default; requires `$CDAMUX_AGENT_ID`).
    Spawn {
        /// Logical worker name (also used for `--to` / peek).
        name: String,
        /// Product client (`claude`|`cursor`|`opencode`|`codex`|`antigravity`); default: caller's client.
        #[arg(long)]
        agent: Option<String>,
        /// The spec, sent as the first message (opencode: `--prompt`; others: paste after
        /// launch). Required, and not empty.
        #[arg(long)]
        prompt_file: Option<PathBuf>,
        /// Use the target repo root (skip worktree + branch); with `--repo`, that repo's root.
        #[arg(long)]
        here: bool,
        /// Target repo: existing directory (git toplevel) or discovered project name.
        #[arg(long)]
        repo: Option<String>,
        /// Web for research / study workers only (ADR-019 amendments 2026-12-07 / 12-08 / 12-14):
        /// Claude gets WebSearch and WebFetch, Codex live web search and sandbox network, Grok
        /// web search, web fetch and any-host proxy, Cursor WebFetch and WebSearch allows for
        /// this process (off without this flag).
        #[arg(long)]
        web: bool,
        /// Boundary of the worker: `sandbox` (the cdamux OS sandbox around any client,
        /// writes confined to the worktree, network only through the proxy allowlist and the
        /// broker, ADR-028) or `text` (the ADR-019 text guard, Claude only, one release).
        /// Default: `[worker] guard` of the user config, else `sandbox`.
        #[arg(long, value_parser = cdamux_core::boundary::Guard::parse)]
        guard: Option<cdamux_core::boundary::Guard>,
        /// Account (label of `[agents.<claude|codex>.accounts]`): a Claude worker runs with
        /// that config dir as `CLAUDE_CONFIG_DIR`, a Codex worker links that home's
        /// `auth.json`. Default: the caller's account, then the client's `default_account`.
        #[arg(long)]
        account: Option<String>,
        /// Hand the target checkout's uncommitted work (tracked changes and untracked files,
        /// not ignored ones) to the worker as a patch it applies first. The checkout is not
        /// touched; a `git -C … stash push` line to clean it is printed. Claude only, not
        /// with `--here`.
        #[arg(long)]
        from_wip: bool,
        /// Planner worker (Claude only): may also run `gh issue create` on its own repo
        /// (literal line, known flags, worktree or scratch body file; ADR-019 amendment
        /// 2026-12-11). Recorded on the agent, kept by restore.
        #[arg(long)]
        planner: bool,
        #[command(flatten)]
        launch: LaunchArgs,
    },
    /// Trust preflight of a worktree before an agent starts in it: check mise and
    /// direnv, and copy the Claude folder trust of its source repo. Exit 1: refused, with
    /// one line naming what to add.
    Trust {
        /// The worktree.
        path: PathBuf,
        /// Its source repo.
        #[arg(long)]
        repo: PathBuf,
    },
    /// List the workers whose `parent` is `$CDAMUX_AGENT_ID`: `session<TAB>status<TAB>path`.
    /// Default: live workers only, with their reported status. `--all` adds dormant ones.
    Ls {
        /// Also the recorded workers whose tmux session is gone (status `dormant`).
        #[arg(long)]
        all: bool,
    },
    /// Kill the caller's finished workers, live or dormant (worktrees stay): `done`, at rest
    /// (`idle` or `error`, quiet for 10 min) or dormant ones whose PRs are all merged or
    /// closed; and `done` ones with no PR and nothing unmerged (reviewer, planner,
    /// research). A blocked worker is listed with its open ask, never killed.
    #[command(after_help = "Prints `killed <id> <host> (<why>)` or `keep <host> (<why>)` per worker, then a summary.\nExit 1: a kill failed.")]
    Reap {
        /// Print what would be killed; kill nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Free the disk finished work holds: temp folders of ended sessions, `[worktrees].disposable`
    /// build dirs of finished worktrees, and a finished worker's whole worktree when it is clean
    /// and published (ADR-017). Never under a live or resumable session; host only; dry runs
    /// the first week; `[worktrees].collect = "off"` turns it off.
    #[command(after_help = "`<id> --worktree`: remove that agent's worktree (live or archived record) with a plain `git worktree remove`, only when no tmux session runs in it, it is not locked, holds no submodule or nested repository, has no uncommitted change (nor file marked assume-unchanged or skip-worktree) and no commit missing from every remote. The branch stays; nothing is forced.\nPrints `removed <path>` (`--json`: {\"id\",\"removed\":true,\"worktree\",\"branch\"}).\nExit 1: refused or failed, one stderr line `worker clean: <id>: <reason>` (`--json` also prints {\"id\",\"removed\":false,\"reason\"}).")]
    Clean {
        /// Print what would be freed and how much; delete nothing.
        #[arg(long, conflicts_with = "worktree")]
        dry_run: bool,
        /// Worktree parent to scan (repeatable); default `[worktrees].root` or `$CDAMUX_HOME/worktrees`.
        #[arg(long, conflicts_with = "worktree")]
        root: Vec<PathBuf>,
        /// Agent id (`a-xxxxx`) whose worktree `--worktree` removes.
        #[arg(requires = "worktree")]
        id: Option<String>,
        /// Remove the worktree of `<id>` itself, only when nothing can be lost.
        #[arg(long, requires = "id")]
        worktree: bool,
        /// With `--worktree`: print the outcome as one JSON object.
        #[arg(long, requires = "worktree")]
        json: bool,
    },
    /// Permanently kill a worker: tmux session gone, state finalized, never respawned
    /// by `restore`. Inside an agent only its own workers; a human may name any agent.
    #[command(after_help = "Prints one `killed <id> <host> (finalized N agent(s), M run(s))` line per agent.\nExit 1: not found or a tmux/state error.")]
    Kill {
        /// Worker name, agent id (`a-xxxxx`) or tmux session.
        name: String,
        /// Also kill every agent below it (its workers, recursively).
        #[arg(long)]
        subtree: bool,
        /// Allow the target (or its subtree) to include an orchestrator (human only).
        #[arg(long)]
        orchestrator: bool,
        /// Inside an agent: also kill a `blocked` worker, on the maintainer's order only.
        /// A `working` one stays refused.
        #[arg(long)]
        force: bool,
        /// Keep each killed agent's record readable under `cdamux archive ls` (its events
        /// stay in `cdamux events --agent <id> --archived`); its worktree stays.
        #[arg(long)]
        archive: bool,
    },
    /// Show the last N lines of a worker pane.
    Peek {
        name: String,
        #[arg(long, default_value_t = 40)]
        lines: i32,
    },
    /// From a worker ($CDAMUX_AGENT_ID): send its own branch `worker/<run>+<name>/<name>` to origin
    /// with a hardened git (no repo hooks / filters, local config allowlist, no nested repo;
    /// ADR-019 amendment 2026-12-08). For workers whose git stays in a sandbox (Codex).
    Push {
        /// Leased force push of the own branch (after a rebase).
        #[arg(long)]
        force_with_lease: bool,
    },
    /// From a worker: fetch origin's default branch into `origin/<default>` (hardened, as push).
    Fetch,
    /// Pane command of a sandboxed worker (Grok Build): run `argv` under the cdamux OS
    /// sandbox rendered for tmux session `host` (proxy, broker, Seatbelt; ADR-019 amendment
    /// 2026-12-08 (c)). macOS (Seatbelt) and Linux (bubblewrap).
    #[command(hide = true)]
    SandboxRun {
        host: String,
        #[arg(last = true, required = true)]
        argv: Vec<String>,
    },
    /// Inside a Linux sandbox (bubblewrap): listen on each loopback `--fwd <port>=<socket>`,
    /// relaying to the supervisor's Unix socket, then run `argv`. Fails closed.
    #[command(hide = true)]
    SandboxFwd {
        #[arg(long = "fwd")]
        fwd: Vec<String>,
        #[arg(last = true, required = true)]
        argv: Vec<String>,
    },
    /// Hook command inside a worker sandbox: hand the hook payload (stdin) to the broker,
    /// which runs the cdamux status hook `script` as the worker.
    #[command(hide = true)]
    BrokerHook { script: String },
    /// From a worker whose project is granted `github_read`: read issues, a PR, its checks
    /// or a failed CI log of its own GitHub repo (`issue list|view`, `pr view|checks`,
    /// `run view [--log-failed]`).
    GhRead {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// From a worker whose project is granted `fluffmind`: read and edit the notes of its
    /// vault folder (`note read|search|query|history|write|create|patch|move`).
    Note {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// From a worker: open the PR of its own branch (`gh pr create --head <own>`), the body
    /// read by cdamux from a regular file of the worktree.
    PrCreate {
        #[arg(long)]
        title: String,
        #[arg(long)]
        body_file: PathBuf,
        /// Base branch; default the repo default branch.
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        draft: bool,
    },
}

#[derive(Subcommand)]
enum ArchiveCommands {
    /// List archived agents: `id<TAB>status<TAB>name<TAB>cwd`.
    Ls {
        /// One JSON array of the archived agent records.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum StateCommands {
    /// Atomically replace `agents/<id>.json` or `runs/<id>.json`.
    Set {
        /// `agents` or `runs`.
        kind: String,
        /// Entity id (`a-xxxxx`, run id, …).
        id: String,
        /// JSON document (private format).
        json: String,
    },
    /// Print the entity JSON to stdout.
    Get {
        kind: String,
        id: String,
    },
    /// Shallow-merge JSON object keys into the entity file.
    Append {
        kind: String,
        id: String,
        json: String,
        /// Keep a sticky `done`/`error`/`blocked` unless the new status is `working`
        /// (checked under the record lock; hooks use this).
        #[arg(long)]
        sticky: bool,
    },
    /// One-shot move to the single `$CDAMUX_HOME` (#391): rename the legacy
    /// `${XDG_STATE_HOME:-~/.local/state}/cdamux` aside and archive ghost orchestrator
    /// records. Prints the plan; changes nothing without `--apply`.
    MigrateHome {
        /// Perform the plan (default: dry-run).
        #[arg(long)]
        apply: bool,
    },
    /// Periodic maintenance hooks call on each status write: remind an orchestrator of a
    /// worker blocked 15 min. Throttled to one pass a minute; always exits 0.
    Tick,
    /// Run `tick` every minute while an unread message or a silent worker can still become
    /// overdue, then exit. Started in the background by cdamux; one per home.
    #[command(hide = true)]
    Watch,
    /// Archive then remove done/error agents and finished runs past retention.
    Gc {
        /// Override `[state].retention_days` from config (`0` = archive eligible now).
        #[arg(long, value_parser = clap::value_parser!(u32).range(0..))]
        retention_days: Option<u32>,
        /// Archive unrestorable `done`/`error` now (same as `--retention-days 0`).
        /// Never live, idle, working, or registry-dormant (ADR-009).
        #[arg(long, conflicts_with = "retention_days")]
        unrestorable: bool,
        /// Finalize non-terminal agents/runs whose tmux host is dead (before retention).
        #[arg(long)]
        sweep_orphans: bool,
        /// With `--sweep-orphans`, print what would be finalized without writing.
        #[arg(long)]
        dry_run: bool,
    },
    /// List agent and run records left by tests (`cwd` / `repo` under `/tmp`,
    /// `/private/var/folders`, `$TMPDIR`, `*/fixtures/*`, `*/target/*`, #675). Archives
    /// them only with `--yes`, after the owner has read the list.
    PurgeFixtures {
        /// Archive the listed records (default: list only). Needs `--plan`.
        #[arg(long, requires = "plan")]
        yes: bool,
        /// Plan id printed by the listing; `--yes` refuses when the set changed since.
        #[arg(long)]
        plan: Option<String>,
    },
}

/// What `msg send --kind elevate` asks for (#663): one admin action by name. cdamux never
/// runs it, and never runs `--command` (a suggestion for a human, see `docs/elevate.md`).
#[derive(clap::Args)]
struct ElevateArgs {
    /// Elevate only: action name, `[a-z0-9][a-z0-9._-]*`.
    #[arg(long)]
    action: Option<String>,
    /// Elevate only: one action argument; repeat for several.
    #[arg(long = "arg", allow_hyphen_values = true)]
    args: Vec<String>,
    /// Elevate only: the command you would run yourself, for a human to run by hand.
    #[arg(long)]
    command: Option<String>,
}

#[derive(Subcommand)]
enum MsgCommands {
    /// Append a message to the target inbox, then wake the target: a mid-turn agent gets
    /// it from its `Stop` hook, one at rest only a `📨 N messages` line. `done` waits a
    /// coalescing window and `report` never wakes on its own (`msg due`). Prints
    /// `<msg-id> woken|scheduled|turn-end|inbox`. See `docs/architecture.md`.
    Send {
        /// Target agent id (`a-xxxxx`) or tmux session / host name.
        #[arg(long)]
        to: String,
        /// `report` | `ask` | `elevate` | `done` | `error` | `relay` | `answer`.
        #[arg(long, default_value = "report")]
        kind: String,
        /// Optional path to `worker-result.json` or a log.
        #[arg(long)]
        r#ref: Option<String>,
        /// Sender agent id (default: `$CDAMUX_AGENT_ID`).
        #[arg(long)]
        from: Option<String>,
        #[command(flatten)]
        elevate: ElevateArgs,
        /// Message body (words joined with spaces). Not used by `--kind elevate`.
        text: Vec<String>,
    },
    /// Answer a worker's pending ask (by ask message id) on a human's behalf: the worker
    /// is unblocked and the orchestrator inbox gets a `relay` copy. Exit 2: unknown or answered.
    /// An `elevate` ask needs `--outcome`, takes the action's output as text (kept: its last
    /// 2 KB) and is refused inside an agent (`$CDAMUX_AGENT_ID` set).
    Answer {
        /// Id of the `ask` message (`m-xxxxx`, see `cdamux events`).
        ask_id: String,
        /// Who is answering; the worker sees `[<from>] text`.
        #[arg(long)]
        from: String,
        /// Print `{"v":1,"id","ask","worker","outcome","relayed"}`.
        #[arg(long)]
        json: bool,
        /// Elevate ask only: `approved` | `refused` | `not_allowed` | `manual`.
        #[arg(long)]
        outcome: Option<String>,
        /// Elevate ask only: exit code of the action.
        #[arg(long, allow_hyphen_values = true)]
        exit_code: Option<i32>,
        /// Answer text (words joined with spaces); `-`: read it from stdin.
        text: Vec<String>,
    },
    /// Mark a worker's pending ask as passed on to the maintainer: no 15 min blocked
    /// alert for it (a later ask is alerted again). Only the agent that was asked, or a
    /// human outside any agent. Exit 2: unknown, answered or not yours.
    Escalated {
        /// Id of the `ask` message (`m-xxxxx`).
        ask_id: String,
    },
    /// Turn-end hook: paste the next queued `say` prompt into an idle orchestrator.
    #[command(hide = true)]
    Drain {
        /// Orchestrator agent id; no-op unless it reports `idle`.
        agent: String,
        /// Background retry after a presence hold (ADR-023): wait out each hold, then
        /// drain once at rest.
        #[arg(long)]
        retry: bool,
    },
    /// Background waker started by `msg send`: types the wake line once the agent at rest
    /// has a quiet pane (`CDAMUX_WAKE_QUIET_SECS`, default 60 s) and no keystroke from an
    /// attached client in `CDAMUX_WAKE_PRESENCE_SECS` (default 30 s, ADR-023).
    #[command(hide = true)]
    Wake {
        /// Agent id.
        agent: String,
    },
    /// Print the seconds until the unread inbox is due for a wake (`0`: due now, or
    /// nothing unread). `ask` / `error` / `answer` / `relay` are due at once, `done` after
    /// `[orchestrator].done_wake_secs`, `report` after `report_wake_secs`. Turn-end hooks
    /// call it before handing an inbox over.
    Due {
        /// Agent id (default: `$CDAMUX_AGENT_ID`).
        #[arg(long)]
        agent: Option<String>,
    },
    /// Print unread inbox lines for an agent; `--ack` advances the cursor.
    Read {
        /// Agent id (default: `$CDAMUX_AGENT_ID`).
        #[arg(long)]
        agent: Option<String>,
        /// Advance the ack cursor past the lines printed.
        #[arg(long)]
        ack: bool,
        /// Print a short digest instead of raw JSONL.
        #[arg(long)]
        digest: bool,
        /// Stop before the line that would pass this many bytes (at least one line);
        /// `--ack` acks only what is printed.
        #[arg(long)]
        max_bytes: Option<usize>,
    },
}

#[derive(Subcommand)]
enum EventsCommands {
    /// Turn-end hook: record the orchestrator's last assistant prose (hook JSON on stdin).
    #[command(hide = true)]
    Reply {
        /// Agent id; no-op unless its role is `orchestrator`.
        agent: String,
    },
    /// Turn-end hook of a Claude agent: log the `usage` its transcript gained (hook JSON on stdin).
    #[command(hide = true)]
    Usage {
        /// Agent id; no-op without an agent record.
        agent: String,
    },
}

#[derive(clap::Args)]
struct CostArgs {
    /// Only days on or after this UTC date (`YYYY-MM-DD`).
    #[arg(long)]
    since: Option<String>,
    /// Group by `agent` (default), `task`, `day`, `role`, `tier` or `role-tier`.
    #[arg(long, default_value = "agent")]
    by: String,
    /// One JSON array instead of the table.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum LogCommands {
    /// Append one event (`v: 2`). Fail-open: a busy lock (500 ms) or an I/O error prints a
    /// note on stderr and exits 0. Exit 2: bad `--type` or `--data`. Prints the `seq`.
    Append {
        /// Dotted lowercase type, e.g. `run.start`, `msg`, `task.update`.
        #[arg(long = "type")]
        kind: String,
        /// Payload: a JSON object, or `@file` to read it from a file (default `{}`).
        #[arg(long)]
        data: Option<String>,
        /// Idempotency key: a retry with the same key returns the first `seq`.
        #[arg(long)]
        idem: Option<String>,
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        repo: Option<String>,
        /// Id of the event this one answers.
        #[arg(long)]
        cause: Option<String>,
        /// Writer name (`orch`, `hook`, `human`); default `cdamux`.
        #[arg(long)]
        client: Option<String>,
        /// Actor agent id (default: `$CDAMUX_AGENT_ID`).
        #[arg(long)]
        agent: Option<String>,
    },
}

#[derive(Subcommand)]
enum AdapterCommands {
    /// Read a print-mode stream on stdin and append its `agent.turn`, `tool.call`, `usage`
    /// and `agent.exit` events to the log. Idempotent: ingesting a stream again appends
    /// nothing. Exit 2: unknown `--client`. Prints `appended N, duplicate M`.
    Ingest {
        /// Persisted client name (`claude`).
        #[arg(long)]
        client: String,
        /// Actor agent id.
        #[arg(long)]
        agent: String,
        #[arg(long)]
        task: Option<String>,
    },
}

#[derive(Subcommand)]
enum AcpCommands {
    /// Pane bridge of an `acp` worker: run the ACP CLI after `--`, print a minimal transcript,
    /// and turn each line typed into the pane (wake lines) into a `session/prompt` turn.
    /// Appends `tool.call`, `usage`, `agent.turn` and `agent.exit` events to the log. Exit 0
    /// when the last turn ended by itself, 1 otherwise, 2 without a command.
    Run {
        /// File holding the first prompt.
        #[arg(long)]
        prompt_file: Option<PathBuf>,
        /// Resume this agent session (`session/load`).
        #[arg(long)]
        session: Option<String>,
        /// Actor agent id (default: `$CDAMUX_AGENT_ID`).
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        task: Option<String>,
        /// Agent command and arguments.
        #[arg(last = true, required = true)]
        argv: Vec<String>,
    },
}

#[derive(Subcommand)]
enum TaskCommands {
    /// Create a task; prints its ULID. `Blocked by: #n` lines of `--body` / `--body-file`
    /// become `depends` edges, once, now.
    Create {
        #[arg(long)]
        title: String,
        #[arg(long)]
        github_issue: Option<u64>,
        /// Foam card slug.
        #[arg(long)]
        card: Option<String>,
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        repo: Option<String>,
        #[arg(long)]
        parent: Option<String>,
        #[arg(long, conflicts_with = "body_file")]
        body: Option<String>,
        #[arg(long)]
        body_file: Option<String>,
    },
    /// Merge fields into a task: `--status`, `--title`, `--message`, `--pr`, `--pr-state`,
    /// `--checks`, `--cost`. With `--card <slug>` instead of an id: the open task of that
    /// foam card (exit 1 when it has none).
    Update {
        #[arg(required_unless_present = "card", conflicts_with = "card")]
        id: Option<String>,
        #[arg(long)]
        card: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        message: Option<String>,
        #[arg(long)]
        pr: Option<u64>,
        #[arg(long)]
        pr_state: Option<String>,
        #[arg(long)]
        checks: Option<String>,
        #[arg(long)]
        cost: Option<f64>,
    },
    /// Add an edge `FROM → TO` (`depends`: FROM waits for TO).
    Edge {
        from: String,
        to: String,
        #[arg(long = "type", default_value = "depends")]
        kind: String,
    },
    /// Claim a task with a lease, or with `--card` the open task of a foam card (created on
    /// first claim). Exit 3: another owner holds a live lease. Exit 1: unknown or finished
    /// task, or the log is not writable.
    Claim {
        #[arg(required_unless_present = "card", conflicts_with = "card")]
        id: Option<String>,
        /// Foam card slug (file name without `.md`).
        #[arg(long, requires = "title")]
        card: Option<String>,
        /// Title of the task made for `--card`.
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        github_issue: Option<u64>,
        /// Owner agent id (default: `$CDAMUX_AGENT_ID`).
        #[arg(long)]
        owner: Option<String>,
        /// Lease length in seconds.
        #[arg(long, default_value_t = 3600)]
        lease_secs: u64,
    },
    /// Resolve the spec of each issue (a number or a foam card slug) once: PLAN > `## Agent Brief`
    /// comment of an OWNER/MEMBER/COLLABORATOR > ready card with `## Acceptance` or `## Done when`.
    /// Prints `spec_ref`, `lane` and `source`; with `--wt` also writes `<wt>/.orch/brief.md` and
    /// `<wt>/.orch/spec.json`. `--check` only reports what is missing, with the fix, per id
    /// (exit 1 when any id is not ready).
    Pick {
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long)]
        repo: Option<String>,
        /// Worktree of the run (plans are searched here first; the files are written here).
        #[arg(long)]
        wt: Option<String>,
        /// Ref a card is read from (merged text only, ADR-006).
        #[arg(long, default_value = "HEAD")]
        base: String,
        /// Preflight: write nothing.
        #[arg(long)]
        check: bool,
    },
    /// Attach a steering note to a task.
    Steer { id: String, text: Vec<String> },
    /// Pending tasks as `ready <n>`, `waiting <n> <blocker>` or `cyclic <n>` (`<n>` is the
    /// issue number, else the task id). Blockers no task answers to are read through `gh`;
    /// when it cannot answer, the task waits as `missing:<ref>`.
    Frontier {
        /// Repo directory gh runs in.
        #[arg(long)]
        repo: Option<String>,
        /// `owner/repo` of the repo under dispatch, for `#n` refs.
        #[arg(long)]
        gh_repo: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Create the tasks and `depends` edges of a graph-plan file (`deps[]`); prints
    /// `<plan id> <task id>` per task. A bad plan writes nothing.
    Plan {
        file: String,
        /// Run id; a retry with the same run reuses its tasks.
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        repo: Option<String>,
    },
}

#[derive(Subcommand)]
enum ProjCommands {
    /// Run/merge lock holders and the job queue per repo (fold of `lock` and `queue` events).
    Locks {
        #[arg(long)]
        json: bool,
    },
    /// The task graph: tasks (status, blockers) and edges.
    Tasks {
        #[arg(long)]
        json: bool,
    },
    /// Worker progress: phase and message per task, from the `tasks` projection.
    Progress,
    /// Board rows: tasks joined with `board.card` events.
    Board {
        #[arg(long)]
        json: bool,
    },
    /// Write the `runs/<id>.json` cache for runs that have tasks and no file yet.
    Rebuild,
    /// Fold new `usage` events into `proj/cost.json` and print the report (same as `cdamux cost`).
    Cost(CostArgs),
}

#[derive(Subcommand)]
enum AccountCommands {
    /// Prepare a Claude account dir and register its label under `[agents.claude.accounts]`.
    #[command(after_help = "Links skills/, CLAUDE.md, settings.json and agents/ from the primary config dir \
($CLAUDE_CONFIG_DIR, else ~/.claude) without overwriting, wires the cdamux hooks in the new dir, and prints \
the login command. cdamux never logs in nor reads credentials: run the printed command yourself.\n\
Safe to repeat; a label already pointing to another dir is refused.")]
    Add {
        /// Name to pass to `--account`.
        label: String,
        /// Claude config dir of that account (created when missing).
        dir: String,
    },
    /// List the configured accounts: label, default marker, login presence, dir.
    List,
}

#[derive(Subcommand)]
enum TierCommands {
    /// Print `<tier><TAB><flags>` of an agent command run as a role (`orch_agent_tier`).
    #[command(after_help = "Tier: --tier > ORCH_TIER > --tier-<role> > ORCH_TIER_<ROLE> > default \
(integrator small, planner and research large, others medium). reviewer ignores ORCH_TIER and is \
never below large; verifier is never below the worker's tier. A command with --model / -m prints `pinned`.\n\
Exit 1: tier table not readable.")]
    Resolve {
        /// Agent command; its first word (basename) names the cli.
        #[arg(long)]
        command: String,
        #[arg(long, default_value = "worker")]
        role: String,
        /// Current tier; beats every role tier.
        #[arg(long)]
        tier: Option<String>,
        #[arg(long)]
        tier_worker: Option<String>,
        #[arg(long)]
        tier_reviewer: Option<String>,
        #[arg(long)]
        tier_verifier: Option<String>,
        #[arg(long)]
        tier_integrator: Option<String>,
        #[arg(long)]
        tier_pr_fix: Option<String>,
        #[arg(long)]
        tier_planner: Option<String>,
        #[arg(long)]
        tier_research: Option<String>,
    },
    /// Record why a run stopped and print the tier of its fresh rerun (ADR-024 §7). Parent only.
    #[command(after_help = "spec and effort keep the tier; capability goes one rung up, once per subject. \
Exit 1: failed at large or above, or already raised once: ask the maintainer, do not spawn.")]
    Decide {
        /// `<repo>#<issue or worker>`, the same on every rerun of the task.
        subject: String,
        /// Tier of the run that failed.
        #[arg(long)]
        failed: String,
        #[arg(long = "class", value_parser = cdamux_core::REASON_CLASSES)]
        class: String,
    },
}

#[derive(Subcommand)]
enum RunCommands {
    /// One verify gate for a batch of open PRs, bisected by prefix on red.
    #[command(after_help = "Merges the PR heads, in the order given, into integration/<run id> in a throwaway \
worktree under <repo>/.orch/worktrees, runs the gate once under a heavy slot, and on red checks the base, \
then the base plus each PR in turn. Never writes the default branch or a PR branch.\n\
Stdout: `integration: <branch>` then `verdict PR #<n> pass|fail|unknown`.\n\
Exit: 0 all pass, 1 a PR or the base failed, 2 usage, 3 merge conflict (stderr `conflict: PR #a #b`).")]
    GateBatch {
        /// Repository (default: current directory).
        #[arg(long)]
        repo: Option<String>,
        /// Run id naming the branch (default: ORCH_RUN_ID, else a timestamp and the pid).
        #[arg(long)]
        run_id: Option<String>,
        /// Print the plan and exit; nothing is merged or verified.
        #[arg(long)]
        dry_run: bool,
        /// Accepted for parity with the former `--gate-batch --agent` flags: no agent runs.
        #[arg(long, hide = true)]
        agent: Option<String>,
        /// PR numbers, in merge order.
        #[arg(required = true)]
        prs: Vec<u64>,
    },
    /// Remove leftover worktrees under `<repo>/.orch/worktrees` (dry-run unless `--apply`).
    #[command(after_help = "An entry without a `.git` is skipped; \
only `git worktree remove --force` on a direct child of <repo>/.orch/worktrees runs. Exit 0.")]
    Cleanup {
        /// Repository (default: current directory).
        #[arg(long)]
        repo: Option<String>,
        /// Remove for real (default: list only).
        #[arg(long, overrides_with = "dry_run")]
        apply: bool,
        /// Accepted for parity with the former bash flags: listing is already the default. Of
        /// `--apply` and `--dry-run`, the last one wins.
        #[arg(long, overrides_with = "apply")]
        dry_run: bool,
        /// Only these entries of `.orch/worktrees` (default: all).
        names: Vec<String>,
    },
    /// Drain the job queue as the run lock holder (ADR-032), or wait for one job.
    #[command(after_help = "Takes the run lock, claims queued jobs by rename, requeues the claims of a dead run and \
runs the jobs in a pool of `--max-parallel`; each job's lines reach its requester. A held lock exits 75.\n\
`--job <id>` is the waiter the scheduler calls: it loops while the job exists, waits for a live holder or worker, \
drains when the lock is free, and after ORCH_QUEUE_WAIT_SECS (14400) with no live holder tells the requester once \
and exits 1, leaving the job queued.")]
    Drain {
        /// Repository (default: current directory).
        #[arg(long)]
        repo: Option<String>,
        /// Wait for this job to finish (bounded) instead of one pass.
        #[arg(long)]
        job: Option<String>,
        /// Workers run at once (default `$ORCH_MAX_PARALLEL`, else 3).
        #[arg(long)]
        max_parallel: Option<usize>,
    },
}

/// `--max-parallel`, else `ORCH_MAX_PARALLEL`, else `default`; at least 1.
fn max_parallel_of(flag: Option<usize>, default: usize) -> usize {
    let env = || std::env::var("ORCH_MAX_PARALLEL").ok().and_then(|v| v.trim().parse().ok()).filter(|n| *n > 0);
    flag.or_else(env).unwrap_or(default).max(1)
}

/// Options of `cdamux run --mode headless`.
struct HeadlessOpts {
    prompt: Option<String>,
    prompt_file: Option<String>,
    max_iter: Option<u32>,
    sandbox: bool,
    pr: Option<u64>,
    /// `--fail-fast` or `--force-clean` was given.
    issue_only: bool,
}

/// `cdamux run --mode headless` (port of the former bash headless loop): exit 0 done, 1 cap, 2 usage, 4 stopped, 5 blocked.
fn cmd_run_headless(repo: Option<String>, agent: Option<String>, dry_run: bool, o: HeadlessOpts) -> ExitCode {
    use cdamux_core::run_headless;
    let usage = |m: &str| {
        eprintln!("run: {m}");
        ExitCode::from(2)
    };
    if o.sandbox {
        return usage("--sandbox is not supported by --mode headless; give --agent the client's own sandbox flags");
    }
    if o.pr.is_some() {
        return usage("--pr does not apply to --mode headless");
    }
    if o.issue_only {
        return usage("--fail-fast and --force-clean do not apply to --mode headless");
    }
    let task = match (&o.prompt, &o.prompt_file) {
        (Some(t), None) => t.clone(),
        (None, Some(f)) => match std::fs::read_to_string(f) {
            Ok(t) => t,
            Err(e) => return usage(&format!("cannot read {f}: {e}")),
        },
        _ => return usage("--mode headless needs --prompt or --prompt-file"),
    };
    if task.trim().is_empty() {
        return usage("--mode headless needs a non-empty prompt");
    }
    // Same resolution as `cdamux run --issue`: --agent, ORCH_AGENT_WORKER, ORCH_AGENT, parent session, PATH.
    let agents = cdamux_core::load_config().map(|c| c.agents).unwrap_or_default();
    let client = match cdamux_core::run_issue_host::worker_client(&agents, agent.as_deref().filter(|a| !a.trim().is_empty())) {
        Ok(c) if !c.command.trim().is_empty() => c,
        Ok(_) => return usage("--mode headless needs an agent command (--agent or ORCH_AGENT)"),
        Err(e) => return usage(&e),
    };
    let root = match repo_dir(repo).canonicalize() {
        Ok(r) => r,
        Err(e) => return usage(&format!("bad --repo: {e}")),
    };
    let max_iter = o.max_iter.or_else(|| std::env::var("ORCH_MAX_ITER").ok().and_then(|v| v.parse().ok())).filter(|n| *n > 0).unwrap_or(10);
    if !dry_run && refused_by_guard(&client.client) {
        return ExitCode::from(1);
    }
    let prompt = match run_headless::write_prompt(&root, &task) {
        Ok(p) => p,
        Err(e) => return usage(&e),
    };
    println!("agent: {}", client.command);
    println!("repo:  {}", root.display());
    for l in cdamux_core::verify::print_lines(&root, &cdamux_core::verify::VerifyEnv::from_env()) {
        println!("verify: {l}");
    }
    println!("prompt: {}", prompt.display());
    println!("max-iter: {max_iter}");
    if dry_run {
        println!("dry-run: skip agent invoke");
        return ExitCode::SUCCESS;
    }
    let out = run_headless::run(&root, &client, &agents, &prompt, max_iter);
    if out.rc != 0 {
        eprintln!("{}", out.reason);
    }
    ExitCode::from(u8::try_from(out.rc).unwrap_or(1))
}

/// A guard setting that can never launch `client` ends the run before it makes a worktree or
/// claims a card: said on stderr and to the parent.
fn refused_by_guard(client: &str) -> bool {
    refused_before_start(cdamux_core::run_issue_host::guard_refusal(client))
}

/// [`refused_by_guard`] plus what only a run of issues needs: the board script of its prompt.
fn issue_run_refused(client: &str, repo: &std::path::Path) -> bool {
    use cdamux_core::run_issue_host::{board_refusal, guard_refusal};
    refused_before_start(guard_refusal(client).or_else(|| board_refusal(repo)))
}

fn refused_before_start(why: Option<String>) -> bool {
    let Some(why) = why else { return false };
    cdamux_core::run_loop::note_refused();
    let line = format!("blocked: {}", cdamux_core::run_loop::refused_reason(&why));
    eprintln!("{line}");
    if let Some(parent) = std::env::var("CDAMUX_AGENT_ID").ok().filter(|p| !p.is_empty()) {
        if let Err(e) = cdamux_core::msg_send(&run_id(), &parent, "error", &line, None, None) {
            eprintln!("run: cannot tell {parent}: {e}");
        }
    }
    true
}

/// `cdamux run cleanup` (port of the former bash cleanup).
fn cmd_run_cleanup(repo: Option<String>, apply: bool, names: &[String]) -> ExitCode {
    let root = cdamux_core::merge::repo_root(&repo_dir(repo));
    let rep = cdamux_core::run_cleanup::run(&root, names, apply);
    rep.lines.iter().for_each(|l| println!("{l}"));
    rep.warnings.iter().for_each(|l| eprintln!("{l}"));
    ExitCode::SUCCESS
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum VerifyLevel {
    Slice,
    Pr,
    Gate,
}

#[derive(Subcommand)]
enum VerifyCommands {
    /// Write `<wt>/.orch/worker-prompt-retry.md` (prompt + tail of a failed log) and print its
    /// path (`orch_verify_retry_prompt`; `--verifier`: `orch_verifier_retry_prompt`).
    RetryPrompt {
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        wt: String,
        /// Failed verify log.
        #[arg(long, default_value = "")]
        log: String,
        /// Tail `<wt>/.orch/verifier-fail` (grounding failed) instead of `--log`.
        #[arg(long)]
        verifier: bool,
    },
}

/// Lock and queue options of `cdamux run`.
struct RunLock {
    queue: bool,
    max_parallel: Option<usize>,
    under_run: Option<String>,
}

fn cmd_gate_batch(repo: Option<String>, run_id: Option<String>, dry_run: bool, prs: &[u64]) -> ExitCode {
    use cdamux_core::gate_batch;
    let dir = std::path::PathBuf::from(repo.unwrap_or_else(|| ".".into()));
    let run_id = run_id.or_else(|| std::env::var("ORCH_RUN_ID").ok().filter(|v| !v.is_empty())).unwrap_or_else(|| {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        format!("{secs}-{}", std::process::id())
    });
    if dry_run {
        return match gate_batch::branch_of(&run_id) {
            Ok(branch) => {
                let list: Vec<String> = prs.iter().map(u64::to_string).collect();
                println!("gate-batch branch={branch} prs={}", list.join(" "));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(gate_batch::EXIT_USAGE)
            }
        };
    }
    let head = gate_batch::gh_head(&dir);
    let rep = gate_batch::run(&dir, prs, &run_id, &cdamux_core::verify::VerifyEnv::from_env(), &head);
    rep.out.iter().for_each(|l| println!("{l}"));
    rep.err.iter().for_each(|l| eprintln!("{l}"));
    ExitCode::from(rep.code)
}

/// Run id of this process: `$ORCH_RUN_ID`, else a UTC stamp.
fn run_id() -> String {
    std::env::var("ORCH_RUN_ID").ok().filter(|v| !v.is_empty()).unwrap_or_else(cdamux_core::queue::utc_stamp)
}

fn exe_spawner(root: &std::path::Path, run: &str) -> cdamux_core::run_drain::ExeSpawner {
    cdamux_core::run_drain::ExeSpawner {
        exe: std::env::current_exe().unwrap_or_else(|_| "cdamux".into()),
        repo: root.to_path_buf(),
        run: run.to_string(),
    }
}

/// Exit code of a lock that stays held: 75 (`EX_TEMPFAIL`); other errors 1.
fn lock_exit(e: &cdamux_core::lock::LockError) -> ExitCode {
    match e {
        cdamux_core::lock::LockError::Held { .. } => ExitCode::from(cdamux_core::lock::EXIT_LOCK_HELD),
        e => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `ORCH_FORCE_CLEAN=1`, the env form of `--force-clean` (a queued job carries it).
fn force_clean_env() -> bool {
    std::env::var("ORCH_FORCE_CLEAN").as_deref() == Ok("1")
}

fn cmd_run_pr_fix(repo: Option<String>, pr: u64, agent: Option<String>, lock: RunLock, force_clean: bool) -> ExitCode {
    use cdamux_core::{queue, run_drain, run_pr_fix, run_pr_fix_host::GhHost};
    let root = repo_dir(repo);
    let lock_root = cdamux_core::merge::repo_root(&root);
    // Resolved before the lock or the queue: a queued job must not fail later for lack of one.
    let agents = cdamux_core::load_config().map(|c| c.agents).unwrap_or_default();
    let flag = agent.as_deref().filter(|a| !a.trim().is_empty());
    let client = match cdamux_core::launch::resolve_client("pr-fix", flag, &agents, &cdamux_core::launch::Probe::real()) {
        Ok(c) if !c.command.trim().is_empty() => c,
        other => {
            let why = other.err().unwrap_or_else(|| "--agent or ORCH_AGENT".into());
            eprintln!("run: --mode pr-fix needs an agent command: {why}");
            return refused_exit(&lock, 2);
        }
    };
    let force_clean = force_clean || force_clean_env();
    let work = || {
        let max_iter = std::env::var("ORCH_MAX_ITER").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(3);
        let out = run_pr_fix::run(&GhHost::new(root.clone(), client.clone()), pr, max_iter);
        if out.rc == 0 {
            println!("{}", out.message);
            if force_clean {
                remove_worktree(&root, &format!("pr-{pr}"), "fix");
            }
        } else {
            eprintln!("{}", out.message);
        }
        u8::try_from(out.rc).unwrap_or(1)
    };
    if let Some(held_by) = &lock.under_run {
        if !run_drain::under_run_ok(&lock_root, held_by) {
            eprintln!("run: --under-run {held_by}: that run does not hold the lock of {}", lock_root.display());
            return refused_exit(&lock, 2);
        }
        let rc = work();
        return if cdamux_core::run_loop::launch_refused() { refused_exit(&lock, rc) } else { ExitCode::from(rc) };
    }
    let run = run_id();
    let spec = lock.queue.then(|| {
        let mut env = std::collections::BTreeMap::new();
        for k in queue::ENV_KEYS {
            if let Ok(v) = std::env::var(k) {
                env.insert((*k).to_string(), v);
            }
        }
        env.insert("ORCH_AGENT".into(), client.command.clone());
        if force_clean {
            env.insert("ORCH_FORCE_CLEAN".into(), "1".into());
        }
        queue::JobSpec {
            mode: "pr-fix".into(),
            pr: pr.to_string(),
            requester: std::env::var("CDAMUX_AGENT_ID").unwrap_or_default(),
            env,
            issues: vec![],
        }
    });
    let spawner = exe_spawner(&lock_root, &run);
    let (wait, _) = run_drain::wait_from_env();
    let launch = run_drain::Launch {
        repo: &lock_root,
        run: &run,
        spec: spec.as_ref(),
        spawner: &spawner,
        own_ids: vec![format!("pr-{pr}")],
        max_parallel: max_parallel_of(lock.max_parallel, 3),
        own_busy: &std::sync::atomic::AtomicUsize::new(0),
        unqueueable: None,
        wait,
        own_refused: &|_| cdamux_core::run_loop::launch_refused(),
    };
    match run_drain::run_or_queue(launch, work) {
        run_drain::Gate::Ran(rc) => ExitCode::from(rc),
        run_drain::Gate::Queued { held, job } => {
            println!("queued for run {held} (job {job})");
            ExitCode::SUCCESS
        }
        run_drain::Gate::Refused { job } => refused_job(&job),
        run_drain::Gate::Held(e) => lock_exit(&e),
    }
}

/// A refused launch exits `direct`, or [`cdamux_core::run_loop::RC_REFUSED`] for a drain child,
/// so the drain keeps its job queued.
fn refused_exit(lock: &RunLock, direct: u8) -> ExitCode {
    ExitCode::from(if lock.under_run.is_some() { cdamux_core::run_loop::RC_REFUSED } else { direct })
}

/// `--queue` drained its own job at once and the launch was refused.
fn refused_job(job: &str) -> ExitCode {
    eprintln!("run: launch refused (reason above); job {job} stays queued");
    ExitCode::from(1)
}

/// `cdamux run --watch`: one Ready pickup tick (or a tick every `ORCH_WATCH_POLL_SECS`).
fn cmd_run_watch(repo: Option<String>, agent: Option<String>, dry_run: bool, once: bool, max_parallel: Option<usize>) -> ExitCode {
    use cdamux_core::run_watch::{self, Outcome};
    let agent = agent.or_else(|| std::env::var("ORCH_AGENT").ok()).filter(|a| !a.trim().is_empty());
    // An AFK tick has no parent session to inherit a CLI from: never guess one (ADR-010).
    let Some(agent) = agent else {
        eprintln!("run --watch: ORCH_AGENT is not set; set it (or pass --agent), e.g. ORCH_AGENT=claude");
        return ExitCode::from(2);
    };
    let root = cdamux_core::merge::repo_root(&repo_dir(repo));
    // Before the tick claims a card. An unresolved client is each job's own error.
    let agents = cdamux_core::load_config().map(|c| c.agents).unwrap_or_default();
    // As the job child resolves it: it only gets `ORCH_AGENT=<agent>`, so `ORCH_AGENT_WORKER` wins.
    let role_agent = std::env::var("ORCH_AGENT_WORKER").ok().filter(|v| !v.is_empty());
    if let Ok(c) = cdamux_core::run_issue_host::worker_client(&agents, Some(role_agent.as_deref().unwrap_or(&agent))) {
        if !dry_run && issue_run_refused(&c.client, &root) {
            return ExitCode::from(1);
        }
    }
    let env_num = |k: &str| std::env::var(k).ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|n| *n > 0);
    let cap = max_parallel_of(max_parallel, 1);
    let lease_secs = env_num("ORCH_WATCH_LEASE_SECS").unwrap_or(run_watch::LEASE_SECS);
    let poll = std::time::Duration::from_secs(env_num("ORCH_WATCH_POLL_SECS").unwrap_or(60));
    let host = match run_watch::GhHost::new(&root) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("run --watch: {e}");
            return ExitCode::from(1);
        }
    };
    let owner = std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| format!("watch-{}", std::process::id()));
    loop {
        let opts = run_watch::Opts { cap, dry: dry_run, owner: &owner, lease_secs };
        let rows = match run_watch::tick(&host, &opts) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("run --watch: {e}");
                return ExitCode::from(1);
            }
        };
        let mut ids = vec![];
        for (id, out) in &rows {
            match out {
                Outcome::Start => ids.push(id.clone()),
                Outcome::Skip(why) => eprintln!("skip #{id} ({why})"),
            }
        }
        if ids.is_empty() {
            eprintln!("run --watch: no eligible Ready cards");
        } else if dry_run {
            ids.iter().for_each(|id| println!("{id}"));
        } else {
            eprintln!("run --watch: starting {}", ids.join(" "));
            let q = cdamux_core::queue::Queue::new(&root);
            // A kept (refused) job still holds its ids: drain it again, do not queue them twice.
            let ids = q.not_queued(ids);
            let mut env = std::collections::BTreeMap::new();
            for k in cdamux_core::queue::ENV_KEYS {
                if let Ok(v) = std::env::var(k) {
                    env.insert((*k).to_string(), v);
                }
            }
            env.insert("ORCH_AGENT".into(), agent.clone());
            let spec = cdamux_core::queue::JobSpec {
                mode: "ready-pickup".into(),
                pr: String::new(),
                requester: std::env::var("CDAMUX_AGENT_ID").unwrap_or_default(),
                env,
                issues: ids,
            };
            if !spec.issues.is_empty() {
                match q.enqueue(&spec) {
                    Ok(job) => eprintln!("run --watch: queued job {job}"),
                    Err(e) => {
                        eprintln!("run --watch: cannot queue: {e}");
                        return ExitCode::from(1);
                    }
                }
            }
            // The holder of the run lock, if any, drains it; else this tick does, up to the cap.
            let run = run_id();
            match cdamux_core::run_drain::drain_once(&root, &run, &exe_spawner(&root, &run), cap) {
                Ok(cdamux_core::run_drain::DrainEnd::Held(holder)) => eprintln!("run --watch: run {holder} holds the lock and drains the job"),
                // A one-tick caller (the timer) must see a failed worker.
                Ok(cdamux_core::run_drain::DrainEnd::Failed | cdamux_core::run_drain::DrainEnd::Refused) if once => return ExitCode::from(1),
                Ok(_) => {}
                Err(e) => return lock_exit(&e),
            }
        }
        if once || dry_run {
            return ExitCode::SUCCESS;
        }
        std::thread::sleep(poll);
    }
}

/// `cdamux run drain`: one pass as the holder, or the bounded waiter for `--job`.
fn cmd_run_drain(repo: Option<String>, job: Option<String>, max_parallel: Option<usize>) -> ExitCode {
    use cdamux_core::run_drain::{self, DrainEnd};
    let max_parallel = max_parallel_of(max_parallel, 3);
    let root = cdamux_core::merge::repo_root(&repo_dir(repo));
    // The queue is run-scoped state of the caller's run: start clean, as the bash drain does.
    for k in cdamux_core::queue::RUN_VARS {
        std::env::remove_var(k);
    }
    let run = run_id();
    let spawner = exe_spawner(&root, &run);
    let end = match job {
        Some(job) if !cdamux_core::queue::valid_job_id(&job) => {
            eprintln!("run drain: bad job id");
            return ExitCode::from(2);
        }
        Some(job) => {
            let (wait, poll) = run_drain::wait_from_env();
            run_drain::wait_for_job(&root, &job, &run, &spawner, max_parallel, wait, poll)
        }
        None => match run_drain::drain_once(&root, &run, &spawner, max_parallel) {
            Ok(end) => end,
            Err(e) => return lock_exit(&e),
        },
    };
    match end {
        // A drain has no work of its own: a failed job is its requester's.
        DrainEnd::Done | DrainEnd::Failed => ExitCode::SUCCESS,
        DrainEnd::Held(holder) => {
            eprintln!("orch: lock held by run {holder} ({})", root.join(".orch/orch.lock").display());
            ExitCode::from(cdamux_core::lock::EXIT_LOCK_HELD)
        }
        DrainEnd::Refused => {
            eprintln!("run drain: launch refused (reason above); the job(s) stay queued in {}", root.join(".orch/queue").display());
            ExitCode::from(1)
        }
        DrainEnd::Expired => ExitCode::from(1),
    }
}

/// Flags of `cdamux run --issue` beyond the lock and queue ones.
struct RunOpts {
    sandbox: bool,
    fail_fast: bool,
    force_clean: bool,
    graph_plan: Option<String>,
}

/// Start `cdamux run --issue <id> --under-run <run>` as a child of the holder.
fn spawn_issue(root: &std::path::Path, run: &str, id: &str, agent: Option<&str>, force_clean: bool) -> std::io::Result<std::process::Child> {
    let mut c = std::process::Command::new(std::env::current_exe().unwrap_or_else(|_| "cdamux".into()));
    c.arg("run").arg("--repo").arg(root).args(["--under-run", run, "--issue", id]);
    if let Some(a) = agent {
        c.args(["--agent", a]);
    }
    if force_clean {
        c.arg("--force-clean");
    }
    for k in cdamux_core::queue::RUN_VARS {
        c.env_remove(k);
    }
    c.env("ORCH_RUN_ID", run).stdin(std::process::Stdio::null()).spawn()
}

/// The own issues of a multi-issue run, `max_p` at a time (the run's pool); returns the exit code
/// of each issue that started. `--fail-fast` stops starting issues after the first failure.
fn run_issues(
    root: &std::path::Path,
    run: &str,
    ids: &[String],
    agent: Option<&str>,
    o: &RunOpts,
    max_p: usize,
    busy: &std::sync::atomic::AtomicUsize,
) -> Vec<(String, i32)> {
    let mut running: Vec<(String, std::process::Child)> = vec![];
    let mut done: Vec<(String, i32)> = vec![];
    let reap = |running: &mut Vec<(String, std::process::Child)>, done: &mut Vec<(String, i32)>| {
        let mut i = 0;
        let before = done.len();
        while i < running.len() {
            match running[i].1.try_wait() {
                Ok(None) => i += 1,
                st => {
                    let (id, _) = running.remove(i);
                    done.push((id, st.ok().flatten().and_then(|s| s.code()).unwrap_or(1)));
                }
            }
        }
        if done.len() == before && !running.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    };
    // Slots still needed here; the queue drain takes the others.
    let need = |running: usize, waiting: usize| busy.store((running + waiting).min(max_p), std::sync::atomic::Ordering::SeqCst);
    for (i, id) in ids.iter().enumerate() {
        while running.len() >= max_p {
            reap(&mut running, &mut done);
        }
        need(running.len(), ids.len() - i);
        if o.fail_fast && done.iter().any(|(_, rc)| *rc != 0) {
            break;
        }
        match spawn_issue(root, run, id, agent, o.force_clean) {
            Ok(child) => running.push((id.clone(), child)),
            Err(e) => {
                eprintln!("run: cannot start #{id}: {e}");
                done.push((id.clone(), 127));
            }
        }
    }
    while !running.is_empty() {
        need(running.len(), 0);
        reap(&mut running, &mut done);
    }
    done
}

/// `--force-clean`: remove the worktree of a run that ended done.
fn remove_worktree(root: &std::path::Path, issue: &str, slug: &str) {
    let name = cdamux_core::run_prep::worktree_path(root, issue, slug).file_name().map(|n| n.to_string_lossy().into_owned());
    let rep = cdamux_core::run_cleanup::run(root, &name.into_iter().collect::<Vec<_>>(), true);
    rep.warnings.iter().for_each(|w| eprintln!("{w}"));
}

#[allow(clippy::too_many_arguments)]
fn cmd_run(repo: Option<String>, issues: Vec<String>, mode: Option<String>, pr: Option<u64>, agent: Option<String>, dry_run: bool, lock: RunLock, opts: RunOpts) -> ExitCode {
    if opts.sandbox {
        eprintln!("run: --sandbox is not supported by cdamux run (ADR-033 decision 8); use the client's own sandbox flags in --agent");
        return ExitCode::from(2);
    }
    if let (Some(mode), Some(pr)) = (mode, pr) {
        if mode == "review" {
            return cmd_run_review(repo, pr, agent, dry_run, lock.queue || lock.under_run.is_some() || opts.force_clean);
        }
        if dry_run {
            println!("pr-fix pr={pr} dry=1");
            for l in cdamux_core::verify::print_lines(&repo_dir(repo), &cdamux_core::verify::VerifyEnv::from_env()) {
                println!("verify: {l}");
            }
            return ExitCode::SUCCESS;
        }
        return cmd_run_pr_fix(repo, pr, agent, lock, opts.force_clean);
    }
    use cdamux_core::run_issue_host;
    let root = repo_dir(repo);
    // The plan is read once, before the lock: a missing file starts nothing.
    let plan_text = match &opts.graph_plan {
        Some(_) if issues.len() != 1 => {
            eprintln!("graph-plan requires exactly one --issue");
            return ExitCode::from(2);
        }
        Some(f) => match std::fs::read_to_string(f) {
            Ok(t) => Some(t),
            Err(_) => {
                eprintln!("graph-plan: missing file {f}");
                return ExitCode::from(1);
            }
        },
        None => None,
    };
    if let (true, Some(text), Some(f)) = (dry_run, &plan_text, &opts.graph_plan) {
        if let Err(e) = cdamux_core::run_graph_plan::parse(text, &issues[0]) {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
        println!("graph-plan issue={} file={f}", issues[0]);
        println!("{text}");
        return ExitCode::SUCCESS;
    }
    let agents = cdamux_core::load_config().map(|c| c.agents).unwrap_or_default();
    let client = run_issue_host::worker_client(&agents, agent.as_deref());
    let max_iter = std::env::var("ORCH_MAX_ITER").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(10);
    if dry_run {
        let mut rc = 0;
        for issue in &issues {
            let r = dry_run_issue(&root, issue, max_iter, &client, &agents);
            if r != ExitCode::SUCCESS {
                rc = 1;
            }
        }
        return ExitCode::from(rc);
    }
    run_issues_gated(root, issues, agent, lock, opts, plan_text, agents, client, max_iter)
}

/// `cdamux run --mode review --pr N`: no run lock, so no queue either.
fn cmd_run_review(repo: Option<String>, pr: u64, agent: Option<String>, dry_run: bool, run_only_flag: bool) -> ExitCode {
    if run_only_flag {
        eprintln!("run: --mode review takes no run lock: --queue and --force-clean do not apply");
        return ExitCode::from(2);
    }
    if dry_run {
        println!("review pr={pr} dry=1");
        return ExitCode::SUCCESS;
    }
    // The verdict opens the merge gate: a worker does not get one for itself.
    if !cdamux_core::model_guard::caller_is_human_or_orchestrator() {
        eprintln!("run: --mode review is refused to workers: ask your orchestrator");
        return ExitCode::from(2);
    }
    let flag = agent.as_deref().filter(|a| !a.trim().is_empty());
    let out = cdamux_core::run_review_pr::run(&repo_dir(repo), pr, flag, &run_id());
    if out.rc == 0 {
        println!("{}", out.message);
    } else {
        eprintln!("{}", out.message);
    }
    ExitCode::from(out.rc)
}

/// `--dry-run` of one issue: the plan, spawning nothing.
fn dry_run_issue(
    root: &std::path::Path,
    issue: &str,
    max_iter: u32,
    client: &Result<cdamux_core::launch::Resolved, String>,
    agents: &cdamux_core::AgentsConfig,
) -> ExitCode {
    use cdamux_core::{run_issue_host, run_prep};
    let root = root.to_path_buf();
    {
        let ctx = run_prep::resolve_context(&root, issue, "");
        let slug = run_issue_host::slug_of(issue);
        println!("repo: {}", root.display());
        println!("issue: {issue}");
        println!("branch: {}", run_issue_host::branch_of(issue));
        println!("worktree: {}", run_prep::worktree_path(&root, issue, &slug).display());
        println!("prd: {}", ctx.prd_path);
        println!("epic: {}", ctx.epic);
        println!("constraints: {}", ctx.constraints);
        println!("max_iter: {max_iter}");
        // A command that picks its own model gets no tier.
        let tier_of = |role: &str, command: &str| {
            let pinned = command.split_whitespace().any(|w| w == "--model" || w == "-m" || w.starts_with("--model="));
            if pinned { "pinned".to_string() } else { cdamux_core::resolve_tier(role, None, None) }
        };
        match client {
            Ok(c) => {
                println!("client: {} ({})", c.client, c.source.as_str());
                let tier = tier_of("worker", &c.command);
                println!("tier: {tier}");
                for role in ["reviewer", "verifier"] {
                    let own = cdamux_core::launch::resolve_client(role, None, agents, &cdamux_core::launch::Probe::real());
                    println!("tier[{role}]: {}", tier_of(role, own.as_ref().map_or("", |r| &r.command)));
                }
                // The one process a dry run starts: the claude CLI, to read what its alias resolves to.
                let flags = cdamux_core::launch_flags(&c.client, cdamux_core::Launch::Tier(&tier)).unwrap_or_default();
                if let Some(line) = cdamux_core::model_guard::dry_run_line(&c.client, &c.command, &flags) {
                    println!("{line}");
                }
            }
            Err(e) => println!("client: unresolved ({e})"),
        }
        // `verify print` as the real run reads it; the worktree does not exist yet.
        for l in cdamux_core::verify::print_lines(&root, &cdamux_core::verify::VerifyEnv::from_env()) {
            println!("verify: {l}");
        }
        // Same resolution as `cdamux task pick`, written once by the real run.
        match pick_spec(&root, None, issue, "HEAD") {
            Ok(s) => {
                println!("spec_ref: {}", s.spec_ref);
                println!("lane: {}", s.lane.as_str());
                ExitCode::SUCCESS
            }
            Err(pieces) => {
                eprintln!("run: issue {issue} has no spec:");
                pieces.iter().for_each(|p| eprintln!("  - {p}"));
                ExitCode::from(1)
            }
        }
    }
}

/// The real run of `issues` under the run lock (or queued for its holder).
#[allow(clippy::too_many_arguments)]
fn run_issues_gated(
    root: std::path::PathBuf,
    issues: Vec<String>,
    agent: Option<String>,
    lock: RunLock,
    opts: RunOpts,
    plan_text: Option<String>,
    agents: cdamux_core::AgentsConfig,
    client: Result<cdamux_core::launch::Resolved, String>,
    max_iter: u32,
) -> ExitCode {
    use cdamux_core::{run_issue, run_issue_host};
    let client = match client {
        Ok(c) => c,
        Err(e) => {
            eprintln!("run: {e}");
            return refused_exit(&lock, 2);
        }
    };
    let run = std::env::var("ORCH_RUN_ID")
        .ok()
        .filter(|r| !r.is_empty())
        .or_else(cdamux_core::generate_run_id)
        .unwrap_or_else(|| "r-run".into());
    // `verify.*` and `agent.exit` events read the run from here.
    std::env::set_var("ORCH_RUN_ID", &run);
    let lock_root = cdamux_core::merge::repo_root(&root);
    let force_clean = opts.force_clean || force_clean_env();
    let max_p = max_parallel_of(lock.max_parallel, 3);
    let own_busy = std::sync::atomic::AtomicUsize::new(0);
    // A queued job was gated when it was claimed (`--under-run`, `queue::default_held`; `ORCH_FRONTIER=0`
    // disables both); only a direct run is gated here.
    let mut held: Vec<(String, String)> = vec![];
    if lock.under_run.is_none() {
        for id in &issues {
            if let Some(why) = cdamux_core::queue::direct_held(&root, id) {
                held.push((id.clone(), why));
            }
        }
    }
    if issues.len() == 1 && !held.is_empty() {
        eprintln!("run: holding #{}: {}", held[0].0, cdamux_core::queue::held_phrase(&held[0].1));
        return ExitCode::from(1);
    }
    for (id, why) in &held {
        eprintln!("orch: holding #{id} ({})", cdamux_core::queue::held_phrase(why));
    }
    let issues: Vec<String> = issues.into_iter().filter(|i| !held.iter().any(|(h, _)| h == i)).collect();
    if issues.is_empty() {
        eprintln!("orch: no frontier — every requested issue is blocked");
        return ExitCode::from(1);
    }
    // Issues of a multi-issue run whose child was refused at launch.
    let refused_ids = std::cell::RefCell::new(Vec::<String>::new());
    let many = || {
        let done = run_issues(&root, &run, &issues, agent.as_deref(), &opts, max_p, &own_busy);
        let refused = done.iter().filter(|(_, rc)| *rc == i32::from(cdamux_core::run_loop::RC_REFUSED));
        refused_ids.borrow_mut().extend(refused.map(|(id, _)| id.clone()));
        if opts.fail_fast && done.iter().any(|(_, rc)| *rc != 0) {
            return 1u8;
        }
        for id in &issues {
            match done.iter().find(|(d, _)| d == id) {
                Some((_, 0)) => println!("summary #{id} done"),
                _ => println!("summary #{id} blocked"),
            }
        }
        for (id, why) in &held {
            println!("summary #{id} blocked — {}", cdamux_core::queue::held_phrase(why));
        }
        u8::from(!held.is_empty() || issues.iter().any(|id| done.iter().all(|(d, rc)| d != id || *rc != 0)))
    };
    let work = || {
        if issues.len() > 1 {
            return many();
        }
        let issue = issues[0].as_str();
        if issue_run_refused(&client.client, &root) {
            return 1;
        }
        let base = run_issue_host::base_ref(&root);
        // A parent gets the heartbeat and the end notice (ADR-020 decision 5); none without one.
        let parent = std::env::var("CDAMUX_AGENT_ID").ok().filter(|p| !p.is_empty());
        let notify: run_issue::Notify = {
            let (parent, from) = (parent.clone(), run.clone());
            std::sync::Arc::new(move |kind, text| {
                if let Some(p) = &parent {
                    if let Err(e) = cdamux_core::msg_send(&from, p, kind, text, None, None) {
                        eprintln!("run: cannot tell {p}: {e}");
                    }
                }
            })
        };
        let cfg = run_issue::Cfg {
            repo: root.clone(),
            issue: issue.to_string(),
            branch: run_issue_host::branch_of(issue),
            default_branch: base.0.clone(),
            run: run.clone(),
            max_iter,
            heartbeat: parent.is_some().then(|| run_issue::heartbeat_period(std::env::var("ORCH_HEARTBEAT_SECS").ok().as_deref())),
            notify,
        };
        let host = run_issue_host::RunHost::new(root.clone(), issue, &run, base, client, agents);
        // The plan runs inside `prepare`, under the run events and the heartbeat of `execute`.
        let plan_host = plan_text.as_ref().map(|text| cdamux_core::run_graph_plan::PlanHost {
            inner: &host,
            text: text.clone(),
            issue: issue.to_string(),
            run: run.clone(),
            repo: root.clone(),
            max_iter,
        });
        let report = match &plan_host {
            Some(h) => run_issue::execute(h, &cfg),
            None => run_issue::execute(&host, &cfg),
        };
        if report.rc == 0 {
            println!("{}", report.message);
            if force_clean {
                remove_worktree(&root, issue, &run_issue_host::slug_of(issue));
            }
        } else {
            eprintln!("{}", report.message);
        }
        u8::try_from(report.rc).unwrap_or(1)
    };
    // The pipeline merges and cleans up: one run per repo (ADR-032 decision 3), as pr-fix.
    if let Some(held_by) = &lock.under_run {
        if !cdamux_core::run_drain::under_run_ok(&lock_root, held_by) {
            eprintln!("run: --under-run {held_by}: that run does not hold the lock of {}", lock_root.display());
            return refused_exit(&lock, 2);
        }
        let rc = work();
        return if cdamux_core::run_loop::launch_refused() { refused_exit(&lock, rc) } else { ExitCode::from(rc) };
    }
    let spec = lock.queue.then(|| {
        let mut env = std::collections::BTreeMap::new();
        for k in cdamux_core::queue::ENV_KEYS {
            if let Ok(v) = std::env::var(k) {
                env.insert((*k).to_string(), v);
            }
        }
        if let Some(a) = agent.as_deref().filter(|a| !a.trim().is_empty()) {
            env.insert("ORCH_AGENT".into(), a.to_string());
        }
        if force_clean {
            env.insert("ORCH_FORCE_CLEAN".into(), "1".into());
        }
        cdamux_core::queue::JobSpec {
            mode: "ready-pickup".into(),
            pr: String::new(),
            requester: std::env::var("CDAMUX_AGENT_ID").unwrap_or_default(),
            env,
            issues: issues.clone(),
        }
    });
    let spawner = exe_spawner(&lock_root, &run);
    let (wait, _) = cdamux_core::run_drain::wait_from_env();
    let launch = cdamux_core::run_drain::Launch {
        repo: &lock_root,
        run: &run,
        spec: spec.as_ref(),
        spawner: &spawner,
        own_ids: issues.clone(),
        max_parallel: max_p,
        own_busy: &own_busy,
        // A job carries no plan: it would ship the issue without it.
        unqueueable: opts.graph_plan.as_ref().map(|_| "--graph-plan is not queueable"),
        wait,
        own_refused: &|id| cdamux_core::run_loop::launch_refused() || refused_ids.borrow().iter().any(|r| r == id),
    };
    match cdamux_core::run_drain::run_or_queue(launch, work) {
        cdamux_core::run_drain::Gate::Ran(rc) => ExitCode::from(rc),
        cdamux_core::run_drain::Gate::Queued { held, job } => {
            println!("queued for run {held} (job {job})");
            ExitCode::SUCCESS
        }
        cdamux_core::run_drain::Gate::Refused { job } => refused_job(&job),
        cdamux_core::run_drain::Gate::Held(e) => lock_exit(&e),
    }
}

fn cmd_verify(
    repo: Option<String>,
    level: VerifyLevel,
    trust: Option<String>,
    print: bool,
    log: Option<String>,
) -> ExitCode {
    use cdamux_core::verify::{self, Level, VerifyEnv};
    let dir = std::path::PathBuf::from(repo.unwrap_or_else(|| ".".into()));
    let mut env = VerifyEnv::from_env();
    if let Some(t) = trust {
        env.untrusted = t == "untrusted";
    }
    if print {
        verify::print_lines(&dir, &env).iter().for_each(|l| println!("{l}"));
        return ExitCode::SUCCESS;
    }
    let level = match level {
        VerifyLevel::Slice => Level::Slice,
        VerifyLevel::Pr => Level::Pr,
        VerifyLevel::Gate => Level::Gate,
    };
    let log = log.map(std::path::PathBuf::from).unwrap_or_else(|| {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        cdamux_core::cdamux_home()
            .unwrap_or_else(std::env::temp_dir)
            .join("verify")
            .join(format!("{}-{ms}.log", level.as_str()))
    });
    match verify::run(&dir, level, &env, &log) {
        Ok(ran) => ExitCode::from(u8::try_from(ran.rc).unwrap_or(1)),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_merge(mut target: Vec<String>, repo: Option<String>, no_rebase: bool, allow_paths: &str, no_verdict: Option<String>, detach: (bool, Option<PathBuf>), cmd: &[String]) -> ExitCode {
    use cdamux_core::merge::{self, Opts, Paths};
    use cdamux_core::merge_background;
    let usage = || {
        eprintln!("merge-lock: need '<pr>' (or '<repo> <pr>') or -- CMD");
        ExitCode::from(merge::EXIT_USAGE)
    };
    let pr = if cmd.is_empty() { target.pop() } else { None };
    let dir = std::path::PathBuf::from(target.pop().or(repo).unwrap_or_else(|| ".".into()));
    if !cmd.is_empty() {
        return ExitCode::from(merge::run_locked(&dir, cmd));
    }
    let Some(pr) = pr.and_then(|p| p.trim_start_matches('#').parse::<u64>().ok()) else { return usage() };
    let paths = if allow_paths == "any" { Paths::Any } else { Paths::Foam };
    let no_verdict = no_verdict.map(|r| r.trim().to_string());
    if no_verdict.as_deref() == Some("") {
        eprintln!("merge-lock: --no-verdict needs a reason");
        return ExitCode::from(merge::EXIT_USAGE);
    }
    if no_verdict.is_some() && !cdamux_core::model_guard::caller_is_human_or_orchestrator() {
        eprintln!("merge-lock: PR #{pr} not merged: --no-verdict is refused to workers: ask your orchestrator");
        return ExitCode::from(merge::EXIT_REFUSED);
    }
    let (background, supervise) = detach;
    if background || supervise.is_some() {
        // The same merge, spelled out again for the blocking call the detached process runs.
        let mut flags = vec![format!("--allow-paths={allow_paths}")];
        flags.extend(no_rebase.then(|| "--no-rebase".to_string()));
        flags.extend(no_verdict.map(|r| format!("--no-verdict={r}")));
        let repo = merge::repo_root(&dir);
        return ExitCode::from(match supervise {
            Some(log) => merge_background::supervise(&repo, pr, &flags, &log),
            None => merge_background::start(&repo, pr, &flags),
        });
    }
    ExitCode::from(merge::run_merge(&dir, pr, Opts { paths, no_rebase, no_verdict }))
}

fn cmd_pr_watch(mut target: Vec<String>, repo: Option<String>, timeout: Option<f64>) -> ExitCode {
    use cdamux_core::pr_watch::{WatchEnv, Watcher};
    let Some(pr) = target.pop().and_then(|p| p.trim_start_matches('#').parse::<u64>().ok()) else {
        eprintln!("pr watch: need '<pr>' (or '<repo> <pr>')");
        return ExitCode::from(2);
    };
    let dir = cdamux_core::merge::repo_root(&std::path::PathBuf::from(target.pop().or(repo).unwrap_or_else(|| ".".into())));
    let mut env = WatchEnv::read(&dir);
    if let Some(t) = timeout.filter(|t| *t >= 0.0) {
        env.timeout = std::time::Duration::from_secs_f64(t);
    }
    let out = Watcher::new(&dir, pr, env).watch();
    if let cdamux_core::pr_watch::Outcome::Ci { mergeable: Some(m), .. } = &out {
        eprintln!("orch: PR #{pr} mergeable={m}");
    }
    println!("{}", out.word());
    ExitCode::from(u8::from(!out.is_done()))
}

#[derive(Subcommand)]
enum PrCommands {
    /// Watch a PR: CI to a verdict, then mergeable; ends early when it is merged or closed.
    #[command(
        after_help = "Prints one word: green (CI green, PR OPEN and MERGEABLE), red, none, timeout, merged \
(by the maintainer, done) or closed. Env: ORCH_CI_TIMEOUT (1800 s), ORCH_CI_POLL (5 s), \
ORCH_CI_NO_CHECKS_GRACE (60 s), ORCH_MERGEABLE_WAIT (60 s), ORCH_ALLOW_NO_CHECKS=1 or `orch: allow-no-checks` \
in AGENTS.md (`none` is green only then). Every transition is a `pr` event with an idempotency key.\n\
Exit: 0 green and mergeable, or merged; 1 otherwise; 2 usage."
    )]
    Watch {
        /// `<pr>`, or `<repo> <pr>` (repo: default `--repo`, else the current directory).
        #[arg(num_args = 0..=2)]
        target: Vec<String>,
        /// Repository (default: current directory).
        #[arg(long)]
        repo: Option<String>,
        /// Bound of the CI watch in seconds (default ORCH_CI_TIMEOUT; 0 = one look).
        #[arg(long)]
        timeout: Option<f64>,
    },
}

#[derive(Subcommand)]
enum WorktreeCommands {
    /// List linked worktrees (`git worktree list`).
    List {
        /// Repository path (default: current directory).
        #[arg(long)]
        path: Option<String>,
    },
    /// Drop the records of worktrees whose folder is gone (`git worktree prune`). Host only:
    /// refused in a sandbox, and to a worker or run agent.
    Prune {
        /// Repository path (default: current directory).
        #[arg(long)]
        path: Option<String>,
        /// Only list what would be dropped.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum NotesCommands {
    /// List note paths for configured projects (and tmux session cwds).
    List,
    /// Print a note (plain or rendered markdown).
    Show {
        #[arg(long, conflicts_with = "session")]
        path: Option<String>,
        #[arg(long, conflicts_with = "path")]
        session: Option<String>,
        /// Render markdown in the terminal (pulldown-cmark).
        #[arg(long)]
        render: bool,
    },
    /// Open note in $EDITOR (or config notes.editor).
    Edit {
        #[arg(long, conflicts_with = "session")]
        path: Option<String>,
        #[arg(long, conflicts_with = "path")]
        session: Option<String>,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum GroupByArg {
    Project,
    Cwd,
    Agent,
    GroupPath,
    None,
}

impl From<GroupByArg> for GroupBy {
    fn from(v: GroupByArg) -> Self {
        match v {
            GroupByArg::Project => GroupBy::Project,
            GroupByArg::Cwd => GroupBy::Cwd,
            GroupByArg::Agent => GroupBy::Agent,
            GroupByArg::GroupPath => GroupBy::GroupPath,
            GroupByArg::None => GroupBy::None,
        }
    }
}

/// Inside a cdamux worker sandbox (`CDAMUX_BROKER` set; `$CDAMUX_HOME` is read-only there):
/// `cdamux msg …` and `cdamux worker push|fetch|pr-create|gh-read|note …` run through the supervisor's
/// broker, as the worker (ADR-019 amendment 2026-12-08 (c)). `None`: run here.
fn forward_to_broker() -> Option<ExitCode> {
    let sock = std::env::var_os("CDAMUX_BROKER").filter(|s| !s.is_empty())?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (op, rest) = match args.first().map(String::as_str) {
        Some("msg") => ("msg", args[1..].to_vec()),
        Some("worker") if matches!(args.get(1).map(String::as_str), Some("push" | "fetch" | "pr-create" | "gh-read" | "note")) => {
            ("worker", args[1..].to_vec())
        }
        _ => return None,
    };
    let req = cdamux_core::sandbox_broker::BrokerRequest {
        op: op.into(),
        args: rest,
        cwd: std::env::current_dir().ok().map(|c| c.to_string_lossy().into_owned()),
        stdin: None,
    };
    Some(relay_broker(&std::path::PathBuf::from(sock), &req))
}

/// Send `req` to the broker at `sock`, print its output, exit with its code.
fn relay_broker(sock: &std::path::Path, req: &cdamux_core::sandbox_broker::BrokerRequest) -> ExitCode {
    match cdamux_core::sandbox_broker::broker_call(sock, req) {
        Ok(r) => {
            print!("{}", r.stdout);
            eprint!("{}", r.stderr);
            ExitCode::from(u8::try_from(r.code).unwrap_or(1))
        }
        Err(e) => {
            eprintln!("cdamux broker unreachable ({}): {e}", sock.display());
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    if let Some(code) = forward_to_broker() {
        return code;
    }
    let cli = Cli::parse();
    cdamux_core::enable_background_waker();

    if cli.pick {
        return cmd_pick();
    }

    match cli.command {
        // Outside tmux: enter the home session (starts the server).
        None if std::env::var_os("TMUX").is_none() => enter_home_session(),
        None => tui::run_dashboard(),
        Some(Commands::Doctor) => cmd_doctor(),
        Some(Commands::Config { command: ConfigCommands::Check { allow, project } }) => {
            cmd_config_check(&allow, project.as_deref())
        }
        Some(Commands::List { json, group_by }) => cmd_list(json, group_by.into()),
        Some(Commands::Projects) => cmd_projects(),
        Some(Commands::Board { command }) => cmd_board(command),
        Some(Commands::Attach { session }) => cmd_attach(&session),
        Some(Commands::Rename { old, new, json }) => cmd_rename(&old, &new, json),
        Some(Commands::Spawn {
            agent,
            path,
            interactive: _,
            account,
            json,
        }) if json => cmd_spawn_json(agent, path, account.as_deref()),
        Some(Commands::Spawn {
            agent,
            path,
            interactive,
            account,
            json: _,
        }) => cmd_spawn(agent, path, interactive, account.as_deref()),
        Some(Commands::Restore { name, all, last_orch }) => cmd_restore(name, all, last_orch),
        Some(Commands::Restart { name, all, force, fresh, handoff }) => {
            cmd_restart(name, all, force, fresh, handoff.as_deref())
        }
        Some(Commands::Send {
            session,
            message,
            enter,
            keys,
            pane,
            json,
        }) => cmd_send(&session, &message, enter, &keys, pane.as_deref(), json),
        Some(Commands::Review {
            session,
            path,
            instruction,
        }) => cmd_review(&session, path, &instruction),
        Some(Commands::Nav { client, in_session }) => nav::cmd_nav(client, in_session),
        Some(Commands::Sidebar {
            left,
            right: _,
            width,
            client,
            in_pane,
        }) => sidebar::cmd_sidebar(
            if left { SidebarSide::Left } else { SidebarSide::Right },
            width,
            client,
            in_pane,
        ),
        Some(Commands::Notes { command }) => match command {
            NotesCommands::List => cmd_notes_list(),
            NotesCommands::Show {
                path,
                session,
                render,
            } => cmd_notes_show(path, session, render),
            NotesCommands::Edit { path, session } => cmd_notes_edit(path, session),
        },
        Some(Commands::Worktree { command }) => match command {
            WorktreeCommands::List { path } => cmd_worktree_list(path),
            WorktreeCommands::Prune { path, dry_run } => worktree_prune_cmd::run(path, dry_run),
        },
        Some(Commands::Tier { command }) => match command {
            TierCommands::Resolve {
                command,
                role,
                tier,
                tier_worker,
                tier_reviewer,
                tier_verifier,
                tier_integrator,
                tier_pr_fix,
                tier_planner,
                tier_research,
            } => {
                let role_flag = match role.as_str() {
                    "worker" => tier_worker,
                    "reviewer" => tier_reviewer,
                    "verifier" => tier_verifier,
                    "integrator" => tier_integrator,
                    "pr-fix" => tier_pr_fix,
                    "planner" => tier_planner,
                    "research" => tier_research,
                    _ => None,
                };
                match cdamux_core::agent_tier(&command, &role, tier.as_deref(), role_flag.as_deref()) {
                    Ok((t, flags)) => {
                        println!("{t}\t{flags}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("orch: {e}");
                        ExitCode::from(1)
                    }
                }
            }
            TierCommands::Decide { subject, failed, class } => {
                let caller = std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty());
                match cdamux_core::decide_tier(&subject, &failed, &class, caller.as_deref()) {
                    Ok(tier) => {
                        println!("{tier}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("tier decide: {e}");
                        ExitCode::from(1)
                    }
                }
            }
        },
        Some(Commands::Verify {
            command: Some(VerifyCommands::RetryPrompt { prompt, wt, log, verifier }),
            ..
        }) => match cdamux_core::verify::write_retry_prompt(
            std::path::Path::new(&prompt),
            std::path::Path::new(&wt),
            std::path::Path::new(&log),
            verifier,
        ) {
            Ok(dest) => {
                println!("{}", dest.display());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("verify: {e}");
                ExitCode::from(1)
            }
        },
        Some(Commands::Verify { command: None, level, repo, trust, print, log }) => {
            cmd_verify(repo, level, trust, print, log)
        }
        Some(Commands::Run { command: Some(RunCommands::GateBatch { repo, run_id, dry_run, prs, .. }), .. }) => {
            cmd_gate_batch(repo, run_id, dry_run, &prs)
        }
        Some(Commands::Run { command: Some(RunCommands::Drain { repo, job, max_parallel }), .. }) => {
            cmd_run_drain(repo, job, max_parallel)
        }
        Some(Commands::Run { command: None, repo, watch: true, once, agent, dry_run, max_parallel, .. }) => {
            cmd_run_watch(repo, agent, dry_run, once, max_parallel)
        }
        Some(Commands::Run { command: None, repo, mode: Some(m), agent, dry_run, prompt, prompt_file, max_iter, sandbox, pr, fail_fast, force_clean, .. }) if m == "headless" => {
            cmd_run_headless(repo, agent, dry_run, HeadlessOpts { prompt, prompt_file, max_iter, sandbox, pr, issue_only: fail_fast || force_clean })
        }
        Some(Commands::Run { command: Some(RunCommands::Cleanup { repo, apply, names, .. }), .. }) => cmd_run_cleanup(repo, apply, &names),
        Some(Commands::Run { command: None, repo, issue, mode, pr, agent, dry_run, queue, max_parallel, under_run, sandbox, fail_fast, force_clean, graph_plan, .. }) => {
            cmd_run(repo, issue, mode, pr, agent, dry_run, RunLock { queue, max_parallel, under_run }, RunOpts { sandbox, fail_fast, force_clean, graph_plan })
        }
        Some(Commands::Merge { target, repo, no_rebase, allow_paths, no_verdict, background, supervise, cmd }) => {
            cmd_merge(target, repo, no_rebase, &allow_paths, no_verdict, (background, supervise), &cmd)
        }
        Some(Commands::Pr { command: PrCommands::Watch { target, repo, timeout } }) => {
            cmd_pr_watch(target, repo, timeout)
        }
        Some(Commands::Account { command }) => match command {
            AccountCommands::Add { label, dir } => cmd_account_add(&label, &dir),
            AccountCommands::List => cmd_account_list(),
        },
        Some(Commands::State { command }) => match command {
            StateCommands::Set { kind, id, json } => cmd_state_set(&kind, &id, &json),
            StateCommands::Get { kind, id } => cmd_state_get(&kind, &id),
            StateCommands::Append { kind, id, json, sticky } => {
                cmd_state_append(&kind, &id, &json, sticky)
            }
            StateCommands::MigrateHome { apply } => cmd_state_migrate_home(apply),
            StateCommands::Tick => {
                cdamux_core::tick_long_blocked();
                ExitCode::SUCCESS
            }
            StateCommands::Watch => match cdamux_core::run_liveness_watch() {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("state watch: {e}");
                    ExitCode::from(1)
                }
            },
            StateCommands::Gc {
                retention_days,
                unrestorable,
                sweep_orphans,
                dry_run,
            } => cmd_state_gc(retention_days, unrestorable, sweep_orphans, dry_run),
            StateCommands::PurgeFixtures { yes, plan } => {
                cmd_state_purge_fixtures(yes, plan.as_deref())
            }
        },
        Some(Commands::Link { target, pr, issue, clear }) => cmd_link(&target, pr, issue, clear),
        Some(Commands::Say { target, from, json, text }) => cmd_say(&target, &from, json, &text),
        Some(Commands::Msg { command }) => match command {
            MsgCommands::Send {
                to,
                kind,
                r#ref,
                from,
                elevate,
                text,
            } => cmd_msg_send(&to, &kind, r#ref.as_deref(), from.as_deref(), &elevate, &text),
            MsgCommands::Answer { ask_id, from, json, outcome, exit_code, text } => {
                cmd_msg_answer(&ask_id, &from, json, outcome.as_deref(), exit_code, &text)
            }
            MsgCommands::Escalated { ask_id } => cmd_msg_escalated(&ask_id),
            MsgCommands::Drain { agent, retry } => {
                // Fail-open hook path: nothing to report, never a failing exit.
                if retry {
                    let _ = cdamux_core::run_drain_retry(&agent);
                } else {
                    let _ = cdamux_core::say_drain(&agent);
                }
                ExitCode::SUCCESS
            }
            MsgCommands::Wake { agent } => {
                match cdamux_core::run_waker(&agent, cdamux_core::wake_quiet_secs()) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(e) => {
                        eprintln!("msg wake: {e}");
                        msg_exit(&e)
                    }
                }
            }
            MsgCommands::Read { agent, ack, digest, max_bytes } => {
                cmd_msg_read(agent.as_deref(), ack, digest, max_bytes)
            }
            MsgCommands::Due { agent } => {
                let id = match resolve_self_agent_id(agent.as_deref()) {
                    Ok(id) => id,
                    Err(c) => return c,
                };
                match cdamux_core::inbox_due_in(&id) {
                    Ok(secs) => {
                        println!("{secs}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("msg due: {e}");
                        msg_exit(&e)
                    }
                }
            }
        },
        Some(Commands::Cost(a)) => cmd_cost(&a),
        Some(Commands::Measures(a)) => measures_cmd::run(&a),
        Some(Commands::Digest { agent }) => {
            let id = match resolve_self_agent_id(agent.as_deref()) {
                Ok(id) => id,
                Err(c) => return c,
            };
            match cdamux_core::digest(&id) {
                Ok(text) => {
                    println!("{text}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("digest: {e}");
                    msg_exit(&e)
                }
            }
        }
        Some(Commands::Adapter { command: AdapterCommands::Ingest { client, agent, task } }) => {
            cmd_adapter_ingest(&client, &agent, task.as_deref())
        }
        Some(Commands::Acp { command: AcpCommands::Run { prompt_file, session, agent, task, argv } }) => {
            let cwd = std::env::current_dir().unwrap_or_default();
            let agent = agent.or_else(|| std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty()));
            // Permission requests are answered inside the worktree only (the sandbox is the boundary).
            let cfg = cdamux_core::acp::AcpConfig { write_set: vec![cwd.clone()], cwd, agent, task };
            ExitCode::from(cdamux_core::acp_run::run(&cdamux_core::acp_run::RunOpts { argv, prompt_file, session, cfg }) as u8)
        }
        Some(Commands::Task { command }) => cmd_task(command),
        Some(Commands::Proj { command }) => cmd_proj(command),
        Some(Commands::Log {
            command: LogCommands::Append { kind, data, idem, task, run, repo, cause, client, agent },
        }) => cmd_log_append(kind, data, idem, [task, run, repo, cause], client, agent),
        Some(Commands::Events {
            command: Some(EventsCommands::Reply { agent }),
            ..
        }) => cmd_events_reply(&agent),
        Some(Commands::Events {
            command: Some(EventsCommands::Usage { agent }),
            ..
        }) => cmd_events_usage(&agent),
        Some(Commands::Events {
            command: None,
            follow,
            since,
            agent,
            orchestrators,
            archived,
            json,
            v1,
        }) => {
            if let (true, Some(id)) = (archived, &agent) {
                if !cdamux_core::archived_agents().iter().any(|(a, _)| a == id) {
                    eprintln!("events: agent {id} is not archived");
                    return ExitCode::from(1);
                }
            }
            cmd_events(follow, &since, cdamux_core::EventFilter { agent, orchestrators }, json, v1)
        }
        Some(Commands::Archive { command: ArchiveCommands::Ls { json } }) => {
            let rows = cdamux_core::archived_agents();
            if json {
                let docs: Vec<&serde_json::Value> = rows.iter().map(|(_, v)| v).collect();
                println!("{}", serde_json::Value::from_iter(docs.into_iter().cloned()));
            } else {
                for (id, v) in &rows {
                    let f = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("-");
                    println!("{id}\t{}\t{}\t{}", f("status"), f("name"), f("cwd"));
                }
            }
            ExitCode::SUCCESS
        }
        Some(Commands::Worker { command }) => match command {
            WorkerCommands::Spawn {
                name,
                agent,
                prompt_file,
                here,
                repo,
                web,
                guard,
                account,
                from_wip,
                planner,
                launch,
            } => cmd_worker_spawn(
                &name,
                agent.as_deref(),
                prompt_file.as_deref(),
                here,
                repo.as_deref(),
                (web, from_wip, planner),
                guard,
                account.as_deref(),
                launch.launch(),
            ),
            WorkerCommands::Trust { path, repo } => cmd_worker_trust(&repo, &path),
            WorkerCommands::Ls { all } => cmd_worker_ls(all),
            WorkerCommands::Reap { dry_run } => cmd_worker_reap(dry_run),
            WorkerCommands::Clean { id: Some(id), worktree: true, json, .. } => {
                cmd_worker_clean_worktree(&id, json)
            }
            WorkerCommands::Clean { dry_run, root, .. } => cmd_worker_clean(dry_run, root),
            WorkerCommands::Peek { name, lines } => cmd_worker_peek(&name, lines),
            WorkerCommands::Kill { name, subtree, orchestrator, force, archive } => {
                cmd_worker_kill(&name, subtree, orchestrator, force, archive)
            }
            WorkerCommands::Push { force_with_lease } => {
                cmd_worker_git(|r| cdamux_core::worker_git::worker_push(r, force_with_lease))
            }
            WorkerCommands::Fetch => cmd_worker_git(cdamux_core::worker_git::worker_fetch),
            WorkerCommands::GhRead { args } => cmd_worker_gh_read(&args),
            WorkerCommands::Note { args } => cmd_worker_note(&args),
            WorkerCommands::SandboxRun { host, argv } => {
                let id = std::env::var("CDAMUX_AGENT_ID").unwrap_or_default();
                match cdamux_core::worker_sandbox::sandbox_run(&host, id.trim(), &argv) {
                    Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
                    Err(e) => {
                        eprintln!("worker sandbox-run: {e}");
                        ExitCode::from(1)
                    }
                }
            }
            WorkerCommands::SandboxFwd { fwd, argv } => match cdamux_core::sandbox_fwd::run_forwarder(&fwd, &argv) {
                Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
                Err(e) => {
                    eprintln!("worker sandbox-fwd: {e}");
                    ExitCode::from(1)
                }
            },
            WorkerCommands::BrokerHook { script } => {
                let Some(sock) = std::env::var_os("CDAMUX_BROKER").filter(|s| !s.is_empty()) else {
                    eprintln!("worker broker-hook: no CDAMUX_BROKER");
                    return ExitCode::from(1);
                };
                let mut stdin = String::new();
                let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut stdin);
                let req = cdamux_core::sandbox_broker::BrokerRequest {
                    op: "hook".into(),
                    args: vec![script],
                    cwd: None,
                    stdin: Some(stdin),
                };
                relay_broker(&std::path::PathBuf::from(sock), &req)
            }
            WorkerCommands::PrCreate { title, body_file, base, draft } => cmd_worker_git(|r| {
                cdamux_core::worker_git::worker_pr_create(r, &title, &body_file, base.as_deref(), draft)
            }),
        },
        Some(Commands::Orch { command }) => match command {
            OrchCommands::New {
                agent,
                path,
                global,
                child,
                launch,
            } => cmd_orch_new(agent.as_deref(), path.as_deref(), global, child, launch.launch()),
            OrchCommands::Ls { json } => cmd_orch_ls(json),
        },
        Some(Commands::Capture {
            session,
            lines,
            json,
            any,
        }) => cmd_capture(&session, lines, json, any),
    }
}

fn cmd_orch_ls(json: bool) -> ExitCode {
    let entries = cdamux_core::list_orchestrators();
    if json {
        #[derive(serde::Serialize)]
        struct OrchLsJson<'a> {
            v: u8,
            orchestrators: &'a [cdamux_core::OrchEntry],
        }
        let out = OrchLsJson { v: 1, orchestrators: &entries };
        println!("{}", serde_json::to_string(&out).unwrap());
        return ExitCode::SUCCESS;
    }
    if entries.is_empty() {
        println!("(no orchestrators)");
        return ExitCode::SUCCESS;
    }
    for e in &entries {
        let live = if e.live { "live" } else { "stale" };
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            e.id,
            if e.host.is_empty() { "-" } else { &e.host },
            e.scope,
            live,
            e.status.as_deref().unwrap_or("-"),
            e.repo.as_deref().unwrap_or("-"),
            e.parent.as_deref().unwrap_or("-"),
        );
    }
    ExitCode::SUCCESS
}

fn cmd_capture(session: &str, lines: u16, json: bool, any: bool) -> ExitCode {
    match cdamux_core::capture_session(session, lines, any) {
        Ok(cap) if json => {
            println!("{}", serde_json::to_string(&cap).unwrap());
            ExitCode::SUCCESS
        }
        Ok(cap) => {
            print!("{}", cap.text);
            ExitCode::SUCCESS
        }
        Err(e @ cdamux_core::CaptureError::Unknown(_)) => {
            eprintln!("capture: {e}");
            ExitCode::from(2)
        }
        Err(e) => {
            eprintln!("capture: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_orch_new(
    agent: Option<&str>,
    path: Option<&str>,
    global: bool,
    child: bool,
    launch: Option<cdamux_core::Launch<'_>>,
) -> ExitCode {
    if global && path.is_some() {
        eprintln!("orch new: --path is incompatible with --global");
        return ExitCode::from(1);
    }
    if global && child {
        eprintln!("orch new: --child is incompatible with --global");
        return ExitCode::from(1);
    }
    if child && path.is_none() {
        eprintln!("orch new: --child requires --path <path|project>");
        return ExitCode::from(1);
    }
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("orch new: {e}");
            return ExitCode::from(1);
        }
    };
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let path_buf: PathBuf = if child {
        let raw = path.expect("checked above");
        match cdamux_core::resolve_spawn_repo(&cfg.projects, raw) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("orch new: {e}");
                return ExitCode::from(1);
            }
        }
    } else if let Some(raw) = path {
        let candidate = Path::new(raw);
        if candidate.is_dir() {
            candidate.to_path_buf()
        } else {
            cdamux_core::resolve_spawn_repo(&cfg.projects, raw)
                .unwrap_or_else(|_| candidate.to_path_buf())
        }
    } else {
        cwd
    };
    let parent_id = if child {
        match resolve_caller_agent_id("orch new") {
            Ok(id) => Some(id),
            Err(c) => return c,
        }
    } else {
        None
    };
    orch_new_gc(cfg.state.retention_days);
    let req = OrchNewRequest {
        path: &path_buf,
        agent,
        agents: &cfg.agents,
        switch_to_session: std::env::var_os("TMUX").is_some(),
        global,
        parent_agent_id: parent_id.as_deref(),
        launch,
    };
    match spawn_orchestrator(req) {
        Ok(r) => {
            let verb = if r.reused { "reusing" } else { "spawned" };
            println!(
                "{verb} orchestrator id={} host={} run={} client={} skill={} path={} home={}{}",
                r.agent_id,
                r.host,
                r.run,
                r.client,
                ORCHESTRATOR_SKILL,
                r.path.display(),
                home_display(),
                if r.reused {
                    String::new()
                } else {
                    r.outcome.note()
                }
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("orch new: {e}");
            ExitCode::from(1)
        }
    }
}

/// Q18: `state gc` (configured retention, default 14 days) before each `orch new`, so
/// state stops growing unattended. Best effort: a failure never blocks the spawn, and
/// an unreachable tmux server skips it (fail closed, M2).
fn orch_new_gc(retention_days: u32) {
    let Some(live) = cdamux_core::list_tmux_sessions_strict()
        .map(|v| v.into_iter().map(|s| s.name).collect::<std::collections::HashSet<_>>())
    else {
        return;
    };
    match run_gc(retention_days, std::time::SystemTime::now(), &|h| live.contains(h)) {
        Ok(r) if r.archived_agents.len() + r.archived_runs.len() + r.archived_inboxes.len() > 0 => {
            println!(
                "orch new: state gc archived {} agent(s), {} run(s), {} inbox file(s)",
                r.archived_agents.len(),
                r.archived_runs.len(),
                r.archived_inboxes.len()
            );
        }
        Ok(_) => {}
        Err(e) => eprintln!("orch new: state gc: {e}"),
    }
}

/// The state home every spawned pane inherits (#391), as printed by spawn commands.
/// Without an explicit `CDAMUX_HOME` nothing is propagated: say so, loudly.
fn home_display() -> String {
    match cdamux_core::explicit_cdamux_home() {
        Some(h) => h.display().to_string(),
        None => {
            eprintln!("warning: CDAMUX_HOME is unset; panes resolve their own home (export it, #391)");
            let fallback = cdamux_core::cdamux_home()
                .map_or_else(|| "-".into(), |h| h.display().to_string());
            format!("{fallback} (fallback, not propagated)")
        }
    }
}

fn resolve_caller_agent_id(cmd: &str) -> Result<String, ExitCode> {
    match std::env::var("CDAMUX_AGENT_ID") {
        Ok(id) if !id.trim().is_empty() => Ok(id.trim().to_string()),
        _ => {
            eprintln!("{cmd}: must run inside an orchestrator (set CDAMUX_AGENT_ID)");
            Err(ExitCode::from(2))
        }
    }
}

fn cmd_worker_spawn(
    name: &str,
    agent: Option<&str>,
    prompt_file: Option<&std::path::Path>,
    here: bool,
    repo: Option<&str>,
    (web, from_wip, planner): (bool, bool, bool),
    guard: Option<cdamux_core::boundary::Guard>,
    account: Option<&str>,
    launch: Option<cdamux_core::Launch<'_>>,
) -> ExitCode {
    let caller_id = match resolve_caller_agent_id("worker") {
        Ok(id) => id,
        Err(c) => return c,
    };
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("worker spawn: {e}");
            return ExitCode::from(1);
        }
    };
    let resolved_repo = match repo {
        Some(v) => match resolve_spawn_repo(&cfg.projects, v) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("worker spawn: {e}");
                return ExitCode::from(1);
            }
        },
        None => None,
    };
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let client = cdamux_core::worker_client(&caller_id, agent, &cfg.agents);
    let guard = guard.unwrap_or_else(|| cdamux_core::default_guard(cfg.worker.guard, &client));
    let req = WorkerSpawnRequest {
        name,
        caller_id: &caller_id,
        agent,
        prompt_file,
        here,
        repo: resolved_repo.as_deref(),
        worktree_root: cfg.worktrees.root.as_deref(),
        agents: &cfg.agents,
        cwd: &cwd,
        max_workers: cfg.orchestrator.max_workers,
        min_free_gib: cfg.worktrees.min_free_gib,
        launch,
        web,
        guard,
        planner,
        account,
        from_wip,
    };
    match spawn_worker(req) {
        Ok(r) => {
            kick_background_clean();
            // A client without status hooks gives no other tick (slice 1.6).
            cdamux_core::kick_watch();
            let base = r
                .base
                .as_ref()
                .map(|b| format!(" base={}@{}", b.rev, b.commit))
                .unwrap_or_default();
            println!(
                "spawned worker '{}' id={} host={} run={} path={}{base}{} home={}{}",
                r.name,
                r.agent_id,
                r.host,
                r.run,
                r.path.display(),
                if web { " web=on" } else { "" },
                home_display(),
                r.outcome.note()
            );
            if let Some(a) = &r.account {
                println!("account: worker '{}' runs on account '{a}'", r.name);
            }
            if let Some(w) = r.base.and_then(|b| b.warning) {
                println!("warning: {w}");
            }
            if let Some(w) = &r.wip {
                println!("wip: {} file(s) from {} in {}", w.files, w.checkout.display(), w.patch.display());
                println!("wip cleanup, once the worker has applied it (a stash, nothing is lost):");
                println!("{}", w.cleanup_line(&r.name));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("worker spawn: {e}");
            let args: Vec<String> = std::env::args().skip(1).collect();
            match e {
                WorkerError::HereOnBranch(_) => eprintln!("run: {}", without_here(&args, false)),
                WorkerError::DirtyHere(_) => {
                    eprintln!("run, without the uncommitted changes: {}", without_here(&args, false));
                    if client == "claude" {
                        eprintln!("to hand them over (--guard=text needs the maintainer's word; they must apply on origin's default branch): {}", without_here(&args, true));
                    }
                }
                _ => {}
            }
            ExitCode::from(1)
        }
    }
}

/// The `cdamux` line that was typed (`args`), without `--here`; `from_wip` swaps in
/// `--from-wip --guard=text`.
fn without_here(args: &[String], from_wip: bool) -> String {
    let mut line = vec!["cdamux".to_string()];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--here" {
            continue;
        }
        if from_wip && (a == "--guard" || a.starts_with("--guard=")) {
            if a == "--guard" {
                it.next();
            }
            continue;
        }
        line.push(cdamux_core::shell_single_quote(a));
    }
    if from_wip {
        line.push("--from-wip --guard=text".into());
    }
    line.join(" ")
}

/// Background `worker clean` after a spawn; its exclusive lock makes a second one a no-op.
fn kick_background_clean() {
    use std::os::unix::process::CommandExt;
    let Some(dir) = cdamux_core::cdamux_state_dir("logs") else {
        return;
    };
    let log = dir.join("worker-clean.log");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let (Ok(exe), Ok(out)) = (
        std::env::current_exe(),
        std::fs::OpenOptions::new().create(true).append(true).open(&log),
    ) else {
        return;
    };
    let Ok(err) = out.try_clone() else {
        return;
    };
    // Own process group: the caller's shell may kill its group when the command returns.
    let _ = std::process::Command::new(exe)
        .args(["worker", "clean"])
        .stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(err)
        .process_group(0)
        .spawn();
}

fn cmd_worker_trust(repo: &std::path::Path, worktree: &std::path::Path) -> ExitCode {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("worker trust: {e}");
            return ExitCode::from(1);
        }
    };
    let env = cdamux_core::trust::TrustEnv {
        claude_config: cdamux_core::trust::claude_config_file(None),
        worktree_roots: cfg
            .worktrees
            .root
            .into_iter()
            .chain(cdamux_core::cdamux_state_dir("worktrees"))
            .collect(),
        path: std::env::var_os("PATH"),
    };
    match cdamux_core::trust::check(repo, worktree, &env) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::from(1)
        }
    }
}

fn cmd_worker_clean(dry_run: bool, roots: Vec<PathBuf>) -> ExitCode {
    use cdamux_core::collect::{self, CollectMode};
    // One pass at a time (background kicks, runs, manual): concurrent removals race.
    let lock = cdamux_core::cdamux_state_dir("logs").and_then(|d| {
        std::fs::create_dir_all(&d).ok()?;
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(d.join("worker-clean.lock"))
            .ok()
    });
    if let Some(f) = &lock {
        if f.try_lock().is_err() {
            println!("worker clean: another pass is running; skipped");
            return ExitCode::SUCCESS;
        }
    }
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("worker clean: {e}");
            return ExitCode::from(1);
        }
    };
    let roots = if roots.is_empty() {
        match cfg
            .worktrees
            .root
            .clone()
            .or_else(|| cdamux_core::cdamux_state_dir("worktrees"))
        {
            Some(r) => vec![r],
            None => {
                eprintln!("worker clean: worktree root unset ([worktrees].root or $CDAMUX_HOME/worktrees)");
                return ExitCode::from(1);
            }
        }
    } else {
        roots
    };
    // A sandbox sees a partial disk, and no worker or `cdamux run` agent collects the others.
    if !cdamux_core::model_guard::caller_is_human_or_orchestrator() {
        eprintln!("worker clean: run by a worker or agent; it runs on the host only, from a shell or an orchestrator");
        return ExitCode::from(1);
    }
    let mode = cfg.worktrees.collect;
    if mode == CollectMode::Off && !dry_run {
        println!("worker clean: off ([worktrees].collect); nothing removed");
        return ExitCode::SUCCESS;
    }
    let mut dry_run = dry_run || mode == CollectMode::DryRun;
    if !dry_run {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let end = cdamux_core::cdamux_state_dir("logs").and_then(|d| collect::dry_run_until(&d, now));
        if let Some(end) = end {
            println!(
                "worker clean: first-week dry run, nothing is removed for {} more day(s) ([worktrees].collect = \"off\" turns it off)",
                (end - now).div_ceil(86_400)
            );
            dry_run = true;
        }
    }
    let spawn_root = cfg
        .worktrees
        .root
        .clone()
        .or_else(|| cdamux_core::cdamux_state_dir("worktrees"));
    let snapshot = collect::Snapshot::read();
    if snapshot.sessions.is_none() {
        eprintln!("worker clean: cannot list tmux sessions; keeping every worktree");
    }
    let facts = snapshot.facts(spawn_root.as_deref());
    let verb = if dry_run { "would free" } else { "freed" };
    let (mut total, mut count, mut failed) = (0u64, 0usize, false);
    // Temp folders first: the facts are fresh, and a removed worktree can no longer be traced
    // back to its session.
    let temps = cdamux_core::cdamux_home()
        .map_or_else(Vec::new, |home| collect::sweep_temp(&home, &facts, dry_run, &collect::Snapshot::read));
    for t in &temps {
        if let Some(e) = &t.error {
            eprintln!("worker clean: {}: {e}", t.dir.display());
            failed = true;
            continue;
        }
        println!("{verb} {}\t{}\t(temp folder of an ended session)", cdamux_core::format_bytes(t.bytes), t.dir.display());
        total += t.bytes;
    }
    let items = cdamux_core::clean_worktrees(
        &roots,
        &cfg.worktrees.disposable,
        dry_run,
        &facts,
        &cdamux_core::gh_pr_state,
        &collect::Snapshot::read,
    );
    for it in &items {
        let size = cdamux_core::format_bytes(it.bytes());
        match it.verdict {
            cdamux_core::Verdict::Clean(why) => {
                let mut what = if it.whole.is_some() {
                    "whole worktree, branch kept".to_string()
                } else {
                    let dirs: Vec<String> = it
                        .dirs
                        .iter()
                        .map(|(d, _)| d.strip_prefix(&it.worktree).unwrap_or(d).display().to_string())
                        .collect();
                    dirs.join(", ")
                };
                if let Some(stays) = &it.stays {
                    what.push_str(&format!("; worktree stays: {stays}"));
                }
                println!("{verb} {size}\t{}\t({why}: {what})", it.worktree.display());
                total += it.bytes();
                count += 1;
            }
            cdamux_core::Verdict::Keep(why) => {
                let stays = it.stays.as_ref().map(|s| format!(": {s}")).unwrap_or_default();
                println!("keep {size}\t{}\t({why}{stays})", it.worktree.display());
            }
        }
        for e in &it.errors {
            eprintln!("worker clean: {e}");
            failed = true;
        }
    }
    println!(
        "worker clean: {verb} {} in {count} worktree(s) and {} temp folder(s){}",
        cdamux_core::format_bytes(total),
        temps.iter().filter(|t| t.error.is_none()).count(),
        if dry_run { " (dry-run)" } else { "" }
    );
    // Private Nix caches of workers that are gone (#1036); unreadable tmux keeps them all.
    if let (Some(sessions), Some(sandboxes)) = (&snapshot.sessions, cdamux_core::cdamux_state_dir("sandbox")) {
        let live: Vec<String> = sessions.iter().map(|(name, _)| name.clone()).collect();
        for c in cdamux_core::nix_cache::sweep(&sandboxes, &live, dry_run) {
            if let Some(e) = &c.error {
                eprintln!("worker clean: {}: {e}", c.dir.display());
                failed = true;
                continue;
            }
            println!("{verb} {}\t{}\t(Nix cache of a gone worker)", cdamux_core::format_bytes(c.bytes), c.dir.display());
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn cmd_worker_ls(all: bool) -> ExitCode {
    let caller_id = match resolve_caller_agent_id("worker") {
        Ok(id) => id,
        Err(c) => return c,
    };
    match list_workers(&caller_id) {
        Ok(rows) => {
            // A killed record has no host left: it would print as a blank row.
            for r in rows.iter().filter(|r| !r.host.is_empty() && (all || r.live())) {
                println!("{}", worker_ls_line(r));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("worker ls: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_worker_reap(dry_run: bool) -> ExitCode {
    let caller_id = match resolve_caller_agent_id("worker") {
        Ok(id) => id,
        Err(c) => return c,
    };
    let items = match cdamux_core::reap_workers(&caller_id, dry_run, &cdamux_core::gh_pr_state) {
        Ok(items) => items,
        Err(e) => {
            eprintln!("worker reap: {e}");
            return ExitCode::from(1);
        }
    };
    let (mut killed, mut failed) = (0usize, false);
    for it in &items {
        match (&it.verdict, &it.error) {
            (cdamux_core::Verdict::Keep(why), _) => match &it.detail {
                Some(d) => println!("keep {} ({why}: {d})", it.row.host),
                None => println!("keep {} ({why})", it.row.host),
            },
            (cdamux_core::Verdict::Clean(_), Some(e)) => {
                eprintln!("worker reap: {}: {e}", it.row.host);
                failed = true;
            }
            (cdamux_core::Verdict::Clean(why), None) => {
                let verb = if dry_run { "would kill" } else { "killed" };
                println!("{verb} {} {} ({why})", it.row.id, it.row.host);
                killed += 1;
            }
        }
    }
    println!(
        "worker reap: {} {killed} of {} worker(s){}",
        if dry_run { "would kill" } else { "killed" },
        items.len(),
        if dry_run { " (dry-run)" } else { "" }
    );
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// `worker clean <id> --worktree`: remove the agent's worktree only when nothing is lost.
fn cmd_worker_clean_worktree(id: &str, json: bool) -> ExitCode {
    let refuse = |why: String| {
        if json {
            println!("{}", serde_json::json!({ "id": id, "removed": false, "reason": why }));
        }
        eprintln!("worker clean: {id}: {why}");
        ExitCode::from(1)
    };
    let Some(rec) = cdamux_core::agent_record_any(id) else {
        return refuse("agent not found".into());
    };
    // Inside an agent only its own workers, as `worker kill`.
    if let Some(caller) = std::env::var("CDAMUX_AGENT_ID").ok().filter(|s| !s.trim().is_empty()) {
        let field = |k: &str| rec.get(k).and_then(|p| p.as_str());
        if field("role") != Some("worker") || field("parent") != Some(caller.trim()) {
            return refuse("not one of your workers".into());
        }
    }
    let Some(cwd) = rec.get("cwd").and_then(|c| c.as_str()).filter(|c| !c.is_empty()) else {
        return refuse("no worktree recorded".into());
    };
    let sessions: Option<Vec<(String, PathBuf)>> = cdamux_core::list_tmux_sessions_or_none_running()
        .map(|v| v.into_iter().map(|s| (s.name, PathBuf::from(s.path))).collect());
    match cdamux_core::remove_worktree(std::path::Path::new(cwd), sessions.as_deref()) {
        Ok(done) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "id": id, "removed": true,
                        "worktree": done.worktree, "branch": done.branch,
                    })
                );
            } else {
                println!("removed {}", done.worktree.display());
            }
            ExitCode::SUCCESS
        }
        Err(why) => refuse(why),
    }
}

fn cmd_worker_kill(name: &str, subtree: bool, orchestrator: bool, force: bool, archive: bool) -> ExitCode {
    let caller = std::env::var("CDAMUX_AGENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty());
    match cdamux_core::kill_worker(caller.as_deref().map(str::trim), name, subtree, orchestrator, force) {
        Ok(killed) => {
            for k in &killed {
                println!(
                    "killed {} {} (finalized {} agent(s), {} run(s))",
                    k.id,
                    if k.host.is_empty() { "-" } else { &k.host },
                    k.report.agents.len(),
                    k.report.runs.len()
                );
            }
            if archive {
                for k in &killed {
                    match cdamux_core::archive_agent(&k.id) {
                        Ok(()) => println!("archived {}", k.id),
                        Err(e) => {
                            eprintln!("worker kill: archive {}: {e}", k.id);
                            return ExitCode::from(1);
                        }
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("worker kill: {e}");
            ExitCode::from(1)
        }
    }
}

/// `worker push|fetch|pr-create`: run `op` on the calling worker's own repo
/// (`$CDAMUX_AGENT_ID`). Exit 1 on a refusal or a git / gh failure.
fn cmd_worker_git(
    op: impl FnOnce(&cdamux_core::worker_git::WorkerRepo) -> Result<String, String>,
) -> ExitCode {
    let id = match resolve_caller_agent_id("worker") {
        Ok(id) => id,
        Err(c) => return c,
    };
    match cdamux_core::worker_git::resolve_worker_repo(&id).and_then(|r| op(&r)) {
        Ok(out) => {
            print!("{out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("worker: {e}");
            ExitCode::from(1)
        }
    }
}

/// `worker gh-read`: exit with `gh`'s code (`pr checks`: 8 pending), 1 on a refusal.
fn cmd_worker_gh_read(args: &[String]) -> ExitCode {
    let id = match resolve_caller_agent_id("worker") {
        Ok(id) => id,
        Err(c) => return c,
    };
    match cdamux_core::worker_git::resolve_worker_repo(&id)
        .and_then(|r| cdamux_core::worker_gh::worker_gh_read(&r, args))
    {
        Ok(out) => {
            print!("{}", out.stdout);
            eprint!("{}", out.stderr);
            ExitCode::from(u8::try_from(out.code).unwrap_or(1))
        }
        Err(e) => {
            eprintln!("worker: {e}");
            ExitCode::from(1)
        }
    }
}

/// `worker note`: exit with `fluffmind`'s code, 1 on a refusal.
fn cmd_worker_note(args: &[String]) -> ExitCode {
    let id = match resolve_caller_agent_id("worker") {
        Ok(id) => id,
        Err(c) => return c,
    };
    // The broker runs this from the caller's cwd when it lies in the worktree.
    let cwd = std::env::current_dir().unwrap_or_default();
    match cdamux_core::worker_git::resolve_worker_repo(&id).and_then(|r| {
        let tmp = cdamux_core::worker_sandbox::worker_tmp_dir(&id);
        cdamux_core::worker_note::worker_note(&r, tmp, &cwd, args)
    }) {
        Ok(out) => {
            print!("{}", out.stdout);
            eprint!("{}", out.stderr);
            ExitCode::from(u8::try_from(out.code).unwrap_or(1))
        }
        Err(e) => {
            eprintln!("worker: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_worker_peek(name: &str, lines: i32) -> ExitCode {
    let caller_id = match resolve_caller_agent_id("worker") {
        Ok(id) => id,
        Err(c) => return c,
    };
    match peek_worker(&caller_id, name, lines) {
        Ok(text) => {
            print!("{text}");
            if !text.ends_with('\n') {
                println!();
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("worker peek: {e}");
            ExitCode::from(1)
        }
    }
}

fn parse_state_kind(kind: &str) -> Result<StateKind, ExitCode> {
    StateKind::parse(kind).ok_or_else(|| {
        eprintln!("state: kind must be 'agents' or 'runs' (got '{kind}')");
        ExitCode::from(2)
    })
}

fn resolve_self_agent_id(explicit: Option<&str>) -> Result<String, ExitCode> {
    if let Some(id) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(id.to_string());
    }
    match std::env::var("CDAMUX_AGENT_ID") {
        Ok(id) if !id.trim().is_empty() => Ok(id.trim().to_string()),
        _ => {
            eprintln!("msg: set --from/--agent or CDAMUX_AGENT_ID");
            Err(ExitCode::from(2))
        }
    }
}

fn cmd_msg_send(
    to: &str,
    kind: &str,
    r#ref: Option<&str>,
    from: Option<&str>,
    elevate: &ElevateArgs,
    text: &[String],
) -> ExitCode {
    if !valid_kind(kind) {
        eprintln!("msg send: kind must be report|ask|elevate|done|error|relay|answer");
        return ExitCode::from(2);
    }
    let body = if kind == "elevate" {
        let built = match (&elevate.action, text.is_empty()) {
            (Some(action), true) => {
                cdamux_core::ElevateRequest::new(action, elevate.args.clone(), elevate.command.clone())
            }
            _ => Err(cdamux_core::MsgError::Invalid("elevate needs --action and no text".into())),
        };
        match built {
            Ok(req) => req.to_text(),
            Err(e) => {
                eprintln!("msg send: {e}");
                return ExitCode::from(2);
            }
        }
    } else if elevate.action.is_some() || !elevate.args.is_empty() || elevate.command.is_some() {
        eprintln!("msg send: --action, --arg and --command belong to --kind elevate");
        return ExitCode::from(2);
    } else {
        text.join(" ")
    };
    if body.trim().is_empty() {
        eprintln!("msg send: text required");
        return ExitCode::from(2);
    }
    let from = match resolve_self_agent_id(from) {
        Ok(id) => id,
        Err(c) => return c,
    };
    match msg_send(&from, to, kind, &body, r#ref, None) {
        Ok(out) => {
            println!("{} {}", out.message.id, out.delivery_word());
            // Delivered all the same (ADR-018 #444): the note only makes the cost visible.
            if let Some(secs) = out.target_done_secs {
                let ago = if secs == 0 { String::new() } else { format!(" {} min ago", secs / 60) };
                eprintln!(
                    "msg send: note: {} had finished (done{ago}); this restarts it on its whole history. A new worker with a short spec may be cheaper.",
                    out.message.to
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            // The delivery word's slot: a script reading stdout sees the refusal (ADR-023 6a).
            if matches!(e, cdamux_core::MsgError::Refused(_)) {
                println!("refused");
            }
            eprintln!("msg send: {e}");
            msg_exit(&e)
        }
    }
}

/// Exit 2 for a caller error (bad target, unknown / answered ask), 1 for an I/O failure.
fn msg_exit(e: &cdamux_core::MsgError) -> ExitCode {
    ExitCode::from(if matches!(e, cdamux_core::MsgError::Io(_)) { 1 } else { 2 })
}

/// Text from argv, or from stdin when it is exactly `-`, so a caller never has to put
/// human text on argv (visible in `ps`). Never read implicitly: a stdin pipe that never
/// closes would block forever. Trailing newlines from stdin are dropped.
fn text_arg(cmd: &str, text: &[String]) -> Result<String, ExitCode> {
    if text != ["-"] {
        return Ok(text.join(" "));
    }
    let mut buf = String::new();
    // Well above the 2 KB message cap, which then rejects the text with exit 2.
    if let Err(e) = io::stdin().take(64 * 1024).read_to_string(&mut buf) {
        eprintln!("{cmd}: stdin: {e}");
        return Err(ExitCode::from(2));
    }
    Ok(buf.trim_end_matches(['\n', '\r']).to_string())
}

fn cmd_say(target: &str, from: &str, json: bool, text: &[String]) -> ExitCode {
    let text = match text_arg("say", text) {
        Ok(t) => t,
        Err(c) => return c,
    };
    let set = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    // A sandboxed worker, any agent, then a print run (marker only, no id).
    let caller = set("CDAMUX_BROKER")
        .map(|_| "a sandboxed worker".to_string())
        .or_else(|| set("CDAMUX_AGENT_ID"))
        .or_else(|| set(cdamux_core::model_guard::AGENT_MARKER).map(|_| "an agent run".to_string()));
    match cdamux_core::say(target, from, &text, caller.as_deref(), DEFAULT_NUDGE_QUIET_SECS, None) {
        Ok(r) if json => {
            let out = serde_json::json!({
                "v": 1, "id": r.id, "target": r.target, "outcome": r.outcome.as_str(),
            });
            println!("{out}");
            ExitCode::SUCCESS
        }
        Ok(r) => {
            println!("{} {}", r.id, r.outcome.as_str());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("say: {e}");
            msg_exit(&e)
        }
    }
}

fn cmd_msg_answer(
    ask_id: &str,
    from: &str,
    json: bool,
    outcome: Option<&str>,
    exit_code: Option<i32>,
    text: &[String],
) -> ExitCode {
    let text = if outcome.is_some() && text.is_empty() {
        String::new() // an elevate answer may carry no output
    } else {
        match text_arg("msg answer", text) {
            Ok(t) => t,
            Err(c) => return c,
        }
    };
    let caller = std::env::var("CDAMUX_AGENT_ID").ok().filter(|s| !s.trim().is_empty());
    let caller = caller.as_deref().map(str::trim);
    let res = match outcome {
        None if exit_code.is_some() => {
            eprintln!("msg answer: --exit-code needs --outcome");
            return ExitCode::from(2);
        }
        None => cdamux_core::answer_ask(ask_id, from, caller, &text),
        Some(o) => {
            let Some(o) = cdamux_core::ElevateOutcome::parse(o) else {
                eprintln!("msg answer: --outcome must be approved|refused|not_allowed|manual");
                return ExitCode::from(2);
            };
            let reply = cdamux_core::ElevateReply::new(o, exit_code, &text);
            cdamux_core::answer_elevate(ask_id, from, caller, &reply)
        }
    };
    match res {
        Ok(r) => {
            if !r.relayed && !r.echo {
                eprintln!("msg answer: answered, but the relay copy to the orchestrator failed");
            }
            if json {
                let out = serde_json::json!({
                    "v": 1, "id": r.id, "ask": r.ask, "worker": r.worker, "outcome": "answered",
                    "relayed": r.relayed,
                });
                println!("{out}");
            } else {
                println!("{} answered", r.id);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("msg answer: {e}");
            msg_exit(&e)
        }
    }
}

fn cmd_msg_escalated(ask_id: &str) -> ExitCode {
    let caller = std::env::var("CDAMUX_AGENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let res = cdamux_core::escalate_ask(ask_id, caller.as_deref().map(str::trim));
    if let Err(e) = &res {
        eprintln!("msg escalated: {e}");
    }
    res.as_ref().map_or_else(msg_exit, |worker| {
        println!("{ask_id} escalated (no blocked alert for {worker})");
        ExitCode::SUCCESS
    })
}

fn cmd_msg_read(agent: Option<&str>, ack: bool, digest: bool, max_bytes: Option<usize>) -> ExitCode {
    let id = match resolve_self_agent_id(agent) {
        Ok(id) => id,
        Err(c) => return c,
    };
    match cdamux_core::read_messages_max(&id, ack, max_bytes) {
        Ok(msgs) => {
            if digest {
                let d = format_unread_digest(&msgs);
                if !d.is_empty() {
                    println!("{d}");
                }
            } else {
                for m in &msgs {
                    match serde_json::to_string(m) {
                        Ok(line) => println!("{line}"),
                        Err(e) => {
                            eprintln!("msg read: {e}");
                            return ExitCode::from(1);
                        }
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("msg read: {e}");
            ExitCode::from(1)
        }
    }
}

fn event_line(v: &serde_json::Value, json: bool) -> String {
    if json {
        return v.to_string();
    }
    let f = |k: &str| v[k].as_str().unwrap_or_default();
    let who = match f("type") {
        "msg" => format!("{}→{} [{}]", f("from"), f("to"), f("kind")),
        "status" => format!("{} {}→{}", f("agent"), v["prev"].as_str().unwrap_or("-"), f("status")),
        _ => f("agent").to_string(),
    };
    let text = f("text").lines().next().unwrap_or_default();
    format!("{} {} {who} {text}", f("cursor"), f("type")).trim_end().to_string()
}

fn cmd_events(follow: bool, since: &str, filter: cdamux_core::EventFilter, json: bool, v1: bool) -> ExitCode {
    let failed = |e: cdamux_core::EventsError| {
        if e.is_cursor_refused() {
            eprintln!("events: cursor refused: {e}");
            ExitCode::from(cdamux_core::EXIT_CURSOR_REFUSED)
        } else {
            eprintln!("events: {e}");
            ExitCode::from(1)
        }
    };
    let mut poll: Box<dyn FnMut() -> Result<Vec<serde_json::Value>, cdamux_core::EventsError>> =
        match cdamux_core::parse_cursor(since) {
            Ok(c) if v1 => match cdamux_core::fold::V1View::new(c) {
                Ok(mut view) => Box::new(move || view.poll()),
                Err(e) => return failed(e),
            },
            Ok(c) => match cdamux_core::EventTail::new(c) {
                Ok(mut tail) => Box::new(move || tail.poll()),
                Err(e) => return failed(e),
            },
            Err(e) => {
                eprintln!("events: {e}");
                return ExitCode::from(2);
            }
        };
    loop {
        let items = match poll() {
            Ok(items) => items,
            Err(e) => return failed(e),
        };
        let mut out = io::stdout().lock();
        for v in items.iter().filter(|v| filter.matches(v)) {
            if writeln!(out, "{}", event_line(v, json)).is_err() {
                return ExitCode::SUCCESS; // reader went away
            }
        }
        if out.flush().is_err() {
            return ExitCode::SUCCESS;
        }
        if !follow {
            return ExitCode::SUCCESS;
        }
        // shortcut: 500 ms poll (one open + fstat when idle); switch to fs notify if latency matters.
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

fn cmd_events_reply(agent: &str) -> ExitCode {
    let mut input = String::new();
    let _ = io::stdin().read_to_string(&mut input);
    let payload = serde_json::from_str(&input).unwrap_or(serde_json::Value::Null);
    // Fail-open: a turn-end hook must never fail on the feed.
    if let Err(e) = cdamux_core::record_reply(agent, &payload) {
        eprintln!("events reply: {e}");
    }
    ExitCode::SUCCESS
}

fn cmd_events_usage(agent: &str) -> ExitCode {
    let mut input = String::new();
    let _ = io::stdin().read_to_string(&mut input);
    let payload = serde_json::from_str(&input).unwrap_or(serde_json::Value::Null);
    // Fail-open, like `events reply`.
    if let Err(e) = cdamux_core::usage::record_transcript(agent, &payload) {
        eprintln!("events usage: {e}");
    }
    ExitCode::SUCCESS
}

fn cmd_cost(a: &CostArgs) -> ExitCode {
    use cdamux_core::proj::{self, By};
    let Some(by) = By::parse(&a.by) else {
        eprintln!("cost: --by must be agent, task, day, role, tier or role-tier");
        return ExitCode::from(2);
    };
    let Some(home) = cdamux_core::cdamux_home() else {
        eprintln!("cost: CDAMUX_HOME / XDG_STATE_HOME / HOME unset");
        return ExitCode::FAILURE;
    };
    let groups = proj::refresh_cost(&home).group(a.since.as_deref(), by);
    if a.json {
        match proj::rows_json(&groups, by) {
            Ok(j) => println!("{j}"),
            Err(e) => {
                eprintln!("cost: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        print!("{}", proj::render(&groups, by));
    }
    ExitCode::SUCCESS
}

fn cmd_log_append(
    kind: String,
    data: Option<String>,
    idem: Option<String>,
    [task, run, repo, cause]: [Option<String>; 4],
    client: Option<String>,
    agent: Option<String>,
) -> ExitCode {
    use cdamux_core::log::{self, NewEvent};
    if !log::valid_type(&kind) {
        eprintln!("log append: invalid --type '{kind}' (lowercase dotted words)");
        return ExitCode::from(2);
    }
    // `cdamux merge` trusts these: only a review (or the merge's own rebase) writes them.
    if kind == "review.verdict" {
        eprintln!("log append: review.verdict is written by a review only: `cdamux run --mode review --pr N`");
        return ExitCode::from(2);
    }
    let raw = match data.as_deref() {
        None => "{}".to_string(),
        Some(d) => match d.strip_prefix('@').map(std::fs::read_to_string) {
            None => d.to_string(),
            Some(Ok(text)) => text,
            Some(Err(e)) => {
                eprintln!("log append: --data file: {e}");
                return ExitCode::from(2);
            }
        },
    };
    let data = match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(v) if v.is_object() => v,
        _ => {
            eprintln!("log append: --data must be a JSON object");
            return ExitCode::from(2);
        }
    };
    let mut ev = NewEvent::new(&kind, data).client(client.as_deref().unwrap_or("cdamux"));
    if let Some(a) = agent.or_else(|| std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty())) {
        ev = ev.actor_agent(&a);
    }
    (ev.idem, ev.task, ev.run, ev.repo, ev.cause) = (idem, task, run, repo, cause);
    // Fail-open: a hook or script must never fail on the journal.
    match log::append(ev) {
        Ok(a) => println!("{}", a.seq),
        Err(e) => eprintln!("log append: not written: {e}"),
    }
    ExitCode::SUCCESS
}

fn cmd_adapter_ingest(client: &str, agent: &str, task: Option<&str>) -> ExitCode {
    use cdamux_core::adapter::{self, stream};
    let Some(a) = adapter::get(client) else {
        eprintln!("adapter ingest: unknown client '{client}'");
        return ExitCode::from(2);
    };
    match stream::ingest(a, agent, task, std::io::stdin().lock()) {
        Ok(r) => {
            println!("appended {}, duplicate {}", r.appended, r.duplicate);
            if r.failed > 0 {
                eprintln!("adapter ingest: {} event(s) not written", r.failed);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("adapter ingest: {e}");
            ExitCode::from(1)
        }
    }
}

fn repo_dir(repo: Option<String>) -> std::path::PathBuf {
    let dir = repo.map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("."));
    std::fs::canonicalize(&dir).unwrap_or(dir)
}

/// Spec of `id` (`task pick`, `run`): comments are read for issue numbers only.
fn pick_spec(
    repo: &std::path::Path,
    wt: Option<&std::path::Path>,
    id: &str,
    base: &str,
) -> Result<cdamux_core::task_pick::Spec, Vec<String>> {
    let comments = (!id.is_empty() && id.chars().all(|c| c.is_ascii_digit())).then(|| cdamux_core::task_pick::gh_comments(repo, id));
    cdamux_core::task_pick::pick(repo, wt, id, base, comments)
}

/// `cdamux task ...`: a write surface, so an I/O error is exit 1 (unlike `log append`).
fn cmd_task(command: TaskCommands) -> ExitCode {
    use cdamux_core::{task, task_pick};
    use serde_json::{Map, Value};
    let result: std::io::Result<()> = (|| {
        match command {
            TaskCommands::Create { title, github_issue, card, run, repo, parent, body, body_file } => {
                let body = match body_file {
                    Some(f) => Some(std::fs::read_to_string(f)?),
                    None => body,
                };
                let id = task::create(task::NewTask { title, github_issue, card, run, repo, parent, body, ..Default::default() })?;
                println!("{id}");
            }
            TaskCommands::Update { id, card, status, title, message, pr, pr_state, checks, cost } => {
                let id = match (id, card) {
                    (Some(id), _) => id,
                    (None, Some(card)) => task::Tasks::load().open_for_card(&card).map(str::to_string).ok_or_else(|| {
                        std::io::Error::new(std::io::ErrorKind::NotFound, format!("no open task for card {card}"))
                    })?,
                    (None, None) => unreachable!("clap requires an id or --card"),
                };
                let mut f = Map::new();
                for (k, v) in [
                    ("status", status.map(Value::from)),
                    ("title", title.map(Value::from)),
                    ("message", message.map(Value::from)),
                    ("pr", pr.map(Value::from)),
                    ("pr_state", pr_state.map(Value::from)),
                    ("checks", checks.map(Value::from)),
                    ("cost", cost.map(Value::from)),
                ] {
                    if let Some(v) = v {
                        f.insert(k.into(), v);
                    }
                }
                task::update(&id, f)?;
            }
            TaskCommands::Edge { from, to, kind } => task::edge(&from, &to, &kind, None)?,
            TaskCommands::Claim { id, card, title, github_issue, owner, lease_secs } => {
                let owner = owner
                    .or_else(|| std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty()))
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no --owner and $CDAMUX_AGENT_ID is unset"))?;
                match (id, card) {
                    (Some(id), _) => task::claim(&id, &owner, lease_secs)?,
                    (None, Some(card)) => {
                        let title = title.unwrap_or_default();
                        println!("{}", task::claim_card(&card, &title, github_issue, &owner, lease_secs)?);
                    }
                    (None, None) => unreachable!("clap requires an id or --card"),
                }
            }
            TaskCommands::Pick { ids, repo, wt, base, check } => {
                let repo = repo_dir(repo);
                let wt = wt.map(std::path::PathBuf::from);
                let mut missing = false;
                for id in &ids {
                    match pick_spec(&repo, wt.as_deref(), id, &base) {
                        Ok(s) if check => println!("ok {id}: {} ({}, {})", s.spec_ref, s.lane.as_str(), s.source.as_str()),
                        Ok(s) => {
                            if let Some(wt) = &wt {
                                task_pick::write_spec(wt, &s)?;
                            }
                            println!("spec_ref: {}\nlane: {}\nsource: {}", s.spec_ref, s.lane.as_str(), s.source.as_str());
                        }
                        Err(pieces) => {
                            missing = true;
                            println!("missing {id}:");
                            pieces.iter().for_each(|p| println!("  - {p}"));
                        }
                    }
                }
                if missing {
                    return Err(std::io::Error::other("not ready: see the missing pieces above"));
                }
            }
            TaskCommands::Steer { id, text } => task::steer(&id, &text.join(" "))?,
            TaskCommands::Frontier { repo, gh_repo, json } => {
                let dir = repo_dir(repo);
                let t = task::Tasks::load();
                let rows = task::frontier_report(&t, &|r| task::gh_ref_state(r, gh_repo.as_deref(), &dir));
                let label = |id: &str| t.tasks[id].github_issue.map_or_else(|| id.to_string(), |n| n.to_string());
                if json {
                    let v: Vec<Value> = rows
                        .iter()
                        .map(|(id, g)| {
                            let mut o = serde_json::to_value(g).unwrap_or_default();
                            o["id"] = Value::from(id.as_str());
                            o["issue"] = Value::from(t.tasks[id].github_issue);
                            o
                        })
                        .collect();
                    println!("{}", Value::from(v));
                } else {
                    for (id, g) in &rows {
                        match g {
                            task::Gate::Ready => println!("ready {}", label(id)),
                            task::Gate::Waiting(r) => println!("waiting {} {r}", label(id)),
                            task::Gate::Cyclic => println!("cyclic {}", label(id)),
                        }
                    }
                }
            }
            TaskCommands::Plan { file, run, repo } => {
                for (key, id) in task::plan(&std::fs::read_to_string(file)?, run.as_deref(), repo.as_deref())? {
                    println!("{key} {id}");
                }
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("task: {e}");
            ExitCode::from(match e.kind() {
                std::io::ErrorKind::InvalidInput => 2,
                std::io::ErrorKind::AlreadyExists => 3,
                _ => 1,
            })
        }
    }
}

fn cmd_proj(command: Option<ProjCommands>) -> ExitCode {
    use cdamux_core::{fold, log, proj, task::Tasks};
    let Some(command) = command else {
        let Some(home) = cdamux_home() else {
            eprintln!("proj: cannot resolve CDAMUX_HOME (set CDAMUX_HOME, XDG_STATE_HOME, or HOME)");
            return ExitCode::from(1);
        };
        let snap = fold::refresh(&home, true);
        let runs = proj::rebuild_runs_cache();
        return match (fold::write_caches(&snap, &home), runs) {
            (Ok(n), Ok(r)) => {
                println!("folded to seq {}; {} cache file(s) written", snap.cursor, n + r);
                ExitCode::SUCCESS
            }
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("proj: {e}");
                ExitCode::from(1)
            }
        };
    };
    let events = || log::log_dir().map(|d| log::read_since(&d, 0)).unwrap_or_default();
    match command {
        ProjCommands::Locks { json } => {
            let Some(home) = cdamux_home() else {
                eprintln!("proj: cannot resolve CDAMUX_HOME (set CDAMUX_HOME, XDG_STATE_HOME, or HOME)");
                return ExitCode::from(1);
            };
            let snap = fold::refresh(&home, false);
            if json {
                println!("{}", serde_json::to_string(&snap.locks).unwrap_or_default());
            } else {
                fold::locks_lines(&snap.locks).iter().for_each(|l| println!("{l}"));
            }
        }
        ProjCommands::Tasks { json } => {
            let t = Tasks::fold(&events());
            if json {
                println!("{}", t.to_json());
            } else {
                t.to_lines().iter().for_each(|l| println!("{l}"));
            }
        }
        ProjCommands::Progress => {
            let t = Tasks::fold(&events());
            let open: Vec<&cdamux_core::task::Task> = t.tasks.values().filter(|t| !cdamux_core::task::is_terminal(&t.status)).collect();
            cdamux_core::progress::board_lines(&open, '⠋').iter().for_each(|l| println!("{l}"));
        }
        ProjCommands::Board { json } => {
            let rows = proj::board(&events());
            if json {
                println!("{}", serde_json::to_string(&rows).unwrap_or_default());
            } else {
                proj::board_lines(&rows).iter().for_each(|l| println!("{l}"));
            }
        }
        ProjCommands::Rebuild => match proj::rebuild_runs_cache() {
            Ok(n) => println!("{n} run file(s) written"),
            Err(e) => {
                eprintln!("proj: {e}");
                return ExitCode::from(1);
            }
        },
        ProjCommands::Cost(a) => return cmd_cost(&a),
    }
    ExitCode::SUCCESS
}

fn parse_state_json(json: &str) -> Result<serde_json::Value, ExitCode> {
    serde_json::from_str(json).map_err(|e| {
        eprintln!("state: invalid JSON: {e}");
        ExitCode::from(2)
    })
}

fn cmd_link(target: &str, pr: Option<String>, issue: Option<String>, clear: bool) -> ExitCode {
    let parse = |flag: &str, v: Option<String>| match v.map(|s| (parse_link_ref(&s), s)) {
        None => Ok(None),
        Some((Some(r), _)) => Ok(Some(r)),
        Some((None, s)) => {
            eprintln!("link: --{flag} wants a number or a URL (got '{s}')");
            Err(ExitCode::from(2))
        }
    };
    let (pr, issue) = match (parse("pr", pr), parse("issue", issue)) {
        (Ok(p), Ok(i)) => (p, i),
        (Err(c), _) | (_, Err(c)) => return c,
    };
    let id = match resolve_agent_id(target) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("link: {e}");
            return ExitCode::from(1);
        }
    };
    let res = if clear {
        clear_links(&id)
    } else if pr.is_some() || issue.is_some() {
        set_link_override(&id, pr, issue)
    } else {
        match agent_cwd(&id) {
            Some(cwd) => refresh_links(&id, &cwd, true),
            None => {
                eprintln!("link: no working directory known for {id}");
                return ExitCode::from(1);
            }
        }
    };
    if let Err(e) = res {
        eprintln!("link: {e}");
        return ExitCode::from(1);
    }
    let agent = state_get(StateKind::Agents, &id).ok().flatten().unwrap_or_default();
    for field in ["pr", "issue"] {
        let link = &agent[field];
        let n = link["number"].as_u64().map_or("—".into(), |n| format!("#{n}"));
        println!("{field}: {n} {}", link["url"].as_str().unwrap_or_default());
    }
    ExitCode::SUCCESS
}

fn cmd_state_set(kind: &str, id: &str, json: &str) -> ExitCode {
    let kind = match parse_state_kind(kind) {
        Ok(k) => k,
        Err(c) => return c,
    };
    let value = match parse_state_json(json) {
        Ok(v) => v,
        Err(c) => return c,
    };
    if let Err(c) = check_agent_status("state set", kind, &value) {
        return c;
    }
    match state_set(kind, id, &value) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("state set: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_state_get(kind: &str, id: &str) -> ExitCode {
    let kind = match parse_state_kind(kind) {
        Ok(k) => k,
        Err(c) => return c,
    };
    match state_get(kind, id) {
        Ok(Some(v)) => {
            match serde_json::to_string_pretty(&v) {
                Ok(s) => {
                    println!("{s}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("state get: {e}");
                    ExitCode::from(1)
                }
            }
        }
        Ok(None) => {
            eprintln!("state get: not found");
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("state get: {e}");
            ExitCode::from(1)
        }
    }
}

/// Agent records only take a known status (ADR-011 §3), not free text.
fn check_agent_status(cmd: &str, kind: StateKind, value: &serde_json::Value) -> Result<(), ExitCode> {
    match value.get("status") {
        Some(serde_json::Value::String(s))
            if kind == StateKind::Agents && cdamux_core::parse_reported_status(s).is_none() =>
        {
            eprintln!("{cmd}: unknown agent status '{s}'");
            Err(ExitCode::from(2))
        }
        _ => Ok(()),
    }
}

fn cmd_state_append(kind: &str, id: &str, json: &str, sticky: bool) -> ExitCode {
    let kind = match parse_state_kind(kind) {
        Ok(k) => k,
        Err(c) => return c,
    };
    let value = match parse_state_json(json) {
        Ok(v) => v,
        Err(c) => return c,
    };
    if let Err(c) = check_agent_status("state append", kind, &value) {
        return c;
    }
    let write = if sticky {
        cdamux_core::state_append_sticky
    } else {
        state_append
    };
    match write(kind, id, &value) {
        Ok(()) => {
            // A turn end may be the last thing anyone does: watch for silence (slice 1.6).
            if value.get("status").is_some() || value.get("turn").is_some() {
                cdamux_core::kick_watch();
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("state append: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_state_gc(
    retention_days: Option<u32>,
    unrestorable: bool,
    sweep: bool,
    dry_run: bool,
) -> ExitCode {
    if dry_run && !sweep {
        eprintln!("state gc: --dry-run requires --sweep-orphans");
        return ExitCode::from(2);
    }
    let days = if unrestorable {
        0
    } else {
        retention_days.unwrap_or_else(|| {
            load_config()
                .map(|c| c.state.retention_days)
                .unwrap_or(cdamux_core::DEFAULT_RETENTION_DAYS)
        })
    };
    let Some(live) = live_tmux_hosts("state gc") else {
        return ExitCode::from(1);
    };
    let host_alive = |host: &str| live.contains(host);
    if sweep {
        match sweep_orphans(&host_alive, dry_run) {
            Ok(report) => {
                let verb = if dry_run { "would finalize" } else { "finalized" };
                println!(
                    "state gc: {verb} {} orphan agent(s), {} orphan run(s)",
                    report.agents.len(),
                    report.runs.len()
                );
                for id in &report.agents {
                    println!("  agent {id}");
                }
                for id in &report.runs {
                    println!("  run {id}");
                }
                if dry_run {
                    return ExitCode::SUCCESS;
                }
            }
            Err(e) => {
                eprintln!("state gc: sweep-orphans: {e}");
                return ExitCode::from(1);
            }
        }
    }
    match run_gc(days, std::time::SystemTime::now(), &host_alive) {
        Ok(report) => {
            println!(
                "state gc: archived {} agent(s), {} run(s), {} inbox file(s); kept {} dormant resumable",
                report.archived_agents.len(),
                report.archived_runs.len(),
                report.archived_inboxes.len(),
                report.skipped_dormant.len()
            );
            for id in &report.archived_agents {
                println!("  agent {id}");
            }
            for id in &report.archived_runs {
                println!("  run {id}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("state gc: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_state_purge_fixtures(yes: bool, expected: Option<&str>) -> ExitCode {
    let Some(live) = live_tmux_hosts("state purge-fixtures") else {
        return ExitCode::from(1);
    };
    let plan = cdamux_core::plan_fixture_purge(&|host: &str| live.contains(host));
    let id = plan.fingerprint();
    if yes && expected != Some(id.as_str()) {
        eprintln!(
            "state purge-fixtures: the set changed since it was listed (plan {id}); re-list and review"
        );
        return ExitCode::from(1);
    }
    println!(
        "state purge-fixtures: {} agent(s), {} run(s), plan {id}",
        plan.agents.len(),
        plan.runs.len()
    );
    for id in &plan.agents {
        println!("  agent {id}");
    }
    for id in &plan.runs {
        println!("  run {id}");
    }
    if !yes {
        println!("state purge-fixtures: nothing changed; re-run with --yes --plan {id} after review");
        return ExitCode::SUCCESS;
    }
    match cdamux_core::apply_fixture_purge(&plan) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("state purge-fixtures: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_state_migrate_home(apply: bool) -> ExitCode {
    let Some(live) = live_tmux_hosts("state migrate-home") else {
        return ExitCode::from(1);
    };
    let owner = |h: &str| {
        live.contains(h)
            .then(|| cdamux_core::tmux_user_option(h, "@cdamux_id").unwrap_or_default())
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .to_string();
    let plan = match cdamux_core::plan_home_migration(&owner, &stamp) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("state migrate-home: {e}");
            return ExitCode::from(2);
        }
    };
    let verb = |done: &str, would: &str| if apply { done.to_string() } else { would.to_string() };
    println!("home: {}", plan.home.display());
    match &plan.legacy {
        Some((from, to)) => println!(
            "{} {} -> {}",
            verb("archived", "would archive"),
            from.display(),
            to.display()
        ),
        None => println!("no legacy home to archive"),
    }
    for l in &plan.legacy_live {
        println!("  still running in the legacy home: {l}");
    }
    for (id, why) in &plan.ghosts {
        println!("{} ghost orchestrator {id}: {why}", verb("archived", "would archive"));
    }
    if !apply {
        println!("dry-run: re-run with --apply");
        return ExitCode::SUCCESS;
    }
    match cdamux_core::apply_home_migration(&plan) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("state migrate-home: {e}");
            ExitCode::from(1)
        }
    }
}

/// Live tmux session names, or `None` (after printing why) when the server cannot be
/// listed: no server, another socket (`TMUX_TMPDIR`), missing binary. Destructive
/// passes (gc, sweep, prune) must then abort instead of treating every host as dead.
fn live_tmux_hosts(cmd: &str) -> Option<std::collections::HashSet<String>> {
    match cdamux_core::list_tmux_sessions_strict() {
        Some(v) => Some(v.into_iter().map(|s| s.name).collect()),
        None => {
            eprintln!("{cmd}: cannot list tmux sessions (no server or another socket); aborting");
            None
        }
    }
}

fn cmd_worktree_list(path: Option<String>) -> ExitCode {
    let cwd = path
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let repo = git_toplevel(&cwd).unwrap_or(cwd);
    match list_worktrees(&repo) {
        Ok(entries) => {
            for e in entries {
                let br = if e.branch.is_empty() {
                    "(detached)"
                } else {
                    e.branch.as_str()
                };
                println!("{}\t{}", e.path.display(), br);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("worktree list: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_account_add(label: &str, dir: &str) -> ExitCode {
    let Some(cfg_path) = config_path() else {
        eprintln!("account add: cannot resolve the config path (set CDAMUX_CONFIG, XDG_CONFIG_HOME, or HOME)");
        return ExitCode::from(1);
    };
    // The caller's own config dir, as for worker inheritance (PRD-513).
    let primary = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")))
        .unwrap_or_default();
    let hooks = cdamux_core::find_hooks_script();
    match cdamux_core::account_add(&cfg_path, &primary, hooks.as_deref(), label, dir) {
        Ok(lines) => {
            lines.iter().for_each(|l| println!("{l}"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("account add: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_account_list() -> ExitCode {
    match load_config() {
        Ok(cfg) => {
            cdamux_core::account_list_lines(&cfg.agents).iter().for_each(|l| println!("{l}"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("account list: {e}");
            ExitCode::from(1)
        }
    }
}

fn shell_escape(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' || c == '/')
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn cmd_doctor() -> ExitCode {
    println!("cdamux: {}", installed::VERSION);
    // A warning only: an old binary still works.
    match installed::doctor_line() {
        (true, line) => eprintln!("{line}"),
        (false, line) => println!("{line}"),
    }

    let tmux = Command::new("tmux").arg("-V").output();
    match tmux {
        Ok(o) if o.status.success() => {
            let ver = String::from_utf8_lossy(&o.stdout);
            println!("tmux: {}", ver.trim());
        }
        _ => {
            eprintln!("tmux: not found on PATH");
            return ExitCode::from(1);
        }
    }

    match cdamux_home() {
        Some(p) => println!("CDAMUX_HOME: {}", p.display()),
        None => eprintln!("CDAMUX_HOME: cannot resolve (set CDAMUX_HOME, XDG_STATE_HOME, or HOME)"),
    }
    match config_path() {
        Some(p) => println!("config: {}", p.display()),
        None => eprintln!("config: cannot resolve (set CDAMUX_CONFIG, XDG_CONFIG_HOME, or HOME)"),
    }

    let mut doctor_ok = true;
    if let Ok(cfg) = load_config() {
        for line in doctor_agent_lines(&cfg) {
            doctor_ok &= !line.contains("MISSING on PATH");
            println!("{line}");
        }
    }

    match Command::new("tailscale").arg("version").output() {
        Ok(o) if o.status.success() => {
            let ver = String::from_utf8_lossy(&o.stdout);
            println!("tailscale: {}", ver.lines().next().unwrap_or("ok"));
        }
        _ => println!("tailscale: not installed (optional)"),
    }

    if !doctor_ok {
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn cmd_config_check(allow: &[String], project: Option<&Path>) -> ExitCode {
    let cfg = match load_config() {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("config check: {e}");
            return ExitCode::from(2);
        }
    };
    let report = cdamux_core::check_config(&cfg, project, allow);
    if let Some(root) = &report.root {
        println!("root\t{}", root.display());
    }
    for entry in &report.ok {
        println!("ok\t{entry}");
    }
    for why in &report.refused {
        eprintln!("{why}");
    }
    ExitCode::from(u8::from(!report.refused.is_empty()))
}

/// Agent section lines of `cdamux doctor`.
pub(crate) fn doctor_agent_lines(cfg: &cdamux_core::Config) -> Vec<String> {
    let mut lines = vec![
        format!("roots: {}", cfg.projects.roots.len()),
        format!("group_by: {:?}", cfg.sessions.group_by),
        format!(
            "agents (configured): {}",
            configured_agent_ids(&cfg.agents).join(", ")
        ),
    ];
    for id in ["cursor", "opencode", "claude", "pi", "antigravity", "codex", "grok", "factory", "gemini"] {
        // A disabled kind (ADR-022) is optional: its absence never fails doctor.
        let configured = agent_enabled(&cfg.agents, id);
        let exe = agent_executable_name(&cfg.agents, id);
        let status = agent_path_status(configured, command_on_path(&exe));
        let tag = if configured { "configured" } else { "optional" };
        lines.push(format!("agent {id}: {status} ({exe}) [{tag}]"));
    }
    lines
}

/// PATH verdict shared by `cdamux doctor` and the Settings `[agents]` rows.
pub(crate) fn agent_path_status(enabled: bool, on_path: bool) -> &'static str {
    match (enabled, on_path) {
        (_, true) => "ok",
        (true, false) => "MISSING on PATH",
        (false, false) => "not on PATH",
    }
}

pub(crate) fn agent_executable_name(agents: &cdamux_core::AgentsConfig, id: &str) -> String {
    resolve_agent_command(agents, id)
        .unwrap_or_else(|_| id.to_string())
}


/// `cdamux list --json`: [`cdamux_core::GroupedSessions`] plus a leading schema `v` and an
/// additive `scope` on orchestrator rows (#388); other rows serialize exactly as before.
/// Mirrors `GroupedSessions` / `SessionGroup` field by field: the byte-compat test in
/// `list_json_adds_scope_only_on_orchestrators` fails if either gains a field.
#[derive(serde::Serialize)]
struct ListJson<'a> {
    v: u8,
    group_by: GroupBy,
    groups: Vec<ListGroupJson<'a>>,
}

#[derive(serde::Serialize)]
struct ListGroupJson<'a> {
    key: &'a str,
    sessions: Vec<ListRowJson<'a>>,
}

#[derive(serde::Serialize)]
struct ListRowJson<'a> {
    #[serde(flatten)]
    session: &'a cdamux_core::EnrichedSession,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<&'static str>,
}

impl<'a> From<&'a cdamux_core::GroupedSessions> for ListJson<'a> {
    fn from(g: &'a cdamux_core::GroupedSessions) -> Self {
        let row = |s: &'a cdamux_core::EnrichedSession| ListRowJson {
            scope: (s.role.as_deref() == Some("orchestrator"))
                .then(|| s.cdamux_id.as_deref().and_then(cdamux_core::orch_scope_of_agent))
                .flatten(),
            session: s,
        };
        ListJson {
            v: 1,
            group_by: g.group_by,
            groups: g
                .groups
                .iter()
                .map(|grp| ListGroupJson {
                    key: &grp.key,
                    sessions: grp.sessions.iter().map(row).collect(),
                })
                .collect(),
        }
    }
}

fn cmd_list(json: bool, group_by: GroupBy) -> ExitCode {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };

    let grouped = cdamux_core::grouped_for_list_ex(
        group_by,
        &cfg.projects,
        cfg.daemon.idle_seconds_for_needs_input,
        cfg.daemon.working_warn_seconds,
    );

    if json {
        if let Err(e) = writeln!(io::stdout(), "{}", serde_json::to_string(&ListJson::from(&grouped)).unwrap()) {
            eprintln!("list: {e}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    if grouped.groups.is_empty()
        || grouped.groups.iter().all(|g| g.sessions.is_empty())
    {
        println!("(no tmux sessions)");
        return ExitCode::SUCCESS;
    }

    for group in &grouped.groups {
        if group_by != GroupBy::None {
            println!("## {}", group.key);
        }
        for s in &group.sessions {
            let st = if s.working_stale {
                format!("{} ⚠", format_state(s.state))
            } else {
                format_state(s.state).to_string()
            };
            println!("{}\t{}\t{}", s.name, s.path, st);
        }
    }
    ExitCode::SUCCESS
}

fn format_state(state: cdamux_core::SessionState) -> &'static str {
    use cdamux_core::SessionState;
    match state {
        SessionState::Idle => "idle",
        SessionState::Working => "working",
        SessionState::NeedsInput => "needs_input",
        SessionState::Blocked => "blocked",
        SessionState::Done => "done",
        SessionState::Error => "error",
        SessionState::Dormant => "dormant",
    }
}

/// Replace this process with `tmux new-session -A -s cdamux cdamux`.
fn enter_home_session() -> ExitCode {
    let _ = ensure_home_session();
    let err = Command::new("tmux").args(home_session_new_argv()).exec();
    eprintln!("cdamux: failed to enter home session: {err}");
    ExitCode::from(1)
}

fn cmd_pick() -> ExitCode {
    if std::env::var_os("TMUX").is_none() {
        eprintln!("cdamux --pick: must run inside tmux (e.g. display-popup -E)");
        return ExitCode::from(1);
    }

    let sessions = match list_tmux_sessions() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("tmux: {e}");
            return ExitCode::from(1);
        }
    };

    if sessions.is_empty() {
        eprintln!("cdamux --pick: no tmux sessions");
        return ExitCode::from(1);
    }

    let lines = sessions
        .iter()
        .map(|s| format!("{}\t{}", s.name, s.path))
        .collect::<Vec<_>>()
        .join("\n");
    let item_reader = SkimItemReader::default();
    let items = item_reader.of_bufread(Cursor::new(lines));

    let options = SkimOptionsBuilder::default()
        .prompt("session> ".into())
        .height("100%".into())
        .build()
        .unwrap();

    let selected = match Skim::run_with(&options, Some(items)) {
        Some(out) => out.selected_items,
        None => return ExitCode::from(1),
    };

    if selected.is_empty() {
        return ExitCode::from(1);
    }

    let line = selected[0].output();
    let session = line.split('\t').next().unwrap_or(&line);

    let status = Command::new("tmux")
        .args(["switch-client", "-t", session])
        .status();

    match status {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("switch-client: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_projects() -> ExitCode {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let projects = discover_projects(&cfg.projects);
    for p in projects {
        println!("{}\t{}\t{}", p.root_label, p.name, p.path.display());
    }
    ExitCode::SUCCESS
}

fn cmd_board(command: Option<BoardCommands>) -> ExitCode {
    match command {
        None => cmd_board_cat(),
        Some(BoardCommands::Refresh { pull }) => cmd_board_refresh(pull),
        Some(BoardCommands::Snapshot { scope }) => cmd_board_snapshot(scope),
        Some(BoardCommands::Reconcile { write, pr, dry_run: _, no_archive, repo }) => {
            use cdamux_core::board_reconcile::{run, Mode};
            let mode = if pr { Mode::Pr } else if write { Mode::Write } else { Mode::Report };
            let dir = repo.unwrap_or_else(|| PathBuf::from("."));
            match run(&dir, mode, !no_archive) {
                Ok(lines) => {
                    lines.iter().for_each(|l| println!("{l}"));
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("board: {e}");
                    ExitCode::from(1)
                }
            }
        }
    }
}

fn cmd_board_home() -> Result<PathBuf, ExitCode> {
    cdamux_home().ok_or_else(|| {
        eprintln!("board: cannot resolve CDAMUX_HOME (set CDAMUX_HOME, XDG_STATE_HOME, or HOME)");
        ExitCode::from(1)
    })
}

fn cmd_board_cat() -> ExitCode {
    let home = match cmd_board_home() {
        Ok(h) => h,
        Err(c) => return c,
    };
    let path = board_index_file(&home);
    match std::fs::read_to_string(&path) {
        Ok(raw) => {
            print!("{raw}");
            ExitCode::SUCCESS
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "board: missing {} — run `cdamux board refresh` (or cat that path after refresh)",
                path.display()
            );
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("board: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_board_snapshot(scope: Option<String>) -> ExitCode {
    let scope = scope.unwrap_or_else(|| "global".into());
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let projects = discover_projects(&cfg.projects);
    match snapshot_for_projects(&projects, &scope) {
        Ok(snap) => match serde_json::to_string_pretty(&snap) {
            Ok(raw) => {
                println!("{raw}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("board: {e}");
                ExitCode::from(1)
            }
        },
        Err(e) => {
            eprintln!("board: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_board_refresh(pull: bool) -> ExitCode {
    let home = match cmd_board_home() {
        Ok(h) => h,
        Err(c) => return c,
    };
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let projects = discover_projects(&cfg.projects);
    let prev_index = std::fs::read_to_string(board_index_file(&home))
        .ok()
        .and_then(|s| serde_json::from_str::<BoardIndex>(&s).ok());
    let opts = RefreshOptions {
        pull,
        ..RefreshOptions::default()
    };
    match refresh_board_index(&home, &projects, &opts) {
        Ok(index) => match serde_json::to_string_pretty(&index) {
            Ok(raw) => {
                // Read-only: report drift, never commit or open a PR from a refresh.
                for p in index.projects.iter().filter(|p| !p.drift.is_empty()) {
                    let cards: Vec<String> = p
                        .drift
                        .iter()
                        .map(|d| format!("{} ({} PR #{})", d.slug, d.status, d.pr))
                        .collect();
                    eprintln!(
                        "board: {}: {} card(s) still open with a merged PR: {}; fix: `cdamux board reconcile --pr` in {}",
                        p.name,
                        cards.len(),
                        cards.join(", "),
                        p.path
                    );
                }
                if let Ok(after) = snapshot_for_projects(&projects, "global") {
                    emit_refresh_foam_changes(prev_index.as_ref(), &after);
                }
                println!("{raw}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("board: {e}");
                ExitCode::from(1)
            }
        },
        Err(e) => {
            eprintln!("board: {e}");
            ExitCode::from(1)
        }
    }
}

pub(crate) const DASHBOARD_REVIEW_INSTRUCTION: &str =
    "Please review these diff hunks and suggest fixes.";

pub(crate) fn run_review_for_session(session: &str) -> ExitCode {
    cmd_review(session, None, DASHBOARD_REVIEW_INSTRUCTION)
}

fn cmd_review(session: &str, path: Option<String>, instruction: &str) -> ExitCode {
    let repo = match resolve_review_repo(session, path) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("review: {e}");
            return ExitCode::from(1);
        }
    };

    let raw = match git_diff_unified(&repo) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("review: {e}");
            return ExitCode::from(1);
        }
    };
    let hunks = parse_unified_diff(&raw);
    review_tui::run_review_tui(session, instruction, &hunks)
}

fn resolve_review_repo(session: &str, path: Option<String>) -> Result<PathBuf, DiffError> {
    if let Some(p) = path {
        return Ok(PathBuf::from(p));
    }
    let sessions = list_tmux_sessions().map_err(|_| DiffError::SessionNotFound(session.to_string()))?;
    let found = sessions.iter().find(|s| s.name == session);
    match found {
        Some(s) if !s.path.is_empty() => Ok(PathBuf::from(&s.path)),
        Some(_) => Err(DiffError::SessionPathMissing(session.to_string())),
        None => Err(DiffError::SessionNotFound(session.to_string())),
    }
}

fn cmd_send(
    session: &str,
    message: &[String],
    enter: bool,
    keys: &[String],
    pane: Option<&str>,
    json: bool,
) -> ExitCode {
    let text = message.join(" ");
    if text.is_empty() && keys.is_empty() && !enter {
        eprintln!("send: provide a message, --key and/or --enter");
        return ExitCode::from(2);
    }
    let result = send_input(session, pane, &text, keys, enter);
    if json {
        let (pane, sent_bytes, sent_keys, outcome) = match &result {
            Ok(o) => (Some(o.pane.as_str()), o.sent_bytes, o.keys.as_slice(), "ok"),
            Err(SendError::SessionNotFound(_)) => (None, 0, keys, "session_not_found"),
            Err(_) => (pane, 0, keys, "failed"),
        };
        let v = serde_json::json!({
            "v": 1, "session": session, "pane": pane, "sent_bytes": sent_bytes,
            "keys": sent_keys, "outcome": outcome,
        });
        println!("{v}");
    }
    match result {
        Ok(_) => ExitCode::SUCCESS,
        Err(SendError::SessionNotFound(name)) => {
            eprintln!("send: no tmux session named '{name}'");
            ExitCode::from(1)
        }
        Err(e @ (SendError::KeyNotAllowed(_) | SendError::PaneNotFound(_) | SendError::ControlInText)) => {
            eprintln!("send: {e}");
            ExitCode::from(2)
        }
        Err(e) => {
            eprintln!("send: {e}");
            ExitCode::from(1)
        }
    }
}

fn cmd_attach(session: &str) -> ExitCode {
    tmux_attach_session_with_mode(session, None)
}

pub(crate) fn tmux_attach_session_with_mode(
    session: &str,
    attach_mode: Option<AttachMode>,
) -> ExitCode {
    let attach_mode = attach_mode.unwrap_or_else(|| {
        load_config()
            .map(|c| c.sessions.attach_mode)
            .unwrap_or(AttachMode::Mirror)
    });
    let nested = std::env::var_os("TMUX").is_some();
    if nested {
        return match cdamux_core::switch_client_to_session(session) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("attach: {e}");
                ExitCode::from(1)
            }
        };
    }
    let status = {
        let mut cmd = Command::new("tmux");
        cmd.arg("attach-session");
        if attach_mode == AttachMode::Exclusive {
            cmd.arg("-d");
        }
        cmd.args(["-t", session])
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
    };

    match status {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("attach: {e}");
            ExitCode::from(1)
        }
    }
}

/// Archive unrestorable `done`/`error` (no live host, not registry-dormant).
fn prune_unrestorable_agents() -> Result<(), ExitCode> {
    // Right after boot no tmux server runs yet (the systemd oneshot): skip the prune
    // (it cannot tell dead hosts from another socket) but still restore.
    let Some(live) = cdamux_core::list_tmux_sessions_strict()
        .map(|v| v.into_iter().map(|s| s.name).collect::<std::collections::HashSet<_>>())
    else {
        eprintln!("restore: cannot list tmux sessions; skipping the unrestorable prune");
        return Ok(());
    };
    let host_alive = |host: &str| live.contains(host);
    match run_gc_agents_only(0, std::time::SystemTime::now(), &host_alive) {
        Ok(report) => {
            println!(
                "restore: pruned {} unrestorable agent(s); kept {} dormant resumable",
                report.archived_agents.len(),
                report.skipped_dormant.len()
            );
            Ok(())
        }
        Err(e) => {
            eprintln!("restore: prune unrestorable: {e}");
            Err(ExitCode::from(1))
        }
    }
}

fn cmd_restore(name: Option<String>, all: bool, last_orch: bool) -> ExitCode {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let _ = reap_dead_agent_panes(&list_panes_all());
    if last_orch {
        if let Err(code) = prune_unrestorable_agents() {
            return code;
        }
    }
    let records = if last_orch {
        let root = last_global_orch_record().map(|r| r.name);
        if let Some(name) = &root {
            println!("restore --last-orch: {name}");
        }
        let (in_flight, dormant) = login_targets(root.as_deref(), session_registry::load_all());
        for r in &dormant {
            println!(
                "{}: skipped (not in flight; `cdamux restore {}` revives it)",
                r.name, r.name
            );
        }
        // No global record: in-flight work is still restored.
        if root.is_none() {
            match find_live_global_orchestrator() {
                Some((_, host)) => println!("restore --last-orch: {host} (already live)"),
                None => {
                    eprintln!("restore: no recorded global orchestrator");
                    if in_flight.is_empty() {
                        return ExitCode::from(1);
                    }
                }
            }
        }
        in_flight
    } else if all {
        let (done, rest): (Vec<_>, Vec<_>) =
            session_registry::load_all().into_iter().partition(is_done_record);
        for rec in &done {
            println!(
                "{}: skipped (agent done or error; `cdamux restore {}` revives it)",
                rec.name, rec.name
            );
        }
        parents_first(rest)
    } else {
        let name = name.unwrap_or_default();
        match restore_targets(&name) {
            Some(r) => r,
            None => {
                eprintln!("restore: no record for session '{name}'");
                return ExitCode::from(1);
            }
        }
    };
    let mut failed = false;
    for rec in &records {
        match restore_one(rec, &cfg.agents) {
            Ok(o) => println!("{}: {}", rec.name, o.label()),
            Err(e) => {
                failed = true;
                println!("{}: error: {e}", rec.name);
            }
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Set on the detached child that restarts the client's own session (see [`cmd_restart`]).
const RESTART_DETACHED_ENV: &str = "CDAMUX_RESTART_DETACHED";

fn cmd_restart(
    name: Option<String>,
    all: bool,
    force: bool,
    fresh: bool,
    handoff: Option<&Path>,
) -> ExitCode {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let live = list_panes_all();
    let _ = reap_dead_agent_panes(&live);
    let records = if all {
        session_registry::load_all()
    } else {
        let name = name.unwrap_or_default();
        match session_registry::load(&name) {
            Some(r) if live.contains_key(&name) => vec![r],
            Some(_) => {
                println!("{name}: skipped (not live; cdamux restore {name})");
                return ExitCode::SUCCESS;
            }
            None => {
                eprintln!("restart: no record for session '{name}'");
                return ExitCode::from(1);
            }
        }
    };
    // `--fresh` (one record, clap): the first prompt is checked before anything is killed.
    let fresh_start = match fresh.then(|| cdamux_core::fresh_start(&records[0], handoff)) {
        Some(Err(e)) => {
            eprintln!("restart: {e}");
            return ExitCode::from(1);
        }
        other => other.and_then(Result::ok),
    };
    // The detached child restarts the session it runs in: no second hand-off.
    let current = if std::env::var_os(RESTART_DETACHED_ENV).is_some() {
        None
    } else {
        current_tmux_session()
    };
    let mut failed = false;
    for (rec, step) in restart_plan(records, &live, current.as_deref(), force) {
        let line = match step {
            Err(reason) => format!("skipped ({reason})"),
            // Killing our own session hangs up this process: a detached copy finishes the job.
            Ok(()) if current.as_deref() == Some(rec.name.as_str()) => {
                println!("{}: restarting in the background (current session)", rec.name);
                match restart_detached(&rec.name, fresh, handoff) {
                    Ok(()) => continue,
                    Err(e) => format!("error: {e}"),
                }
            }
            Ok(()) => match kill_tmux_session(&rec.name) {
                Err(e) => format!("error: kill: {e}"),
                Ok(()) => match fresh_start.as_ref().map_or_else(
                    || restore_one(&rec, &cfg.agents),
                    |start| cdamux_core::restore_fresh(&rec, &cfg.agents, start),
                ) {
                    Ok(o) => format!("restarted, {}", o.label()),
                    Err(e) => format!("error: killed, restore failed: {e}"),
                },
            },
        };
        failed |= line.starts_with("error");
        println!("{}: {line}", rec.name);
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// `cdamux restart <name> --force` in its own process group under `nohup`, so the
/// tmux hang-up of `name`'s panes cannot stop it; output goes to `restart.log` next to
/// the registry (`--force`: the caller already checked busy). `fresh` / `handoff` are
/// passed on (the handoff as an absolute path: the child may not share our cwd).
fn restart_detached(name: &str, fresh: bool, handoff: Option<&Path>) -> io::Result<()> {
    let mut extra: Vec<std::ffi::OsString> = Vec::new();
    if fresh {
        extra.push("--fresh".into());
    }
    if let Some(h) = handoff {
        extra.push("--handoff".into());
        extra.push(std::path::absolute(h)?.into());
    }
    let log = session_registry::registry_dir()
        .and_then(|d| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(d.with_file_name("restart.log"))
                .ok()
        })
        .map_or_else(Stdio::null, Stdio::from);
    Command::new("nohup")
        .arg(std::env::current_exe()?)
        .args(["restart", name, "--force"])
        .args(extra)
        .env(RESTART_DETACHED_ENV, "1")
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

fn cmd_spawn(agent: Option<String>, path: Option<String>, interactive: bool, account: Option<&str>) -> ExitCode {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };

    let (path_buf, agent_name) = if interactive {
        match interactive_spawn(&cfg) {
            Ok(v) => v,
            Err(()) => return ExitCode::from(1),
        }
    } else if path.is_none() && agent.is_none() {
        eprintln!("spawn: provide --path and --agent, or use -i / --interactive");
        return ExitCode::from(1);
    } else {
        let agent_name = agent.unwrap_or_else(|| default_agent_name(&cfg.agents));
        let path_buf = match path {
            Some(p) => PathBuf::from(p),
            None => match interactive_pick_path(&cfg) {
                Ok(p) => p,
                Err(()) => return ExitCode::from(1),
            },
        };
        (path_buf, agent_name)
    };

    match spawn_with_path_and_agent(&cfg, &path_buf, &agent_name, account, true, false) {
        Ok((session_name, o)) => {
            println!("spawned session '{}' in {}{}", session_name, path_buf.display(), o.note());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("spawn: {e}");
            ExitCode::from(1)
        }
    }
}

/// `spawn --json` (remote callers, e.g. neomind Fleet): no picker, prompt or switch-client;
/// the path must sit under a configured project root; refusals never echo a full path.
fn cmd_spawn_json(agent: Option<String>, path: Option<String>, account: Option<&str>) -> ExitCode {
    let fail = |msg: &str| {
        eprintln!("spawn: {}", redact_paths(msg));
        ExitCode::from(1)
    };
    let cfg = match load_config() {
        Ok(c) => c,
        // A parse error quotes the config source line: never forward it.
        Err(_) => return fail("invalid config, see the host"),
    };
    let Some(path) = path else {
        return fail("--json needs --path");
    };
    let Some(path_buf) = cfg.projects.resolve_under_roots(Path::new(&path)).filter(|p| p.is_dir()) else {
        return fail("project not under configured project roots");
    };
    let agent_name = agent.unwrap_or_else(|| default_agent_name(&cfg.agents));
    match spawn_with_path_and_agent(&cfg, &path_buf, &agent_name, account, false, true) {
        Ok((session, o)) => {
            if o != cdamux_core::SpawnOutcome::Created {
                eprintln!("spawn: session not recorded for restore");
            }
            let id = cdamux_core::tmux_user_option(&session, "@cdamux_id").filter(|s| !s.is_empty());
            let out = serde_json::json!({
                "v": 1, "session": session, "id": id,
                "agent": cdamux_core::normalize_client_name(&agent_name), "outcome": "spawned",
            });
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(e) => fail(&e),
    }
}

/// `None` when `name` is a valid new session name, else the reason. tmux maps `.` and `:`
/// (target separators) to `_` and the restore record maps `/`, so such a name would not
/// be the one recorded.
fn session_name_error(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("empty session name")
    } else if name.contains(['.', ':', '/']) || name.chars().any(char::is_control) {
        Some("invalid session name (no dot, colon, slash or control character)")
    } else {
        None
    }
}

/// `rename <old> <new>`: the tmux session, then its restore record (which updates the
/// agent `host`). A refusal is one stderr line without paths.
fn cmd_rename(old: &str, new: &str, json: bool) -> ExitCode {
    let fail = |msg: &str| {
        eprintln!("rename: {}", redact_paths(msg));
        ExitCode::from(1)
    };
    if let Some(reason) = session_name_error(new) {
        return fail(reason);
    }
    match cdamux_core::tmux_has_session(old) {
        Ok(true) => {}
        Ok(false) => return fail(&format!("no session named '{old}'")),
        Err(e) => return fail(&e.to_string()),
    }
    match cdamux_core::tmux_has_session(new) {
        Ok(false) => {}
        Ok(true) => return fail(&format!("session name '{new}' is taken")),
        Err(e) => return fail(&e.to_string()),
    }
    match cdamux_core::rename_tmux_session(old, new) {
        Ok(()) => {}
        Err(SendError::SendFailed) => return fail("tmux rename-session failed"),
        Err(e) => return fail(&e.to_string()),
    }
    if session_registry::rename(old, new).is_err() {
        eprintln!("rename: restore record not moved");
    }
    if json {
        let id = cdamux_core::tmux_user_option(new, "@cdamux_id").filter(|s| !s.is_empty());
        let out = serde_json::json!({ "v": 1, "old": old, "new": new, "id": id, "outcome": "renamed" });
        println!("{out}");
    } else {
        println!("renamed session '{old}' to '{new}'");
    }
    ExitCode::SUCCESS
}

/// One-line reason cut at the first `/` or `~`, so a remote caller learns no filesystem
/// layout. Everything after goes too: a path may contain spaces.
fn redact_paths(msg: &str) -> String {
    let one_line = msg.split_whitespace().collect::<Vec<_>>().join(" ");
    match one_line.find(['/', '~']) {
        Some(i) => format!("{}<path>", &one_line[..i]),
        None => one_line,
    }
}

/// Spawn `agent_name` (or `shell`: a plain terminal) in `path_buf`. Returns the session name.
fn spawn_with_path_and_agent(
    cfg: &cdamux_core::Config,
    path_buf: &Path,
    agent_name: &str,
    account: Option<&str>,
    switch_to_session: bool,
    quiet: bool,
) -> Result<(String, cdamux_core::SpawnOutcome), String> {
    let command = if agent_name == "shell" {
        cdamux_core::default_shell_command()
    } else {
        match resolve_agent_command(&cfg.agents, agent_name) {
            Ok(c) => c,
            Err(SpawnError::UnknownAgent(a)) => {
                return Err(format!(
                    "unknown agent '{a}' — add [agents.{a}] in config (cursor, opencode, claude, pi, antigravity, codex, grok, gemini)"
                ));
            }
            Err(e) => return Err(e.to_string()),
        }
    };

    // A Codex account is applied by the worker boundary only: a plain session keeps the
    // user's Codex home, and says so instead of recording an account that does nothing.
    let account = if cdamux_core::normalize_client_name(agent_name) == "codex" {
        if account.is_some() {
            return Err("codex accounts apply to workers only (`cdamux worker spawn --account`)".into());
        }
        None
    } else {
        cdamux_core::resolve_account(&cfg.agents, agent_name, account, None)?
    };
    let command = cdamux_core::with_account(&command, account.as_ref());
    let session_name = unique_session_name(&session_name_for_path(path_buf));
    spawn_tmux_session_ex(
        &session_name,
        path_buf,
        &command,
        PaneLayout::Single,
        switch_to_session,
        Some(agent_name),
        None,
        SpawnExtra { account: account.as_ref().map(|a| a.label.as_str()), quiet, ..Default::default() },
    )
    .map(|o| (session_name, o))
    .map_err(|e| e.to_string())
}

fn interactive_spawn(cfg: &cdamux_core::Config) -> Result<(PathBuf, String), ()> {
    let path_buf = interactive_pick_path(cfg)?;
    let agent = interactive_pick_agent(cfg)?;
    Ok((path_buf, agent))
}

fn interactive_pick_path(cfg: &cdamux_core::Config) -> Result<PathBuf, ()> {
    let projects = discover_projects(&cfg.projects);
    let mut lines: Vec<String> = projects
        .iter()
        .map(|p| format!("{}\t{}\t{}", p.root_label, p.name, p.path.display()))
        .collect();
    lines.push(CUSTOM_PATH_ITEM.to_string());

    let path = skim_pick("project> ", &lines.join("\n"))?;
    if path == CUSTOM_PATH_ITEM {
        eprint!("path> ");
        io::stderr().flush().ok();
        let mut stdin = io::stdin().lock();
        let mut buf = String::new();
        if stdin.read_line(&mut buf).is_err() {
            return Err(());
        }
        Ok(PathBuf::from(buf.trim()))
    } else {
        let parts: Vec<&str> = path.split('\t').collect();
        let p = parts.last().map(|s| *s).unwrap_or(path.as_str());
        Ok(PathBuf::from(p))
    }
}

fn interactive_pick_agent(cfg: &cdamux_core::Config) -> Result<String, ()> {
    let agents = configured_agent_ids(&cfg.agents);
    let agent_line = agents.join("\n");
    skim_pick("agent> ", &agent_line)
}

fn cmd_notes_list() -> ExitCode {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let projects = discover_projects(&cfg.projects);
    let paths = projects.iter().map(|p| p.path.clone()).collect::<Vec<_>>();
    let mut paths = paths;
    if let Ok(sessions) = list_tmux_sessions() {
        for s in sessions {
            if !s.path.is_empty() {
                let p = PathBuf::from(&s.path);
                if !paths.iter().any(|x| x == &p) {
                    paths.push(p);
                }
            }
        }
    }
    let refs = note_refs_for_projects(&cfg.notes, &paths);
    for r in refs {
        let exists = if r.note_path.exists() { "yes" } else { "no" };
        println!(
            "{}\t{}\texists={}",
            r.project_path.display(),
            r.note_path.display(),
            exists
        );
    }
    ExitCode::SUCCESS
}

fn resolve_notes_project(
    path: Option<String>,
    session: Option<String>,
) -> Result<PathBuf, ExitCode> {
    if let Some(p) = path {
        return Ok(PathBuf::from(p));
    }
    if let Some(name) = session {
        return session_cwd(&name).map(PathBuf::from).ok_or_else(|| {
            eprintln!("notes: unknown session '{name}'");
            ExitCode::from(1)
        });
    }
    if let Ok(sessions) = list_tmux_sessions() {
        if sessions.len() == 1 {
            return Ok(PathBuf::from(&sessions[0].path));
        }
        if let Ok(current) = current_tmux_session_name() {
            if let Some(s) = sessions.iter().find(|x| x.name == current) {
                return Ok(PathBuf::from(&s.path));
            }
        }
    }
    eprintln!("notes: pass --path or --session (or run with a single tmux session)");
    Err(ExitCode::from(1))
}

fn session_cwd(session: &str) -> Option<String> {
    list_tmux_sessions()
        .ok()?
        .into_iter()
        .find(|s| s.name == session)
        .map(|s| s.path)
}

fn current_tmux_session_name() -> Result<String, ()> {
    let out = Command::new("tmux")
        .args(["display-message", "-p", "#{session_name}"])
        .output()
        .map_err(|_| ())?;
    if !out.status.success() {
        return Err(());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn cmd_notes_show(path: Option<String>, session: Option<String>, render: bool) -> ExitCode {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let project = match resolve_notes_project(path, session) {
        Ok(p) => p,
        Err(code) => return code,
    };
    let note_path = resolve_note_path(&cfg.notes, &project);
    if !note_path.exists() {
        eprintln!("notes: no file at {}", note_path.display());
        return ExitCode::from(1);
    }
    let body = match std::fs::read_to_string(&note_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("notes: read {}: {e}", note_path.display());
            return ExitCode::from(1);
        }
    };
    if render {
        if let Err(e) = render_markdown_stdout(&body) {
            eprintln!("notes: render: {e}");
            return ExitCode::from(1);
        }
    } else if let Err(e) = writeln!(io::stdout(), "{body}") {
        eprintln!("notes: {e}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn cmd_notes_edit(path: Option<String>, session: Option<String>) -> ExitCode {
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let project = match resolve_notes_project(path, session) {
        Ok(p) => p,
        Err(code) => return code,
    };
    let note_path = resolve_note_path(&cfg.notes, &project);
    if let Err(e) = ensure_note_file(&note_path) {
        eprintln!("notes: create {}: {e}", note_path.display());
        return ExitCode::from(1);
    }
    let editor = notes_editor(&cfg.notes);
    let status = Command::new("sh")
        .arg("-c")
        .arg(format!(
            "exec {} {}",
            editor,
            shell_escape(note_path.to_string_lossy().as_ref())
        ))
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    match status {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("notes: editor: {e}");
            ExitCode::from(1)
        }
    }
}

fn render_markdown_stdout(md: &str) -> io::Result<()> {
    let rendered = cdamux_core::render_markdown_terminal(md);
    write!(io::stdout(), "{rendered}")?;
    if !rendered.ends_with('\n') {
        writeln!(io::stdout())?;
    }
    Ok(())
}

fn notes_editor(notes: &cdamux_core::NotesConfig) -> String {
    if !notes.editor.is_empty() {
        return notes.editor.clone();
    }
    std::env::var("EDITOR").unwrap_or_else(|_| "vi".to_string())
}

fn skim_pick(prompt: &str, input: &str) -> Result<String, ()> {
    let item_reader = SkimItemReader::default();
    let items = item_reader.of_bufread(Cursor::new(input.to_string()));
    let options = SkimOptionsBuilder::default()
        .prompt(prompt.into())
        .height("100%".into())
        .build()
        .unwrap();
    let selected = match Skim::run_with(&options, Some(items)) {
        Some(out) => out.selected_items,
        None => return Err(()),
    };
    if selected.is_empty() {
        return Err(());
    }
    Ok(selected[0].output().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_send(args: &[&str]) -> (String, Vec<String>, bool) {
        let cli = Cli::try_parse_from(args).expect("parse");
        match cli.command {
            Some(Commands::Send { session, message, enter, .. }) => (session, message, enter),
            _ => panic!("expected send"),
        }
    }

    #[test]
    fn send_keys_are_repeatable_and_allow_listed() {
        let cli = Cli::try_parse_from(["cdamux", "send", "t1", "y", "--key", "C-c", "--key", "Enter", "--json"]).unwrap();
        match cli.command {
            Some(Commands::Send { message, keys, json, .. }) => {
                assert_eq!(message, ["y"]);
                assert_eq!(keys, ["C-c", "Enter"]);
                assert!(json);
            }
            _ => panic!("expected send"),
        }
        let err = Cli::try_parse_from(["cdamux", "send", "t1", "--key", "C-c; kill-server"]).err().expect("refused");
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn restore_takes_a_name_or_all_or_last_orch() {
        for args in [
            &["cdamux", "restore", "c-a"][..],
            &["cdamux", "restore", "--all"],
            &["cdamux", "restore", "--last-orch"],
        ] {
            assert!(matches!(Cli::try_parse_from(args).unwrap().command, Some(Commands::Restore { .. })));
        }
        assert!(Cli::try_parse_from(["cdamux", "restore"]).is_err());
        assert!(Cli::try_parse_from(["cdamux", "restore", "c-a", "--all"]).is_err());
        assert!(Cli::try_parse_from(["cdamux", "restore", "--all", "--last-orch"]).is_err());
    }

    #[test]
    fn session_name_error_refuses_empty_and_separators() {
        assert!(session_name_error("c-proj-2").is_none());
        for bad in ["", "  ", "a.b", "a:b", "a/b", "a\nb"] {
            assert!(session_name_error(bad).is_some(), "{bad:?}");
        }
    }

    #[test]
    fn redact_paths_hides_absolute_and_home_paths() {
        assert_eq!(
            redact_paths("account 'x': config dir /home/u/.claude-x does not exist"),
            "account 'x': config dir <path>"
        );
        assert_eq!(redact_paths("config dir /home/u/My Claude does not exist"), "config dir <path>");
        assert_eq!(redact_paths("path '~/a' (/b)"), "path '<path>");
        assert_eq!(redact_paths("unknown agent 'nope'"), "unknown agent 'nope'");
    }

    #[test]
    fn worker_spawn_web_is_opt_in() {
        let web = |args: &[&str]| match Cli::try_parse_from(args).unwrap().command {
            Some(Commands::Worker { command: WorkerCommands::Spawn { web, .. } }) => web,
            _ => panic!("not worker spawn"),
        };
        assert!(!web(&["cdamux", "worker", "spawn", "w1"]));
        assert!(web(&["cdamux", "worker", "spawn", "w1", "--web", "--tier", "small"]));
    }

    #[test]
    fn account_flag_on_spawn_and_worker_spawn() {
        let worker = |args: &[&str]| match Cli::try_parse_from(args).unwrap().command {
            Some(Commands::Worker { command: WorkerCommands::Spawn { account, .. } }) => account,
            _ => panic!("not worker spawn"),
        };
        assert_eq!(worker(&["cdamux", "worker", "spawn", "w1"]), None);
        assert_eq!(worker(&["cdamux", "worker", "spawn", "w1", "--account", "perso"]).as_deref(), Some("perso"));
        match Cli::try_parse_from(["cdamux", "spawn", "--path", "/p", "--account", "perso"]).unwrap().command {
            Some(Commands::Spawn { account, .. }) => assert_eq!(account.as_deref(), Some("perso")),
            _ => panic!("not spawn"),
        }
    }

    #[test]
    fn account_add_needs_label_and_dir_list_takes_none() {
        let cli = Cli::try_parse_from(["cdamux", "account", "add", "perso", "/d"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Account { command: AccountCommands::Add { ref label, ref dir } }) if label == "perso" && dir == "/d"
        ));
        assert!(Cli::try_parse_from(["cdamux", "account", "add", "perso"]).is_err());
        assert!(Cli::try_parse_from(["cdamux", "account", "list"]).is_ok());
    }

    #[test]
    fn restart_takes_a_name_or_all_and_force() {
        let cli = Cli::try_parse_from(["cdamux", "restart", "--all", "--force"]).unwrap();
        assert!(matches!(cli.command, Some(Commands::Restart { all: true, force: true, .. })));
        assert!(Cli::try_parse_from(["cdamux", "restart", "c-a"]).is_ok());
        assert!(Cli::try_parse_from(["cdamux", "restart"]).is_err());
        assert!(Cli::try_parse_from(["cdamux", "restart", "c-a", "--all"]).is_err());
    }

    #[test]
    fn send_enter_works_before_and_after_text() {
        let after = parse_send(&["cdamux", "send", "t1", "echo hi", "--enter"]);
        assert_eq!(after, ("t1".into(), vec!["echo hi".to_string()], true));
        let before = parse_send(&["cdamux", "send", "--enter", "t1", "echo", "hi"]);
        assert_eq!(before, ("t1".into(), vec!["echo".to_string(), "hi".to_string()], true));
        let after_words = parse_send(&["cdamux", "send", "t1", "echo", "hi", "--enter"]);
        assert_eq!(after_words.1, ["echo", "hi"]);
        assert!(after_words.2);
    }

    #[test]
    fn board_refresh_parses_pull() {
        let cli = Cli::try_parse_from(["cdamux", "board", "refresh", "--pull"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Board {
                command: Some(BoardCommands::Refresh { pull: true })
            })
        ));
        let cat = Cli::try_parse_from(["cdamux", "board"]).unwrap();
        assert!(matches!(
            cat.command,
            Some(Commands::Board { command: None })
        ));
        let snap = Cli::try_parse_from(["cdamux", "board", "snapshot", "--scope", "project:kit"]).unwrap();
        assert!(matches!(
            snap.command,
            Some(Commands::Board {
                command: Some(BoardCommands::Snapshot { scope: Some(s) })
            }) if s == "project:kit"
        ));
    }

    #[test]
    fn capture_lines_bounds_exit_2() {
        let ok = Cli::try_parse_from(["cdamux", "capture", "c-a", "--lines", "500", "--json"]);
        assert!(matches!(
            ok.unwrap().command,
            Some(Commands::Capture { lines: 500, json: true, any: false, .. })
        ));
        for bad in ["501", "0"] {
            let err = Cli::try_parse_from(["cdamux", "capture", "c-a", "--lines", bad]).err().unwrap();
            assert_eq!(err.exit_code(), 2, "--lines {bad}");
        }
    }

    #[test]
    fn list_json_adds_scope_only_on_orchestrators() {
        let _g = cdamux_core::env_lock();
        let dir = tempfile::tempdir().unwrap();
        let prev = std::env::var_os("CDAMUX_HOME");
        std::env::set_var("CDAMUX_HOME", dir.path());
        let rec = |scope: Option<&str>| {
            let mut v = serde_json::json!({"role": "orchestrator", "host": "h"});
            if let Some(s) = scope {
                v["scope"] = s.into();
            }
            v
        };
        cdamux_core::state_set(cdamux_core::StateKind::Agents, "a-g", &rec(Some("global"))).unwrap();
        cdamux_core::state_set(cdamux_core::StateKind::Agents, "a-p", &rec(None)).unwrap();

        let sess = |name: &str, role: Option<&str>, id: Option<&str>| cdamux_core::EnrichedSession {
            name: name.into(),
            path: "/p".into(),
            role: role.map(str::to_string),
            cdamux_id: id.map(str::to_string),
            ..Default::default()
        };
        let plain = cdamux_core::GroupedSessions {
            group_by: GroupBy::Project,
            groups: vec![cdamux_core::SessionGroup {
                key: "k".into(),
                sessions: vec![sess("w", Some("worker"), Some("a-w")), sess("s", None, None)],
            }],
        };
        let before = serde_json::to_string(&plain).unwrap();
        assert_eq!(
            serde_json::to_string(&ListJson::from(&plain)).unwrap(),
            format!("{{\"v\":1,{}", &before[1..]),
            "only a leading v is added; non-orchestrator rows stay byte-identical"
        );

        let orch = cdamux_core::GroupedSessions {
            group_by: GroupBy::Project,
            groups: vec![cdamux_core::SessionGroup {
                key: "k".into(),
                sessions: vec![
                    sess("g", Some("orchestrator"), Some("a-g")),
                    sess("p", Some("orchestrator"), Some("a-p")),
                ],
            }],
        };
        let v = serde_json::to_value(ListJson::from(&orch)).unwrap();
        let rows = &v["groups"][0]["sessions"];
        assert_eq!((rows[0]["scope"].as_str(), rows[1]["scope"].as_str()), (Some("global"), Some("project")));
        match prev {
            Some(p) => std::env::set_var("CDAMUX_HOME", p),
            None => std::env::remove_var("CDAMUX_HOME"),
        }
    }
}

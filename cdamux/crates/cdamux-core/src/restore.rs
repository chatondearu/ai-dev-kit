//! Restore recorded sessions (ADR-009): recreate a dormant session from its registry
//! record and resume the agent on the same conversation when the agent supports it.

use crate::agent_status::{load_reported_status, status_from_value};
use crate::client_name::normalize_client_name;
use crate::msg::msg_send;
use crate::orch::{find_live_global_orchestrator, ORCH_SCOPE_GLOBAL};
use crate::send::tmux_has_session;
use crate::session::SessionState;
use crate::session_manage::{is_home_session, is_nav_session};
use crate::session_registry::{self, SessionRecord};
use crate::spawn::{
    agent_entry, default_shell_command, resolve_agent_command, respawn_recorded,
    with_claude_session_id, SpawnError, SpawnOutcome,
};
use crate::state::{state_append, state_get, state_list, StateKind};
use crate::state_gc::is_gc_agent_status;
use crate::tmux::SessionPaneInfo;
use crate::AgentsConfig;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RestoreError {
    #[error("{0}")]
    Spawn(#[from] SpawnError),
    #[error("tmux: cannot check whether the session is live")]
    LiveCheck,
    #[error("{0}")]
    Settings(String),
    /// The worker's client cannot run under its recorded boundary.
    #[error("{0}")]
    Boundary(String),
    /// `restart --fresh`: wrong target, bad handoff, or a first prompt that did not go in.
    #[error("{0}")]
    Fresh(String),
}

/// What `restore_one` did with a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// Recreated on the recorded conversation (or a shell reopened).
    Restored(SpawnOutcome),
    /// Recreated with a fresh conversation; `reason` says why it could not resume.
    Fresh {
        reason: &'static str,
        spawn: SpawnOutcome,
    },
    /// A tmux session with that name already runs: nothing done.
    SkippedLive,
}

impl RestoreOutcome {
    /// One status word for `cdamux restore` lines and Fleet status messages.
    pub fn label(&self) -> String {
        match self {
            Self::Restored(o) => format!("restored{}", o.note()),
            Self::Fresh { reason, spawn } => format!("fresh ({reason}){}", spawn.note()),
            Self::SkippedLive => "skipped (live)".to_string(),
        }
    }
}

/// The command a restore types into the primary pane, and whether it resumes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Plan {
    SkipLive,
    Resume(String),
    /// Fresh conversation; claude still gets a new pre-assigned id to record.
    Fresh {
        command: String,
        reason: &'static str,
    },
    /// The recorded claude id was pre-assigned but its conversation never started (#532):
    /// launch fresh again, with the original first prompt.
    Relaunch(String),
}

/// `RestoreOutcome::Fresh` reason of [`Plan::Relaunch`].
const NEVER_STARTED: &str = "never started";

/// Claude config dirs a conversation may live in: `$CLAUDE_CONFIG_DIR`, `~/.claude`, and
/// every `[agents.claude.accounts]` dir (PRD-513).
fn claude_config_roots(agents: &AgentsConfig) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let accounts = agents.claude.iter().flat_map(|e| e.accounts.values());
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain(home.as_ref().map(|h| h.join(".claude")))
        .chain(accounts.map(|d| crate::account::expand_tilde(d, home.clone())))
        .collect()
}

/// Whether claude wrote the transcript of conversation `id`
/// (`<root>/projects/<any project>/<id>.jsonl`). `None` when no root has a `projects` dir:
/// nothing to tell from, so the caller resumes as before.
fn claude_transcript_exists(roots: &[PathBuf], id: &str) -> Option<bool> {
    let file = format!("{id}.jsonl");
    let mut known = false;
    for root in roots {
        let Ok(dirs) = std::fs::read_dir(root.join("projects")) else {
            continue;
        };
        known = true;
        if dirs.flatten().any(|d| d.path().join(&file).is_file()) {
            return Some(true);
        }
    }
    known.then_some(false)
}

/// Resume command for `agent` on conversation `id`: the `resume` template of
/// `[agents.<agent>]` with `{id}` replaced, else the built-in default on the configured
/// executable. `None` when the agent has no resume (pi, `resume = ""`, unknown agent).
pub fn resume_command(agents: &AgentsConfig, agent: &str, id: &str) -> Option<String> {
    let product = normalize_client_name(agent);
    let entry = agent_entry(agents, product)?;
    let resumed = match &entry.resume {
        Some(t) => t.replace("{id}", id),
        None => {
            let cmd = resolve_agent_command(agents, product).ok()?;
            crate::adapter::get(product)?.resume(&cmd, id)?
        }
    };
    (!resumed.trim().is_empty()).then_some(resumed)
}

/// The id is typed into a shell: accept only plain id characters (uuids, `ses_…`).
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `claude_roots`: where claude transcripts live ([`claude_config_roots`]). A claude id
/// with no transcript there was pre-assigned (`--session-id`) by a launch that never
/// started (untrusted `mise.toml`, trust prompt, …): `--resume` would fail, so relaunch.
fn plan(
    rec: &SessionRecord,
    agents: &AgentsConfig,
    live: bool,
    claude_roots: &[PathBuf],
) -> Result<Plan, SpawnError> {
    if live {
        return Ok(Plan::SkipLive);
    }
    if rec.role == "shell" || rec.agent == "shell" {
        return Ok(Plan::Resume(default_shell_command()));
    }
    let fresh = resolve_agent_command(agents, &rec.agent)?;
    let id = rec.agent_session_id.as_deref().filter(|id| safe_id(id));
    Ok(match id {
        None => Plan::Fresh {
            command: fresh,
            reason: "no id",
        },
        Some(id) => match resume_command(agents, &rec.agent, id) {
            Some(_)
                if crate::adapter::capabilities(normalize_client_name(&rec.agent)).preassigned_session_id
                    && claude_transcript_exists(claude_roots, id) == Some(false) =>
            {
                Plan::Relaunch(fresh)
            }
            Some(cmd) => Plan::Resume(cmd),
            None => Plan::Fresh {
                command: fresh,
                reason: "no resume command",
            },
        },
    })
}

/// Recreate `rec`'s tmux session (same name, cwd, layout, agent / role / parent options)
/// unless one with that name is live. Never switches the client. Missing cwd →
/// `Err` and the record is kept. A fresh claude conversation gets a new `--session-id`
/// that replaces the stale one in the record; a claude id whose conversation never
/// started is relaunched fresh with its recorded first prompt (`restart` too).
pub fn restore_one(
    rec: &SessionRecord,
    agents: &AgentsConfig,
) -> Result<RestoreOutcome, RestoreError> {
    let live = tmux_has_session(&rec.name).map_err(|_| RestoreError::LiveCheck)?;
    let outcome = restore_plan_run(rec, agents, live)?;
    if !matches!(outcome, RestoreOutcome::SkippedLive) {
        lift_error(rec);
    }
    Ok(outcome)
}

/// A revived `error` agent runs again: drop the sticky `error` so it holds a cap slot
/// and takes hook updates (L7). Its next prompt moves it to `working`. Other statuses stay.
fn lift_error(rec: &SessionRecord) {
    if let Some(id) = rec.cdamux_id.as_deref() {
        let _ = crate::state::state_update(StateKind::Agents, id, |cur| {
            let mut cur = cur?;
            (cur.get("status")?.as_str()? == "error").then_some(())?;
            cur.as_object_mut()?.insert("status".into(), "idle".into());
            Some(cur)
        });
    }
}

fn restore_plan_run(
    rec: &SessionRecord,
    agents: &AgentsConfig,
    live: bool,
) -> Result<RestoreOutcome, RestoreError> {
    let guard = |cmd: String| guarded(rec, cmd, agents);
    let planned = match plan(rec, agents, live, &claude_config_roots(agents))? {
        Plan::Resume(cmd) => Plan::Resume(guard(cmd)?),
        Plan::Fresh { command, reason } => Plan::Fresh { command: guard(command)?, reason },
        Plan::Relaunch(command) => Plan::Relaunch(guard(command)?),
        p => p,
    };
    let fresh = |command: &str, reason| -> Result<RestoreOutcome, RestoreError> {
        let (command, new_id) = with_claude_session_id(command, Some(&rec.agent));
        let rec = SessionRecord {
            agent_session_id: new_id,
            ..rec.clone()
        };
        let command = match reason {
            NEVER_STARTED => with_recorded_first_prompt(&rec, &command),
            _ => command,
        };
        Ok(RestoreOutcome::Fresh {
            reason,
            spawn: respawn_recorded(&rec, &command)?,
        })
    };
    match planned {
        Plan::SkipLive => Ok(RestoreOutcome::SkippedLive),
        Plan::Resume(cmd) => Ok(RestoreOutcome::Restored(respawn_recorded(rec, &cmd)?)),
        Plan::Fresh { command, reason } => fresh(&command, reason),
        Plan::Relaunch(command) => fresh(&command, NEVER_STARTED),
    }
}

/// `command` with the first prompt `worker spawn` / `orch new` wrote for this session
/// (`$CDAMUX_HOME/prompts/<session>.md`), so a launch that never started gets its task.
/// Plain sessions had no first prompt: unchanged, as is a missing file.
fn with_recorded_first_prompt(rec: &SessionRecord, command: &str) -> String {
    let file = (rec.role == "worker" || rec.role == "orchestrator")
        .then(|| crate::paths::cdamux_state_dir("prompts"))
        .flatten()
        .map(|d| d.join(format!("{}.md", rec.name)));
    let prompt = file.as_deref().and_then(|f| std::fs::read_to_string(f).ok());
    // Claude reads the file on its command line: never a paste.
    crate::worker::with_first_prompt(command, &rec.agent, prompt.as_deref(), file.as_deref()).0
}

/// What a respawned session keeps from its spawn: the model / effort flags of
/// `--tier` / `--model` (agent record `launch_flags`, ADR-010 amendment 2026-12-07), and
/// for a worker the ADR-019 permission boundary (with the web tools of `--web`, agent
/// record `web`), under the same fail-closed rule as `worker spawn`, on the
/// branch recorded at spawn ([`crate::worker::spawn_branch_refusal`]). Cursor
/// sessions (worker or not) keep `--trust` so a restored worktree does not re-prompt
/// "Trust this workspace".
fn guarded(rec: &SessionRecord, cmd: String, agents: &AgentsConfig) -> Result<String, RestoreError> {
    let doc = rec
        .cdamux_id
        .as_deref()
        .and_then(|id| state_get(StateKind::Agents, id).ok().flatten());
    let flags = doc
        .as_ref()
        .and_then(|v| v.get("launch_flags")?.as_str().map(str::to_string));
    let flag = |key: &str| doc.as_ref().and_then(|v| v.get(key)?.as_bool()).unwrap_or(false);
    let web = flag("web");
    let cmd = crate::tiers::with_launch_flags(&cmd, flags.as_deref());
    // The conversation lives in the account's config dir (PRD-513): refuse rather than
    // resume on another login when the label is gone. Only the recorded account counts:
    // a default set since then must not move an old session off its login.
    let account = match doc.as_ref().and_then(|v| v.get("account")?.as_str()) {
        Some(label) => crate::account::resolve_account(agents, &rec.agent, Some(label), None)
            .map_err(RestoreError::Boundary)?,
        None => None,
    };
    let with_account = |cmd: String| crate::account::with_account(&cmd, account.as_ref());
    if rec.role != "worker" {
        let trust = crate::adapter::capabilities(normalize_client_name(&rec.agent)).trust_on_restore;
        return Ok(with_account(if trust { format!("{cmd} --trust") } else { cmd }));
    }
    let client = normalize_client_name(&rec.agent);
    // `--guard=sandbox` is recorded: a restored worker keeps its sandbox. An old record
    // without it ran the text guard (Claude only, ADR-028).
    // A record without it is a Claude text-guard worker, or a non-Claude one spawned before
    // #688 (guarded another way then): that one resumes under the sandbox.
    let sandbox = flag("sandbox") || client != "claude";
    let refusal = if sandbox {
        crate::worker::sandbox_refusal(client).or_else(|| crate::worker::sandbox_account_refusal(true, account.as_ref()))
    } else {
        crate::worker::text_guard_refusal(client)
    }
    .or_else(|| crate::worker::setup_refusal(client, &cmd));
    if let Some(why) = refusal {
        return Err(RestoreError::Boundary(why));
    }
    let pinned = doc.as_ref().and_then(|v| v.get("branch")?.as_str());
    if let Some(why) = crate::worker::spawn_branch_refusal(client, pinned, &rec.cwd) {
        return Err(RestoreError::Boundary(why));
    }
    // `with_worker_permissions` only says no: name the bad opt-in entry, as spawn does.
    if client == "claude" {
        if let Ok(cfg) = crate::load_config() {
            crate::worker_optin::project_allow(&cfg.worker, &rec.cwd).map_err(RestoreError::Boundary)?;
        }
    }
    if sandbox {
        return crate::worker::with_sandbox_guard(&cmd, &rec.agent, &rec.name, &rec.cwd, web, account.as_ref(), &[])
            .map(with_account)
            .ok_or_else(|| RestoreError::Settings(crate::worker::permission_settings_error()));
    }
    crate::worker::with_worker_permissions_as(&cmd, &rec.agent, &rec.name, &rec.cwd, (web, flag("planner")))
        .map(with_account)
        .ok_or_else(|| RestoreError::Settings(crate::worker::permission_settings_error()))
}

/// Handoff file an orchestrator leaves before `cdamux restart <session> --fresh`:
/// `$CDAMUX_HOME/handoff/<agent id>.md`.
pub fn handoff_path(agent_id: &str) -> Option<PathBuf> {
    crate::paths::cdamux_state_dir("handoff").map(|d| d.join(format!("{agent_id}.md")))
}

/// Largest handoff typed into a first prompt (it rides one command-line argument).
const HANDOFF_MAX_BYTES: usize = 64 * 1024;

/// First prompt of a `restart --fresh`, checked before the live session is killed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreshStart {
    pub prompt: String,
    /// The default handoff file that was read: renamed `<agent id>.last.md` once the
    /// session runs, so a later rotation never replays it.
    consumed: Option<PathBuf>,
}

/// First prompt for `rec` on a new conversation: the orchestrator boot prompt, then the
/// handoff: the file given with `--handoff` (left in place), else [`handoff_path`] when
/// it exists. `Err`: `rec` is not an orchestrator, or the handoff is unreadable or too big.
pub fn fresh_start(rec: &SessionRecord, handoff: Option<&Path>) -> Result<FreshStart, RestoreError> {
    if rec.role != "orchestrator" {
        return Err(RestoreError::Fresh(format!(
            "{}: --fresh restarts an orchestrator session only (role {})",
            rec.name, rec.role
        )));
    }
    let id = rec.cdamux_id.as_deref().unwrap_or_default();
    let default = handoff_path(id).filter(|p| handoff.is_none() && p.is_file());
    let text = match handoff.or(default.as_deref()) {
        Some(p) => {
            let t = std::fs::read_to_string(p)
                .map_err(|e| RestoreError::Fresh(format!("handoff {}: {e}", p.display())))?;
            if t.len() > HANDOFF_MAX_BYTES {
                return Err(RestoreError::Fresh(format!(
                    "handoff {}: {} bytes (max {HANDOFF_MAX_BYTES}); keep pointers, not content",
                    p.display(),
                    t.len()
                )));
            }
            Some(t)
        }
        None => None,
    };
    // `rec.parent` is the tmux fork source; the agent parent lives in the agent record.
    let agent_parent = state_get(StateKind::Agents, id)
        .ok()
        .flatten()
        .and_then(|v| v.get("parent").and_then(|p| p.as_str()).filter(|p| !p.is_empty()).map(str::to_string));
    let global = crate::orch::agent_scope_is_global(id);
    let boot = match agent_parent {
        Some(parent) if !global => crate::orch::orch_boot_prompt_child(&parent),
        _ => crate::orch::orch_boot_prompt_for(global).to_string(),
    };
    let rotation = "You are the same orchestrator on a new conversation (`cdamux restart --fresh`): \
                    same agent id, same workers, same inbox. Nothing from the previous conversation \
                    is in your context.";
    let prompt = match text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => format!("{boot}\n\n{rotation}\n\n## Handoff from your previous conversation\n\n{t}"),
        None => format!(
            "{boot}\n\n{rotation} No handoff file was left: rebuild the picture from \
             `cdamux worker ls` and `cdamux msg read`."
        ),
    };
    Ok(FreshStart { prompt, consumed: default })
}

/// `cdamux restart <orchestrator session> --fresh` (ADR-009 amendment 2026-12-07): the
/// same orchestrator (agent id, tmux session, cwd, run, workers, launch flags) on a new
/// conversation: never the resume command; the first prompt is `start.prompt`. The
/// caller killed the live session. The record's conversation id is replaced (claude: a
/// new pre-assigned one; others: cleared until their session-start hook records it).
pub fn restore_fresh(
    rec: &SessionRecord,
    agents: &AgentsConfig,
    start: &FreshStart,
) -> Result<RestoreOutcome, RestoreError> {
    let command = guarded(rec, resolve_agent_command(agents, &rec.agent)?, agents)?;
    let (command, new_id) = with_claude_session_id(&command, Some(&rec.agent));
    let file = crate::worker::write_first_prompt(&rec.name, &start.prompt);
    let (command, paste_after) =
        crate::worker::with_first_prompt(&command, &rec.agent, Some(&start.prompt), file.as_deref());
    let rec = SessionRecord {
        agent_session_id: new_id,
        ..rec.clone()
    };
    let spawn = respawn_recorded(&rec, &command)?;
    lift_error(&rec);
    if paste_after {
        crate::send::send_to_session(&rec.name, start.prompt.trim(), true)
            .map_err(|e| RestoreError::Fresh(format!("first prompt paste failed: {e}")))?;
    }
    if let Some(p) = &start.consumed {
        let _ = std::fs::rename(p, p.with_extension("last.md"));
    }
    Ok(RestoreOutcome::Fresh {
        reason: "new conversation",
        spawn,
    })
}

/// Records with no live tmux session of that name, parents before children.
pub fn dormant(records: Vec<SessionRecord>, live: &HashSet<String>) -> Vec<SessionRecord> {
    parents_first(
        records
            .into_iter()
            .filter(|r| !live.contains(&r.name))
            .collect(),
    )
}

/// Stable sort so a fork parent present in `records` comes before its children
/// (its `@cdamux_parent` then names a live session again).
pub fn parents_first(mut records: Vec<SessionRecord>) -> Vec<SessionRecord> {
    let parent_of: HashMap<String, Option<String>> = records
        .iter()
        .map(|r| (r.name.clone(), r.parent.clone()))
        .collect();
    let depth = |name: &str| {
        let mut d = 0;
        let mut cur = parent_of.get(name).cloned().flatten();
        // Bounded walk: a parent cycle in hand-edited files must not hang.
        while let Some(p) = cur.filter(|_| d < parent_of.len()) {
            d += 1;
            cur = parent_of.get(&p).cloned().flatten();
        }
        d
    };
    records.sort_by_cached_key(|r| depth(&r.name));
    records
}

/// True when `agents/<id>.json` has `parent` in `parent_ids` and role is worker or
/// nested orchestrator (ADR-015: global → project orch → workers).
fn agent_is_child_of(cdamux_id: &str, parent_ids: &HashSet<String>) -> bool {
    match state_get(StateKind::Agents, cdamux_id) {
        Ok(Some(v)) => {
            let role = v.get("role").and_then(|r| r.as_str());
            let nested = role == Some("worker") || role == Some("orchestrator");
            nested
                && v.get("parent")
                    .and_then(|p| p.as_str())
                    .is_some_and(|p| parent_ids.contains(p))
        }
        _ => false,
    }
}

/// When registry `parent` is missing, fill it from agent-state `parent` → host so
/// `parents_first` and `@cdamux_parent` on restore still nest under the orch.
fn fill_missing_host_parents(records: &mut [SessionRecord]) {
    let host_of: HashMap<String, String> = records
        .iter()
        .filter_map(|r| r.cdamux_id.clone().map(|id| (id, r.name.clone())))
        .collect();
    for r in records.iter_mut() {
        if r.parent.is_some() {
            continue;
        }
        let Some(id) = r.cdamux_id.as_deref() else {
            continue;
        };
        if let Ok(Some(v)) = state_get(StateKind::Agents, id) {
            if let Some(pid) = v.get("parent").and_then(|p| p.as_str()) {
                if let Some(host) = host_of.get(pid) {
                    r.parent = Some(host.clone());
                }
            }
        }
    }
}

/// `root` plus its descendants: registry `parent` session names, and workers whose
/// agent `parent` is an agent id already in the set (ADR-011). Parents first.
pub fn restore_subtree(root: SessionRecord, all: Vec<SessionRecord>) -> Vec<SessionRecord> {
    let mut wanted: HashSet<String> = HashSet::from([root.name.clone()]);
    let mut agent_ids: HashSet<String> = root.cdamux_id.iter().cloned().collect();
    // Fixpoint: registry children of wanted hosts + agent-linked workers.
    loop {
        let before = wanted.len();
        for r in &all {
            if wanted.contains(&r.name) {
                if let Some(id) = &r.cdamux_id {
                    agent_ids.insert(id.clone());
                }
                continue;
            }
            let by_host = r.parent.as_ref().is_some_and(|p| wanted.contains(p));
            let by_agent = r
                .cdamux_id
                .as_deref()
                .is_some_and(|id| agent_is_child_of(id, &agent_ids));
            if by_host || by_agent {
                wanted.insert(r.name.clone());
                if let Some(id) = &r.cdamux_id {
                    agent_ids.insert(id.clone());
                }
            }
        }
        if wanted.len() == before {
            break;
        }
    }
    let mut out: Vec<SessionRecord> = all
        .into_iter()
        .filter(|r| wanted.contains(&r.name))
        .collect();
    if !out.iter().any(|r| r.name == root.name) {
        out.push(root);
    }
    fill_missing_host_parents(&mut out);
    parents_first(out)
}

/// Reported status of the record's agent. A record without `cdamux_id` is matched to the
/// agent docs by `host` (the newest status wins).
fn record_status(rec: &SessionRecord) -> Option<SessionState> {
    if let Some(id) = rec.cdamux_id.as_deref() {
        return load_reported_status(id);
    }
    state_list(StateKind::Agents)
        .into_iter()
        .filter(|(.., v)| v.get("host").and_then(|h| h.as_str()) == Some(rec.name.as_str()))
        .max_by_key(|(.., v)| v.get("status_ts").and_then(|t| t.as_u64()))
        .and_then(|(.., v)| status_from_value(&v))
}

/// True when the record's agent is finished: `done` (`cdamux msg --kind done`) or
/// `error` (crashed, finalized). Bulk restores (`--all`, an orchestrator's subtree)
/// leave it dormant (L7); `cdamux restore <name>` still revives it.
pub fn is_done_record(rec: &SessionRecord) -> bool {
    matches!(
        record_status(rec),
        Some(SessionState::Done | SessionState::Error)
    )
}

/// Split every session record for `restore --last-orch` into `(restored, left dormant)`,
/// parents first. Restored: `root` (the recorded global orchestrator, if any), agents in
/// flight (`working` / `needs_input`), and the sessions above them, which wait on their
/// reports. Another global orchestrator is never restored (ADR-015: one live global).
pub fn login_targets(
    root: Option<&str>,
    mut records: Vec<SessionRecord>,
) -> (Vec<SessionRecord>, Vec<SessionRecord>) {
    fill_missing_host_parents(&mut records);
    let records = parents_first(records);
    let is_root = |r: &SessionRecord| root == Some(r.name.as_str());
    let eligible = |r: &SessionRecord| !record_scope_is_global(r) && !is_done_record(r);
    let mut keep: HashSet<String> = records
        .iter()
        .filter(|r| {
            is_root(r)
                || (eligible(r)
                    && matches!(
                        record_status(r),
                        Some(SessionState::Working | SessionState::NeedsInput)
                    ))
        })
        .map(|r| r.name.clone())
        .collect();
    loop {
        let kept = || records.iter().filter(|r| keep.contains(&r.name));
        let hosts: HashSet<&str> = kept().filter_map(|r| r.parent.as_deref()).collect();
        let ids: HashSet<String> = kept()
            .filter_map(|r| state_get(StateKind::Agents, r.cdamux_id.as_deref()?).ok()?)
            .filter_map(|v| v.get("parent")?.as_str().map(str::to_string))
            .collect();
        let above: Vec<String> = records
            .iter()
            .filter(|r| !keep.contains(&r.name) && eligible(r))
            // An agent parent gets the reports, whatever its role. A host parent may only
            // be the fork source: orchestrators only.
            .filter(|r| {
                (r.role == "orchestrator" && hosts.contains(r.name.as_str()))
                    || r.cdamux_id.as_ref().is_some_and(|id| ids.contains(id))
            })
            .map(|r| r.name.clone())
            .collect();
        if above.is_empty() {
            break;
        }
        keep.extend(above);
    }
    records.into_iter().partition(|r| keep.contains(&r.name))
}

/// Registry record of the most recently updated `scope=global` orchestrator, if any.
/// Reboot path (`cdamux restore --last-orch`): restore this host and its resumable workers.
/// Prefers a live global host (ADR-015) over a newer dormant record.
pub fn last_global_orch_record() -> Option<SessionRecord> {
    let live = find_live_global_orchestrator().map(|(_, host)| host);
    pick_global_orch_record(live.as_deref())
}

/// `live_host`: tmux session of a live `scope=global` orch, when one exists.
/// Live host wins even if another global record has a newer `updated_ts`.
pub fn pick_global_orch_record(live_host: Option<&str>) -> Option<SessionRecord> {
    if let Some(host) = live_host.filter(|h| !h.is_empty()) {
        return session_registry::load(host).or_else(|| {
            session_registry::load_all()
                .into_iter()
                .find(|r| r.name == host)
        });
    }
    newest_recorded_global_orch()
}

fn newest_recorded_global_orch() -> Option<SessionRecord> {
    session_registry::load_all()
        .into_iter()
        .filter(|r| r.role == "orchestrator" && record_scope_is_global(r))
        .max_by_key(|r| r.updated_ts)
}

fn record_scope_is_global(rec: &SessionRecord) -> bool {
    rec.cdamux_id
        .as_deref()
        .and_then(|id| state_get(StateKind::Agents, id).ok().flatten())
        .and_then(|v| v.get("scope").and_then(|s| s.as_str()).map(str::to_string))
        .as_deref()
        == Some(ORCH_SCOPE_GLOBAL)
}

/// Records `cdamux restore <name>` should touch: an orchestrator expands to its
/// worker subtree (minus finished workers); anything else is the single record.
pub fn restore_targets(name: &str) -> Option<Vec<SessionRecord>> {
    let root = session_registry::load(name)?;
    if root.role == "orchestrator" {
        let subtree = restore_subtree(root, session_registry::load_all());
        // The named root is restored even when done: the user asked for it by name.
        Some(
            subtree
                .into_iter()
                .filter(|r| r.name == name || !is_done_record(r))
                .collect(),
        )
    } else {
        Some(vec![root])
    }
}

/// `@cdamux_state` of an agent mid-turn: `cdamux restart` leaves it alone without `--force`.
pub fn is_busy_state(raw: Option<&str>) -> bool {
    raw.is_some_and(|s| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "running" | "active" | "working" | "busy"
        )
    })
}

/// Busy when transitional `@cdamux_state` says so, or when `agents/<id>.json` reports
/// `working` (hooks write there; ADR-011 reported-wins).
fn is_busy_session(info: &SessionPaneInfo, record_id: Option<&str>) -> bool {
    // Agent CLI gone (fish / mise / direnv) for long enough: not busy.
    if pane_is_dead_agent(info) {
        return false;
    }
    if is_busy_state(info.hook_state.as_deref()) {
        return true;
    }
    let id = info.cdamux_id.as_deref().or(record_id);
    id.and_then(load_reported_status)
        .is_some_and(|s| s == SessionState::Working)
}

/// What `cdamux restart` does with each live record of `records` (dormant ones are
/// dropped): `Ok` = kill then [`restore_one`], `Err` = skip reason. Parents come first
/// and `current` (the client's session) last, so the client keeps its session the longest.
/// `live` is [`crate::list_panes_all`]: live sessions with their raw `@cdamux_state`.
pub fn restart_plan(
    records: Vec<SessionRecord>,
    live: &HashMap<String, SessionPaneInfo>,
    current: Option<&str>,
    force: bool,
) -> Vec<(SessionRecord, Result<(), &'static str>)> {
    let mut plan: Vec<_> = parents_first(
        records
            .into_iter()
            .filter(|r| live.contains_key(&r.name))
            .collect(),
    )
    .into_iter()
    .map(|r| {
        let info = &live[&r.name];
        let step = if is_home_session(&r.name) {
            Err("home session")
        } else if is_nav_session(&r.name) {
            Err("navigator session")
        } else if r.role == "shell" || r.agent == "shell" {
            Err("shell session")
        } else if !force && is_busy_session(info, r.cdamux_id.as_deref()) {
            Err("busy; --force restarts it")
        } else {
            Ok(())
        };
        (r, step)
    })
    .collect();
    plan.sort_by_key(|(r, _)| current == Some(r.name.as_str()));
    plan
}

/// Seconds a shell/`mise` pane must stay that way before we treat the agent as dead.
/// Avoids the spawn race where `#{pane_current_command}` is still `sh` wrapping the CLI.
pub const DEAD_AGENT_PANE_SECS: u32 = 10;

fn pane_is_dead_agent(info: &SessionPaneInfo) -> bool {
    // Foreground comm of fish/mise/direnv is dead even when tmux still reports
    // `cursor-agent` (`has_agent_process` is then already false). The shell that
    // owns `pane_pid` stays `fish` for the whole session, so that comm is not the signal.
    let proc_dead = info
        .proc_comm
        .as_deref()
        .is_some_and(crate::tmux::is_dead_pane_comm);
    let cmd_dead = info.saw_pane_command && !info.has_agent_process;
    (proc_dead || cmd_dead) && info.idle_seconds.is_some_and(|s| s >= DEAD_AGENT_PANE_SECS)
}

/// Recorded agent/worker/orch whose tmux host is live but the pane is only a
/// shell (or `mise` / `direnv`): mark `error` and inbox the parent (nudge).
/// Host is kept so `cdamux restore` / `restart --force` can resume.
/// Fail-open: IO / msg errors skip that row.
pub fn reap_dead_agent_panes(panes: &HashMap<String, SessionPaneInfo>) -> usize {
    let mut n = 0;
    for rec in session_registry::load_all() {
        if rec.role == "shell" || rec.agent == "shell" {
            continue;
        }
        let Some(info) = panes.get(&rec.name) else {
            continue;
        };
        if !pane_is_dead_agent(info) {
            continue;
        }
        let Some(id) = rec.cdamux_id.as_deref() else {
            continue;
        };
        let Ok(Some(v)) = state_get(StateKind::Agents, id) else {
            continue;
        };
        let status = v.get("status").and_then(|s| s.as_str()).unwrap_or("");
        if is_gc_agent_status(status) {
            continue;
        }
        // Force error even from sticky `blocked`: the process is gone.
        if state_append(
            StateKind::Agents,
            id,
            &serde_json::json!({"status": "error"}),
        )
        .is_err()
        {
            continue;
        }
        if let Some(parent) = v
            .get("parent")
            .and_then(|p| p.as_str())
            .filter(|p| !p.is_empty())
        {
            let text = format!(
                "agent process gone on {} (pane is shell/mise, CLI exited or mise untrusted). cdamux restore {}",
                rec.name, rec.name
            );
            let _ = msg_send(
                id,
                parent,
                "error",
                &text,
                None,
                None,
            );
        }
        n += 1;
    }
    tick_long_blocked();
    n
}

/// Q17: a worker `blocked` longer than this gets its orchestrator one reminder.
/// Checked by [`tick_long_blocked`]: pane-reaping passes and the hooks' `state tick`.
pub const BLOCKED_ALERT_SECS: u64 = 15 * 60;

/// Runs [`alert_long_blocked`] and the stuck detector ([`crate::stuck::alert_stuck`],
/// ADR-023 guard 6b) at most once a minute across processes (stamp file
/// `$CDAMUX_HOME/logs/blocked-alert.stamp`): the reap pass runs on every Fleet refresh
/// and hooks call `cdamux state tick` on every status write, while the scan reads every
/// agent record. Two racing passes cannot double-alert (claim under the record lock).
pub fn tick_long_blocked() {
    let Some(dir) = crate::paths::cdamux_state_dir("logs") else {
        return;
    };
    let stamp = dir.join("blocked-alert.stamp");
    let fresh = std::fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() < 60);
    if fresh || std::fs::create_dir_all(&dir).is_err() || std::fs::write(&stamp, b"").is_err() {
        return;
    }
    let now = session_registry::now_secs();
    let _ = alert_long_blocked(now);
    let _ = crate::stuck::alert_stuck_live(now);
}

/// Send each worker's parent one `error` when the worker has been `blocked` (unanswered
/// ask) for [`BLOCKED_ALERT_SECS`]: once per blocked episode (`blocked_alert_ts` set
/// under the record lock before sending). Records without `status_ts` are skipped.
/// `error`, not `report`: a report no longer wakes on its own (ADR-018 amendment
/// 2026-12-07), and the worker's sticky `blocked` survives its own `error`.
/// Returns the alerted worker ids.
pub fn alert_long_blocked(now: u64) -> Vec<String> {
    let mut out = Vec::new();
    for (id, _, v) in crate::state::state_list(StateKind::Agents) {
        let due = |v: &serde_json::Value| {
            let since = v.get("status_ts").and_then(|t| t.as_u64())?;
            let alerted = v.get("blocked_alert_ts").and_then(|t| t.as_u64()).unwrap_or(0);
            (v.get("role").and_then(|r| r.as_str()) == Some("worker")
                && v.get("status").and_then(|s| s.as_str()) == Some("blocked")
                && now.saturating_sub(since) >= BLOCKED_ALERT_SECS
                && alerted < since)
                .then_some(since)
        };
        let Some(parent) = v.get("parent").and_then(|p| p.as_str()).filter(|p| !p.is_empty())
        else {
            continue;
        };
        if due(&v).is_none() {
            continue;
        }
        let mut since = 0;
        let claimed = crate::state::state_update(StateKind::Agents, &id, |cur| {
            let mut cur = cur?;
            since = due(&cur)?;
            cur.as_object_mut()?.insert("blocked_alert_ts".into(), now.into());
            Some(cur)
        });
        if !matches!(claimed, Ok(true)) {
            continue;
        }
        let who = v.get("name").and_then(|n| n.as_str()).unwrap_or(&id);
        let text = format!(
            "worker {who} ({id}) blocked for {} min: its ask is unanswered. Answer it (cdamux msg send --to {id} --kind answer …) or escalate to the maintainer.",
            now.saturating_sub(since) / 60
        );
        let _ = msg_send(&id, parent, "error", &text, None, None);
        out.push(id);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
    use crate::paths::env_lock;
    use crate::spawn::PaneLayout;
    use crate::state::{initial_agent_value, state_append, state_set, StateKind};
    use crate::AgentEntry;

    fn entry(command: &str, resume: Option<&str>) -> Option<AgentEntry> {
        Some(AgentEntry {
            command: command.into(),
            resume: resume.map(str::to_string),
            ..Default::default()
        })
    }

    fn agents() -> AgentsConfig {
        AgentsConfig {
            default: "claude".into(),
            cursor: entry("cursor-agent", None),
            opencode: entry("", None),
            claude: entry("/opt/bin/claude --model opus", None),
            pi: entry("pi", None),
            antigravity: entry("agy", None),
            codex: entry("codex", None),
            grok: entry("grok", None),
            custom: Default::default(),
            factory: entry("droid", None),
            gemini: None,
        }
    }

    fn rec(name: &str, agent: &str, id: Option<&str>, parent: Option<&str>) -> SessionRecord {
        SessionRecord {
            name: name.into(),
            cwd: "/tmp".into(),
            agent: agent.into(),
            agent_session_id: id.map(str::to_string),
            cdamux_id: None,
            parent: parent.map(str::to_string),
            role: if agent == "shell" { "shell" } else { "agent" }.into(),
            layout: PaneLayout::Single,
            created_ts: 1,
            updated_ts: 1,
        }
    }

    /// #788: `restart --fresh` of a child orchestrator keeps the "ask your parent" rule.
    #[test]
    fn fresh_start_of_a_child_names_its_parent() {
        let _g = env_lock();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        state_set(
            StateKind::Agents,
            "a-ch1",
            &serde_json::json!({"id": "a-ch1", "role": "orchestrator", "parent": "a-glob"}),
        )
        .unwrap();
        let mut r = rec("c-ch", "claude", Some("u1"), None);
        r.cdamux_id = Some("a-ch1".into());
        r.role = "orchestrator".into();
        let out = fresh_start(&r, None);
        std::env::remove_var("CDAMUX_HOME");
        let p = out.unwrap().prompt;
        assert!(p.contains("--to a-glob --kind ask"), "{p}");
    }

    #[test]
    fn respawn_keeps_launch_flags_and_fresh_start_reads_the_handoff() {
        let _g = env_lock();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        state_set(
            StateKind::Agents,
            "a-fr1",
            &serde_json::json!({"id": "a-fr1", "role": "orchestrator", "launch_flags": "--model sonnet --effort low"}),
        )
        .unwrap();
        let mut r = rec("c-fr", "claude", Some("u1"), None);
        r.cdamux_id = Some("a-fr1".into());
        // A pinned model on the configured command gives way to the spawn-time choice.
        let cmd = guarded(&r, "/opt/bin/claude --model opus --resume u1".into(), &agents());
        // Not an orchestrator record: refused.
        let not_orch = fresh_start(&r, None);
        r.role = "orchestrator".into();
        let none = fresh_start(&r, None);
        let file = handoff_path("a-fr1").unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "PR #7 waits\n").unwrap();
        let default = fresh_start(&r, None);
        let other = home.path().join("other.md");
        std::fs::write(&other, "explicit").unwrap();
        let explicit = fresh_start(&r, Some(&other));
        std::fs::write(&other, "x".repeat(HANDOFF_MAX_BYTES + 1)).unwrap();
        let too_big = fresh_start(&r, Some(&other));
        let missing = fresh_start(&r, Some(&home.path().join("nope.md")));
        std::env::remove_var("CDAMUX_HOME");

        assert_eq!(cmd.unwrap(), "/opt/bin/claude --resume u1 --model sonnet --effort low");
        assert!(not_orch.unwrap_err().to_string().contains("orchestrator session only"));
        let none = none.unwrap();
        assert!(none.prompt.contains("cda-orchestrator") && none.prompt.contains("No handoff file"), "{none:?}");
        assert_eq!(none.consumed, None);
        let default = default.unwrap();
        assert!(default.prompt.ends_with("PR #7 waits"), "{default:?}");
        assert_eq!(default.consumed.as_deref(), Some(file.as_path()));
        // `--handoff` wins over the default file and is never consumed.
        let explicit = explicit.unwrap();
        assert!(explicit.prompt.ends_with("explicit") && explicit.consumed.is_none(), "{explicit:?}");
        assert!(too_big.unwrap_err().to_string().contains("max"));
        assert!(missing.is_err());
    }

    #[test]
    fn respawned_worker_keeps_web_tools_from_its_record() {
        let _g = env_lock();
        let home = tempfile::tempdir().unwrap();
        let wt = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        crate::worker::use_test_cda_hook();
        let settings = |id: &str, web: bool| {
            let doc = serde_json::json!({"id": id, "role": "worker", "web": web, "branch": ""});
            state_set(StateKind::Agents, id, &doc).unwrap();
            let mut r = rec(&format!("c-{id}"), "claude", Some("u1"), None);
            (r.cdamux_id, r.role, r.cwd) = (Some(id.into()), "worker".into(), wt.path().into());
            guarded(&r, "claude --resume u1".into(), &agents()).unwrap();
            std::fs::read_to_string(home.path().join(format!("settings/c-{id}.json"))).unwrap()
        };
        let (on, off) = (settings("a-web1", true), settings("a-web0", false));
        std::env::remove_var("CDAMUX_HOME");
        assert!(on.contains("\"WebFetch\"") && on.contains("\"WebSearch\""), "{on}");
        assert!(!off.contains("\"WebFetch\""), "{off}");
    }

    #[test]
    fn respawned_worker_keeps_planner_from_its_record() {
        let _g = env_lock();
        let home = tempfile::tempdir().unwrap();
        let wt = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        crate::worker::use_test_cda_hook();
        let settings = |id: &str, planner: bool| {
            let doc = serde_json::json!({"id": id, "role": "worker", "planner": planner, "branch": ""});
            state_set(StateKind::Agents, id, &doc).unwrap();
            let mut r = rec(&format!("c-{id}"), "claude", Some("u1"), None);
            (r.cdamux_id, r.role, r.cwd) = (Some(id.into()), "worker".into(), wt.path().into());
            guarded(&r, "claude --resume u1".into(), &agents()).unwrap();
            std::fs::read_to_string(home.path().join(format!("settings/c-{id}.json"))).unwrap()
        };
        let (on, off) = (settings("a-plan1", true), settings("a-plan0", false));
        std::env::remove_var("CDAMUX_HOME");
        assert!(on.contains("Bash(gh issue create *)") && on.contains("--issue-create"), "{on}");
        assert!(!off.contains("gh issue create") && !off.contains("--issue-create"), "{off}");
        let home_arg = format!("--cdamux-home={}", home.path().display());
        assert!(on.contains(&home_arg), "the guard gets the cdamux home: {on}");
    }

    #[test]
    fn respawned_worker_pushes_only_its_spawn_branch() {
        let _g = env_lock();
        let home = tempfile::tempdir().unwrap();
        let wt = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        crate::worker::use_test_cda_hook();
        let git = |args: &[&str]| {
            let ok = Command::new("git").arg("-C").arg(wt.path()).args(args).status().unwrap();
            assert!(ok.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "worker/r1/x"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "i"]);
        git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        let restore = |id: &str, branch: Option<&str>| {
            let mut doc = serde_json::json!({"id": id, "role": "worker"});
            if let Some(b) = branch {
                doc["branch"] = b.into();
            }
            state_set(StateKind::Agents, id, &doc).unwrap();
            let mut r = rec(&format!("c-{id}"), "claude", Some("u1"), None);
            (r.cdamux_id, r.role, r.cwd) = (Some(id.into()), "worker".into(), wt.path().into());
            let out = guarded(&r, "claude --resume u1".into(), &agents()).map_err(|e| e.to_string());
            let settings = std::fs::read_to_string(home.path().join(format!("settings/c-{id}.json")));
            (out, settings.unwrap_or_default())
        };
        let same = restore("a-br0", Some("worker/r1/x"));
        let unpinned = restore("a-br1", None);
        // An invalid opt-in entry of this project is named in the refusal.
        let config = home.path().join("config.toml");
        let toml = format!("schema_version = 1\n[worker.projects.\"{}\"]\nallow = [\"pnpm exec\"]\n", wt.path().display());
        std::fs::write(&config, toml).unwrap();
        let previous = std::env::var_os("CDAMUX_CONFIG");
        std::env::set_var("CDAMUX_CONFIG", &config);
        let bad_entry = restore("a-br3", Some("worker/r1/x"));
        match previous {
            Some(v) => std::env::set_var("CDAMUX_CONFIG", v),
            None => std::env::remove_var("CDAMUX_CONFIG"),
        }
        git(&["switch", "-q", "-c", "release/1.0"]);
        let moved = restore("a-br2", Some("worker/r1/x"));
        std::env::remove_var("CDAMUX_HOME");

        let err = bad_entry.0.unwrap_err();
        assert!(err.contains("\"pnpm exec\"") && bad_entry.1.is_empty(), "{err}");

        // The guard's argv: own branch, default branch.
        assert!(same.0.is_ok() && same.1.contains("'worker/r1/x' 'main'"), "{same:?}");
        let err = unpinned.0.unwrap_err();
        assert!(err.contains("no spawn branch") && unpinned.1.is_empty(), "{err}");
        let err = moved.0.unwrap_err();
        assert!(err.contains("release/1.0") && err.contains("worker/r1/x") && moved.1.is_empty(), "{err}");
    }

    #[test]
    fn respawned_claude_worker_without_sandbox_record_keeps_the_text_guard() {
        let _g = env_lock();
        let home = tempfile::tempdir().unwrap();
        let wt = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        crate::worker::use_test_cda_hook();
        let cfg = agents();
        // An agent doc written before #688 may carry `unguarded: true`: ignored on read.
        let doc = serde_json::json!({"id": "a-ug0", "role": "worker", "branch": "", "unguarded": true});
        state_set(StateKind::Agents, "a-ug0", &doc).unwrap();
        let mut r = rec("c-a-ug0", "claude", Some("u1"), None);
        (r.cdamux_id, r.role, r.cwd) = (Some("a-ug0".into()), "worker".into(), wt.path().into());
        let cmd = guarded(&r, "claude --resume u1".into(), &cfg).unwrap();
        let file = home.path().join("settings/c-a-ug0.json");
        let settings = std::fs::read_to_string(&file).unwrap();
        std::env::remove_var("CDAMUX_HOME");
        let quoted = crate::worker::shell_single_quote(&file.to_string_lossy());
        assert_eq!(cmd, format!("claude --resume u1 --permission-mode dontAsk --settings {quoted}"));
        assert!(settings.contains("PreToolUse"), "{settings}");
    }

    #[test]
    fn respawned_session_keeps_its_account_and_refuses_a_lost_one() {
        let _g = env_lock();
        let (home, wt, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::env::set_var("CDAMUX_HOME", home.path());
        crate::worker::use_test_cda_hook();
        let mut cfg = agents();
        let claude = cfg.claude.as_mut().unwrap();
        claude.accounts.insert("perso".into(), dir.path().display().to_string());
        // A default set after the session started must not move it to another login.
        claude.default_account = Some("perso".into());
        let restore = |cfg: &AgentsConfig, id: &str, role: &str, account: Option<&str>| {
            let doc = serde_json::json!({"id": id, "role": role, "account": account, "branch": ""});
            state_set(StateKind::Agents, id, &doc).unwrap();
            let mut r = rec(&format!("c-{id}"), "claude", Some("u1"), None);
            (r.cdamux_id, r.role, r.cwd) = (Some(id.into()), role.into(), wt.path().into());
            guarded(&r, "claude --resume u1".into(), cfg)
        };
        let prefix = format!("env CLAUDE_CONFIG_DIR={} claude --resume u1", crate::worker::shell_single_quote(&dir.path().to_string_lossy()));
        let worker = restore(&cfg, "a-ac1", "worker", Some("perso")).unwrap();
        assert!(worker.starts_with(&prefix) && worker.contains("--permission-mode dontAsk"), "{worker}");
        assert!(restore(&cfg, "a-ac2", "orchestrator", Some("perso")).unwrap().starts_with(&prefix));
        let old = restore(&cfg, "a-ac3", "worker", None).unwrap();
        assert!(old.starts_with("claude --resume u1") && !old.contains("CLAUDE_CONFIG_DIR"), "{old}");
        cfg.claude.as_mut().unwrap().accounts.clear();
        let err = restore(&cfg, "a-ac1", "worker", Some("perso")).unwrap_err().to_string();
        std::env::remove_var("CDAMUX_HOME");
        assert!(err.contains("unknown account 'perso'"), "{err}");
    }

    #[test]
    fn respawned_codex_worker_relinks_its_account_login_or_is_refused() {
        let _g = env_lock();
        let (home, wt, acct) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::env::set_var("CDAMUX_HOME", home.path());
        let mut cfg = agents();
        cfg.codex.as_mut().unwrap().accounts.insert("perso".into(), acct.path().display().to_string());
        let doc = serde_json::json!({"id": "a-cx1", "role": "worker", "account": "perso", "branch": "", "sandbox": true});
        state_set(StateKind::Agents, "a-cx1", &doc).unwrap();
        let mut r = rec("c-cx1", "codex", Some("u1"), None);
        (r.cdamux_id, r.role, r.cwd) = (Some("a-cx1".into()), "worker".into(), wt.path().into());
        // No file login in the account home: refused, never a silent fall back to the user's.
        let lost = guarded(&r, "codex resume u1".into(), &cfg).unwrap_err().to_string();
        std::fs::write(acct.path().join("auth.json"), "{}").unwrap();
        let back = guarded(&r, "codex resume u1".into(), &cfg);
        std::env::remove_var("CDAMUX_HOME");
        assert!(lost.contains("auth.json is missing"), "{lost}");
        // Rendering needs codex >= 0.173 and a test binary outside the temp dirs: the link
        // check is skipped (visibly) on a host without them; the refusal above always runs.
        match back {
            Ok(_) => assert_eq!(
                std::fs::read_link(home.path().join("codex/c-cx1/auth.json")).unwrap(),
                acct.path().join("auth.json")
            ),
            Err(e) => eprintln!("skip link check: {e}"),
        }
    }

    #[test]
    fn respawned_non_claude_worker_without_sandbox_record_never_gets_the_text_guard() {
        let _g = env_lock();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        let restore = |id: &str, agent: &str| {
            state_set(StateKind::Agents, id, &serde_json::json!({"id": id, "role": "worker"})).unwrap();
            let mut r = rec(&format!("c-{id}"), agent, Some("u1"), None);
            (r.cdamux_id, r.role) = (Some(id.into()), "worker".into());
            guarded(&r, format!("{agent} --session u1"), &agents())
        };
        // Only Claude ever ran the text guard: an old record of another client resumes under
        // the sandbox, never through the text guard.
        let refused = restore("a-oc0", "opencode");
        let cursor = restore("a-cu0", "cursor");
        for r in [&refused, &cursor] {
            assert!(r.as_ref().err().is_none_or(|e| !e.to_string().contains("--guard=text covers")), "{r:?}");
        }
        // A plain (non-worker) opencode session is not a worker: no boundary applies.
        let mut plain = rec("c-oc", "opencode", Some("u1"), None);
        plain.cdamux_id = None;
        let plain = guarded(&plain, "opencode --session u1".into(), &agents());
        std::env::remove_var("CDAMUX_HOME");
        assert_eq!(plain.unwrap(), "opencode --session u1");
    }

    #[test]
    fn resume_command_defaults_custom_and_none() {
        let a = agents();
        // Default keeps the configured executable and its flags.
        assert_eq!(
            resume_command(&a, "claude", "u1").as_deref(),
            Some("/opt/bin/claude --model opus --resume u1")
        );
        assert_eq!(
            resume_command(&a, "cursor", "c1").as_deref(),
            Some("cursor-agent --resume=c1")
        );
        // Flags on `command` stay in front of the built-in `--resume={id}`.
        let mut pinned = agents();
        pinned.cursor = entry("cursor-agent --model grok-4.7-high-fast", None);
        assert_eq!(
            resume_command(&pinned, "cursor", "c1").as_deref(),
            Some("cursor-agent --model grok-4.7-high-fast --resume=c1")
        );
        // Empty command → agent id as executable.
        assert_eq!(
            resume_command(&a, "opencode", "s1").as_deref(),
            Some("opencode --session s1")
        );
        assert_eq!(
            resume_command(&a, "agy", "u-1").as_deref(),
            Some("agy --conversation u-1")
        );
        assert_eq!(resume_command(&a, "pi", "x"), None);
        assert_eq!(resume_command(&a, "nope", "x"), None);

        let mut a = agents();
        a.claude = entry("claude", Some("cl -r {id} --x"));
        a.cursor = entry("cursor-agent", Some(""));
        a.pi = entry("pi", Some("pi --continue {id}"));
        assert_eq!(
            resume_command(&a, "claude", "u1").as_deref(),
            Some("cl -r u1 --x")
        );
        assert_eq!(resume_command(&a, "cursor", "c1"), None);
        assert_eq!(
            resume_command(&a, "pi", "p1").as_deref(),
            Some("pi --continue p1")
        );
    }

    #[test]
    fn plan_resume_fresh_shell_and_live() {
        let a = agents();
        let p = |r: &SessionRecord, live| plan(r, &a, live, &[]).unwrap();
        assert_eq!(
            p(&rec("c", "claude", Some("u1"), None), true),
            Plan::SkipLive
        );
        assert_eq!(
            p(&rec("c", "claude", Some("u1"), None), false),
            Plan::Resume("/opt/bin/claude --model opus --resume u1".into())
        );
        assert_eq!(
            p(&rec("c", "cursor", None, None), false),
            Plan::Fresh {
                command: "cursor-agent".into(),
                reason: "no id"
            }
        );
        // An id that could inject shell syntax is treated as missing.
        assert_eq!(
            p(&rec("c", "cursor", Some("x; rm -rf ~"), None), false),
            Plan::Fresh {
                command: "cursor-agent".into(),
                reason: "no id"
            }
        );
        assert_eq!(
            p(&rec("c", "pi", Some("p1"), None), false),
            Plan::Fresh {
                command: "pi".into(),
                reason: "no resume command"
            }
        );
        assert_eq!(
            p(&rec("c", "shell", None, None), false),
            Plan::Resume(default_shell_command())
        );
        assert!(matches!(
            plan(&rec("c", "gone", Some("x"), None), &a, false, &[]),
            Err(SpawnError::UnknownAgent(_))
        ));
    }

    /// #532: a pre-assigned claude id with no transcript relaunches fresh; one with a
    /// transcript (in any root) resumes; no `projects` dir anywhere resumes as before.
    #[test]
    fn plan_relaunches_a_claude_id_that_never_started() {
        let _g = env_lock();
        let (home, cfg, acct) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        // A row written before #532: the stored JSON still loads as is.
        let json = r#"{"name":"c-w","cwd":"/tmp","agent":"claude","agent_session_id":"u-new",
            "cdamux_id":"a-w","parent":null,"role":"worker","layout":"single","created_ts":1,"updated_ts":1}"#;
        let old: SessionRecord = serde_json::from_str(json).unwrap();
        let a = agents();
        let p = |r: &SessionRecord, roots: &[PathBuf]| plan(r, &a, false, roots).unwrap();
        let roots = [cfg.path().to_path_buf(), acct.path().to_path_buf()];
        let unknown = p(&old, &roots);
        std::fs::create_dir_all(cfg.path().join("projects/-tmp")).unwrap();
        let never = p(&old, &roots);
        let started = acct.path().join("projects/-hdd-x");
        std::fs::create_dir_all(&started).unwrap();
        std::fs::write(started.join("u-new.jsonl"), "{}\n").unwrap();
        let resumed = p(&old, &roots);
        // Only claude pre-assigns ids: other agents' ids come from a started session.
        let cursor = p(&rec("c", "cursor", Some("c9"), None), &roots);

        // The relaunch replays the first prompt `worker spawn` wrote for this session.
        std::env::set_var("CDAMUX_HOME", home.path());
        let first = crate::worker::write_first_prompt("c-w", "do #532").unwrap();
        let worker_cmd = with_recorded_first_prompt(&old, "claude --session-id n1");
        let plain = with_recorded_first_prompt(&SessionRecord { role: "agent".into(), ..old.clone() }, "claude");
        std::env::remove_var("CDAMUX_HOME");

        assert_eq!(unknown, Plan::Resume("/opt/bin/claude --model opus --resume u-new".into()));
        assert_eq!(never, Plan::Relaunch("/opt/bin/claude --model opus".into()));
        assert_eq!(resumed, Plan::Resume("/opt/bin/claude --model opus --resume u-new".into()));
        assert_eq!(cursor, Plan::Resume("cursor-agent --resume=c9".into()));
        let quoted = crate::worker::shell_single_quote(&first.to_string_lossy());
        assert_eq!(worker_cmd, format!("claude --session-id n1 \"$(cat {quoted})\""));
        assert_eq!(plain, "claude");
    }

    #[test]
    fn restart_plan_skips_busy_shell_home_and_dormant_current_last() {
        let state = |s: Option<&str>| SessionPaneInfo {
            hook_state: s.map(str::to_string),
            ..Default::default()
        };
        let live: HashMap<String, SessionPaneInfo> = [
            ("a-cur", state(None)),
            ("b-busy", state(Some("running"))),
            ("c-idle", state(Some("idle"))),
            ("d-shell", state(None)),
            ("cdamux", state(None)),
            ("e-child", state(Some("waiting"))),
        ]
        .into_iter()
        .map(|(n, s)| (n.to_string(), s))
        .collect();
        let records = vec![
            rec("a-cur", "claude", None, None),
            rec("b-busy", "claude", None, None),
            rec("c-idle", "cursor", None, None),
            rec("d-shell", "shell", None, None),
            rec("cdamux", "claude", None, None),
            rec("e-child", "claude", None, Some("c-idle")),
            rec("f-dormant", "claude", None, None),
        ];
        let steps = |force| -> Vec<(String, Result<(), &'static str>)> {
            restart_plan(records.clone(), &live, Some("a-cur"), force)
                .into_iter()
                .map(|(r, s)| (r.name, s))
                .collect()
        };
        let plan = steps(false);
        let names: Vec<&str> = plan.iter().map(|(n, _)| n.as_str()).collect();
        assert!(!names.contains(&"f-dormant"));
        assert_eq!(names.last(), Some(&"a-cur"), "current session last");
        let pos = |n: &str| names.iter().position(|x| *x == n).unwrap();
        assert!(pos("c-idle") < pos("e-child"), "parents first");
        let step = |p: &[(String, Result<(), &'static str>)], n: &str| {
            p.iter().find(|(x, _)| x == n).unwrap().1
        };
        assert_eq!(step(&plan, "b-busy"), Err("busy; --force restarts it"));
        assert_eq!(step(&plan, "d-shell"), Err("shell session"));
        assert_eq!(step(&plan, "cdamux"), Err("home session"));
        assert_eq!(step(&plan, "c-idle"), Ok(()));
        assert_eq!(step(&plan, "e-child"), Ok(()));
        let forced = steps(true);
        assert_eq!(step(&forced, "b-busy"), Ok(()));
        assert_eq!(
            step(&forced, "cdamux"),
            Err("home session"),
            "--force never kills home"
        );
        assert!(
            is_busy_state(Some(" Working "))
                && !is_busy_state(Some("done"))
                && !is_busy_state(None)
        );
    }

    #[test]
    fn restart_plan_restarts_worker_role_and_dead_agent_pane() {
        let live: HashMap<String, SessionPaneInfo> = [
            (
                "c-w",
                SessionPaneInfo {
                    hook_state: Some("working".into()),
                    saw_pane_command: true,
                    has_agent_process: false,
                    idle_seconds: Some(super::DEAD_AGENT_PANE_SECS),
                    ..Default::default()
                },
            ),
            (
                "c-ok",
                SessionPaneInfo {
                    hook_state: Some("working".into()),
                    saw_pane_command: true,
                    has_agent_process: true,
                    ..Default::default()
                },
            ),
        ]
        .into_iter()
        .map(|(n, s)| (n.to_string(), s))
        .collect();
        let mut worker = rec("c-w", "claude", None, None);
        worker.role = "worker".into();
        let mut live_agent = rec("c-ok", "claude", None, None);
        live_agent.role = "worker".into();
        let plan = restart_plan(vec![worker, live_agent], &live, None, false);
        let step = |n: &str| plan.iter().find(|(r, _)| r.name == n).unwrap().1;
        assert_eq!(
            step("c-w"),
            Ok(()),
            "dead pane is not a shell skip and not busy"
        );
        assert_eq!(step("c-ok"), Err("busy; --force restarts it"));
        assert_eq!(
            restart_plan(vec![rec("c-ok", "claude", None, None)], &live, None, true)[0].1,
            Ok(())
        );
    }

    #[test]
    fn restart_plan_skips_reported_working_without_hook_state() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let id = "a-rep1";
        state_set(
            StateKind::Agents,
            id,
            &initial_agent_value(id, "claude", "s-rep", "agent", None),
        )
        .unwrap();
        state_append(
            StateKind::Agents,
            id,
            &serde_json::json!({"status": "working"}),
        )
        .unwrap();

        let live: HashMap<String, SessionPaneInfo> = [(
            "s-rep".to_string(),
            SessionPaneInfo {
                hook_state: None,
                cdamux_id: Some(id.into()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect();
        let mut record = rec("s-rep", "claude", None, None);
        record.cdamux_id = Some(id.into());
        let plan = restart_plan(vec![record.clone()], &live, None, false);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].1, Err("busy; --force restarts it"));
        assert_eq!(restart_plan(vec![record], &live, None, true)[0].1, Ok(()));
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn dormant_skips_live_and_orders_parents_first() {
        let records = vec![
            rec("a-child", "claude", None, Some("z-root")),
            rec("b-grandchild", "claude", None, Some("a-child")),
            rec("live", "claude", None, None),
            rec("z-root", "claude", None, None),
            rec("orphan", "claude", None, Some("gone")),
            rec("cyc1", "claude", None, Some("cyc2")),
            rec("cyc2", "claude", None, Some("cyc1")),
        ];
        let live: HashSet<String> = ["live".to_string()].into();
        let names: Vec<String> = dormant(records, &live)
            .into_iter()
            .map(|r| r.name)
            .collect();
        let pos = |n: &str| names.iter().position(|x| x == n).unwrap();
        assert!(!names.contains(&"live".to_string()));
        assert_eq!(names.len(), 6);
        assert!(pos("z-root") < pos("a-child") && pos("a-child") < pos("b-grandchild"));
    }

    #[test]
    fn restore_subtree_by_registry_parent_orders_orch_then_workers() {
        let orch = SessionRecord {
            role: "orchestrator".into(),
            cdamux_id: Some("a-orch".into()),
            ..rec("c-orch", "claude", Some("oid"), None)
        };
        let w1 = SessionRecord {
            role: "worker".into(),
            cdamux_id: Some("a-w1".into()),
            ..rec("c-w1", "claude", Some("w1"), Some("c-orch"))
        };
        let w2 = SessionRecord {
            role: "worker".into(),
            cdamux_id: Some("a-w2".into()),
            ..rec("c-w2", "claude", Some("w2"), Some("c-orch"))
        };
        let other = rec("c-other", "claude", None, None);
        let names: Vec<String> = restore_subtree(orch.clone(), vec![w2, other, w1, orch])
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names[0], "c-orch");
        assert!(names.contains(&"c-w1".into()) && names.contains(&"c-w2".into()));
        assert!(!names.contains(&"c-other".into()));
        assert_eq!(names.len(), 3);
    }

    #[test]
    fn long_blocked_worker_alerts_its_parent_once_per_episode() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        std::env::set_var("TMUX_TMPDIR", dir.path());
        state_set(StateKind::Agents, "a-par", &serde_json::json!({"id": "a-par", "role": "orchestrator"})).unwrap();
        state_set(StateKind::Agents, "a-blk", &serde_json::json!({"id": "a-blk", "role": "worker", "parent": "a-par", "name": "api"})).unwrap();
        state_append(StateKind::Agents, "a-blk", &serde_json::json!({"status": "blocked"})).unwrap();
        let since = state_get(StateKind::Agents, "a-blk").unwrap().unwrap()["status_ts"].as_u64().unwrap();

        assert!(alert_long_blocked(since + BLOCKED_ALERT_SECS - 1).is_empty(), "not yet 15 min");
        assert_eq!(alert_long_blocked(since + BLOCKED_ALERT_SECS), ["a-blk"]);
        assert!(alert_long_blocked(since + 2 * BLOCKED_ALERT_SECS).is_empty(), "one alert per episode");
        let inbox = std::fs::read_to_string(dir.path().join("inbox/a-par.jsonl")).unwrap();
        assert_eq!(inbox.lines().count(), 1);
        assert!(inbox.contains("worker api (a-blk) blocked for 15 min"), "{inbox}");
        // An `error` (it must wake at once), and the worker keeps its open ask.
        assert!(inbox.contains(r#""kind":"error""#), "{inbox}");
        assert_eq!(state_get(StateKind::Agents, "a-blk").unwrap().unwrap()["status"], "blocked");

        std::env::remove_var("TMUX_TMPDIR");
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn is_done_record_reads_agent_status() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let with_id = |name: &str, id: &str| SessionRecord {
            cdamux_id: Some(id.into()),
            ..rec(name, "claude", None, None)
        };
        state_set(
            StateKind::Agents,
            "a-done",
            &serde_json::json!({"id": "a-done", "status": "done"}),
        )
        .unwrap();
        state_set(
            StateKind::Agents,
            "a-idle",
            &serde_json::json!({"id": "a-idle", "status": "idle"}),
        )
        .unwrap();
        state_set(
            StateKind::Agents,
            "a-err",
            &serde_json::json!({"id": "a-err", "status": "error"}),
        )
        .unwrap();
        assert!(is_done_record(&with_id("c-done", "a-done")));
        assert!(is_done_record(&with_id("c-err", "a-err")));
        assert!(!is_done_record(&with_id("c-idle", "a-idle")));
        assert!(!is_done_record(&with_id("c-none", "a-missing")));
        assert!(!is_done_record(&rec("c-noid", "claude", None, None)));
        // No `cdamux_id`: matched by `host`.
        state_set(
            StateKind::Agents,
            "a-host",
            &serde_json::json!({"id": "a-host", "host": "c-noid", "status": "done"}),
        )
        .unwrap();
        assert!(is_done_record(&rec("c-noid", "claude", None, None)));
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn login_targets_keeps_root_in_flight_and_their_orchestrators() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let agent = |name: &str, role: &str, parent: &str, status: &str| {
            let id = format!("a-{name}");
            state_set(
                StateKind::Agents,
                &id,
                &serde_json::json!({"id": id, "host": name, "parent": parent, "status": status}),
            )
            .unwrap();
            SessionRecord {
                role: role.into(),
                cdamux_id: Some(id),
                ..rec(name, "claude", None, None)
            }
        };
        let records = vec![
            agent("root", "orchestrator", "", "idle"),
            agent("busy-orch", "orchestrator", "a-root", "idle"),
            agent("idle-orch", "orchestrator", "a-root", "idle"),
            agent("working", "worker", "a-busy-orch", "working"),
            agent("asking", "worker", "a-root", "needs_input"),
            agent("idle", "worker", "a-root", "idle"),
            agent("blocked", "worker", "a-root", "blocked"),
            rec("no-status", "claude", None, Some("root")),
        ];
        let (kept, skipped) = login_targets(Some("root"), records);
        let names = |v: Vec<SessionRecord>| {
            let mut n: Vec<String> = v.into_iter().map(|r| r.name).collect();
            n.sort();
            n
        };
        assert_eq!(names(kept), ["asking", "busy-orch", "root", "working"]);
        assert_eq!(names(skipped), ["blocked", "idle", "idle-orch", "no-status"]);

        // No global record: a parentless orchestrator and a plain session with workers.
        let records = vec![
            agent("lone-orch", "orchestrator", "", "idle"),
            agent("lone-worker", "worker", "a-lone-orch", "working"),
            agent("plain", "agent", "", "idle"),
            agent("plain-worker", "worker", "a-plain", "working"),
            agent("done-orch", "orchestrator", "", "done"),
            agent("orphan", "worker", "a-done-orch", "working"),
        ];
        let (kept, skipped) = login_targets(None, records);
        std::env::remove_var("CDAMUX_HOME");
        assert_eq!(
            names(kept),
            ["lone-orch", "lone-worker", "orphan", "plain", "plain-worker"]
        );
        assert_eq!(names(skipped), ["done-orch"]);
    }

    /// `restore_one` and `restore_fresh` share it: a respawned `error` agent is `idle`.
    #[test]
    fn lift_error_clears_only_sticky_error() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let with_id = |id: &str| SessionRecord {
            cdamux_id: Some(id.into()),
            ..rec("c", "claude", None, None)
        };
        for (id, status) in [("a-err", "error"), ("a-blk", "blocked"), ("a-done", "done")] {
            state_set(StateKind::Agents, id, &serde_json::json!({"id": id, "status": status})).unwrap();
            lift_error(&with_id(id));
        }
        lift_error(&with_id("a-missing"));
        let status = |id: &str| state_get(StateKind::Agents, id).unwrap().map(|v| v["status"].clone());
        let got = [status("a-err"), status("a-blk"), status("a-done"), status("a-missing")];
        std::env::remove_var("CDAMUX_HOME");

        assert_eq!(
            got,
            [Some("idle".into()), Some("blocked".into()), Some("done".into()), None]
        );
    }

    #[test]
    fn restore_subtree_includes_worker_via_agent_parent() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let orch = SessionRecord {
            role: "orchestrator".into(),
            cdamux_id: Some("a-orch".into()),
            ..rec("c-orch", "claude", None, None)
        };
        // Registry parent missing; agent state still links the worker.
        let worker = SessionRecord {
            role: "worker".into(),
            cdamux_id: Some("a-w".into()),
            ..rec("c-w", "claude", Some("wid"), None)
        };
        state_set(
            StateKind::Agents,
            "a-w",
            &initial_agent_value("a-w", "claude", "c-w", "worker", Some("a-orch")),
        )
        .unwrap();
        let names: Vec<String> = restore_subtree(orch.clone(), vec![worker, orch])
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, vec!["c-orch".to_string(), "c-w".to_string()]);
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn restore_subtree_two_levels_global_project_orch_worker() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let global = SessionRecord {
            role: "orchestrator".into(),
            cdamux_id: Some("a-global".into()),
            ..rec("c-global", "claude", None, None)
        };
        // Registry parent missing; agent parent links project orch → global, worker → project.
        let project = SessionRecord {
            role: "orchestrator".into(),
            cdamux_id: Some("a-proj".into()),
            ..rec("c-proj", "claude", None, None)
        };
        let worker = SessionRecord {
            role: "worker".into(),
            cdamux_id: Some("a-w".into()),
            ..rec("c-w", "claude", None, None)
        };
        state_set(
            StateKind::Agents,
            "a-proj",
            &initial_agent_value(
                "a-proj",
                "claude",
                "c-proj",
                "orchestrator",
                Some("a-global"),
            ),
        )
        .unwrap();
        state_set(
            StateKind::Agents,
            "a-w",
            &initial_agent_value("a-w", "claude", "c-w", "worker", Some("a-proj")),
        )
        .unwrap();
        let names: Vec<String> = restore_subtree(global.clone(), vec![worker, project, global])
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(
            names,
            vec![
                "c-global".to_string(),
                "c-proj".to_string(),
                "c-w".to_string()
            ]
        );
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn restore_targets_expands_orchestrator_only() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let orch = SessionRecord {
            role: "orchestrator".into(),
            cdamux_id: Some("a-orch".into()),
            ..rec("c-orch", "claude", None, None)
        };
        let worker = SessionRecord {
            role: "worker".into(),
            cdamux_id: Some("a-w".into()),
            ..rec("c-w", "claude", None, Some("c-orch"))
        };
        let plain = rec("c-plain", "claude", None, None);
        session_registry::record(&orch).unwrap();
        session_registry::record(&worker).unwrap();
        session_registry::record(&plain).unwrap();
        let orch_names: Vec<String> = restore_targets("c-orch")
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(orch_names, vec!["c-orch".to_string(), "c-w".to_string()]);
        assert_eq!(
            restore_targets("c-plain")
                .unwrap()
                .into_iter()
                .map(|r| r.name)
                .collect::<Vec<_>>(),
            vec!["c-plain".to_string()]
        );
        assert!(restore_targets("missing").is_none());
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn last_global_orch_record_picks_newest_global() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let old = SessionRecord {
            role: "orchestrator".into(),
            cdamux_id: Some("a-old".into()),
            updated_ts: 10,
            ..rec("c-old-global", "cursor", Some("sid-old"), None)
        };
        let newest = SessionRecord {
            role: "orchestrator".into(),
            cdamux_id: Some("a-new".into()),
            updated_ts: 50,
            ..rec("c-global", "cursor", Some("sid-new"), None)
        };
        let project = SessionRecord {
            role: "orchestrator".into(),
            cdamux_id: Some("a-proj".into()),
            updated_ts: 99,
            ..rec("c-proj", "cursor", Some("sid-p"), None)
        };
        session_registry::record(&old).unwrap();
        session_registry::record(&newest).unwrap();
        session_registry::record(&project).unwrap();
        state_set(
            StateKind::Agents,
            "a-old",
            &serde_json::json!({"id":"a-old","role":"orchestrator","scope":"global","status":"error","host":""}),
        )
        .unwrap();
        state_set(
            StateKind::Agents,
            "a-new",
            &serde_json::json!({"id":"a-new","role":"orchestrator","scope":"global","status":"working","host":"c-global"}),
        )
        .unwrap();
        state_set(
            StateKind::Agents,
            "a-proj",
            &serde_json::json!({"id":"a-proj","role":"orchestrator","status":"error","host":""}),
        )
        .unwrap();
        let got = pick_global_orch_record(None).expect("global orch");
        assert_eq!(got.name, "c-global");
        assert_eq!(got.cdamux_id.as_deref(), Some("a-new"));
        let live = pick_global_orch_record(Some("c-old-global")).expect("live wins");
        assert_eq!(live.name, "c-old-global");
        assert_eq!(live.cdamux_id.as_deref(), Some("a-old"));
        assert!(
            pick_global_orch_record(Some("c-missing-live")).is_none(),
            "live host with no registry must not fall back to a newer dormant"
        );
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn reap_dead_agent_panes_marks_error_and_inboxes_parent() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        state_set(
            StateKind::Agents,
            "a-orch-reap",
            &initial_agent_value(
                "a-orch-reap",
                "claude",
                "c-reap-orch-no-tmux",
                "orchestrator",
                None,
            ),
        )
        .unwrap();
        state_set(
            StateKind::Agents,
            "a-dead",
            &initial_agent_value(
                "a-dead",
                "cursor",
                "c-fil-diag",
                "worker",
                Some("a-orch-reap"),
            ),
        )
        .unwrap();
        state_append(
            StateKind::Agents,
            "a-dead",
            &serde_json::json!({"status": "working"}),
        )
        .unwrap();
        state_set(
            StateKind::Agents,
            "a-live",
            &initial_agent_value("a-live", "cursor", "c-alive", "worker", Some("a-orch-reap")),
        )
        .unwrap();
        state_append(
            StateKind::Agents,
            "a-live",
            &serde_json::json!({"status": "working"}),
        )
        .unwrap();
        let mut dead = rec("c-fil-diag", "cursor", None, Some("c-reap-orch-no-tmux"));
        dead.role = "worker".into();
        dead.cdamux_id = Some("a-dead".into());
        let mut live = rec("c-alive", "cursor", None, Some("c-reap-orch-no-tmux"));
        live.role = "worker".into();
        live.cdamux_id = Some("a-live".into());
        session_registry::record(&dead).unwrap();
        session_registry::record(&live).unwrap();

        let panes: HashMap<String, SessionPaneInfo> = [
            (
                "c-fil-diag".to_string(),
                SessionPaneInfo {
                    saw_pane_command: true,
                    has_agent_process: false,
                    idle_seconds: Some(DEAD_AGENT_PANE_SECS),
                    ..Default::default()
                },
            ),
            (
                "c-alive".to_string(),
                SessionPaneInfo {
                    saw_pane_command: true,
                    has_agent_process: true,
                    idle_seconds: Some(DEAD_AGENT_PANE_SECS),
                    ..Default::default()
                },
            ),
        ]
        .into_iter()
        .collect();

        assert_eq!(reap_dead_agent_panes(&panes), 1);
        let dead_st = state_get(StateKind::Agents, "a-dead").unwrap().unwrap();
        assert_eq!(dead_st["status"], "error");
        let live_st = state_get(StateKind::Agents, "a-live").unwrap().unwrap();
        assert_eq!(live_st["status"], "working");
        let inbox = crate::msg::read_inbox_all("a-orch-reap").unwrap();
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].kind, "error");
        assert!(inbox[0].text.contains("c-fil-diag"));
        assert_eq!(reap_dead_agent_panes(&panes), 0, "idempotent once error");

        let mut mise = rec("c-mise", "cursor", None, Some("c-reap-orch-no-tmux"));
        mise.role = "worker".into();
        mise.cdamux_id = Some("a-mise".into());
        state_set(
            StateKind::Agents,
            "a-mise",
            &initial_agent_value("a-mise", "cursor", "c-mise", "worker", Some("a-orch-reap")),
        )
        .unwrap();
        state_append(
            StateKind::Agents,
            "a-mise",
            &serde_json::json!({"status": "working"}),
        )
        .unwrap();
        session_registry::record(&mise).unwrap();
        let mut panes = panes;
        panes.insert(
            "c-mise".into(),
            SessionPaneInfo {
                saw_pane_command: true,
                has_agent_process: false,
                idle_seconds: Some(DEAD_AGENT_PANE_SECS),
                ..Default::default()
            },
        );
        // Fresh spawn: pane still `sh` wrapping the CLI — do not reap.
        let mut fresh = rec("c-fresh", "cursor", None, Some("c-reap-orch-no-tmux"));
        fresh.role = "worker".into();
        fresh.cdamux_id = Some("a-fresh".into());
        state_set(
            StateKind::Agents,
            "a-fresh",
            &initial_agent_value(
                "a-fresh",
                "cursor",
                "c-fresh",
                "worker",
                Some("a-orch-reap"),
            ),
        )
        .unwrap();
        state_append(
            StateKind::Agents,
            "a-fresh",
            &serde_json::json!({"status": "working"}),
        )
        .unwrap();
        session_registry::record(&fresh).unwrap();
        panes.insert(
            "c-fresh".into(),
            SessionPaneInfo {
                saw_pane_command: true,
                has_agent_process: false,
                idle_seconds: Some(0),
                ..Default::default()
            },
        );
        assert_eq!(reap_dead_agent_panes(&panes), 1);
        assert_eq!(
            state_get(StateKind::Agents, "a-mise").unwrap().unwrap()["status"],
            "error"
        );
        assert_eq!(
            state_get(StateKind::Agents, "a-fresh").unwrap().unwrap()["status"],
            "working",
            "idle 0 shell pane is spawn, not death"
        );
        std::env::remove_var("CDAMUX_HOME");
    }
}

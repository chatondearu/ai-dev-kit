//! Spawn tmux sessions with configured agent commands.

use crate::client_name::normalize_client_name;
use crate::paths::explicit_cdamux_home;
use crate::session_manage::is_home_session;
use crate::session_registry::{self, now_secs, SessionRecord};
use crate::state::{
    generate_agent_id, initial_agent_value, random_bytes, state_append, state_get, state_set,
    StateKind,
};
use crate::tmux::pane_target;
use crate::{AgentEntry, AgentsConfig};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SpawnError {
    #[error("unknown agent '{0}' (configure [agents.{0}] in config)")]
    UnknownAgent(String),
    #[error("path does not exist: {0}")]
    PathNotFound(PathBuf),
    #[error("path is not a directory: {0}")]
    NotDirectory(PathBuf),
    #[error("tmux new-session failed")]
    TmuxFailed,
    #[error("tmux: {0}")]
    Tmux(String),
}

/// skzv-style session name for interoperability.
pub fn session_name_for_path(path: &Path) -> String {
    let base = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "session".to_string());
    // tmux itself maps `.` and `:` to `_` (they are target separators).
    format!("c-{}", base.replace(['.', ':'], "_"))
}

pub(crate) fn agent_entry<'a>(agents: &'a AgentsConfig, name: &str) -> Option<&'a AgentEntry> {
    crate::adapter::get(normalize_client_name(name))
        .and_then(|a| a.config(agents))
        .or_else(|| agents.custom.get(name))
}

/// The client a `--agent <name>` runs: `acp` for a block with `client = "acp"` (a free block,
/// or a built-in slot such as `[agents.gemini]` that opts into ACP), else the product name of
/// the built-in slot (an unknown name passes through).
pub fn client_of<'a>(agents: &AgentsConfig, name: &'a str) -> &'a str {
    match agent_entry(agents, name).and_then(|e| e.client.as_deref()) {
        Some("acp") => "acp",
        _ => normalize_client_name(name),
    }
}

pub fn resolve_agent_command(agents: &AgentsConfig, name: &str) -> Result<String, SpawnError> {
    let product = normalize_client_name(name);
    match agent_entry(agents, product) {
        Some(entry) => Ok(agent_executable(&entry.command, product)),
        None => Err(SpawnError::UnknownAgent(name.to_string())),
    }
}

fn agent_executable(command: &str, agent_id: &str) -> String {
    if command.is_empty() {
        agent_id.to_string()
    } else {
        command.to_string()
    }
}

pub fn default_agent_name(agents: &AgentsConfig) -> String {
    agents.default.clone()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnOutcome {
    Created,
    /// The session runs but its restore-registry write failed (fail-open).
    CreatedUnrecorded(String),
}

impl SpawnOutcome {
    /// Suffix for a status line: empty, or the registry warning.
    pub fn note(&self) -> String {
        match self {
            Self::Created => String::new(),
            Self::CreatedUnrecorded(e) => format!(" (not recorded for restore: {e})"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneLayout {
    #[default]
    Single,
    Horizontal,
    Vertical,
}

pub fn default_shell_command() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "bash".to_string())
}

/// Optional role / run / parent-agent overrides for worker and orchestrator spawns.
#[derive(Debug, Clone, Default)]
pub struct SpawnExtra<'a> {
    /// `@cdamux_role` and agent `role` (default: agent/shell from label).
    pub role: Option<&'a str>,
    /// `@cdamux_run` and agent `run`.
    pub run: Option<&'a str>,
    /// Agent-state `parent` (agent id). When set, skips registry lookup of `parent` session.
    pub parent_agent_id: Option<&'a str>,
    /// Optional logical name (worker spawn `<name>`) stored on the agent doc.
    pub name: Option<&'a str>,
    /// Model / effort flags already on the command (`--tier`, `--model`), stored on the
    /// agent doc as `launch_flags` so restore keeps them (ADR-010 amendment 2026-12-07).
    pub launch_flags: Option<&'a str>,
    /// Worker spawned with `--web`: stored on the agent doc as `web: true` so restore keeps
    /// the web tools (ADR-019 amendment 2026-12-07).
    pub web: bool,
    /// Worker spawned with `--planner` (may run `gh issue create`): stored as
    /// `planner: true` so restore keeps it (ADR-019 amendment 2026-12-11).
    pub planner: bool,
    /// Worker spawned with `--guard=sandbox`: stored as `sandbox: true` so restore keeps the
    /// OS sandbox around the client (ADR-028).
    pub sandbox: bool,
    /// Claude account label (PRD-513): stored as `account` so restore and the child
    /// workers of this agent keep it.
    pub account: Option<&'a str>,
    /// A worker's own branch at spawn (empty when detached): stored as `branch`, the only
    /// one restore accepts (ADR-019 amendment 2026-12-10).
    pub branch: Option<&'a str>,
    /// Drop tmux's stderr (`spawn --json`): it names socket paths a remote caller must not see.
    pub quiet: bool,
}

/// Primary pane runs `primary_command`; optional split adds a second pane with a shell.
/// `parent` (fork source) becomes `@cdamux_parent` so the Fleet nests the new session.
/// A labelled session is recorded in the restore registry (ADR-009); `claude` gets a
/// pre-assigned `--session-id` so it can be resumed on the same conversation.
pub fn spawn_tmux_session_with_layout(
    session_name: &str,
    path: &Path,
    primary_command: &str,
    layout: PaneLayout,
    switch_to_session: bool,
    agent_label: Option<&str>,
    parent: Option<&str>,
) -> Result<SpawnOutcome, SpawnError> {
    spawn_tmux_session_ex(
        session_name,
        path,
        primary_command,
        layout,
        switch_to_session,
        agent_label,
        parent,
        SpawnExtra::default(),
    )
}

/// Like [`spawn_tmux_session_with_layout`] with role / run / parent-agent overrides.
pub fn spawn_tmux_session_ex(
    session_name: &str,
    path: &Path,
    primary_command: &str,
    layout: PaneLayout,
    switch_to_session: bool,
    agent_label: Option<&str>,
    parent: Option<&str>,
    extra: SpawnExtra<'_>,
) -> Result<SpawnOutcome, SpawnError> {
    let agent_label = agent_label.map(normalize_client_name);
    // A record still naming this free session is stale: finalize it so the new agent
    // is the only one claiming the host (ghost orchestrators sharing `c-global`, Q8).
    if agent_label.is_some() && !crate::send::tmux_has_session(session_name).unwrap_or(true) {
        let _ = crate::state_finalize::finalize_session_host(session_name);
    }
    let cdamux_id = agent_label.and_then(|_| generate_agent_id());
    let (primary_command, agent_session_id) =
        with_claude_session_id(primary_command, agent_label);
    let primary_command =
        with_agent_id_env(&primary_command, cdamux_id.as_deref(), extra.role);
    create_tmux_session(
        session_name,
        path,
        &primary_command,
        layout,
        switch_to_session,
        agent_label,
        parent,
        cdamux_id.as_deref(),
        &extra,
    )?;
    write_agent_state(session_name, agent_label, parent, cdamux_id.as_deref(), &extra);
    let rec = registry_record(
        session_name,
        path,
        agent_label,
        parent,
        layout,
        agent_session_id,
        cdamux_id,
        &extra,
    );
    Ok(record_outcome(rec))
}

/// Recreate a recorded session as-is (same name, cwd, layout, links) running
/// `primary_command`; the record keeps its `created_ts`, `updated_ts` is bumped.
/// No `--session-id` is added here: the caller built the exact command (restore).
pub(crate) fn respawn_recorded(rec: &SessionRecord, primary_command: &str) -> Result<SpawnOutcome, SpawnError> {
    let primary_command =
        with_agent_id_env(primary_command, rec.cdamux_id.as_deref(), Some(rec.role.as_str()));
    // The registry record has no run: it lives in the agent state, restore `@cdamux_run` from there.
    let run = rec
        .cdamux_id
        .as_deref()
        .and_then(|id| state_get(StateKind::Agents, id).ok().flatten())
        .and_then(|doc| doc["run"].as_str().map(str::to_string));
    let extra = SpawnExtra {
        role: Some(rec.role.as_str()),
        run: run.as_deref(),
        ..Default::default()
    };
    create_tmux_session(
        &rec.name,
        &rec.cwd,
        &primary_command,
        rec.layout,
        false,
        Some(&rec.agent),
        rec.parent.as_deref(),
        rec.cdamux_id.as_deref(),
        &extra,
    )?;
    // Merge, do not replace: append-only keys (status, resume ids, …) must survive restore.
    refresh_agent_state_on_restore(
        &rec.name,
        Some(rec.agent.as_str()),
        rec.parent.as_deref(),
        rec.cdamux_id.as_deref(),
        &extra,
    );
    let mut rec = rec.clone();
    rec.updated_ts = now_secs();
    Ok(record_outcome(Some(rec)))
}

fn record_outcome(rec: Option<SessionRecord>) -> SpawnOutcome {
    match rec.map(|r| session_registry::record(&r)) {
        Some(Err(e)) => SpawnOutcome::CreatedUnrecorded(e.to_string()),
        _ => SpawnOutcome::Created,
    }
}

/// The spawner's SSH agent socket, else the one in the tmux server's global environment.
pub(crate) fn ssh_auth_sock() -> Option<String> {
    std::env::var("SSH_AUTH_SOCK").ok().filter(|s| !s.is_empty()).or_else(|| {
        let out = Command::new("tmux").args(["show-environment", "-g", "SSH_AUTH_SOCK"]).output().ok()?;
        // `-SSH_AUTH_SOCK` (removed) has no `=`; an unknown variable fails with no stdout.
        let line = String::from_utf8(out.stdout).ok()?;
        line.trim_end().strip_prefix("SSH_AUTH_SOCK=").filter(|s| !s.is_empty()).map(str::to_string)
    })
}

fn create_tmux_session(
    session_name: &str,
    path: &Path,
    primary_command: &str,
    layout: PaneLayout,
    switch_to_session: bool,
    agent_label: Option<&str>,
    parent: Option<&str>,
    cdamux_id: Option<&str>,
    extra: &SpawnExtra<'_>,
) -> Result<(), SpawnError> {
    if !path.exists() {
        return Err(SpawnError::PathNotFound(path.to_path_buf()));
    }
    if !path.is_dir() {
        return Err(SpawnError::NotDirectory(path.to_path_buf()));
    }

    let shell = default_shell_command();
    let quiet = |c: &mut Command| {
        if extra.quiet {
            c.stderr(std::process::Stdio::null());
        }
    };
    let mut new_session = Command::new("tmux");
    new_session.args(["new-session", "-d", "-s", session_name, "-c", &path.to_string_lossy()]);
    // One state home for every pane (#391): the shell, its hooks and later panes all
    // inherit the spawner's explicit home instead of whatever the tmux server had.
    if let Some(home) = explicit_cdamux_home() {
        new_session.arg("-e").arg(format!("CDAMUX_HOME={}", home.display()));
    }
    // tmux's `update-environment` marks SSH_AUTH_SOCK removed in a session created by a
    // client without it; `-e` wins over that (ADR-019 amendment 2026-12-16 (b)).
    if let Some(sock) = ssh_auth_sock() {
        new_session.arg("-e").arg(format!("SSH_AUTH_SOCK={sock}"));
    }
    if let Some(v) = worker_cargo_incremental(extra.role, std::env::var("CARGO_INCREMENTAL").ok().as_deref()) {
        new_session.arg("-e").arg(format!("CARGO_INCREMENTAL={v}"));
    }
    new_session.arg(&shell);
    quiet(&mut new_session);
    let status = new_session
        .status()
        .map_err(|e| SpawnError::Tmux(e.to_string()))?;

    if !status.success() {
        return Err(SpawnError::TmuxFailed);
    }
    crate::session_manage::neutralize_detach_on_destroy();

    if let Some(id) = cdamux_id {
        let mut set_env = Command::new("tmux");
        set_env.args(["set-environment", "-t", session_name, "CDAMUX_AGENT_ID", id]);
        quiet(&mut set_env);
        let _ = set_env.status();
    }

    if primary_command != shell {
        let mut send_keys = Command::new("tmux");
        send_keys.args(["send-keys", "-t", &pane_target(session_name), primary_command, "Enter"]);
        quiet(&mut send_keys);
        let send = send_keys
            .status()
            .map_err(|e| SpawnError::Tmux(e.to_string()))?;
        if !send.success() {
            return Err(SpawnError::TmuxFailed);
        }
    }

    if layout != PaneLayout::Single {
        apply_pane_split(session_name, layout)?;
    }

    for (option, value) in link_options(agent_label, parent, cdamux_id, extra) {
        let mut set_option = Command::new("tmux");
        set_option.args(["set-option", "-t", session_name, option, value]);
        quiet(&mut set_option);
        let _ = set_option.status();
    }

    if switch_to_session && std::env::var_os("TMUX").is_some() {
        let _ = Command::new("tmux")
            .args(["switch-client", "-t", session_name])
            .status();
    }
    Ok(())
}

/// `CARGO_INCREMENTAL` for a worker: 0 by default (the EDR scans every written file, and
/// incremental builds write thousands), the spawner's own non-empty value when it set one.
/// `None` for every other role, so the owner's and orchestrators' builds are untouched.
pub(crate) fn worker_cargo_incremental(role: Option<&str>, explicit: Option<&str>) -> Option<String> {
    (role == Some("worker")).then(|| explicit.filter(|v| !v.is_empty()).unwrap_or("0").to_string())
}

/// Prefix the pane command so the agent process sees `CDAMUX_AGENT_ID`, the resolved
/// `CDAMUX_HOME` (and for orchestrators `CDA_ROLE`) even when the shell started before
/// `set-environment` or its rc files reset the env.
fn with_agent_id_env(command: &str, cdamux_id: Option<&str>, role: Option<&str>) -> String {
    let mut prefix = String::new();
    if let Some(home) = cdamux_id.filter(|s| !s.is_empty()).and(explicit_cdamux_home()) {
        prefix.push_str("CDAMUX_HOME=");
        prefix.push_str(&crate::worker::shell_single_quote(&home.to_string_lossy()));
        prefix.push(' ');
    }
    if role == Some("orchestrator") {
        prefix.push_str("CDA_ROLE=orchestrator ");
    }
    if let Some(id) = cdamux_id.filter(|s| !s.is_empty()) {
        prefix.push_str("CDAMUX_AGENT_ID=");
        prefix.push_str(id);
        prefix.push(' ');
    }
    if prefix.is_empty() {
        command.to_string()
    } else {
        format!("{prefix}{command}")
    }
}

/// Resolve a fork parent's tmux session name to its agent id (ADR-011 §1).
/// Missing registry / id → `None` (persist JSON null until the parent is known).
fn parent_agent_id(parent_session: Option<&str>) -> Option<String> {
    parent_session.and_then(|name| session_registry::load(name)?.cdamux_id)
}

fn write_agent_state(
    session_name: &str,
    agent_label: Option<&str>,
    parent: Option<&str>,
    cdamux_id: Option<&str>,
    extra: &SpawnExtra<'_>,
) {
    let (Some(id), Some(client)) = (cdamux_id, agent_label) else {
        return;
    };
    let role = resolve_role(agent_label, extra);
    let parent_id = extra
        .parent_agent_id
        .map(str::to_string)
        .or_else(|| parent_agent_id(parent));
    let mut value = initial_agent_value(id, client, session_name, role, parent_id.as_deref());
    if let Some(run) = extra.run.filter(|s| !s.is_empty()) {
        value
            .as_object_mut()
            .map(|m| m.insert("run".into(), serde_json::Value::String(run.into())));
    }
    for (key, v) in [("name", extra.name), ("launch_flags", extra.launch_flags), ("account", extra.account)] {
        if let Some(v) = v.filter(|s| !s.is_empty()) {
            value
                .as_object_mut()
                .map(|m| m.insert(key.into(), serde_json::Value::String(v.into())));
        }
    }
    // Kept even when empty: absent means "spawned before the pin", which restore refuses.
    if let Some(b) = extra.branch {
        value.as_object_mut().map(|m| m.insert("branch".into(), serde_json::Value::String(b.into())));
    }
    for (key, on) in [("web", extra.web), ("planner", extra.planner), ("sandbox", extra.sandbox)] {
        if on {
            value.as_object_mut().map(|m| m.insert(key.into(), serde_json::Value::Bool(true)));
        }
    }
    if state_set(StateKind::Agents, id, &value).is_ok() {
        crate::events::emit_lifecycle("spawn", id, Some(&value));
    }
}

/// On restore: refresh `host` and fill only missing baseline fields so keys added via
/// `cdamux state append` (status, resume ids, …) survive (ADR-011 resilience).
fn refresh_agent_state_on_restore(
    session_name: &str,
    agent_label: Option<&str>,
    parent: Option<&str>,
    cdamux_id: Option<&str>,
    extra: &SpawnExtra<'_>,
) {
    let (Some(id), Some(client)) = (cdamux_id, agent_label) else {
        return;
    };
    let role = resolve_role(agent_label, extra);
    let parent_id = extra
        .parent_agent_id
        .map(str::to_string)
        .or_else(|| parent_agent_id(parent));
    let baseline = initial_agent_value(id, client, session_name, role, parent_id.as_deref());
    match state_get(StateKind::Agents, id) {
        Ok(Some(existing)) => {
            let patch = match (&existing, &baseline) {
                (serde_json::Value::Object(ex), serde_json::Value::Object(base)) => {
                    let mut patch = serde_json::Map::new();
                    if let Some(host) = base.get("host") {
                        patch.insert("host".into(), host.clone());
                    }
                    for (k, v) in base {
                        if k != "host" && !ex.contains_key(k) {
                            patch.insert(k.clone(), v.clone());
                        }
                    }
                    serde_json::Value::Object(patch)
                }
                _ => baseline,
            };
            let _ = state_append(StateKind::Agents, id, &patch);
        }
        _ => {
            let _ = state_set(StateKind::Agents, id, &baseline);
        }
    }
}

/// A client that pre-assigns its conversation id (claude: `--session-id <uuid>`) → command
/// plus that argument, and the uuid; other agents untouched.
/// No uuid source (no `/dev/urandom`) → no pre-assign rather than a failed spawn.
pub(crate) fn with_claude_session_id(command: &str, agent_label: Option<&str>) -> (String, Option<String>) {
    let adapter = agent_label
        .and_then(crate::adapter::get)
        .filter(|a| a.capabilities().preassigned_session_id);
    match adapter.zip(adapter.and_then(|_| uuid_v4())) {
        Some((a, id)) => {
            let spec = crate::adapter::SpawnSpec { command, session_id: Some(&id), ..Default::default() };
            (a.spawn(&spec), Some(id))
        }
        None => (command.to_string(), None),
    }
}

/// Random RFC 4122 v4 uuid from `/dev/urandom` (no extra crate).
fn uuid_v4() -> Option<String> {
    let mut b = random_bytes::<16>()?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Some(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

/// Registry entry for a spawned session; `None` for the home session and unlabelled
/// spawns (nothing to restore). Orch workers never reach this path (`cdamux run` launches them).
fn registry_record(
    name: &str,
    path: &Path,
    agent_label: Option<&str>,
    parent: Option<&str>,
    layout: PaneLayout,
    agent_session_id: Option<String>,
    cdamux_id: Option<String>,
    extra: &SpawnExtra<'_>,
) -> Option<SessionRecord> {
    let agent = agent_label?;
    if is_home_session(name) || crate::session_manage::is_nav_session(name) {
        return None;
    }
    let now = now_secs();
    Some(SessionRecord {
        name: name.to_string(),
        cwd: path.to_path_buf(),
        agent: normalize_client_name(agent).to_string(),
        agent_session_id,
        cdamux_id,
        parent: parent.map(str::to_string),
        role: resolve_role(agent_label, extra).to_string(),
        layout,
        created_ts: now,
        updated_ts: now,
    })
}

fn role_for(agent_label: Option<&str>) -> &'static str {
    if agent_label == Some("shell") {
        "shell"
    } else {
        "agent"
    }
}

fn resolve_role<'a>(agent_label: Option<&str>, extra: &SpawnExtra<'a>) -> &'a str {
    extra.role.unwrap_or_else(|| role_for(agent_label))
}

/// Session user options set at spawn: agent label, role, stable id, run, and the fork parent.
fn link_options<'a>(
    agent_label: Option<&'a str>,
    parent: Option<&'a str>,
    cdamux_id: Option<&'a str>,
    extra: &SpawnExtra<'a>,
) -> Vec<(&'static str, &'a str)> {
    let mut out = Vec::new();
    if let Some(label) = agent_label {
        out.push(("@cdamux_agent", label));
    }
    out.push(("@cdamux_role", resolve_role(agent_label, extra)));
    if let Some(id) = cdamux_id {
        out.push(("@cdamux_id", id));
    }
    if let Some(p) = parent {
        out.push(("@cdamux_parent", p));
    }
    if let Some(run) = extra.run.filter(|s| !s.is_empty()) {
        out.push(("@cdamux_run", run));
    }
    out
}

fn apply_pane_split(session_name: &str, layout: PaneLayout) -> Result<(), SpawnError> {
    let flag = match layout {
        PaneLayout::Single => return Ok(()),
        PaneLayout::Horizontal => "-h",
        PaneLayout::Vertical => "-v",
    };
    // Session target = active pane of the current window (independent of base-index);
    // split-window already starts the default shell in the new pane.
    let status = Command::new("tmux")
        .args(["split-window", flag, "-t", &pane_target(session_name)])
        .status()
        .map_err(|e| SpawnError::Tmux(e.to_string()))?;
    if !status.success() {
        return Err(SpawnError::TmuxFailed);
    }
    Ok(())
}

/// Agent slots of `AgentsConfig`, sorted like [`configured_agent_ids`].
pub const AGENT_IDS: [&str; 9] = ["antigravity", "claude", "codex", "cursor", "factory", "gemini", "grok", "opencode", "pi"];

/// `[agents.<id>]` exists and is not `enabled = false` (ADR-022).
pub fn agent_enabled(agents: &AgentsConfig, id: &str) -> bool {
    agent_entry(agents, id).is_some_and(|e| e.enabled)
}

/// Enabled agents, offered by the interactive pickers (spawn, New session).
pub fn configured_agent_ids(agents: &AgentsConfig) -> Vec<String> {
    let mut out: Vec<String> = AGENT_IDS
        .iter()
        .filter(|id| agent_enabled(agents, id))
        .map(|id| id.to_string())
        .collect();
    if out.is_empty() {
        out.push(agents.default.clone());
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AgentsConfig;

    #[test]
    fn session_name_replaces_tmux_separators() {
        assert_eq!(session_name_for_path(Path::new("/x/web.app")), "c-web_app");
        assert_eq!(session_name_for_path(Path::new("/x/a:b")), "c-a_b");
    }

    #[test]
    fn agent_id_env_adds_cda_role_only_for_orchestrator() {
        let _g = crate::paths::env_lock();
        std::env::set_var("CDAMUX_HOME", "/st ate");
        let h = "CDAMUX_HOME='/st ate' ";
        assert_eq!(
            with_agent_id_env("claude", Some("a-orch1"), Some("orchestrator")),
            format!("{h}CDA_ROLE=orchestrator CDAMUX_AGENT_ID=a-orch1 claude")
        );
        assert_eq!(
            with_agent_id_env("claude", Some("a-work1"), Some("worker")),
            format!("{h}CDAMUX_AGENT_ID=a-work1 claude")
        );
        assert_eq!(
            with_agent_id_env("claude", Some("a-agent"), Some("agent")),
            format!("{h}CDAMUX_AGENT_ID=a-agent claude")
        );
        assert_eq!(
            with_agent_id_env("claude", Some("a-x"), None),
            format!("{h}CDAMUX_AGENT_ID=a-x claude")
        );
        // No agent id (plain shell spawn): no home prefix, the pane env carries it.
        assert_eq!(
            with_agent_id_env("claude", None, Some("orchestrator")),
            "CDA_ROLE=orchestrator claude"
        );
        assert_eq!(with_agent_id_env("claude", None, Some("worker")), "claude");
        // The XDG fallback is never propagated.
        std::env::remove_var("CDAMUX_HOME");
        assert_eq!(with_agent_id_env("claude", Some("a-x"), None), "CDAMUX_AGENT_ID=a-x claude");
    }

    #[test]
    fn cargo_incremental_is_off_for_workers_only() {
        assert_eq!(worker_cargo_incremental(Some("worker"), None).as_deref(), Some("0"));
        assert_eq!(worker_cargo_incremental(Some("worker"), Some("")).as_deref(), Some("0"));
        assert_eq!(worker_cargo_incremental(Some("worker"), Some("1")).as_deref(), Some("1"));
        assert_eq!(worker_cargo_incremental(Some("orchestrator"), None), None);
        assert_eq!(worker_cargo_incremental(None, None), None);
    }

    #[test]
    fn fork_sets_parent_and_agent_role() {
        let extra = SpawnExtra::default();
        assert_eq!(
            link_options(Some("claude"), Some("c-main"), Some("a-7f3k2"), &extra),
            vec![
                ("@cdamux_agent", "claude"),
                ("@cdamux_role", "agent"),
                ("@cdamux_id", "a-7f3k2"),
                ("@cdamux_parent", "c-main"),
            ]
        );
        assert_eq!(
            link_options(Some("shell"), None, None, &extra),
            vec![("@cdamux_agent", "shell"), ("@cdamux_role", "shell")]
        );
        let worker = SpawnExtra {
            role: Some("worker"),
            run: Some("r-abc12"),
            ..Default::default()
        };
        assert_eq!(
            link_options(Some("claude"), Some("c-orch"), Some("a-w1"), &worker),
            vec![
                ("@cdamux_agent", "claude"),
                ("@cdamux_role", "worker"),
                ("@cdamux_id", "a-w1"),
                ("@cdamux_parent", "c-orch"),
                ("@cdamux_run", "r-abc12"),
            ]
        );
    }

    #[test]
    fn parent_agent_id_resolves_registry_or_null() {
        use crate::paths::env_lock;
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        assert_eq!(parent_agent_id(None), None);
        assert_eq!(parent_agent_id(Some("c-missing")), None);
        session_registry::record(&session_registry::SessionRecord {
            name: "c-main".into(),
            cwd: "/tmp/p".into(),
            agent: "claude".into(),
            agent_session_id: None,
            cdamux_id: Some("a-parent".into()),
            parent: None,
            role: "agent".into(),
            layout: PaneLayout::Single,
            created_ts: 1,
            updated_ts: 1,
        })
        .unwrap();
        assert_eq!(parent_agent_id(Some("c-main")).as_deref(), Some("a-parent"));
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn restore_refresh_preserves_appended_fields() {
        use crate::paths::env_lock;
        use crate::state::state_get;
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());

        let id = "a-keep1";
        let extra = SpawnExtra::default();
        write_agent_state("c-old", Some("claude"), None, Some(id), &extra);
        state_append(
            StateKind::Agents,
            id,
            &serde_json::json!({"status": "idle", "resume_id": "conv-9"}),
        )
        .unwrap();

        refresh_agent_state_on_restore("c-new", Some("claude"), None, Some(id), &extra);

        let got = state_get(StateKind::Agents, id).unwrap().unwrap();
        assert_eq!(got["host"], "c-new");
        assert_eq!(got["status"], "idle");
        assert_eq!(got["resume_id"], "conv-9");
        assert_eq!(got["id"], id);
        assert_eq!(got["client"], "claude");
        // Baseline `run` was already present → not overwritten to null.
        assert!(got["run"].is_null());

        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn resolve_accepts_cursor_aliases() {
        let agents = AgentsConfig {
            default: "cursor".into(),
            cursor: Some(AgentEntry {
                command: "cursor-agent".into(),
                ..Default::default()
            }),
            opencode: None,
            claude: None,
            pi: None,
            antigravity: None,
            codex: None,
            grok: None,
            custom: Default::default(),
            factory: None,
            gemini: None,
        };
        assert_eq!(resolve_agent_command(&agents, "agent").unwrap(), "cursor-agent");
        assert_eq!(resolve_agent_command(&agents, "cursor-agent").unwrap(), "cursor-agent");
        // `grok` is its own product id (ADR-019 amendment 2026-12-08 (c)): never the cursor slot.
        assert!(resolve_agent_command(&agents, "grok").is_err());
        let with_grok = AgentsConfig {
            grok: Some(AgentEntry { command: "grok".into(), ..Default::default() }),
            gemini: None,
            ..agents
        };
        assert_eq!(resolve_agent_command(&with_grok, "grok").unwrap(), "grok");
    }

    #[test]
    fn resolve_accepts_antigravity_aliases() {
        let agents = AgentsConfig {
            default: "cursor".into(),
            cursor: None,
            opencode: None,
            claude: None,
            pi: None,
            antigravity: Some(AgentEntry {
                command: "agy".into(),
                ..Default::default()
            }),
            codex: None,
            grok: None,
            custom: Default::default(),
            factory: None,
            gemini: None,
        };
        assert_eq!(resolve_agent_command(&agents, "agy").unwrap(), "agy");
        assert_eq!(resolve_agent_command(&agents, "antigravity").unwrap(), "agy");
    }

    #[test]
    fn claude_gets_session_id_others_untouched() {
        let (cmd, id) = with_claude_session_id("claude --x", Some("claude"));
        let id = id.unwrap();
        assert_eq!(cmd, format!("claude --x --session-id {id}"));
        let parts: Vec<usize> = id.split('-').map(str::len).collect();
        assert_eq!(parts, [8, 4, 4, 4, 12]);
        assert_eq!(&id[14..15], "4");
        assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));
        assert_ne!(Some(id), with_claude_session_id("claude", Some("claude")).1);

        for label in [Some("cursor"), Some("shell"), None] {
            assert_eq!(with_claude_session_id("agent", label), ("agent".into(), None));
        }
    }

    #[test]
    fn registry_record_skips_home_and_unlabelled() {
        let p = Path::new("/tmp/p");
        let extra = SpawnExtra::default();
        assert!(registry_record(
            "cdamux",
            p,
            Some("claude"),
            None,
            PaneLayout::Single,
            None,
            None,
            &extra,
        )
        .is_none());
        assert!(registry_record(
            "c-p",
            p,
            None,
            None,
            PaneLayout::Single,
            None,
            None,
            &extra
        )
        .is_none());
        let r = registry_record(
            "c-p",
            p,
            Some("shell"),
            Some("c-main"),
            PaneLayout::Vertical,
            None,
            Some("a-shell".into()),
            &extra,
        )
        .unwrap();
        assert_eq!(
            (
                r.agent.as_str(),
                r.role.as_str(),
                r.parent.as_deref(),
                r.layout,
                r.cdamux_id.as_deref()
            ),
            ("shell", "shell", Some("c-main"), PaneLayout::Vertical, Some("a-shell"))
        );
        assert_eq!(
            registry_record(
                "c-p",
                p,
                Some("cursor-agent"),
                None,
                PaneLayout::Single,
                Some("u".into()),
                Some("a-xyz12".into()),
                &extra,
            )
            .unwrap()
            .agent
            .as_str(),
            "cursor"
        );
    }

    #[test]
    fn pane_layout_cycles_default() {
        assert_eq!(PaneLayout::default(), PaneLayout::Single);
    }

    #[test]
    fn empty_command_uses_agent_id() {
        let agents = AgentsConfig {
            default: "claude".into(),
            cursor: None,
            opencode: None,
            claude: Some(AgentEntry {
                ..Default::default()
            }),
            pi: None,
            antigravity: None,
            codex: None,
            grok: None,
            custom: Default::default(),
            factory: None,
            gemini: None,
        };
        assert_eq!(resolve_agent_command(&agents, "claude").unwrap(), "claude");
    }

    #[test]
    fn disabled_agent_leaves_pickers_but_still_resolves() {
        let entry = |enabled| Some(AgentEntry { enabled, ..Default::default() });
        let mut agents = AgentsConfig {
            default: "claude".into(),
            claude: entry(true),
            cursor: entry(false),
            ..AgentsConfig::default()
        };
        assert_eq!(configured_agent_ids(&agents), ["claude"]);
        assert!(!agent_enabled(&agents, "cursor") && !agent_enabled(&agents, "pi"));
        // Explicit `--agent` and restore never strand a disabled kind (ADR-022).
        assert_eq!(resolve_agent_command(&agents, "cursor").unwrap(), "cursor");
        // Nothing enabled: the pickers fall back to `default`.
        agents.claude = entry(false);
        assert_eq!(configured_agent_ids(&agents), ["claude"]);
    }

    #[test]
    fn enabled_is_omitted_when_true_and_defaults_to_true() {
        let agents: AgentsConfig =
            toml::from_str("[claude]\ncommand = \"c\"\n[cursor]\nenabled = false\n").unwrap();
        assert!(agents.claude.as_ref().unwrap().enabled);
        assert!(!agents.cursor.as_ref().unwrap().enabled);
        let out = toml::to_string(&agents).unwrap();
        assert!(out.contains("enabled = false") && out.matches("enabled").count() == 1, "{out}");
    }

    #[test]
    fn a_free_agents_block_with_client_acp_runs_the_acp_client() {
        let src = "default = \"claude\"\n[claude]\ncommand = \"c\"\n[kimi]\nclient = \"acp\"\ncommand = \"kimi --acp\"\ndomains = [\"*.googleapis.com\"]\n";
        let agents: AgentsConfig = toml::from_str(src).unwrap();
        assert_eq!(client_of(&agents, "kimi"), "acp");
        assert_eq!(client_of(&agents, "agent"), "cursor");
        assert_eq!(resolve_agent_command(&agents, "kimi").unwrap(), "kimi --acp");
        assert!(resolve_agent_command(&agents, "nope").is_err());
        // The picker list stays the built-in slots: an acp block is not a plain session.
        assert_eq!(configured_agent_ids(&agents), ["claude"]);
        let back: AgentsConfig = toml::from_str(&toml::to_string(&agents).unwrap()).unwrap();
        assert_eq!(back.custom["kimi"].domains, ["*.googleapis.com"]);
        assert_eq!(back.custom["kimi"].client.as_deref(), Some("acp"));
    }

    #[test]
    fn the_documented_acp_gemini_block_stays_acp_on_the_native_slot() {
        // `[agents.gemini] client = "acp"` deserialises into the typed gemini slot, not `custom`.
        let src = "default = \"claude\"\n[gemini]\nclient = \"acp\"\ncommand = \"gemini --acp\"\ndomains = [\"generativelanguage.googleapis.com\"]\n";
        let agents: AgentsConfig = toml::from_str(src).unwrap();
        assert_eq!(client_of(&agents, "gemini"), "acp");
        assert_eq!(agent_entry(&agents, "gemini").unwrap().domains, ["generativelanguage.googleapis.com"]);
        assert_eq!(resolve_agent_command(&agents, "gemini").unwrap(), "gemini --acp");
        // Without `client`, the same slot is the native adapter.
        let native: AgentsConfig = toml::from_str("default = \"claude\"\n[gemini]\ncommand = \"gemini\"\n").unwrap();
        assert_eq!(client_of(&native, "gemini"), "gemini");
    }
}

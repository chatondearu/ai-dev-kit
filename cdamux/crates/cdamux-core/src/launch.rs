//! Launch one agent run for a role (ADR-031, slice 4 of #679): the client of the role, the
//! trust preflight, the boundary and the tmux replay runner, all through the
//! [`AgentAdapter`](crate::adapter::AgentAdapter) of ADR-030. Port of the
//! former bash agent launch (resolve, run, run in tmux). No `match` on a client name: the adapter registry
//! answers; a client it does not know gets the neutral defaults and no boundary.

use crate::adapter::{self, AgentAdapter, SpawnSpec};
use crate::boundary::Guard;
use crate::client_name::normalize_client_name;
use crate::log::{emit, NewEvent};
use crate::watchdog::{watch_agent, Watch, Watched};
use crate::worker::shell_single_quote;
use crate::AgentsConfig;
use serde_json::json;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// CLI binaries the process ancestry and the env markers can name.
const CLI_BINARIES: [&str; 7] = ["claude", "agent", "cursor-agent", "grok", "opencode", "codex", "agy"];
/// First CLI found on `PATH` wins: claude first, the only client with a text guard.
const PATH_ORDER: [&str; 6] = ["claude", "agent", "cursor-agent", "grok", "opencode", "agy"];
/// Ancestor lookups before giving up (a loop would otherwise spin on a bad `ps`).
const MAX_ANCESTORS: u32 = 64;

/// Where the client of a role came from, in precedence order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `--client-<role>`.
    Flag,
    /// `ORCH_AGENT_<ROLE>`.
    RoleOverride,
    /// `ORCH_AGENT`.
    Override,
    /// The client of the session that launched us (ADR-010).
    Parent,
    /// First CLI on `PATH`.
    Path,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::RoleOverride => "role-override",
            Self::Override => "override",
            Self::Parent => "parent",
            Self::Path => "path",
        }
    }
}

/// The client of one role and how to run it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// Persisted product name (`claude`, `cursor`, ...), or the bare name of an unknown CLI.
    pub client: String,
    /// Executable and flags to run: the configured command of a bare client name, else the
    /// value as given (a path or a command line).
    pub command: String,
    pub source: Source,
}

/// One process of the ancestry, as `ps -o ppid=,comm=,args=` prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsRow {
    pub ppid: u32,
    pub comm: String,
    pub args: String,
}

/// What client detection reads from its surroundings, so a test feeds a fake world.
pub struct Probe<'a> {
    /// Environment variable; unset and empty are the same.
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// `PATH` the CLIs are looked up on.
    pub path: Option<OsString>,
    /// Process row of a pid; `None` ends the ancestry walk.
    pub ps: &'a dyn Fn(u32) -> Option<PsRow>,
    /// Where the ancestry walk starts: the parent of this process.
    pub start_pid: u32,
}

fn real_env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

fn real_ps(pid: u32) -> Option<PsRow> {
    let ps = |field: &str| {
        let out = Command::new("ps").args(["-o", field, "-p", &pid.to_string()]).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let head = ps("ppid=,comm=")?;
    let (ppid, comm) = head.split_once(char::is_whitespace)?;
    Some(PsRow { ppid: ppid.parse().ok()?, comm: comm.trim().to_string(), args: ps("args=").unwrap_or_default() })
}

impl Probe<'static> {
    /// The real environment, `PATH` and process table.
    pub fn real() -> Self {
        Self {
            env: &real_env,
            path: std::env::var_os("PATH"),
            ps: &real_ps,
            start_pid: std::os::unix::process::parent_id(),
        }
    }
}

/// True when `name` is an executable file in a directory of `path`.
fn on_path(path: Option<&OsString>, name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = path else { return false };
    std::env::split_paths(path).any(|d| {
        std::fs::metadata(d.join(name)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// The CLI of the session running us: env markers first, else the nearest ancestor process
/// named like a known CLI (its command, or the interpreter and script of its arguments).
fn parent_binary(p: &Probe<'_>) -> Option<String> {
    let env = |k: &str| (p.env)(k);
    if env("CLAUDECODE").as_deref() == Some("1") {
        return Some("claude".into());
    }
    if env("CODEX_THREAD_ID").or_else(|| env("CODEX_SESSION_ID")).is_some() {
        return Some("codex".into());
    }
    // Set by the cursor-agent launcher script (its process comm is `node`).
    if let Some(v) = env("CURSOR_INVOKED_AS").filter(|v| ["agent", "cursor-agent", "grok"].contains(&v.as_str())) {
        return Some(v);
    }
    let mut pid = p.start_pid;
    for _ in 0..MAX_ANCESTORS {
        if pid <= 1 {
            break;
        }
        let row = (p.ps)(pid)?;
        let mut args = row.args.split_whitespace();
        for t in [Some(row.comm.as_str()), args.next(), args.next()].into_iter().flatten() {
            let base = t.rsplit('/').next().unwrap_or(t);
            if CLI_BINARIES.contains(&base) {
                return Some(base.to_string());
            }
        }
        pid = row.ppid;
    }
    None
}

fn resolved(raw: String, source: Source, agents: &AgentsConfig) -> Resolved {
    let first = raw.split_whitespace().next().unwrap_or("");
    // A leading `KEY=value` is not a client name, and its value must not be reported as one.
    let client = if first.contains('=') { "custom" } else { normalize_client_name(first.rsplit('/').next().unwrap_or(first)) }.to_string();
    // A bare name stands for the configured executable; a path or a command line is taken as is.
    let configured = (!raw.contains(['/', ' ']))
        .then(|| adapter::get(&client)?.config(agents).map(|e| e.command.clone()).filter(|c| !c.is_empty()))
        .flatten();
    Resolved { client, command: configured.unwrap_or(raw), source }
}

/// Client of `role` (`worker`, `reviewer`, `verifier`, `integrator`, `pr-fix`), first set
/// wins: `flag` (`--client-<role>`), `ORCH_AGENT_<ROLE>`, `ORCH_AGENT`, the client of the
/// parent session when its CLI is installed (ADR-010), else the first CLI on `PATH`.
pub fn resolve_client(role: &str, flag: Option<&str>, agents: &AgentsConfig, p: &Probe<'_>) -> Result<Resolved, String> {
    let role_var = format!("ORCH_AGENT_{}", role.to_uppercase().replace('-', "_"));
    let explicit = flag
        .filter(|v| !v.is_empty())
        .map(|v| (v.to_string(), Source::Flag))
        .or_else(|| (p.env)(&role_var).map(|v| (v, Source::RoleOverride)))
        .or_else(|| (p.env)("ORCH_AGENT").map(|v| (v, Source::Override)));
    if let Some((raw, source)) = explicit {
        return Ok(resolved(raw, source, agents));
    }
    if let Some(bin) = parent_binary(p).filter(|b| on_path(p.path.as_ref(), b)) {
        return Ok(resolved(bin, Source::Parent, agents));
    }
    PATH_ORDER
        .iter()
        .find(|b| on_path(p.path.as_ref(), b))
        .map(|b| resolved(b.to_string(), Source::Path, agents))
        .ok_or_else(|| format!("No agent CLI found (tried {}). Set ORCH_AGENT.", PATH_ORDER.join(", ")))
}

/// Kind of the worker client, as `orch_detect_agent`: `custom` when `ORCH_AGENT` is set, else
/// the product name.
pub fn detect_kind(agents: &AgentsConfig, p: &Probe<'_>) -> Result<String, String> {
    let r = resolve_client("worker", None, agents, p)?;
    Ok(if (p.env)("ORCH_AGENT").is_some() { "custom".to_string() } else { r.client })
}

/// Seconds grok waits for its own background tasks (#628): it exits 1 at 600 s while a long
/// verify still runs. `ORCH_GROK_BG_WAIT`; anything but digits falls back to 3600.
pub fn grok_bg_wait() -> u64 {
    std::env::var("ORCH_GROK_BG_WAIT").ok().and_then(|v| v.parse().ok()).unwrap_or(3600)
}

/// How the agent runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The adapter's launch command (what `worker spawn` types), in a tmux session of its own.
    Interactive,
    /// The print-mode command, run once here; its output comes back.
    Print,
    /// The print-mode command in a tmux session: watchable, same rc.
    PrintInPane,
}

/// What one launch needs.
pub struct LaunchReq<'a> {
    pub role: &'a str,
    pub client: &'a Resolved,
    /// `--tier`, then `ORCH_TIER`, then `--tier-<role>`, `ORCH_TIER_<ROLE>` ([`crate::resolve_tier`]).
    pub tier: Option<&'a str>,
    pub role_tier: Option<&'a str>,
    /// The loop's own quality retry: same tier and model, effort one step up (ADR-024 §2).
    pub retry: bool,
    pub agents: &'a AgentsConfig,
    pub prompt_file: &'a Path,
    /// The worktree the agent works in.
    pub cwd: &'a Path,
    /// Source checkout of `cwd`: set, the trust preflight runs.
    pub repo: Option<&'a Path>,
    /// Worker id: names the tmux session and the boundary files.
    pub host: &'a str,
    pub run: Option<&'a str>,
    /// `CDAMUX_AGENT_ID` the agent runs as, never the caller's; unset when `None`.
    pub agent_id: Option<&'a str>,
    /// Extra environment of the agent.
    pub env: &'a [(&'a str, &'a str)],
    pub guard: Guard,
    /// Run without a boundary, said loudly (`ORCH_UNGUARDED=1`).
    pub unguarded: bool,
    /// Claude only: the flags of a reader ([`crate::worker::read_only_flags`]). Set, they are
    /// the whole boundary: `guard` and `unguarded` are not read.
    pub read_only: Option<&'a str>,
    /// One file outside `cwd` a text-guarded agent may write (the reviewer's verdict).
    pub may_write: Option<&'a Path>,
    pub web: bool,
    pub mode: Mode,
    /// Worker log the pane output is appended to; `None`: a temp file.
    pub log: Option<&'a Path>,
    /// Keep the tmux session after the exit, marked done or error (`ORCH_TMUX_KEEP=1`).
    pub keep: bool,
}

/// A finished launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunHandle {
    pub rc: i32,
    /// What the agent printed.
    pub output: String,
    /// The line that was run.
    pub command: String,
    pub tier: String,
    /// Words of the tier row put on the command; empty when the model is pinned.
    pub launch_flags: Vec<String>,
    pub sandbox: bool,
    /// How a watched print-mode run ended; `None` when it was not watched.
    pub watched: Option<Watched>,
}

/// Tier and flags of `command` run as `role`: pinned (no flags) when it picks its own model,
/// else the adapter's row of the resolved tier. A client without a row runs without model
/// flags and says so; an unreadable table is an error.
fn tier_and_flags(
    adapter: Option<&dyn AgentAdapter>,
    command: &str,
    req: &LaunchReq<'_>,
) -> Result<(String, String), String> {
    if command.split_whitespace().any(|w| w == "--model" || w == "-m" || w.starts_with("--model=")) {
        return Ok(("pinned".into(), String::new()));
    }
    let tier = crate::resolve_tier(req.role, req.tier, req.role_tier);
    let flags = match adapter.map(|a| a.tier_flags(&tier)) {
        Some(Ok(f)) => f,
        Some(Err(e)) if e.contains("not readable") => return Err(format!("orch: {e}")),
        _ => {
            eprintln!("orch: warn: no tier row for {}/{tier}; running it without model flags", req.client.client);
            String::new()
        }
    };
    Ok((tier, flags))
}

/// Print arguments that make the client stream its events: a [`Mode::Print`] run by a client
/// that has a stream parser (ADR-030). `Some("")`: it streams already.
fn stream_args(req: &LaunchReq<'_>) -> Option<&'static str> {
    if req.mode != Mode::Print {
        return None;
    }
    adapter::get(&req.client.client)?.print_stream_args()
}

/// Append the `usage` a streamed run printed to the event log (the run loop writes its own
/// `agent.exit`), with the model the CLI resolved at start (#975), and warn when that is not
/// the tier's. A run that printed none (no stream, or a client cdamux cannot read) is
/// recorded as unreported. Fail-open.
fn ingest_run(req: &LaunchReq<'_>, tier: &str, flags: &str, output: &str) {
    let agent = req.agent_id.unwrap_or(req.host);
    // A run agent has no record: the event names its repo, or nothing could attribute it
    // (`cdamux measures`). Resolved now, while a review worktree still exists.
    let repo = crate::measures::repo_key(req.repo.unwrap_or(req.cwd));
    let adapter = adapter::get(&req.client.client).filter(|_| stream_args(req).is_some());
    let Some(a) = adapter else {
        let stamp = [("role", req.role), ("tier", tier), ("repo", repo.as_str())];
        return crate::usage::record_unreported(agent, &req.client.client, &stamp);
    };
    let model = crate::model_guard::init_model(&req.client.client, output);
    let mut stamp = vec![("role", req.role), ("tier", tier), ("repo", repo.as_str())];
    if let Some(m) = &model {
        stamp.push(("resolved_model", m));
        if let Some(why) = crate::model_guard::mismatch(flags, m).filter(|_| req.client.client == "claude") {
            eprintln!("orch: WARNING {} {why}", req.role);
        }
    }
    let got = adapter::stream::ingest_kinds(a, agent, None, std::io::Cursor::new(output), &["usage"], &stamp);
    if got.is_ok_and(|g| g == Default::default()) {
        crate::usage::record_unreported(agent, &req.client.client, &stamp);
    }
}

/// A client check failure without its paths or command line.
fn detect_reason(client: &str, why: &str) -> String {
    let what = if why.contains("API key") { "its dedicated API key file is missing" } else { "its CLI version is too old or unreadable" };
    format!("orch: {client} worker: {what} (details on stderr)")
}

/// Why `guard` can never run `client`, whatever the folder or the host: known before anything
/// is created.
pub(crate) fn guard_refusal(guard: Guard, client: &str, has_agent_id: bool) -> Option<String> {
    match guard {
        // `sandbox-run` refuses an empty id a second after the spawn: say it now.
        Guard::Sandbox => (!has_agent_id).then(|| {
            "orch: cdamux run agents cannot use --guard=sandbox yet (no agent id); set ORCH_GUARD=text (Claude only), or ORCH_UNGUARDED=1 to run without a boundary".into()
        }),
        Guard::Text => crate::worker::text_guard_refusal(client).map(|why| format!("orch: {why}; set ORCH_UNGUARDED=1 to run it without a boundary")),
    }
}

/// The line `mode` runs and whether a sandbox wraps it. Refuses (one line) when the boundary
/// cannot be rendered: a client never runs unguarded by accident.
fn compose(req: &LaunchReq<'_>, flags: &str) -> Result<(String, bool), String> {
    let client = req.client.client.as_str();
    let adapter = adapter::get(client);
    let base = &req.client.command;
    let print = req.mode != Mode::Interactive;
    let flags = &match stream_args(req) {
        Some(extra) => adapter::words(&[flags, extra]),
        None => flags.to_string(),
    };
    // The command a boundary wraps: print mode puts its own arguments after the executable.
    let (wrapped, stdin) = if print {
        let p = match adapter {
            Some(a) => a.print_cmd(base, flags, req.prompt_file),
            None => adapter::PrintCmd { command: adapter::words(&[base, flags]), stdin: Some(req.prompt_file.to_path_buf()) },
        };
        (p.command, p.stdin)
    } else {
        (crate::with_launch_flags(base, Some(flags)), None)
    };
    let (boundary, sandbox) = if let Some(reader) = req.read_only {
        if client != "claude" {
            return Err(format!("orch: a read-only agent covers Claude only, not {client}"));
        }
        (format!("{wrapped} {reader}"), false)
    } else if req.unguarded {
        eprintln!("orch: WARNING {client} runs WITHOUT the worker boundary (ORCH_UNGUARDED=1)");
        (wrapped, false)
    } else {
        if let Some(why) = guard_refusal(req.guard, client, req.agent_id.is_some()) {
            return Err(why);
        }
        match req.guard {
            Guard::Sandbox => {
                if let Some(why) = crate::worker::sandbox_refusal(client) {
                    return Err(format!("orch: {why}; set ORCH_UNGUARDED=1 to run it without a boundary"));
                }
                let cmd = crate::worker::with_sandbox_guard(&wrapped, client, req.host, req.cwd, req.web, None, &[])
                    .ok_or_else(crate::worker::permission_settings_error)?;
                (cmd, true)
            }
            Guard::Text => {
                let cmd = crate::worker::with_worker_permissions_as(&wrapped, client, req.host, req.cwd, (req.web, false))
                    .ok_or_else(|| format!("orch: {}; not running {client}", crate::worker::permission_settings_error()))?;
                if let Some(file) = req.may_write {
                    crate::worker::allow_write(req.host, file)
                        .ok_or_else(|| format!("orch: cannot allow the {} to write its verdict; not running {client}", req.role))?;
                }
                (cmd, false)
            }
        }
    };
    let line = match (print, stdin) {
        (false, _) => match adapter {
            Some(a) => a.spawn(&SpawnSpec { command: &boundary, prompt_file: Some(req.prompt_file), session_id: None }),
            None => format!("{boundary} < {}", shell_single_quote(&req.prompt_file.to_string_lossy())),
        },
        (true, Some(f)) => format!("{boundary} < {}", shell_single_quote(&f.to_string_lossy())),
        (true, None) => boundary,
    };
    Ok((line, sandbox))
}

/// Launch one run of `req.role` and wait for the agent to exit. Order, as `orch_agent_run`:
/// tier, client refusal (version, key), boundary, trust preflight, the `agent.spawn` event,
/// then the agent. `Err` is one line and nothing ran.
pub fn launch(req: &LaunchReq<'_>) -> Result<RunHandle, String> {
    launch_watched(req, None)
}

/// [`launch`] with a watcher: a [`Mode::Print`] agent writes into `watch.log`, is stopped on
/// silence or interrupt, and the handle says which ([`RunHandle::watched`]). Pane modes ignore it.
pub fn launch_watched(req: &LaunchReq<'_>, watch: Option<&Watch<'_>>) -> Result<RunHandle, String> {
    let adapter = adapter::get(&req.client.client);
    if let Some(why) = adapter.and_then(|a| a.detect(&req.client.command)) {
        // The detail names key files and the command line: it stays on this host's stderr, the
        // returned reason travels to the task and the parent.
        eprintln!("orch: {why}");
        return Err(detect_reason(&req.client.client, &why));
    }
    let (tier, mut flags) = tier_and_flags(adapter, &req.client.command, req)?;
    if req.retry {
        flags = crate::tiers::bump_effort(&flags);
    }
    let (line, sandbox) = compose(req, &flags)?;
    // Before any agent starts: a trust prompt would leave a dead pane (#531).
    if let Some(repo) = req.repo {
        let env = crate::trust::TrustEnv {
            claude_config: adapter
                .is_some_and(|a| a.name() == "claude")
                .then(|| crate::trust::claude_config_file(None))
                .flatten(),
            worktree_roots: Vec::new(),
            path: std::env::var_os("PATH"),
        };
        crate::trust::check(repo, req.cwd, &env)?;
    }
    let launch_flags: Vec<String> = flags.split_whitespace().map(str::to_string).collect();
    let mut ev = NewEvent::new(
        "agent.spawn",
        json!({
            "client": req.client.client, "role": req.role, "tier": tier, "sandbox": sandbox,
            "launch_flags": launch_flags, "source": req.client.source.as_str(),
            "mode": format!("{:?}", req.mode).to_lowercase(), "cwd": req.cwd.display().to_string(),
        }),
    )
    .client(&req.client.client);
    ev.run = req.run.map(str::to_string);
    if let Some(id) = req.agent_id {
        ev = ev.actor_agent(id);
    }
    ev.actor.insert("role".into(), json!(req.role));
    emit(ev);
    let (rc, mut output, watched) = match (req.mode, watch) {
        (Mode::Print, Some(w)) => run_watched(&line, req, w)?,
        (Mode::Print, None) => {
            let (rc, output) = run_inline(&line, req)?;
            (rc, output, None)
        }
        (Mode::Interactive | Mode::PrintInPane, _) => {
            let (rc, output) = run_in_pane(&line, req)?;
            (rc, output, None)
        }
    };
    ingest_run(req, &tier, &flags, &output);
    if stream_args(req).is_some() {
        // The reviewer's log is quoted into the fix prompt: keep it text.
        if let Some(a) = adapter.filter(|_| req.role != "worker") {
            output = adapter::stream::plain_text(a, &output);
        }
    }
    Ok(RunHandle { rc, output, command: line, tier, launch_flags, sandbox, watched })
}

/// `CDAMUX_AGENT_ID` of the agent: its own id, never the caller's (its hooks and `cdamux msg`
/// default to that variable).
fn apply_agent_id(cmd: &mut Command, id: Option<&str>) {
    match id {
        Some(id) => cmd.env("CDAMUX_AGENT_ID", id),
        None => cmd.env_remove("CDAMUX_AGENT_ID"),
    };
}

/// An agent launched by orch builds with `CARGO_INCREMENTAL=0` (EDR file-scan load) unless
/// the caller set a value; never touches the owner's own shells.
fn agent_cargo_incremental() -> String {
    std::env::var("CARGO_INCREMENTAL").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "0".into())
}

fn inline_command(line: &str, req: &LaunchReq<'_>) -> Command {
    let mut cmd = Command::new("bash");
    cmd.args(["-c", line]).current_dir(req.cwd).stdin(Stdio::null());
    cmd.env("CARGO_INCREMENTAL", agent_cargo_incremental());
    cmd.envs(req.env.iter().copied());
    apply_agent_id(&mut cmd, req.agent_id);
    cmd.env(crate::model_guard::AGENT_MARKER, "1");
    cmd
}

/// Print-mode run under the watcher: stdout and stderr go to `w.log`, whose growth is one of
/// the activity signals. The rc of a stopped agent is 1 and `watched` says why.
fn run_watched(line: &str, req: &LaunchReq<'_>, w: &Watch<'_>) -> Result<(i32, String, Option<Watched>), String> {
    let open = || std::fs::OpenOptions::new().create(true).append(true).open(w.log).map_err(|e| format!("orch: cannot open the agent log: {e}"));
    let offset = std::fs::metadata(w.log).map_or(0, |m| m.len());
    let (out, err) = (open()?, open()?);
    let mut child = inline_command(line, req).stdout(out).stderr(err).spawn().map_err(|e| format!("orch: cannot run bash: {e}"))?;
    let end = watch_agent(&mut child, w).map_err(|e| format!("orch: cannot watch the agent: {e}"))?;
    let bytes = std::fs::read(w.log).unwrap_or_default();
    let output = String::from_utf8_lossy(bytes.get(offset as usize..).unwrap_or_default()).into_owned();
    let rc = if let Watched::Exited(rc) = end { rc } else { 1 };
    Ok((rc, output, Some(end)))
}

fn run_inline(line: &str, req: &LaunchReq<'_>) -> Result<(i32, String), String> {
    let mut cmd = inline_command(line, req);
    let out = cmd.output().map_err(|e| format!("orch: cannot run bash: {e}"))?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok((out.status.code().unwrap_or(1), text))
}

/// `orch-<run>-<host>`, tmux-safe.
pub fn session_name(run: Option<&str>, host: &str) -> String {
    format!("orch-{}-{host}", run.unwrap_or("run"))
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect()
}

fn tmux(args: &[&str]) -> Option<String> {
    let out = Command::new("tmux").args(args).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A new private file next to the temp dir's others (the runner holds the environment, so
/// secrets: mode 0600).
fn private_temp(prefix: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    use std::os::unix::fs::OpenOptionsExt;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    for n in 0..100u32 {
        let path = std::env::temp_dir().join(format!("{prefix}.{}.{nanos:x}{n}", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free temp name"))
}

/// The script the pane runs: the tmux server does not hand our environment down, so it is
/// replayed here. It deletes itself first, writes the agent's exit code to `rcf` and echoes
/// the output into `log`.
fn runner_script(line: &str, req: &LaunchReq<'_>, log: &Path, rcf: &Path) -> String {
    let q = |p: &Path| shell_single_quote(&p.to_string_lossy());
    let mut s = String::from("rm -f -- \"$0\"\n_t=${TMUX-} _tp=${TMUX_PANE-}\n{\n");
    for (k, v) in std::env::vars() {
        let name_ok = !k.is_empty() && !k.starts_with(|c: char| c.is_ascii_digit()) && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if name_ok && !["TMUX", "TMUX_PANE", "_"].contains(&k.as_str()) {
            s.push_str(&format!("export {k}={}\n", shell_single_quote(&v)));
        }
    }
    s.push_str("} 2>/dev/null\nexport TMUX=\"$_t\" TMUX_PANE=\"$_tp\"\n");
    s.push_str(&format!("export CARGO_INCREMENTAL={}\n", shell_single_quote(&agent_cargo_incremental())));
    match req.agent_id {
        Some(id) => s.push_str(&format!("export CDAMUX_AGENT_ID={}\n", shell_single_quote(id))),
        None => s.push_str("unset CDAMUX_AGENT_ID\n"),
    }
    for (k, v) in req.env {
        s.push_str(&format!("export {k}={}\n", shell_single_quote(v)));
    }
    s.push_str(&format!("export {}=1\n", crate::model_guard::AGENT_MARKER));
    s.push_str(&format!(
        "bash -c {} 2>&1 | tee -a {}\necho \"${{PIPESTATUS[0]}}\" >{}\n",
        shell_single_quote(line),
        q(log),
        q(rcf)
    ));
    s
}

fn run_in_pane(line: &str, req: &LaunchReq<'_>) -> Result<(i32, String), String> {
    let session = session_name(req.run, req.host);
    let target = format!("={session}:");
    let (own_log, log) = match req.log {
        Some(l) => (false, l.to_path_buf()),
        None => (true, private_temp("orch-agent-log").map_err(|e| format!("orch: cannot create the agent log: {e}"))?.0),
    };
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let offset = std::fs::metadata(&log).map_or(0, |m| m.len());
    // A placeholder command, so remain-on-exit is set before the agent can exit.
    let cwd = req.cwd.to_string_lossy();
    if tmux(&["has-session", "-t", &target]).is_none() {
        if tmux(&["new-session", "-d", "-s", &session, "-c", &cwd, "cat"]).is_none() {
            return Err(format!("orch: tmux new-session {session} failed"));
        }
        tmux(&["set-option", "-w", "-t", &target, "remain-on-exit", "on"]);
        crate::neutralize_detach_on_destroy();
    }
    let parent = std::env::var_os("TMUX").and_then(|_| tmux(&["display-message", "-p", "#{session_name}"]));
    let set = |k: &str, v: &str| tmux(&["set-option", "-t", &target, k, v]);
    set("@cdamux_run", req.run.unwrap_or("run"));
    set("@cdamux_role", req.role);
    set("@cdamux_agent", &req.client.client);
    set("@cdamux_state", "running");
    if let Some(parent) = parent {
        set("@cdamux_parent", &parent);
    }
    let (rcf, _) = private_temp("orch-agent-rc").map_err(|e| format!("orch: cannot create the rc file: {e}"))?;
    let (runner, mut file) = private_temp("orch-agent").map_err(|e| format!("orch: cannot create the runner: {e}"))?;
    std::io::Write::write_all(&mut file, runner_script(line, req, &log, &rcf).as_bytes())
        .map_err(|e| format!("orch: cannot write the runner: {e}"))?;
    drop(file);
    let bash = std::env::var("BASH").unwrap_or_else(|_| "bash".into());
    let pane_cmd = format!("{} {}", shell_single_quote(&bash), shell_single_quote(&runner.to_string_lossy()));
    if tmux(&["respawn-pane", "-k", "-t", &target, &pane_cmd]).is_none() {
        let _ = std::fs::remove_file(&runner);
        let _ = std::fs::remove_file(&rcf);
        kill_session(&session);
        return Err(format!("orch: tmux respawn-pane {session} failed"));
    }
    // Done when the rc lands, the pane dies (agent killed) or the session is gone.
    while std::fs::metadata(&rcf).map_or(0, |m| m.len()) == 0
        && tmux(&["display-message", "-p", "-t", &target, "#{pane_dead}"]).as_deref() == Some("0")
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    let rc = std::fs::read_to_string(&rcf).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(1);
    let _ = std::fs::remove_file(&rcf);
    let _ = std::fs::remove_file(&runner);
    let bytes = std::fs::read(&log).unwrap_or_default();
    let output = String::from_utf8_lossy(bytes.get(offset as usize..).unwrap_or_default()).into_owned();
    if own_log {
        let _ = std::fs::remove_file(&log);
    }
    if req.keep {
        tmux(&["set-option", "-t", &target, "@cdamux_state", if rc == 0 { "done" } else { "error" }]);
    } else {
        kill_session(&session);
    }
    Ok((rc, output))
}

/// Kill our session; the detach-on-destroy neutralising keeps a tmux 3.7 kill from taking the
/// whole server down.
fn kill_session(session: &str) {
    crate::neutralize_detach_on_destroy();
    tmux(&["kill-session", "-t", &format!("={session}:")]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
    use std::collections::HashMap;

    /// A world: env map, a `PATH` dir holding stub CLIs, a process table.
    struct World {
        env: HashMap<String, String>,
        bin: tempfile::TempDir,
        ps: HashMap<u32, PsRow>,
    }

    impl World {
        fn with_clis(clis: &[&str]) -> Self {
            let bin = tempfile::tempdir().unwrap();
            for c in clis {
                let f = bin.path().join(c);
                crate::write_exe(&f, "#!/bin/sh\n");
            }
            Self { env: HashMap::new(), bin, ps: HashMap::new() }
        }
        fn set(mut self, k: &str, v: &str) -> Self {
            self.env.insert(k.into(), v.into());
            self
        }
        fn resolve(&self, role: &str, flag: Option<&str>) -> Result<Resolved, String> {
            let env = |k: &str| self.env.get(k).cloned();
            let ps = |pid: u32| self.ps.get(&pid).cloned();
            let p = Probe { env: &env, path: Some(self.bin.path().into()), ps: &ps, start_pid: 500 };
            resolve_client(role, flag, &AgentsConfig::default(), &p)
        }
        fn pair(&self, role: &str) -> (String, &'static str) {
            let r = self.resolve(role, None).unwrap();
            (r.command, r.source.as_str())
        }
    }

    const ALL: [&str; 6] = ["claude", "cursor-agent", "grok", "codex", "agy", "custom-stub"];

    #[test]
    fn client_precedence_per_role() {
        let w = World::with_clis(&ALL).set("ORCH_AGENT", "claude").set("ORCH_AGENT_VERIFIER", "codex").set("ORCH_AGENT_PR_FIX", "agy");
        // flag > role env > ORCH_AGENT; pr-fix maps to ORCH_AGENT_PR_FIX.
        assert_eq!(w.resolve("verifier", Some("grok")).unwrap().source, Source::Flag);
        assert_eq!(w.resolve("verifier", Some("grok")).unwrap().client, "grok");
        assert_eq!(w.pair("verifier"), ("codex".into(), "role-override"));
        assert_eq!(w.pair("pr-fix"), ("agy".into(), "role-override"));
        assert_eq!(w.pair("worker"), ("claude".into(), "override"));
        // A path or command line is run as given; its client is the basename.
        let w = World::with_clis(&ALL).set("ORCH_AGENT", "/x/claude --print");
        let r = w.resolve("worker", None).unwrap();
        assert_eq!((r.client.as_str(), r.command.as_str()), ("claude", "/x/claude --print"));
    }

    #[test]
    fn a_refusal_reason_carries_no_path_and_no_command() {
        let w = World::with_clis(&ALL).set("ORCH_AGENT", "KEY=s3cret/value claude");
        let client = w.resolve("worker", None).unwrap().client;
        assert_eq!(client, "custom");
        let why = guard_refusal(Guard::Text, &client, false).unwrap();
        assert!(!why.contains("s3cret") && !why.contains("value"), "{why}");
        let why = detect_reason("grok", "grok worker needs its dedicated API key in /home/u/key (one line, 0600)");
        assert_eq!(why, "orch: grok worker: its dedicated API key file is missing (details on stderr)");
    }

    #[test]
    fn parent_client_then_path_order() {
        let w = World::with_clis(&ALL);
        assert_eq!(w.pair("worker"), ("claude".into(), "path"), "claude first (ADR-019)");
        let w = World::with_clis(&ALL).set("CLAUDECODE", "1");
        assert_eq!(w.pair("worker"), ("claude".into(), "parent"));
        let w = World::with_clis(&ALL).set("CODEX_THREAD_ID", "t1");
        assert_eq!(w.resolve("worker", None).unwrap().client, "codex");
        // The env markers keep their order: claude before cursor.
        let w = World::with_clis(&["claude"]).set("CLAUDECODE", "1").set("CURSOR_INVOKED_AS", "agent");
        assert_eq!(w.pair("worker"), ("claude".into(), "parent"));
        // A parent whose CLI is not installed gives way to PATH.
        let w = World::with_clis(&["cursor-agent"]).set("CLAUDECODE", "1");
        assert_eq!(w.pair("worker"), ("cursor-agent".into(), "path"));
        assert_eq!(w.resolve("worker", None).unwrap().client, "cursor", "alias normalised through the registry");
        let w = World::with_clis(&["grok"]);
        assert_eq!(w.pair("worker"), ("grok".into(), "path"));
        assert_eq!(World::with_clis(&["grok"]).set("CURSOR_INVOKED_AS", "grok").pair("worker"), ("grok".into(), "parent"));
        assert_eq!(World::with_clis(&["agy"]).pair("worker"), ("agy".into(), "path"));
        assert_eq!(World::with_clis(&["agy"]).resolve("worker", None).unwrap().client, "antigravity");
        let err = World::with_clis(&[]).resolve("worker", None).unwrap_err();
        assert!(err.contains("No agent CLI found") && err.contains("Set ORCH_AGENT"), "{err}");
    }

    #[test]
    fn parent_client_from_the_process_ancestry() {
        let row = |ppid, comm: &str, args: &str| PsRow { ppid, comm: comm.into(), args: args.into() };
        // <start 500> -> 400 node (args: a cursor-agent script) -> 1.
        let mut w = World::with_clis(&ALL);
        w.ps.insert(500, row(400, "bash", "zsh -c run.sh"));
        w.ps.insert(400, row(1, "node", "node /opt/bin/cursor-agent -p"));
        assert_eq!(w.pair("worker"), ("cursor-agent".into(), "parent"), "ps ancestry -> cursor-agent");
        // The env marker beats the ancestry.
        let w2 = World { env: HashMap::from([("CLAUDECODE".to_string(), "1".to_string())]), ..w };
        assert_eq!(w2.pair("worker"), ("claude".into(), "parent"));
        for (comm, client) in [("agy", "antigravity"), ("grok", "grok")] {
            let mut w = World::with_clis(&ALL);
            w.ps.insert(500, row(400, "zsh", "zsh -c run.sh"));
            w.ps.insert(400, row(1, comm, &format!("{comm} -p")));
            assert_eq!(w.resolve("worker", None).unwrap().client, client);
        }
        // A broken `ps` ends the walk: PATH answers.
        let mut w = World::with_clis(&ALL);
        w.ps.insert(500, row(999, "bash", ""));
        assert_eq!(w.pair("worker").1, "path");
    }

    #[test]
    fn detect_kind_and_configured_command() {
        let w = World::with_clis(&["claude"]);
        let env = |k: &str| w.env.get(k).cloned();
        let ps = |_: u32| None::<PsRow>;
        let p = Probe { env: &env, path: Some(w.bin.path().into()), ps: &ps, start_pid: 1 };
        assert_eq!(detect_kind(&AgentsConfig::default(), &p).unwrap(), "claude");
        let w = World::with_clis(&["claude"]).set("ORCH_AGENT", "claude");
        let env = |k: &str| w.env.get(k).cloned();
        let p = Probe { env: &env, path: Some(w.bin.path().into()), ps: &ps, start_pid: 1 };
        assert_eq!(detect_kind(&AgentsConfig::default(), &p).unwrap(), "custom");
        // A bare client name stands for the configured command.
        let agents = AgentsConfig {
            cursor: Some(crate::AgentEntry { command: "agent --x".into(), ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(resolved("agent".into(), Source::Parent, &agents).command, "agent --x");
        assert_eq!(resolved("agent".into(), Source::Parent, &AgentsConfig::default()).command, "agent");
    }

    #[test]
    fn grok_background_wait_falls_back_to_an_hour() {
        let _g = crate::paths::env_lock();
        for (v, want) in [(None, 3600), (Some("90"), 90), (Some("abc"), 3600), (Some(""), 3600), (Some("-5"), 3600)] {
            match v {
                Some(v) => std::env::set_var("ORCH_GROK_BG_WAIT", v),
                None => std::env::remove_var("ORCH_GROK_BG_WAIT"),
            }
            assert_eq!(grok_bg_wait(), want, "{v:?}");
        }
        std::env::remove_var("ORCH_GROK_BG_WAIT");
    }

    fn req<'a>(client: &'a Resolved, agents: &'a AgentsConfig, prompt: &'a Path, cwd: &'a Path, mode: Mode) -> LaunchReq<'a> {
        LaunchReq {
            role: "worker",
            client,
            tier: None,
            role_tier: None,
            retry: false,
            agents,
            prompt_file: prompt,
            cwd,
            repo: None,
            host: "w1",
            run: Some("r1"),
            agent_id: Some("a-w1"),
            env: &[],
            guard: Guard::Sandbox,
            unguarded: true,
            read_only: None,
            may_write: None,
            web: false,
            mode,
            log: None,
            keep: false,
        }
    }

    fn client(raw: &str) -> Resolved {
        resolved(raw.into(), Source::Override, &AgentsConfig::default())
    }

    /// The command line is what `worker spawn` types for the same client and tier.
    #[test]
    fn interactive_line_equals_the_worker_spawn_line() {
        let _g = crate::paths::env_lock();
        std::env::remove_var("ORCH_TIERS_FILE");
        std::env::remove_var("ORCH_TIER");
        let tmp = tempfile::tempdir().unwrap();
        let prompt = tmp.path().join("prompt.md");
        std::fs::write(&prompt, "hi").unwrap();
        let agents = AgentsConfig::default();
        for name in ["claude", "cursor", "opencode", "codex", "antigravity", "grok", "factory"] {
            let c = client(name);
            let r = req(&c, &agents, &prompt, tmp.path(), Mode::Interactive);
            let flags = adapter::get(name).unwrap().tier_flags("medium").unwrap();
            let (line, sandbox) = compose(&r, &flags).unwrap();
            let spawn = crate::with_launch_flags(name, Some(&flags));
            let (want, _) = crate::with_first_prompt(&spawn, name, Some("hi"), Some(&prompt));
            assert_eq!(line, want, "{name}");
            assert!(!sandbox && line.contains(&flags), "{name}");
        }
    }

    #[test]
    fn print_forms_per_client() {
        let _g = crate::paths::env_lock();
        std::env::remove_var("ORCH_GROK_BG_WAIT");
        let f = Path::new("/p/prompt.md");
        let arg = "\"$(cat /p/prompt.md)\"";
        let golden = [
            ("claude", "claude -p -m x".to_string(), Some(f)),
            ("opencode", "opencode run -m x".to_string(), Some(f)),
            ("codex", "codex exec --sandbox workspace-write -m x -".to_string(), Some(f)),
            ("cursor", format!("cursor -p --trust -m x {arg}"), None),
            ("grok", format!("grok -p --trust --background-wait-timeout 3600 -m x {arg}"), None),
            ("antigravity", format!("antigravity -p {arg} -m x"), None),
            ("factory", format!("factory exec -o stream-json -m x {arg}"), None),
        ];
        for (name, want, stdin) in golden {
            let got = adapter::get(name).unwrap().print_cmd(name, "-m x", f);
            assert_eq!((got.command, got.stdin.as_deref()), (want, stdin), "{name}");
        }
    }

    /// Only a print-mode run of a client with a stream parser prints its stream (#909, #974).
    #[test]
    fn a_print_run_streams_and_an_interactive_one_does_not() {
        let _g = crate::paths::env_lock();
        let agents = AgentsConfig::default();
        let (prompt, cwd) = (Path::new("/p/prompt.md"), Path::new("/tmp"));
        let (claude, codex, grok) = (client("claude"), client("codex"), client("grok"));
        let r = req(&claude, &agents, prompt, cwd, Mode::Print);
        assert_eq!(stream_args(&r), Some("--output-format stream-json --verbose"));
        assert!(compose(&r, "-m x").unwrap().0.starts_with("claude -p -m x --output-format stream-json --verbose"));
        let r = req(&codex, &agents, prompt, cwd, Mode::Print);
        assert!(compose(&r, "-m x").unwrap().0.contains("-m x --json -"));
        assert_eq!(stream_args(&req(&grok, &agents, prompt, cwd, Mode::Print)), None);
        assert_eq!(stream_args(&req(&claude, &agents, prompt, cwd, Mode::Interactive)), None);
        let mut r = req(&claude, &agents, prompt, cwd, Mode::Print);
        r.role = "verifier";
        assert_eq!(stream_args(&r), Some("--output-format stream-json --verbose"));
        // Its log stays text: the message and the stderr lines, not the JSON.
        let out = "warn: x\n{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"LGTM\"}]}}\n{\"type\":\"result\",\"subtype\":\"success\"}\n";
        assert_eq!(adapter::stream::plain_text(adapter::get("claude").unwrap(), out), "warn: x\nLGTM\n");
        // Past the log's cap the whole message stays, and a failed result keeps its error.
        let long = format!("{}REVIEW: ok", "f".repeat(4000));
        let failed = r#"{"type":"result","subtype":"error_during_execution","result":"API down"}"#;
        let msg = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": long}]}});
        let got = adapter::stream::plain_text(adapter::get("claude").unwrap(), &format!("{msg}\n{failed}\n"));
        assert_eq!(got, format!("{long}\n{failed}\n"));
    }

    /// A run agent has no id: the marker is what stops its `run --dry-run` from starting a CLI.
    #[test]
    fn every_launched_agent_carries_the_marker() {
        let _g = crate::paths::env_lock();
        let tmp = tempfile::tempdir().unwrap();
        let agents = AgentsConfig::default();
        let c = client("claude");
        let mut r = req(&c, &agents, Path::new("/p"), tmp.path(), Mode::Print);
        r.agent_id = None;
        let marker = crate::model_guard::AGENT_MARKER;
        let cmd = inline_command("true", &r);
        assert!(cmd.get_envs().any(|(k, v)| k == marker && v.is_some()), "print mode");
        let script = runner_script("true", &r, Path::new("/l"), Path::new("/r"));
        assert!(script.contains(&format!("export {marker}=1\n")), "pane mode: {script}");
    }

    #[test]
    fn a_print_run_records_the_model_the_cli_resolved() {
        let _home = crate::TempHome::new();
        std::env::remove_var("ORCH_TIERS_FILE");
        let tmp = tempfile::tempdir().unwrap();
        let stub = tmp.path().join("claude");
        crate::hermetic::write_exe(
            &stub,
            "#!/usr/bin/env bash\ncat >/dev/null\necho '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\",\"model\":\"claude-sonnet-5-5\"}'\necho '{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"s\",\"usage\":{\"input_tokens\":1,\"output_tokens\":2}}'\n",
        );
        let prompt = tmp.path().join("prompt.md");
        std::fs::write(&prompt, "hi").unwrap();
        let agents = AgentsConfig::default();
        let c = client(stub.to_str().unwrap());
        launch(&req(&c, &agents, &prompt, tmp.path(), Mode::Print)).unwrap();
        let events = std::fs::read_to_string(crate::log::log_dir().unwrap().join("events.jsonl")).unwrap();
        assert!(events.contains(r#""resolved_model":"claude-sonnet-5-5""#), "{events}");
        let repo = crate::measures::repo_key(tmp.path());
        let usage = events.lines().find(|l| l.contains(r#""type":"usage""#)).unwrap();
        assert!(usage.contains(&format!(r#""repo":"{repo}""#)), "{usage}");
    }

    #[test]
    fn tier_flags_come_from_the_adapter_and_a_pinned_model_gets_none() {
        let _g = crate::paths::env_lock();
        for v in ["ORCH_TIER", "ORCH_TIER_WORKER", "ORCH_TIERS_FILE"] {
            std::env::remove_var(v);
        }
        let tmp = tempfile::tempdir().unwrap();
        let agents = AgentsConfig::default();
        let c = client("claude");
        let mut r = req(&c, &agents, Path::new("/p"), tmp.path(), Mode::Print);
        let a = adapter::get("claude");
        assert_eq!(tier_and_flags(a, "claude", &r).unwrap(), ("medium".into(), "--model sonnet --effort medium".into()));
        r.tier = Some("large");
        assert_eq!(tier_and_flags(a, "claude", &r).unwrap().1, "--model opus --effort high");
        assert_eq!(tier_and_flags(a, "claude --model x", &r).unwrap(), ("pinned".into(), String::new()));
        // A client without a row runs without flags; a missing table is an error.
        assert_eq!(tier_and_flags(adapter::get("pi"), "pi", &r).unwrap().1, "");
        assert_eq!(tier_and_flags(None, "custom-stub", &r).unwrap().1, "");
        std::env::set_var("ORCH_TIERS_FILE", tmp.path().join("nope.tsv"));
        let missing = tier_and_flags(a, "claude", &r);
        std::env::remove_var("ORCH_TIERS_FILE");
        assert!(missing.unwrap_err().contains("not readable"));
    }

    #[test]
    fn a_client_without_a_boundary_is_refused_unless_unguarded() {
        let _g = crate::paths::env_lock();
        let tmp = tempfile::tempdir().unwrap();
        let agents = AgentsConfig::default();
        let c = client("custom-stub");
        let mut r = req(&c, &agents, Path::new("/p"), tmp.path(), Mode::Print);
        r.unguarded = false;
        let err = compose(&r, "").unwrap_err();
        assert!(err.contains("no boundary plan for custom-stub") && err.contains("ORCH_UNGUARDED=1"), "{err}");
        r.guard = Guard::Text;
        let err = compose(&r, "").unwrap_err();
        assert!(err.contains("--guard=text covers Claude only"), "{err}");
        r.unguarded = true;
        assert_eq!(compose(&r, "").unwrap(), ("custom-stub < /p".to_string(), false));
        // A sandboxed agent without an id would die after its spawn (#959).
        let c = client("claude");
        let mut r = req(&c, &agents, Path::new("/p"), tmp.path(), Mode::Print);
        (r.unguarded, r.agent_id) = (false, None);
        let err = compose(&r, "").unwrap_err();
        assert!(err.contains("ORCH_GUARD=text"), "{err}");
    }

    #[test]
    fn watched_print_mode_stops_a_silent_agent_and_keeps_a_talkative_one() {
        let _home = crate::TempHome::new();
        let tmp = tempfile::tempdir().unwrap();
        let wt = tempfile::tempdir().unwrap();
        let prompt = tmp.path().join("prompt.md");
        std::fs::write(&prompt, "p").unwrap();
        let agents = AgentsConfig::default();
        let run = |script: &str, interrupt: &dyn Fn() -> bool| {
            let stub = tmp.path().join("stub");
            crate::write_exe(&stub, &format!("#!/bin/sh\n{script}\n"));
            let c = client(&stub.to_string_lossy());
            let r = req(&c, &agents, &prompt, wt.path(), Mode::Print);
            let log = tmp.path().join("agent.log");
            let _ = std::fs::remove_file(&log);
            let w = Watch { bound_ms: 400, worktree: wt.path(), log: &log, events: None, run: None, agent: None, pane: &|| 0, paused: &|| false, interrupt };
            launch_watched(&r, Some(&w)).unwrap()
        };
        let h = run("sleep 30", &|| false);
        assert_eq!(h.watched, Some(Watched::Silent), "{h:?}");
        let h = run("echo hello; exit 3", &|| false);
        assert_eq!((h.rc, h.watched, h.output.trim()), (3, Some(Watched::Exited(3)), "hello"));
        let h = run("sleep 30", &|| true);
        assert_eq!(h.watched, Some(Watched::Interrupted));
    }

    #[test]
    fn print_mode_runs_the_stub_returns_its_rc_and_logs_agent_spawn() {
        let home = crate::TempHome::new();
        let tmp = tempfile::tempdir().unwrap();
        let stub = tmp.path().join("stub");
        crate::write_exe(&stub, "#!/bin/sh\necho \"stub-out aid=$CDAMUX_AGENT_ID ci=$CARGO_INCREMENTAL $*\"; cat; exit 7\n");
        let prompt = tmp.path().join("prompt.md");
        std::fs::write(&prompt, "prompt-body").unwrap();
        let agents = AgentsConfig::default();
        let c = client(&stub.to_string_lossy());
        let mut r = req(&c, &agents, &prompt, tmp.path(), Mode::Print);
        std::env::set_var("CDAMUX_AGENT_ID", "a-caller");
        std::env::remove_var("CARGO_INCREMENTAL");
        let h = launch(&r).unwrap();
        assert_eq!(h.rc, 7);
        // CARGO_INCREMENTAL defaults to 0 for the agent, an explicit value wins.
        assert!(h.output.contains("stub-out aid=a-w1 ci=0") && h.output.contains("prompt-body"), "{}", h.output);
        std::env::set_var("CARGO_INCREMENTAL", "1");
        assert!(launch(&r).unwrap().output.contains("ci=1"), "explicit CARGO_INCREMENTAL kept");
        std::env::remove_var("CARGO_INCREMENTAL");
        assert!(!h.sandbox && h.tier == "medium" && h.launch_flags.is_empty(), "{h:?}");
        // No agent id: the caller's own is never handed on.
        r.agent_id = None;
        assert!(launch(&r).unwrap().output.contains("stub-out aid= "), "agent id unset");
        std::env::remove_var("CDAMUX_AGENT_ID");
        let events = crate::log::read_since(&home.path().join("log"), 0);
        let spawns: Vec<_> = events.iter().filter(|e| e["type"] == "agent.spawn").collect();
        assert_eq!(spawns.len(), 3, "{events:?}");
        let d = &spawns[0]["data"];
        assert_eq!((d["role"].as_str(), d["tier"].as_str(), d["sandbox"].as_bool()), (Some("worker"), Some("medium"), Some(false)));
        assert_eq!(d["launch_flags"], json!([]));
        assert_eq!(spawns[0]["run"], "r1");
    }

    /// ADR-024 §2: the retry hop runs the same tier and model, one effort step up.
    #[test]
    fn a_retry_hop_launches_with_more_effort_on_the_same_model() {
        let _home = crate::TempHome::new();
        std::env::remove_var("ORCH_TIERS_FILE");
        std::env::remove_var("ORCH_TIER");
        std::env::remove_var("ORCH_TIER_WORKER");
        let tmp = tempfile::tempdir().unwrap();
        let stub = tmp.path().join("claude");
        crate::write_exe(&stub, "#!/bin/sh\necho \"$*\"\n");
        let prompt = tmp.path().join("prompt.md");
        std::fs::write(&prompt, "p").unwrap();
        let agents = AgentsConfig::default();
        let c = client(&stub.to_string_lossy());
        let mut r = req(&c, &agents, &prompt, tmp.path(), Mode::Print);
        let first = launch(&r).unwrap();
        r.retry = true;
        let retry = launch(&r).unwrap();
        assert_eq!((first.tier.as_str(), retry.tier.as_str()), ("medium", "medium"));
        assert_eq!(first.launch_flags, ["--model", "sonnet", "--effort", "medium"]);
        assert_eq!(retry.launch_flags, ["--model", "sonnet", "--effort", "high"]);
        assert!(retry.command.contains("--effort high"), "{}", retry.command);
    }

    #[test]
    fn trust_refusal_stops_before_the_agent_and_the_event() {
        let home = crate::TempHome::new();
        let tmp = tempfile::tempdir().unwrap();
        let git = |dir: &Path, args: &[&str]| {
            assert!(Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().status.success(), "{args:?}");
        };
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["-c", "user.email=a@b", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "init"]);
        let wt = tmp.path().join("wt");
        git(&repo, &["worktree", "add", "-q", "-b", "w", wt.to_str().unwrap()]);
        let prompt = tmp.path().join("p.md");
        std::fs::write(&prompt, "x").unwrap();
        let cfg_dir = tmp.path().join("claude-cfg");
        std::fs::create_dir(&cfg_dir).unwrap();
        std::env::set_var("CLAUDE_CONFIG_DIR", &cfg_dir);
        let agents = AgentsConfig::default();
        let c = client("claude");
        let mut r = req(&c, &agents, &prompt, &wt, Mode::Print);
        r.repo = Some(&repo);
        let err = launch(&r).unwrap_err();
        std::env::remove_var("CLAUDE_CONFIG_DIR");
        assert!(err.contains("is not a trusted Claude folder"), "{err}");
        assert!(crate::log::read_since(&home.path().join("log"), 0).iter().all(|e| e["type"] != "agent.spawn"));
    }

    #[test]
    fn session_names_are_tmux_safe() {
        assert_eq!(session_name(Some("r.1"), "a b"), "orch-r_1-a_b");
        assert_eq!(session_name(None, "w1"), "orch-run-w1");
    }
}

//! Interactive workers under an orchestrator (`cdamux worker spawn|ls|peek`).

use crate::client_name::normalize_client_name;
use crate::paths::cdamux_state_dir;
use crate::preamble::Preamble;
use crate::send::{send_to_session, SendError};
use crate::session_manage::unique_session_name;
use crate::spawn::{
    resolve_agent_command, session_name_for_path, spawn_tmux_session_ex, PaneLayout, SpawnError,
    SpawnExtra, SpawnOutcome,
};
use crate::state::{
    generate_run_id, state_append, state_get, state_list, state_set, valid_state_id, StateKind,
};
use crate::tmux::capture_pane_text;
use crate::worktree_clean::{clean_verdict, PrState, Verdict};
use crate::worktree::{
    current_branch, git_toplevel, resolve_worktree_dest, worktree_add_new_branch, WorktreeError,
};
use crate::AgentsConfig;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WorkerError {
    #[error("caller agent not found: {0}")]
    CallerNotFound(String),
    #[error("caller has no host (tmux session)")]
    NoHost,
    #[error("invalid worker name '{0}'")]
    BadName(String),
    #[error("worker already exists: {0}")]
    Exists(String),
    #[error("worktree root unset ([worktrees].root or $CDAMUX_HOME/worktrees)")]
    NoWorktreeRoot,
    #[error("path is not inside a git repository")]
    NotGit,
    #[error("{0}")]
    Spawn(#[from] SpawnError),
    #[error("{0}")]
    Worktree(#[from] WorktreeError),
    #[error("first message paste failed: {0}")]
    Send(#[from] SendError),
    #[error("io: {0}")]
    Io(String),
    #[error("worker not found: {0}")]
    NotFound(String),
    #[error("worker cap reached: {live}/{cap} live workers ([orchestrator].max_workers)")]
    Cap { live: u32, cap: u32 },
    #[error("refuse --here on branch {0}: drop --here to work on a new branch from origin's default branch, in its own worktree (uncommitted changes stay here)")]
    HereOnBranch(String),
    #[error("refuse --here on a dirty tree, uncommitted: {}\ncommit them first, or drop --here: the new worktree starts from origin's default branch, without these changes or this branch's own commits", listed(.0))]
    DirtyHere(Vec<String>),
    #[error("{0}")]
    Other(String),
}

/// The first ten `paths`, then how many are left.
fn listed(paths: &[String]) -> String {
    const SHOWN: usize = 10;
    let mut out = paths.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if paths.len() > SHOWN {
        out.push_str(&format!(" (+{} more)", paths.len() - SHOWN));
    }
    out
}

/// The client a worker of `caller_id` runs: `agent` (the `--agent` value), else the caller's
/// client, else the configured default.
pub fn worker_client(caller_id: &str, agent: Option<&str>, agents: &crate::AgentsConfig) -> String {
    let caller = state_get(StateKind::Agents, caller_id).ok().flatten();
    let agent = worker_agent(caller.as_ref(), agent, agents);
    crate::spawn::client_of(agents, &agent).to_string()
}

fn worker_agent(caller: Option<&Value>, agent: Option<&str>, agents: &crate::AgentsConfig) -> String {
    agent
        .map(str::to_string)
        .or_else(|| caller.and_then(|c| c.get("client")).and_then(|c| c.as_str()).map(str::to_string))
        .unwrap_or_else(|| agents.default.clone())
}

/// The boundary of a spawn without `--guard`: `[worker] guard`, else the sandbox. A configured
/// `text` covers Claude only, so any other client keeps the sandbox.
pub fn default_guard(configured: Option<crate::boundary::Guard>, client: &str) -> crate::boundary::Guard {
    configured
        .filter(|g| *g != crate::boundary::Guard::Text || text_guard_refusal(client).is_none())
        .unwrap_or_default()
}

impl From<io::Error> for WorkerError {
    fn from(e: io::Error) -> Self {
        WorkerError::Io(e.to_string())
    }
}

#[derive(Debug, Clone)]
pub struct WorkerSpawnRequest<'a> {
    pub name: &'a str,
    pub caller_id: &'a str,
    /// Product client override; inherit caller's client when `None`.
    pub agent: Option<&'a str>,
    pub prompt_file: Option<&'a Path>,
    /// Spawn in the target repo root (no new worktree/branch); with `repo`, that root.
    pub here: bool,
    /// Target repo toplevel (from `--repo`); when set, worktree/here use this instead of caller cwd.
    pub repo: Option<&'a Path>,
    pub worktree_root: Option<&'a Path>,
    pub agents: &'a AgentsConfig,
    /// Fallback cwd when the caller's host path cannot be resolved.
    pub cwd: &'a Path,
    /// From `[orchestrator].max_workers` (`0` = no cap).
    pub max_workers: u32,
    /// From `[worktrees].min_free_gib` (`0` = no disk guard).
    pub min_free_gib: u64,
    /// `--tier` / `--model`: model and effort flags for this worker (`None`: the
    /// configured command as is).
    pub launch: Option<crate::tiers::Launch<'a>>,
    /// `--web`: Claude workers also get WebSearch / WebFetch (ADR-019 amendment 2026-12-07).
    pub web: bool,
    /// `--guard`: `Sandbox` (the default) runs any supported client inside the cdamux OS
    /// sandbox; `Text` is the Claude-only ADR-019 text guard (ADR-028).
    pub guard: crate::boundary::Guard,
    /// `--planner`: a Claude worker that may run `gh issue create` (recorded on the agent
    /// doc; ADR-019 amendment 2026-12-11).
    pub planner: bool,
    /// `--account`: Claude account label (PRD-513); `None` inherits the caller's, then the
    /// configured default.
    pub account: Option<&'a str>,
    /// `--from-wip`: hand the target checkout's uncommitted work to the worker (Claude,
    /// new worktree only).
    pub from_wip: bool,
}

#[derive(Debug, Clone)]
pub struct WorkerSpawnResult {
    pub agent_id: String,
    pub host: String,
    pub name: String,
    pub path: PathBuf,
    pub run: String,
    pub outcome: SpawnOutcome,
    /// Base of the new worktree branch; `None` for `--here`.
    pub base: Option<crate::worktree::SpawnBase>,
    /// Label of the Claude account the worker runs on, if any.
    pub account: Option<String>,
    /// The patch written for `--from-wip`.
    pub wip: Option<crate::wip::WipHandoff>,
}

#[derive(Debug, Clone)]
pub struct WorkerRow {
    pub name: String,
    pub id: String,
    pub host: String,
    pub client: String,
    pub run: Option<String>,
    pub status: Option<String>,
    /// Worktree (or `--here` checkout) path. Empty when neither tmux nor the registry has it.
    pub path: String,
}

impl WorkerRow {
    /// Its tmux session exists ([`list_workers`] marks the others `dormant`).
    pub fn live(&self) -> bool {
        self.status.as_deref() != Some("dormant")
    }
}

/// One line an orchestrator can act on: tmux session name, status, worktree path.
pub fn worker_ls_line(row: &WorkerRow) -> String {
    let status = row.status.as_deref().unwrap_or("-");
    if row.path.is_empty() {
        format!("{}\t{status}", row.host)
    } else {
        format!("{}\t{status}\t{}", row.host, row.path)
    }
}

/// Shell-escape for embedding a prompt in a pane command line.
pub fn shell_single_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Build the pane launch command. Product clients read the first prompt from
/// `prompt_file` on their command line (opencode `--prompt`, others positional);
/// the typed command stays short because a tty in canonical mode keeps only
/// ~1 KB of pending input (macOS), which truncated long pasted prompts.
/// Other clients, or no file: paste after spawn. Returns `(command, paste_prompt_after)`.
pub fn with_first_prompt(
    command: &str,
    client: &str,
    prompt: Option<&str>,
    prompt_file: Option<&Path>,
) -> (String, bool) {
    if prompt.map(str::trim).filter(|s| !s.is_empty()).is_none() {
        return (command.to_string(), false);
    }
    let spec = crate::adapter::SpawnSpec { command, prompt_file, ..Default::default() };
    match crate::adapter::get(normalize_client_name(client)).map(|a| a.spawn(&spec)) {
        Some(launch) if launch != command => (launch, false),
        _ => (command.to_string(), true),
    }
}

/// Claude Code permission template and push guard hook for workers (ADR-019); kept
/// identical to `skills/core/cda-dev/templates/` (checked by a test below).
const WORKER_SETTINGS_TEMPLATE: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/worker-settings.json"));

/// Render the template for a worker on `branch` in a repo whose default branch is
/// `default`, editing `worktree`, guarded by `<cda_hook> push-guard`, which also lets the
/// read-only scripts of the kit at `kit` run (none when empty): push only to its own
/// branch, never to the default one. A branch
/// name outside `[A-Za-z0-9._/@+-]` counts as unknown; no push when either is unknown or
/// they are equal. `cda_hook` is an absolute path (the hook fails closed). `web` adds
/// `WebSearch` and `WebFetch` to `allow` (`--web`). `None` when a path holds a quote,
/// paren or `*` (rule syntax).
#[cfg(test)]
pub fn worker_settings_json(
    branch: &str,
    default: &str,
    worktree: &str,
    kit: &str,
    cda_hook: &str,
    web: bool,
) -> Option<String> {
    worker_settings_json_with(branch, default, worktree, kit, cda_hook, web, &SettingsExtra::default())
}

/// What a Claude worker's settings add to [`worker_settings_json`] (amendment 2026-12-11).
#[derive(Default)]
pub struct SettingsExtra {
    /// `<claude config dir>/skills` (`__SKILLS__`): `foam-board.sh` allowed by that path too.
    /// Empty: those rules are dropped.
    pub skills: String,
    /// `$CDAMUX_HOME`, handed to the guard (`--cdamux-home=`): `--body-file` may name a
    /// scratch file there. Empty: no argument.
    pub cdamux_home: String,
    /// The file these settings are written to, handed to the guard (`--settings=`): rtk
    /// forms are judged against its rules. Empty: no argument, rtk refused.
    pub settings: String,
    /// `cdamux worker spawn --planner`: `gh issue create` allowed and passed by the guard.
    pub planner: bool,
}

/// [`worker_settings_json`] with the [`SettingsExtra`] of a Claude worker. Rules naming
/// the kit or the skills dir are dropped when that path is unknown.
pub fn worker_settings_json_with(
    branch: &str,
    default: &str,
    worktree: &str,
    kit: &str,
    cda_hook: &str,
    web: bool,
    extra: &SettingsExtra,
) -> Option<String> {
    let SettingsExtra { skills, cdamux_home, settings, planner } = extra;
    if worktree.is_empty()
        || cda_hook.is_empty()
        || format!("{worktree}{kit}{cda_hook}{skills}{cdamux_home}{settings}").contains(['\'', '"', '(', ')', '*'])
    {
        return None;
    }
    let (branch, default) = guard_refs(branch, default);
    let fill = |r: &str| {
        r.replace("__BRANCH__", &branch)
            .replace("__DEFAULT__", &default)
            .replace("__WORKTREE__", worktree)
            .replace("__KIT__", kit)
            .replace("__SKILLS__", skills)
            .replace("__CDAMUX_HOME__", cdamux_home)
            .replace("__CDA_HOOK__", cda_hook)
            .replace("__SETTINGS__", settings)
    };
    let mut v: Value = serde_json::from_str(WORKER_SETTINGS_TEMPLATE).expect("embedded template");
    for key in ["allow", "deny"] {
        let rules: Vec<Value> = v["permissions"][key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|r| !branch.is_empty() || key == "deny" || !(r.starts_with("Bash(git push") || r.contains("__BRANCH__")))
            .filter(|r| !default.is_empty() || !r.contains("__DEFAULT__"))
            .filter(|r| !kit.is_empty() || !r.contains("__KIT__"))
            .filter(|r| !skills.is_empty() || !r.contains("__SKILLS__"))
            .map(|r| Value::from(fill(r)))
            .collect();
        v["permissions"][key] = Value::Array(rules);
    }
    if let Some(allow) = v["permissions"]["allow"].as_array_mut() {
        if web {
            allow.extend(["WebSearch", "WebFetch"].map(Value::from));
        }
        if *planner {
            allow.push(Value::from("Bash(gh issue create *)"));
        }
    }
    for hook in v["hooks"]["PreToolUse"].as_array_mut().into_iter().flatten() {
        for h in hook["hooks"].as_array_mut().into_iter().flatten() {
            let Some(c) = h["command"].as_str() else { continue };
            let mut c = c.to_string();
            if cdamux_home.is_empty() {
                c = c.replace(" '--cdamux-home=__CDAMUX_HOME__'", "");
            }
            if settings.is_empty() {
                c = c.replace(" '--settings=__SETTINGS__'", "");
            }
            if *planner {
                c = c.replace(" || exit 2", " '--issue-create' || exit 2");
            }
            h["command"] = Value::from(fill(&c));
        }
    }
    serde_json::to_string_pretty(&v).ok()
}

/// Own branch and default branch as the push guard gets them: a name outside
/// `[A-Za-z0-9._/@+-]` counts as unknown (empty), and no own branch when the default is
/// unknown or equal to it.
fn guard_refs(branch: &str, default: &str) -> (String, String) {
    let safe = |b: &str| {
        b.chars().all(|c| c.is_ascii_alphanumeric() || "._/@+-".contains(c)).then(|| b.to_string()).unwrap_or_default()
    };
    let default = safe(default);
    let branch = Some(safe(branch)).filter(|b| !default.is_empty() && *b != default).unwrap_or_default();
    (branch, default)
}

/// The dedicated, low-privilege API key a Grok worker runs with (owner-provided, one line;
/// readable by the worker through its environment, never by its sandboxed code as a file).
pub fn grok_key_file() -> Option<PathBuf> {
    Some(cdamux_state_dir("keys")?.join("grok"))
}

/// Why a client cannot run a guarded worker now (version, key), or `None`: Codex needs
/// hook `onFailure`, Grok Build, OpenCode and Antigravity their covered version and the
/// owner's dedicated API key ([`crate::adapter::AgentAdapter::detect`]). Only Claude runs
/// without the sandbox, and it has nothing to detect.
pub fn setup_refusal(client: &str, command: &str) -> Option<String> {
    crate::adapter::get(normalize_client_name(client))?.detect(command)
}

/// Why `--guard=sandbox` cannot run `client`: an OS without a renderer, Linux without working
/// bubblewrap user namespaces (a real probe), or a client without network facts.
pub fn sandbox_refusal(client: &str) -> Option<String> {
    let client = normalize_client_name(client);
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return Some("--guard=sandbox runs on macOS and Linux only".into());
    }
    #[cfg(target_os = "linux")]
    if let Some(why) = crate::sandbox_bwrap::probe() {
        return Some(why);
    }
    if crate::boundary::client_facts(client).is_none() {
        return Some(format!("--guard=sandbox has no boundary plan for {client}"));
    }
    None
}

/// Why `--guard=text` cannot run `client`: only Claude ever had the text guard (hook plus
/// allowlist); every other client runs under `--guard=sandbox` (ADR-028).
pub fn text_guard_refusal(client: &str) -> Option<String> {
    let client = normalize_client_name(client);
    (client != "claude").then(|| format!("--guard=text covers Claude only (ADR-028): run {client} with --guard=sandbox"))
}

/// `--guard=sandbox` cannot run on an account yet: its dir is unreadable inside the sandbox.
pub(crate) fn sandbox_account_refusal(sandbox: bool, account: Option<&crate::account::Account>) -> Option<String> {
    let a = account.filter(|_| sandbox)?;
    Some(format!(
        "--guard=sandbox does not support accounts yet (resolved account '{}': the account dir is unreadable there); drop --account / default_account, or run Claude with --guard=text",
        a.label
    ))
}

/// The branch the guard of a worker in `worktree` would name as its own: the one checked
/// out, empty when detached or unknown.
fn own_branch(worktree: &Path) -> String {
    current_branch(worktree).filter(|b| b != "HEAD").unwrap_or_default()
}

/// Why a worker may not be restored in `worktree`, or `None`. The renderers take the own
/// branch from `HEAD`, which the worker can move (`git switch -c`), so `HEAD` must still be
/// `pinned`, the branch recorded on the agent doc at spawn (ADR-019 amendment 2026-12-10).
/// Clients that get no own-branch rules are not concerned.
pub(crate) fn spawn_branch_refusal(client: &str, pinned: Option<&str>, worktree: &Path) -> Option<String> {
    let client = normalize_client_name(client);
    if !crate::adapter::capabilities(client).own_branch_rules {
        return None;
    }
    let Some(pinned) = pinned else {
        return Some("no spawn branch on the agent record: cannot tell which branch this worker may push; spawn a new one".into());
    };
    let head = own_branch(worktree);
    (head != pinned).then(|| {
        format!(
            "{} is on branch {head:?}, the worker was spawned on {pinned:?}: switch it back, then restore",
            worktree.display()
        )
    })
}

/// `<claude config dir>/skills`: `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
fn claude_skills_dir() -> Option<PathBuf> {
    let claude = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".claude")))?;
    Some(claude.join("skills"))
}

/// The ai-dev-kit checkout, found through the skill link `install.sh` writes:
/// `<claude config dir>/skills/cda-kanban` → `<kit>/skills/core/cda-kanban`.
pub fn kit_root() -> Option<PathBuf> {
    let skill = claude_skills_dir()?.join("cda-kanban").canonicalize().ok()?;
    let kit = skill.ancestors().nth(3)?;
    kit.join(BOARD_SCRIPT).is_file().then(|| kit.to_path_buf())
}

const BOARD_SCRIPT: &str = "skills/core/cda-kanban/scripts/foam-board.sh";

/// The kit's board script: the one path the guard accepts, as it is given the same [`kit_root`].
pub(crate) fn kit_board() -> Option<PathBuf> {
    kit_root().map(|k| k.join(BOARD_SCRIPT))
}

/// The `cda-hook` binary every worker guard runs (PRD-533), as an absolute path: `CDA_HOOK`
/// (absolute), else next to the running cdamux (the Nix package installs both), else on
/// `PATH`. `None` when absent: the caller refuses to spawn rather than run without it.
pub(crate) fn cda_hook_bin() -> Option<PathBuf> {
    find_cda_hook(std::env::var_os("CDA_HOOK"), std::env::current_exe().ok(), std::env::var_os("PATH"))
}

/// [`cda_hook_bin`] on explicit inputs: `env` (`CDA_HOOK`), `exe` (the running binary),
/// `path` (`PATH`). A set, non-empty `CDA_HOOK` is that path or nothing (no silent fallback
/// to another build).
fn find_cda_hook(env: Option<std::ffi::OsString>, exe: Option<PathBuf>, path: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let usable = |p: &PathBuf| p.is_absolute() && p.is_file();
    if let Some(env) = env.filter(|e| !e.is_empty()) {
        return Some(PathBuf::from(env)).filter(usable);
    }
    let sibling = exe.and_then(|e| Some(e.canonicalize().ok()?.parent()?.join("cda-hook")));
    let on_path = path.into_iter().flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).map(|d| d.join("cda-hook"));
    sibling.into_iter().chain(on_path).find(usable)
}

/// Whether `cda_hook` refuses `rm -rf x`, as a guard that narrows `rm` does.
fn guard_narrows_rm(cda_hook: &str) -> bool {
    let probe = || -> io::Result<Option<i32>> {
        let mut child = Command::new(cda_hook)
            .args(["push-guard", "", "", "", ""])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        // A broken pipe only means the guard did not read the payload: its exit code decides.
        if let Some(mut stdin) = child.stdin.take() {
            let _ = io::Write::write_all(&mut stdin, br#"{"tool_name":"Bash","tool_input":{"command":"rm -rf x"}}"#);
        }
        Ok(child.wait()?.code())
    };
    matches!(probe(), Ok(Some(2)))
}

/// `rm *` and the by-path `foam-board.sh` rules are safe only if the guard narrows them, and
/// `cda_hook` may be older than the embedded template: they are dropped from the rendered
/// `settings` unless it refuses `rm -rf x`.
fn fit_to_guard(settings: String, cda_hook: &str) -> Option<String> {
    if guard_narrows_rm(cda_hook) {
        return Some(settings);
    }
    eprintln!(
        "cdamux: WARNING {cda_hook} does not refuse rm -rf (older than cdamux?): worker gets no rm or \
         foam-board.sh path rules (rebuild: nix build .#cda-hook)"
    );
    let mut v: Value = serde_json::from_str(&settings).ok()?;
    v["permissions"]["allow"]
        .as_array_mut()?
        .retain(|r| r.as_str().is_none_or(|r| r != "Bash(rm *)" && !r.contains("/foam-board.sh ")));
    serde_json::to_string_pretty(&v).ok()
}

/// Why a worker's permission settings could not be rendered, naming a missing `cda-hook`.
pub(crate) fn permission_settings_error() -> String {
    let mut msg = String::from("cannot write worker permission settings");
    if cda_hook_bin().is_none() {
        msg.push_str(" (cda-hook not found: set CDA_HOOK, or install it next to cdamux or on PATH: nix build .#cda-hook)");
    }
    msg
}

/// Claude workers under `--guard=text`: write `$CDAMUX_HOME/settings/<host>.json`, with the
/// project's opted-in prefixes ([`crate::worker_optin`]), and append
/// `--permission-mode dontAsk --settings <file>` to `command`. `None` when the files cannot
/// be written or the client is not Claude ([`text_guard_refusal`] gives the reason). `web`
/// adds Claude's web tools; a planner Claude worker (`--planner`) may also run
/// `gh issue create`.
pub(crate) fn with_worker_permissions_as(
    command: &str,
    client: &str,
    host: &str,
    worktree: &Path,
    (web, planner): (bool, bool),
) -> Option<String> {
    if normalize_client_name(client) != "claude" {
        return None;
    }
    let branch = current_branch(worktree).filter(|b| b != "HEAD").unwrap_or_default();
    let default = crate::worktree::default_branch(worktree).unwrap_or_default();
    let dir = cdamux_state_dir("settings")?;
    let wt = worktree.canonicalize().ok()?;
    let kit = kit_root().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let cda_hook = cda_hook_bin()?.to_string_lossy().into_owned();
    let extra = SettingsExtra {
        skills: claude_skills_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        cdamux_home: crate::paths::cdamux_home().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        planner,
        settings: dir.join(format!("{host}.json")).to_string_lossy().into_owned(),
    };
    let json = worker_settings_json_with(&branch, &default, &wt.to_string_lossy(), &kit, &cda_hook, web, &extra)?;
    let json = fit_to_guard(json, &cda_hook)?;
    // An unreadable config or an invalid entry renders nothing (fail closed).
    let config = crate::load_config().ok()?.worker;
    let prefixes = crate::worker_optin::project_allow(&config, &wt).ok()?;
    let flake_refs = crate::worker_optin::project_flake_refs(&config, &wt);
    let json = crate::worker_optin::customize_settings(json, &prefixes, &flake_refs)?;
    let file = dir.join(format!("{host}.json"));
    crate::state::write_atomic(&file, json.as_bytes()).ok()?;
    Some(format!(
        "{command} --permission-mode dontAsk --settings {}",
        shell_single_quote(&file.to_string_lossy())
    ))
}

/// `file` as a permission rule can name it: absolute, without rule syntax.
fn rule_path(file: &Path) -> Option<&str> {
    file.to_str().filter(|f| f.starts_with('/') && !f.contains(['(', ')', '*', '?', '[', ']', '{', '}']))
}

/// Let the text-guarded Claude `host` write `file`, outside its worktree: one `Edit` rule in
/// the settings [`with_worker_permissions_as`] rendered. For the reviewer's verdict file,
/// which lives outside the tree under review; without the rule `dontAsk` denies the write.
pub(crate) fn allow_write(host: &str, file: &Path) -> Option<()> {
    let rule = format!("Edit(/{})", rule_path(file)?);
    let settings = cdamux_state_dir("settings")?.join(format!("{host}.json"));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&settings).ok()?).ok()?;
    v["permissions"]["allow"].as_array_mut()?.push(Value::from(rule));
    crate::state::write_atomic(&settings, serde_json::to_string_pretty(&v).ok()?.as_bytes()).ok()
}

/// Claude flags of a reviewer that only reads (`run --mode review`, #1038): no tool that runs
/// code exists, no user or project settings (so no hooks) and no MCP server is loaded, and the
/// one write allowed is `verdict`. The settings go to `dir`, the reviewer's cwd; `add_dirs`
/// are what it may read besides. A CLI too old for a flag exits and the review is an error.
/// `None` when a path cannot be written into a rule or the file cannot be written.
pub(crate) fn read_only_flags(dir: &Path, verdict: &Path, add_dirs: &[PathBuf]) -> Option<String> {
    let verdict = rule_path(verdict)?;
    let settings = serde_json::json!({"permissions": {
        "allow": [format!("Edit(/{verdict})")],
        "deny": ["Bash", "PowerShell", "WebFetch", "WebSearch", "NotebookEdit", "Task", "Agent"],
    }});
    let file = dir.join("settings.json");
    std::fs::write(&file, settings.to_string()).ok()?;
    let quoted = |p: &Path| shell_single_quote(&p.to_string_lossy());
    let dirs: String = add_dirs.iter().map(|d| format!(" {}", quoted(d))).collect();
    Some(format!(
        "--restricted --strict-mcp-config --tools Read,Grep,Glob,Write --permission-mode dontAsk --settings {} --add-dir{dirs}",
        quoted(&file)
    ))
}

/// Exec-policy rules of a Codex worker (only git / gh / `cdamux msg` run outside the
/// sandbox).
pub const CODEX_WORKER_RULES: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/worker-codex.rules"));

/// Environment of a Codex worker's commands: no editor or pager for a non-interactive agent
/// to get stuck in (or to drive through `write_stdin`, which has no hook). Set on the launch
/// command and in `shell_environment_policy`.
pub const CODEX_WORKER_ENV: [(&str, &str); 10] = [
    ("GIT_EDITOR", "false"),
    ("GIT_SEQUENCE_EDITOR", "false"),
    ("GH_EDITOR", "false"),
    ("EDITOR", "false"),
    ("VISUAL", "false"),
    ("GIT_PAGER", "cat"),
    ("GH_PAGER", "cat"),
    ("PAGER", "cat"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GH_PROMPT_DISABLED", "1"),
];

/// First Codex release whose hooks honour `onFailure: "block"` (PR #62831, tag
/// `rust-v0.173.0`): older ones ignore the key, so a guard that crashes or times out would
/// let the call run.
pub const CODEX_MIN_VERSION: [u64; 3] = [0, 173, 0];

/// True when `version` (`codex --version` output) is `codex-cli X.Y.Z` at or above
/// [`CODEX_MIN_VERSION`]; pre-releases and anything else are refused.
pub fn codex_version_ok(version: &str) -> bool {
    let nums: Option<Vec<u64>> =
        version.trim().strip_prefix("codex-cli ").and_then(|v| v.split('.').map(|n| n.parse().ok()).collect());
    nums.is_some_and(|n| n.len() == 3 && n.as_slice() >= CODEX_MIN_VERSION.as_slice())
}

/// Why the Codex CLI of `command` (its first word) may not run a worker: fail closed when
/// `--version` does not run or is below [`CODEX_MIN_VERSION`].
pub fn codex_version_refusal(command: &str) -> Option<String> {
    let exe = command.split_whitespace().next().unwrap_or("codex");
    let out = Command::new(exe).arg("--version").output().ok().filter(|o| o.status.success());
    let version = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let min = CODEX_MIN_VERSION.map(|n| n.to_string()).join(".");
    (!codex_version_ok(&version)).then(|| {
        format!(
            "codex worker needs codex-cli >= {min} (hook onFailure; ADR-019 amendment 2026-12-08), \
             `{exe} --version` gave {:?}",
            version
        )
    })
}

/// Sandbox filesystem entries that let a linked worktree's git run inside the Codex sandbox
/// (git never runs outside it; network goes through `cdamux worker push|fetch|pr-create`):
/// write on the resolved gitdir (spelled as its `.git` pointer says: Codex lifts its `.git`
/// protection only for that exact path), on the shared objects, and on the own branch's ref,
/// ref lock and reflog only; read-only on what would redirect git's config or objects
/// (`commondir`, `gitdir`, `config.worktree`, `objects/info`). Creates the own branch's ref
/// and log dirs. Built from the spawn record ([`crate::worker_git::worker_git_record`]), not
/// from the current `.git` pointer or `HEAD`. Empty when the branch is no `worker/<x>/<name>`.
pub fn codex_git_entries(rec: &crate::worker_git::WorkerGitRecord) -> Vec<(String, &'static str)> {
    let (gitdir, common, branch) = (&rec.gitdir, &rec.common, rec.branch.as_str());
    let Some((parent, _)) = branch.rsplit_once('/') else {
        return Vec::new();
    };
    let seg_ok = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "_@+-".contains(c));
    if !branch.starts_with("worker/") || branch.split('/').count() != 3 || !branch.split('/').all(seg_ok) {
        return Vec::new();
    }
    let _ = fs::create_dir_all(common.join("refs/heads").join(parent));
    let _ = fs::create_dir_all(common.join("logs/refs/heads").join(parent));
    let s = |p: PathBuf| p.to_string_lossy().into_owned();
    let mut out = vec![(s(gitdir.clone()), "write")];
    if let Some(real) = gitdir.canonicalize().ok().map(s).filter(|r| *r != out[0].0) {
        out.push((real, "write"));
    }
    out.extend([
        (s(common.join("objects")), "write"),
        (s(common.join("refs/heads").join(branch)), "write"),
        (s(common.join(format!("refs/heads/{branch}.lock"))), "write"),
        (s(common.join("logs/refs/heads").join(branch)), "write"),
        (s(gitdir.join("commondir")), "read"),
        (s(gitdir.join("gitdir")), "read"),
        (s(gitdir.join("config.worktree")), "read"),
        (s(common.join("objects/info")), "read"),
    ]);
    out
}

/// The branch of a worker spawned in its own worktree. The middle segment names this worker
/// alone (`+` is in no run id nor name), so its ref dir holds no other worker's ref.
pub fn worker_branch(run: &str, name: &str) -> String {
    format!("worker/{run}+{name}/{name}")
}

/// The ref dir of a [`worker_branch`] (`worker/<run>+<name>`, under `refs/heads`); `None` for
/// any other branch, the `worker/<run>/<name>` of earlier spawns included (shared by a run).
pub(crate) fn own_ref_dir(branch: &str) -> Option<&str> {
    let (dir, name) = branch.rsplit_once('/')?;
    let (run, owner) = dir.strip_prefix("worker/")?.split_once('+')?;
    (!run.is_empty() && !name.is_empty() && owner == name).then_some(dir)
}

/// The git write set of a bubblewrap sandbox, from [`codex_git_entries`]'s: git creates
/// `<ref>.lock` and renames it over the ref, which no file bind allows (the lock does not
/// exist yet; a mounted ref cannot be renamed over), so the worker's own ref and reflog dirs
/// are writable instead (#1091, ADR-019). A branch without its own dir keeps the file binds.
/// The `.keep` files (ignored by git) stop a host `git gc` from removing a mounted dir.
pub fn bwrap_git_sets(common: &Path, branch: &str, write: &mut Vec<PathBuf>) {
    let Some(own) = own_ref_dir(branch) else { return };
    for dir in ["refs/heads", "logs/refs/heads"].map(|d| common.join(d).join(own)) {
        // The worker writes in `dir`: O_EXCL never follows a planted link nor opens a FIFO.
        let _ = fs::File::create_new(dir.join(".keep"));
        write.retain(|p| !p.starts_with(&dir));
        write.push(dir);
    }
}

/// Agent sockets a Codex worker's sandbox never gets (also with `--web`): unset on the
/// launch command and excluded in `shell_environment_policy`. The helpers use the SSH agent
/// recorded at spawn ([`crate::worker_git::WorkerGitRecord`]).
pub const CODEX_AGENT_SOCKETS: [&str; 3] = ["SSH_AUTH_SOCK", "SSH_AGENT_PID", "GPG_AGENT_INFO"];

/// System temp dirs (the profile denies them; never a place for the cdamux binary).
const SYSTEM_TMP: [&str; 4] = ["/tmp", "/private/tmp", "/var/tmp", "/private/var/tmp"];

/// True when `exe` (canonical) lies under none of `writable` (each compared canonical too).
pub fn exe_outside(exe: &Path, writable: &[PathBuf]) -> bool {
    let real = exe.canonicalize().unwrap_or_else(|_| exe.to_path_buf());
    writable.iter().all(|w| {
        let w_real = w.canonicalize().unwrap_or_else(|_| w.clone());
        !real.starts_with(&w_real) && !real.starts_with(w)
    })
}

/// Files under `$HOME` a Codex worker's sandbox may not read (ADR-019 (f)).
pub const CODEX_SECRET_PATHS: [&str; 8] =
    [".ssh", ".gnupg", ".aws", ".config/gh", ".codex", ".git-credentials", ".netrc", ".config/git/credentials"];

/// `config.toml` of a Codex worker's own CODEX_HOME (ADR-019 amendment 2026-12-08): no
/// approvals, the `cdamux_worker` permission profile (writes in the workspace, `tmp` and the
/// `git` entries ([`codex_git_entries`]) only — the system temp dirs are denied —, the
/// `deny_read` dirs unreadable, network only
/// with `web`), commands get `TMPDIR=<tmp>` and [`CODEX_WORKER_ENV`], web search only with
/// `web`, hooks on, `projects` untrusted (their `.codex/` config, rules and hooks never
/// load; the TUI then shows its restricted screen, whose Enter never saves trust), file auth
/// (the user's `auth.json` is linked in).
pub fn codex_worker_config(
    projects: &[String],
    deny_read: &[String],
    tmp: &str,
    git: &[(String, &str)],
    web: bool,
    gitconfig: Option<&str>,
) -> Option<String> {
    let mut filesystem: serde_json::Map<String, Value> = deny_read.iter().map(|d| (d.clone(), json!("deny"))).collect();
    filesystem.extend([(":tmpdir".into(), json!("deny")), (":slash_tmp".into(), json!("deny")), (tmp.into(), json!("write"))]);
    filesystem.extend(git.iter().map(|(p, mode)| (p.clone(), json!(mode))));
    let mut env: HashMap<&str, &str> = CODEX_WORKER_ENV.into_iter().collect();
    env.extend([("TMPDIR", tmp), ("TMP", tmp), ("TEMP", tmp)]);
    // `~/.gitconfig` is unreadable in the sandbox: the user's identity only.
    env.extend(gitconfig.map(|g| ("GIT_CONFIG_GLOBAL", g)));
    let trust: serde_json::Map<String, Value> =
        projects.iter().map(|p| (p.clone(), json!({ "trust_level": "untrusted" }))).collect();
    let doc = json!({
        "approval_policy": "never",
        "default_permissions": "cdamux_worker",
        "web_search": if web { "live" } else { "disabled" },
        "cli_auth_credentials_store": "file",
        "features": { "hooks": true },
        "permissions": { "cdamux_worker": {
            "extends": ":workspace",
            "filesystem": filesystem,
            "network": { "enabled": web },
        }},
        "projects": trust,
        "shell_environment_policy": { "set": env, "exclude": CODEX_AGENT_SOCKETS },
    });
    toml::to_string(&toml::Value::try_from(doc).ok()?).ok()
}

/// `hooks.json` of a Codex worker: the cdamux entries of the user's own hooks file (the
/// status / stuck-detector feed; other user hooks would run untrusted under
/// `--dangerously-bypass-hook-trust`, so they are dropped). No guard: the sandbox is the
/// boundary (ADR-028).
pub fn codex_worker_hooks(user_hooks: Option<&str>) -> String {
    let user: Value = user_hooks.and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
    let ours = |g: &Value| {
        g["hooks"].as_array().is_some_and(|h| h.iter().any(|x| x["command"].as_str().is_some_and(|c| c.contains("/cdamux/hooks/"))))
    };
    let mut hooks = serde_json::Map::new();
    for (event, groups) in user["hooks"].as_object().into_iter().flatten() {
        let kept: Vec<Value> = groups.as_array().into_iter().flatten().filter(|g| ours(g)).cloned().collect();
        if !kept.is_empty() {
            hooks.insert(event.clone(), Value::Array(kept));
        }
    }
    serde_json::to_string_pretty(&json!({ "hooks": hooks })).unwrap_or_default()
}

/// The user's CODEX_HOME (`$CODEX_HOME`, else `~/.codex`).
fn user_codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".codex")))
}

/// Codex workers: render `$CDAMUX_HOME/codex/<host>/` (outside the worktree, so the
/// sandbox cannot write it) and run `env CODEX_HOME=<it> <command> -a never
/// --dangerously-bypass-hook-trust` (the per-worker hooks would otherwise wait for a trust
/// review in `/hooks`). Sessions stay in that dir across restores; config, hooks and rules
/// are rewritten each time. `account` (PRD-513) picks whose `auth.json` is linked in; its home
/// is unreadable in the sandbox like the user's. `None` when a file cannot be written or a
/// path cannot be put in a rule.
fn with_codex_boundary(
    command: &str,
    host: &str,
    worktree: &Path,
    web: bool,
    account: Option<&crate::account::Account>,
) -> Option<String> {
    let wt = worktree.canonicalize().ok()?;
    let kit = kit_root().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let wt_s = wt.to_string_lossy().into_owned();
    // The rules name cdamux by absolute path: no PATH lookup decides which program leaves
    // the sandbox.
    let cdamux = cdamux_exe();
    if !cdamux.starts_with('/') || cdamux.contains(['"', '\\', '\'', ' ', '\n']) {
        return None;
    }
    let tmp = cdamux_state_dir("codex")?.join(format!("{host}.tmp"));
    let record = crate::worker_git::worker_git_record(host, &wt);
    // The binary the rules let out of the sandbox must not be one the sandbox can replace.
    let writable: Vec<PathBuf> = [Some(wt.clone()), Some(tmp.clone())]
        .into_iter()
        .chain(record.iter().flat_map(|r| [Some(r.gitdir.clone()), Some(r.common.join("objects"))]))
        .chain(SYSTEM_TMP.iter().map(|t| Some(PathBuf::from(t))))
        .chain([std::env::var_os("TMPDIR").map(PathBuf::from)])
        .flatten()
        .collect();
    if !exe_outside(Path::new(&cdamux), &writable) {
        return None;
    }

    let home = cdamux_state_dir("codex")?.join(host);
    crate::paths::create_private_dir(&home.join("rules")).ok()?;
    let user_home = user_codex_home();
    let mut deny_read: Vec<String> = std::env::var_os("HOME")
        .map(PathBuf::from)
        .into_iter()
        .flat_map(|h| CODEX_SECRET_PATHS.map(|d| h.join(d)))
        .chain(user_home.clone())
        .chain(account.map(|a| a.dir.clone()))
        .chain([home.clone()])
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    deny_read.dedup();
    // The TUI resolves trust on the repo root; a linked worktree's root is the main checkout.
    let main_root = crate::worktree::git_stdout(&wt, &["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .and_then(|d| Path::new(&d).parent().map(|p| p.to_string_lossy().into_owned()));
    let projects: Vec<String> = [Some(wt_s.clone()), main_root].into_iter().flatten().collect();
    // The commands' temp dir: the system ones are denied.
    crate::paths::create_private_dir(&tmp).ok()?;
    // Branch and git dirs are recorded once, at spawn (fresh worktree), outside the sandbox:
    // at restore, HEAD and the gitdir (writable in the sandbox) could name anything.
    let git = record.as_ref().map(codex_git_entries).unwrap_or_default();
    // The record holds the SSH agent socket the helpers use: neither it nor the socket (and
    // its dir) is readable in the sandbox, `--web` or not.
    let sock = record.as_ref().and_then(|r| r.ssh_auth_sock.clone()).or_else(|| std::env::var("SSH_AUTH_SOCK").ok());
    deny_read.extend(cdamux_state_dir("settings").map(|d| d.join(format!("{host}.git.json")).to_string_lossy().into_owned()));
    for s in sock.iter().filter(|s| s.starts_with('/')) {
        deny_read.push(s.clone());
        deny_read.extend(Path::new(s).parent().filter(|p| p.parent().is_some()).map(|p| p.to_string_lossy().into_owned()));
    }
    // Review of #506, shared with the grok sandbox: `$HOME` and `$CDAMUX_HOME` (other agents'
    // inboxes, prompts, records) are unreadable as a whole, the toolchain dirs readable,
    // their secrets denied again; no other terminal (/dev/ttys*, /dev/pty*) can be opened.
    let user_dir = std::env::var_os("HOME").map(PathBuf::from);
    deny_read.extend(user_dir.iter().chain(crate::paths::cdamux_home().as_ref()).map(|p| p.to_string_lossy().into_owned()));
    deny_read.extend(user_dir.iter().flat_map(|h| crate::worker_sandbox::TOOLCHAIN_SECRETS.map(|s| h.join(s).to_string_lossy().into_owned())));
    deny_read.extend(["/dev/ttys*", "/dev/pty*"].map(String::from));
    let gitconfig = cdamux_state_dir("codex")?.join(format!("{host}.gitconfig"));
    crate::state::write_atomic(&gitconfig, git_identity_config().as_bytes()).ok()?;
    let mut entries = git.clone();
    entries.push((wt_s.clone(), "write"));
    entries.push((gitconfig.to_string_lossy().into_owned(), "read"));
    entries.extend(user_dir.iter().flat_map(|h| crate::worker_sandbox::fluffmind_codex_entries(h)));
    // The main repo's common git dir (config, refs, objects: git status / commit read them)
    // and the kit's skills (the guard's read-only kit scripts), not the whole kit checkout.
    let extra: Vec<PathBuf> = record
        .iter()
        .map(|r| r.common.clone())
        .chain((!kit.is_empty()).then(|| Path::new(&kit).join("skills")))
        .collect();
    let readable = match &user_dir {
        Some(h) => crate::worker_sandbox::readable_exceptions(h, &extra),
        None => extra,
    };
    // Second review of #506: reads closed by default (other repos, other agents' config dirs,
    // `$TMPDIR`); Codex's platform defaults (`:minimal`), the system roots, the toolchains.
    deny_read.push(":root".into());
    entries.push((":minimal".into(), "read"));
    let system = crate::sandbox_profile::SYSTEM_READ.iter().map(PathBuf::from).filter(|p| p.exists());
    entries.extend(system.chain(readable).map(|p| (crate::sandbox_profile::canonical(&p).to_string_lossy().into_owned(), "read")));
    let config = codex_worker_config(&projects, &deny_read, &tmp.to_string_lossy(), &entries, web, Some(&gitconfig.to_string_lossy()))?;
    crate::state::write_atomic(&home.join("config.toml"), config.as_bytes()).ok()?;
    let user_hooks = user_home.as_ref().and_then(|h| fs::read_to_string(h.join("hooks.json")).ok());
    crate::state::write_atomic(&home.join("hooks.json"), codex_worker_hooks(user_hooks.as_deref()).as_bytes()).ok()?;
    let rules = CODEX_WORKER_RULES.replace("__CDAMUX__", &cdamux);
    crate::state::write_atomic(&home.join("rules/cdamux-worker.rules"), rules.as_bytes()).ok()?;
    // Reuse the account's login, else the user's (file store); a keyring login is keyed by
    // CODEX_HOME and is not reachable from here: the worker then asks to log in (an account
    // without `auth.json` is refused at spawn instead).
    let auth = home.join("auth.json");
    let login_home = account.map(|a| a.dir.clone()).or(user_home);
    let src = login_home.map(|h| h.join("auth.json")).filter(|p| p.is_file());
    // A host name is reused after a reap: drop a link left by a spawn on another account (a
    // real file written by a login inside the worker is kept).
    if fs::read_link(&auth).is_ok_and(|t| Some(&t) != src.as_ref()) {
        let _ = fs::remove_file(&auth);
    }
    if let Some(src) = src {
        if fs::symlink_metadata(&auth).is_err() {
            let _ = std::os::unix::fs::symlink(src, &auth);
        }
    }
    let unset: String = CODEX_AGENT_SOCKETS.iter().map(|k| format!(" -u {k}")).collect();
    let env: String = CODEX_WORKER_ENV.iter().map(|(k, v)| format!(" {k}={v}")).collect();
    Some(format!(
        "env{unset} CODEX_HOME={}{env} {command} -a never --dangerously-bypass-hook-trust",
        shell_single_quote(&home.to_string_lossy())
    ))
}

/// The global git config of a sandboxed worker: the user's `user.name` / `user.email` (read
/// now, outside the sandbox; `~/.gitconfig` is unreadable there) and signing off. The sandbox
/// never gets a key, and `/etc/gitconfig` may ask for signatures; global overrides system
/// (a repo's own config still wins).
fn git_identity_config() -> String {
    let get = |k: &str| {
        Command::new("git")
            .args(["config", "--global", "--get", k])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().replace(['"', '\\', '\n'], ""))
            .filter(|s| !s.is_empty())
    };
    let mut out = String::from("[user]\n");
    for k in ["name", "email"] {
        if let Some(v) = get(&format!("user.{k}")) {
            out.push_str(&format!("\t{k} = \"{v}\"\n"));
        }
    }
    out.push_str("[commit]\n\tgpgsign = false\n[tag]\n\tgpgsign = false\n\tforceSignAnnotated = false\n");
    out
}

/// What every client under the cdamux OS sandbox shares ([`crate::worker_sandbox`]): its
/// dirs under `$CDAMUX_HOME/sandbox/<host>/` (`guard/` holds the client config the sandbox
/// cannot write), and a [`crate::worker_sandbox::SandboxRun`] with the client fields (client,
/// domains, key, read-only paths) left for the caller.
struct SandboxBase {
    dir: PathBuf,
    home: PathBuf,
    guard_dir: PathBuf,
    run: crate::worker_sandbox::SandboxRun,
}

/// Render the parts of a sandboxed worker every client shares. `None` when a file cannot be
/// written or the cdamux binary lies where the sandbox can write.
fn sandbox_base(host: &str, worktree: &Path, web: bool) -> Option<SandboxBase> {
    use crate::worker_sandbox as ws;
    let wt = worktree.canonicalize().ok()?;
    let dir = ws::sandbox_dir(host)?;
    let (home, guard_dir) = (dir.join("home"), dir.join("guard"));
    for d in [home.clone(), guard_dir.clone(), dir.join("tmp"), dir.join("run")] {
        crate::paths::create_private_dir(&d).ok()?;
    }
    let kit = kit_root().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let cda_hook = cda_hook_bin()?;
    let record = crate::worker_git::worker_git_record(host, &wt);
    let cdamux = cdamux_exe();
    let writable: Vec<PathBuf> = [wt.clone(), dir.clone()]
        .into_iter()
        .chain(record.iter().flat_map(|r| [r.gitdir.clone(), r.common.join("objects")]))
        .chain(SYSTEM_TMP.iter().map(PathBuf::from))
        .chain(std::env::var_os("TMPDIR").map(PathBuf::from))
        .collect();
    if !cdamux.starts_with('/')
        || cdamux.contains(['"', '\\', '\'', ' ', '\n'])
        || !exe_outside(Path::new(&cdamux), &writable)
        || !exe_outside(&cda_hook, &writable)
    {
        return None;
    }
    let entries = record.as_ref().map(codex_git_entries).unwrap_or_default();
    let pick = |mode: &str| entries.iter().filter(|(_, m)| *m == mode).map(|(p, _)| PathBuf::from(p)).collect::<Vec<_>>();
    let mut git_write = pick("write");
    // Seatbelt takes literal paths, not yet existing ones included: only bubblewrap needs dirs.
    if let Some(r) = record.as_ref().filter(|_| cfg!(target_os = "linux") && !entries.is_empty()) {
        bwrap_git_sets(&r.common, &r.branch, &mut git_write);
    }
    // `$HOME` and `$CDAMUX_HOME` are unreadable in the sandbox: name what it reads there.
    let mut extra: Vec<PathBuf> = record.iter().flat_map(|r| [r.gitdir.clone(), r.common.clone()]).collect();
    // The status hooks run in the sandbox: the cda-hook binary must be readable there.
    extra.extend(cda_hook.canonicalize().ok().and_then(|n| n.parent().map(Path::to_path_buf)));
    extra.extend(Path::new(&cdamux).parent().map(Path::to_path_buf));
    extra.extend((!kit.is_empty()).then(|| Path::new(&kit).join("skills")));
    let readable = match std::env::var_os("HOME") {
        Some(h) => ws::readable_exceptions(Path::new(&h), &extra),
        None => extra,
    };
    // `~/.gitconfig` is unreadable: the sandboxed git gets the user's identity only.
    let gitconfig = guard_dir.join("gitconfig");
    crate::state::write_atomic(&gitconfig, git_identity_config().as_bytes()).ok()?;
    // The main checkout as recorded at spawn, not as the worktree's (writable) gitdir names it.
    let main = record.as_ref().and_then(|r| crate::worker_git::recorded_main(r, &wt));
    let mut run = ws::SandboxRun {
        readable,
        client: String::new(),
        worktree: wt,
        web,
        domains: Vec::new(),
        env: vec![("GIT_CONFIG_GLOBAL".into(), gitconfig.to_string_lossy().into_owned())],
        key_file: None,
        key_env: None,
        read_only: Vec::new(),
        git_write,
        git_read_only: pick("read"),
        cda_hook,
        cdamux: PathBuf::from(&cdamux),
        writable: Vec::new(),
    };
    let cfg = crate::load_config().map(|c| c.worker).unwrap_or_default();
    let user_home = std::env::var_os("HOME").map(PathBuf::from);
    crate::nix_cache::add_to_run(&mut run, &cfg, main.as_deref(), user_home.as_deref(), &dir)?;
    crate::dev_shell::add_to_run(&mut run, &cfg, main.as_deref(), &dir);
    // The worktree's mise config is trusted inside the sandbox only: nothing is written to the
    // host's trust store, and `mise env` never runs on the host.
    let trusted = run.worktree.to_string_lossy().into_owned();
    run.env.push(("MISE_TRUSTED_CONFIG_PATHS".into(), trusted));
    Some(SandboxBase { dir, home, guard_dir, run })
}

/// Write the run's `spec.json` and return `<cdamux> worker sandbox-run <host> -- <command><flags>`.
fn sandbox_launch(dir: &Path, run: &crate::worker_sandbox::SandboxRun, host: &str, command: &str, flags: &str) -> Option<String> {
    crate::state::write_atomic(&dir.join("spec.json"), serde_json::to_string_pretty(run).ok()?.as_bytes()).ok()?;
    Some(format!(
        "{} worker sandbox-run {} -- {command}{flags}",
        shell_single_quote(&run.cdamux.to_string_lossy()),
        shell_single_quote(host)
    ))
}

/// Grok Build workers (ADR-019 amendment 2026-12-08 (c)): render `$CDAMUX_HOME/sandbox/<host>/`
/// ([`crate::worker_sandbox`]) and run `<cdamux> worker sandbox-run <host> -- <command>
/// --sandbox off --permission-mode dontAsk --no-auto-update [--disable-web-search]`. `None`
/// when a file cannot be written, a path cannot go into the profile, or the cdamux binary
/// lies where the sandbox can write.
pub(crate) fn with_grok_boundary(command: &str, host: &str, worktree: &Path, web: bool) -> Option<String> {
    use crate::worker_sandbox as ws;
    let SandboxBase { dir, home, mut run, .. } = sandbox_base(host, worktree, web)?;
    crate::paths::create_private_dir(&home.join("hooks")).ok()?;
    let (allow, deny) = crate::client_sandbox::shell_rules();
    crate::state::write_atomic(&home.join("config.toml"), ws::grok_config(&allow, &deny, web)?.as_bytes()).ok()?;
    let hooks = ws::grok_hooks(&run.cdamux.to_string_lossy());
    crate::state::write_atomic(&home.join("hooks/cdamux.json"), hooks.as_bytes()).ok()?;
    run.client = "grok".into();
    run.domains = ws::GROK_DOMAINS.map(String::from).into();
    run.env = [ws::grok_env(&home, web), std::mem::take(&mut run.env)].concat();
    run.key_file = grok_key_file();
    run.key_env = Some("XAI_API_KEY".into());
    run.read_only = ws::grok_read_only(&home, &run.worktree);
    let web_flag = if web { "" } else { " --disable-web-search" };
    sandbox_launch(&dir, &run, host, command, &format!(" --sandbox off --permission-mode dontAsk --no-auto-update{web_flag}"))
}

/// The dedicated, low-privilege Anthropic API key an OpenCode worker runs with (as Grok's).
pub fn opencode_key_file() -> Option<PathBuf> {
    Some(cdamux_state_dir("keys")?.join("opencode"))
}

/// OpenCode v2 workers (ADR-019 amendment 2026-12-08 (d)), rendered but REFUSED until a live
/// check passes: the cdamux OS sandbox, the guard plugin and its
/// config under `guard/` (readable, not writable), state under `home/`, and
/// `<cdamux> worker sandbox-run <host> -- <command> --standalone` (the TUI runs its own
/// server as a child, inside the sandbox, not the shared background service). `None` as
/// [`with_grok_boundary`].
pub(crate) fn with_opencode_boundary(command: &str, host: &str, worktree: &Path, web: bool) -> Option<String> {
    use crate::worker_sandbox as ws;
    let SandboxBase { dir, home, guard_dir, mut run } = sandbox_base(host, worktree, web)?;
    let plugin = guard_dir.join("opencode-plugin");
    for d in [plugin.clone(), home.join("config")] {
        crate::paths::create_private_dir(&d).ok()?;
    }
    let index = ws::opencode_plugin(&run.cdamux.to_string_lossy(), web)?;
    crate::state::write_atomic(&plugin.join("index.mjs"), index.as_bytes()).ok()?;
    let package = r#"{"name":"cdamux-worker-guard","type":"module","main":"index.mjs"}"#;
    crate::state::write_atomic(&plugin.join("package.json"), package.as_bytes()).ok()?;
    let config = guard_dir.join("opencode.json");
    crate::state::write_atomic(&config, ws::opencode_config(&plugin, web).as_bytes()).ok()?;
    run.client = "opencode".into();
    run.domains = ws::OPENCODE_DOMAINS.map(String::from).into();
    run.env = [ws::opencode_env(&home, &config), std::mem::take(&mut run.env)].concat();
    run.key_file = opencode_key_file();
    run.key_env = Some("ANTHROPIC_API_KEY".into());
    run.read_only = ws::opencode_read_only(&home, &run.worktree);
    sandbox_launch(&dir, &run, host, command, " --standalone")
}

/// The dedicated, low-privilege Gemini API key an Antigravity worker runs with (as Grok's).
pub fn antigravity_key_file() -> Option<PathBuf> {
    Some(cdamux_state_dir("keys")?.join("antigravity"))
}

/// Antigravity CLI workers (ADR-019 amendment 2026-12-08 (e)), rendered but REFUSED until a
/// live check passes: the cdamux OS sandbox with `HOME` = the
/// worker's `home/` (no variable relocates agy's config), its `settings.json` and named
/// `cdamux` hook read-only there, and `<cdamux> worker sandbox-run <host> -- <command>`. `None`
/// as [`with_grok_boundary`].
pub(crate) fn with_antigravity_boundary(command: &str, host: &str, worktree: &Path, web: bool) -> Option<String> {
    use crate::worker_sandbox as ws;
    let SandboxBase { dir, home, mut run, .. } = sandbox_base(host, worktree, web)?;
    for d in [home.join(".gemini/antigravity-cli"), home.join(".gemini/config")] {
        crate::paths::create_private_dir(&d).ok()?;
    }
    let (allow, deny) = crate::client_sandbox::shell_rules();
    let agy_settings = ws::agy_settings(&allow, &deny, web);
    crate::state::write_atomic(&home.join(".gemini/antigravity-cli/settings.json"), agy_settings.as_bytes()).ok()?;
    let hooks = ws::agy_hooks(&run.cdamux.to_string_lossy());
    crate::state::write_atomic(&home.join(".gemini/config/hooks.json"), hooks.as_bytes()).ok()?;
    let user_home = std::env::var_os("HOME").map(PathBuf::from);
    run.client = "antigravity".into();
    run.domains = ws::AGY_DOMAINS.map(String::from).into();
    run.env = [ws::agy_env(&home, user_home.as_deref()), std::mem::take(&mut run.env)].concat();
    run.key_file = antigravity_key_file();
    run.key_env = Some("GEMINI_API_KEY".into());
    run.read_only = ws::agy_read_only(&home, &run.worktree);
    sandbox_launch(&dir, &run, host, command, "")
}

/// `--guard=sandbox` (ADR-028, slice 1): run `client` inside the cdamux OS sandbox, whatever
/// the client. No client gets a text guard: the sandbox judges effects, not command spelling,
/// and only the deny patterns of [`crate::client_sandbox`] and the exec-policy rules of Codex
/// remain. The pane runs `<cdamux> worker sandbox-run <host> -- <client command>`.
/// `None` when a file cannot be written or the cdamux binary lies where the sandbox can write.
pub(crate) fn with_sandbox_guard(
    command: &str,
    client: &str,
    host: &str,
    worktree: &Path,
    web: bool,
    account: Option<&crate::account::Account>,
    domains: &[String],
) -> Option<String> {
    let req = crate::adapter::BoundaryReq { command, host, worktree, web, account, domains };
    crate::adapter::get(normalize_client_name(client))?.sandbox(&req)
}

/// What a client adds to the generic sandbox of [`with_native_sandbox`].
#[derive(Default)]
pub(crate) struct NativeBoundary {
    env: Vec<(String, String)>,
    /// Files the client reads under `$CDAMUX_HOME` (unreadable as a whole), besides its settings.
    readable: Vec<PathBuf>,
    writable: Vec<PathBuf>,
}

/// The cdamux sandbox of `client` with its native flags stacked inside: `native` returns the
/// inner command and the flags typed after it, and fills in what the client reads and writes.
fn with_native_sandbox(
    req: &crate::adapter::BoundaryReq<'_>,
    client: &str,
    native: impl FnOnce(&SandboxBase, &Path, &mut NativeBoundary) -> Option<(String, String)>,
) -> Option<String> {
    use crate::worker_sandbox as ws;
    let facts = crate::boundary::client_facts(client)?;
    // A generic client that names no host reaches any host (the writes stay confined).
    let any_host = facts.domains.is_empty() && req.domains.is_empty();
    let base = sandbox_base(req.host, req.worktree, req.web || any_host)?;
    let settings = cdamux_state_dir("settings")?.join(format!("{}.json", req.host));
    let mut extra = NativeBoundary { readable: vec![settings.clone()], ..Default::default() };
    let (inner, flags) = native(&base, &settings, &mut extra)?;
    let SandboxBase { dir, mut run, .. } = base;
    run.writable.extend(extra.writable);
    run.readable.extend(extra.readable.into_iter().filter(|p| p.exists()));
    run.client = client.into();
    run.domains = match req.domains {
        [] => facts.domains.iter().map(|d| d.to_string()).collect(),
        named => named.to_vec(),
    };
    run.env.extend(extra.env);
    // The dedicated key, when the owner provided one (else the client logs in by itself).
    run.key_file = cdamux_state_dir("keys").map(|d| d.join(client)).filter(|p| p.is_file() && !facts.key_env.is_empty());
    run.key_env = run.key_file.is_some().then(|| facts.key_env.to_string());
    // Claude only: a subscription token wins over an API key file. One variable is passed,
    // since `ANTHROPIC_API_KEY` would take precedence inside the client.
    if client == "claude" {
        // Anything at that name counts: an unreadable one stops the run, never the API key.
        if let Some(token) = cdamux_state_dir("keys").map(|d| d.join(ws::CLAUDE_TOKEN_FILE)).filter(|p| p.symlink_metadata().is_ok()) {
            run.key_file = Some(token);
            run.key_env = Some(ws::CLAUDE_TOKEN_ENV.into());
        }
    }
    run.read_only = ws::guard_read_only(&run.worktree);
    sandbox_launch(&dir, &run, req.host, &inner, &flags)
}

/// Cursor under the sandbox: its own `--trust` and web flags.
pub(crate) fn cursor_sandbox(req: &crate::adapter::BoundaryReq<'_>) -> Option<String> {
    let web = req.web;
    with_native_sandbox(req, "cursor", |_, _, extra| {
        extra.env.push(("GROK_WEB_FETCH".to_string(), if web { "1" } else { "0" }.to_string()));
        let flags = if web { " --trust --allow 'WebFetch(*)' --allow WebSearch" } else { " --trust --disable-web-search" };
        Some((req.command.to_string(), flags.to_string()))
    })
}

/// Factory droid under the sandbox: its autonomy flag comes from the tier row, and its native
/// sandbox setting ([`crate::client_sandbox::factory_settings`]) is not typed until the live
/// check (#741), so the outer profile is the boundary.
pub(crate) fn factory_sandbox(req: &crate::adapter::BoundaryReq<'_>) -> Option<String> {
    with_native_sandbox(req, "factory", |_, _, _| Some((req.command.to_string(), String::new())))
}

/// Codex under the sandbox: its own `CODEX_HOME` ([`with_codex_boundary`]).
pub(crate) fn codex_sandbox(req: &crate::adapter::BoundaryReq<'_>) -> Option<String> {
    with_native_sandbox(req, "codex", |_, _, extra| {
        let inner = with_codex_boundary(req.command, req.host, req.worktree, req.web, req.account)?;
        let (codex, host) = (cdamux_state_dir("codex")?, req.host);
        extra.writable.extend([codex.join(host), codex.join(format!("{host}.tmp"))]);
        extra.readable.extend([codex.join(host), codex.join(format!("{host}.tmp")), codex.join(format!("{host}.gitconfig"))]);
        // Its own Seatbelt cannot nest inside this one: the outer profile is the boundary.
        Some((inner, " --sandbox danger-full-access".to_string()))
    })
}

/// An ACP CLI under the sandbox: its own command, no native flags (ADR-028: the sandbox judges
/// effects). The `cdamux acp run` bridge stays outside it and drives this command's stdio.
pub(crate) fn acp_sandbox(req: &crate::adapter::BoundaryReq<'_>) -> Option<String> {
    with_native_sandbox(req, "acp", |_, _, _| Some((req.command.to_string(), String::new())))
}

/// Gemini under the sandbox: its own `--sandbox` stacked inside (ADR-028 decision 2). The
/// backend is `CDAMUX_GEMINI_SANDBOX` (`seatbelt|docker|podman`, default `docker`); a bad value
/// renders nothing. The backend reaches the client as `GEMINI_SANDBOX`.
pub(crate) fn gemini_sandbox(req: &crate::adapter::BoundaryReq<'_>) -> Option<String> {
    let mode = std::env::var("CDAMUX_GEMINI_SANDBOX").unwrap_or_else(|_| "docker".into());
    let (flag, backend) = crate::adapter::gemini::native_sandbox(&mode)?;
    with_native_sandbox(req, "gemini", |_, _, extra| {
        extra.env.push(("GEMINI_SANDBOX".to_string(), backend.to_string()));
        Some((req.command.to_string(), flag.clone()))
    })
}

/// Claude under the sandbox: its rendered settings (shell rules, deny patterns, scratch writes).
pub(crate) fn claude_sandbox(req: &crate::adapter::BoundaryReq<'_>) -> Option<String> {
    with_native_sandbox(req, "claude", |base, file, extra| {
        let SandboxBase { dir, home, run, .. } = base;
        extra.env.push(("CLAUDE_CONFIG_DIR".to_string(), home.to_string_lossy().into_owned()));
        // Shell rules, deny patterns and the scratch `Write` rules (report, commit message).
        let write_set = [run.worktree.clone(), dir.join("home"), dir.join("tmp")].into_iter().chain(run.writable.iter().cloned());
        let write = crate::client_sandbox::write_rules(dir, write_set.collect::<Vec<_>>().iter().map(PathBuf::as_path));
        let rendered = crate::client_sandbox::sandbox_settings(&run.cdamux.to_string_lossy(), &run.worktree.to_string_lossy(), &write, req.web)?;
        crate::state::write_atomic(file, rendered.as_bytes()).ok()?;
        Some((format!("{} --permission-mode dontAsk --settings {}", req.command, shell_single_quote(&file.to_string_lossy())), String::new()))
    })
}

/// Write the first prompt under `$CDAMUX_HOME/prompts/<host>.md`; `None` when no home.
pub(crate) fn write_first_prompt(host: &str, prompt: &str) -> Option<PathBuf> {
    let dir = cdamux_state_dir("prompts")?;
    crate::paths::create_private_dir(&dir).ok()?;
    let file = dir.join(format!("{host}.md"));
    crate::state::write_atomic(&file, prompt.trim().as_bytes()).ok()?;
    Some(file)
}

fn sanitize_worker_name(name: &str) -> Result<String, WorkerError> {
    let t = name.trim();
    if t.is_empty() || !valid_state_id(t) {
        return Err(WorkerError::BadName(name.to_string()));
    }
    Ok(t.to_string())
}

fn slug_session(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("c-{}", if safe.is_empty() { "worker" } else { &safe })
}

/// cdamux's own absolute path (what a Codex worker types, ADR-019 amendment 2026-12-08).
pub(crate) fn cdamux_exe() -> String {
    std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "cdamux".into())
}

/// The preamble of one worker ([`crate::preamble`]), then the user prompt from `--prompt-file`.
pub(crate) fn compose_worker_first_prompt(preamble: &Preamble<'_>, user: Option<&str>) -> String {
    let preamble = preamble.render();
    match user.map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => format!("{preamble}\n\n{u}"),
        None => preamble,
    }
}

/// Does the sandbox proxy reach any host? `--web`, or a client with no hosts of its own
/// (ACP) whose agent block names none (as [`with_native_sandbox`] renders it).
fn open_net(client: &str, web: bool, named: &[String]) -> bool {
    web || (named.is_empty() && crate::boundary::client_facts(client).is_some_and(|f| f.domains.is_empty()))
}

/// Can worker `name` of `run`, starting in `base`, publish? The sandbox's broker does it
/// from a linked worktree on the worker's own branch only
/// ([`crate::worker_git::resolve_worker_repo`]): a new worktree is one, a `--here` checkout
/// is usually not.
fn has_publish_route(sandbox: bool, here: bool, base: &Path, run: &str, name: &str) -> bool {
    !sandbox
        || !here
        || crate::worker_git::read_git_record(base).is_some_and(|r| crate::worker_git::is_branch_of(&r.branch, run, name))
}

/// `user` preceded by the broker commands the user config grants to the project of `repo`:
/// GitHub reads ([`crate::worker_gh`], an origin on GitHub only) and project notes
/// ([`crate::worker_note`]).
fn with_grants(repo: &Path, user: Option<String>) -> Option<String> {
    let cfg = crate::load_config().map(|c| c.worker).unwrap_or_default();
    let on_github = || {
        crate::worktree::git_stdout(repo, &["config", "--get", "remote.origin.url"])
            .is_some_and(|url| crate::worker_git::github_slug(url.trim()).is_some())
    };
    let Some(main) = crate::worker_optin::main_checkout(repo) else { return user };
    let mut sections = Vec::new();
    if crate::worker_gh::granted(&cfg, &main) && on_github() {
        sections.push(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../prompts/worker-github-read.md")).trim().to_string());
    }
    if let Some(grant) = crate::worker_note::granted(&cfg, &main) {
        let folder = if grant.folder.is_empty() { "the whole vault".to_string() } else { format!("`{}/`", grant.folder) };
        let section = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../prompts/worker-fluffmind.md"));
        sections.push(section.trim().replace("__FOLDER__", &folder));
    }
    if sections.is_empty() {
        return user;
    }
    sections.extend(user);
    Some(sections.join("\n\n"))
}

/// Prefer session registry; fall back to agent state docs by `host` (CreatedUnrecorded).
pub(crate) fn resolve_spawned_agent_id(host: &str) -> String {
    crate::session_registry::load(host)
        .and_then(|r| r.cdamux_id)
        .or_else(|| {
            state_list(StateKind::Agents)
                .into_iter()
                .find_map(|(id, _, v)| {
                    (v.get("host").and_then(|h| h.as_str()) == Some(host)).then_some(id)
                })
        })
        .unwrap_or_default()
}

/// Ensure the orchestrator has a long-lived run id (mint + write when missing).
pub fn ensure_orch_run(
    caller_id: &str,
    caller: &Value,
    repo: &Path,
) -> Result<String, WorkerError> {
    if let Some(run) = caller
        .get("run")
        .and_then(|r| r.as_str())
        .filter(|s| !s.is_empty())
    {
        return Ok(run.to_string());
    }
    let run = generate_run_id().ok_or_else(|| WorkerError::Other("cannot mint run id".into()))?;
    state_append(StateKind::Agents, caller_id, &json!({ "run": run }))?;
    let _ = state_set(
        StateKind::Runs,
        &run,
        &json!({
            "id": run,
            "parent": caller_id,
            "repo": repo.display().to_string(),
        }),
    );
    Ok(run)
}

/// With `parent`, only its direct children: workers and child orchestrators (#788).
fn find_worker_doc(key: &str, parent: Option<&str>) -> Result<(String, Value), WorkerError> {
    for (id, _, v) in state_list(StateKind::Agents) {
        if let Some(p) = parent {
            if !matches!(
                v.get("role").and_then(|r| r.as_str()),
                Some("worker" | "orchestrator")
            )
                || v.get("parent").and_then(|x| x.as_str()) != Some(p)
            {
                continue;
            }
        }
        let name = v.get("name").and_then(|n| n.as_str());
        let host = v.get("host").and_then(|h| h.as_str());
        if id == key || name == Some(key) || host == Some(key) {
            return Ok((id, v));
        }
    }
    Err(WorkerError::NotFound(key.to_string()))
}

/// List workers whose `parent` is `caller_id` (or all workers when `caller_id` is empty — unused).
pub fn list_workers(caller_id: &str) -> Result<Vec<WorkerRow>, WorkerError> {
    // Hosts that are not live tmux sessions show `dormant`, like Fleet (a killed worker
    // keeps its stored `working`).
    let panes = crate::tmux::list_panes_all();
    let _ = crate::restore::reap_dead_agent_panes(&panes);
    let sessions = crate::tmux::list_tmux_sessions().unwrap_or_default();
    let live: Vec<String> = sessions.iter().map(|s| s.name.clone()).collect();
    let session_path: HashMap<String, String> =
        sessions.into_iter().map(|s| (s.name, s.path)).collect();
    let mut rows: Vec<WorkerRow> = state_list(StateKind::Agents)
        .into_iter()
        .filter(|(_, _, v)| {
            v.get("role").and_then(|r| r.as_str()) == Some("worker")
                && v.get("parent").and_then(|p| p.as_str()) == Some(caller_id)
        })
        .map(|(id, _, v)| WorkerRow {
            name: v
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or(&id)
                .to_string(),
            id,
            host: v
                .get("host")
                .and_then(|h| h.as_str())
                .unwrap_or("")
                .to_string(),
            client: v
                .get("client")
                .and_then(|c| c.as_str())
                .unwrap_or("")
                .to_string(),
            run: v.get("run").and_then(|r| r.as_str()).map(str::to_string),
            status: v.get("status").and_then(|s| s.as_str()).map(str::to_string),
            path: worker_path(
                &v.get("host").and_then(|h| h.as_str()).unwrap_or(""),
                &session_path,
            ),
        })
        .map(|mut row| {
            if !live.contains(&row.host) {
                row.status = Some("dormant".into());
            }
            row
        })
        .collect();
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}

/// Capture the last `lines` of a worker pane (by name, id, or host).
pub fn peek_worker(caller_id: &str, key: &str, lines: i32) -> Result<String, WorkerError> {
    let (_id, v) = find_worker_doc(key, Some(caller_id))?;
    let host = v
        .get("host")
        .and_then(|h| h.as_str())
        .filter(|s| !s.is_empty())
        .ok_or(WorkerError::NoHost)?;
    capture_pane_text(host, lines.max(1), false).map_err(|e| WorkerError::Other(e.to_string()))
}

/// After a failed spawn: the session named `host` is ours when it carries no
/// `@cdamux_id` yet (it failed before the options were set) or the id of the worker
/// record this spawn wrote (`name` under `caller`). Unknown (tmux error) → not ours.
fn spawn_session_is_ours(host: &str, caller: &str, name: &str) -> bool {
    match crate::tmux::session_owner(host) {
        Ok(Some(o)) if o.is_empty() => true,
        Ok(Some(o)) => state_get(StateKind::Agents, &o).ok().flatten().is_some_and(|v| {
            v.get("parent").and_then(Value::as_str) == Some(caller)
                && v.get("name").and_then(Value::as_str) == Some(name)
        }),
        _ => false,
    }
}

/// One agent removed by [`kill_worker`].
#[derive(Debug, Clone)]
pub struct KilledAgent {
    pub id: String,
    /// tmux session it ran in; empty when its pane was already gone.
    pub host: String,
    pub report: crate::state_finalize::FinalizeReport,
}

/// `cdamux worker kill`: permanent kill of a worker (by name, id or host) and, with
/// `subtree`, of every agent below it. `caller` limits the target to its own workers
/// (an orchestrator) and, per Q23, to finished ones (`done` / `idle` / `error`: the
/// maintainer kills a working one), plus `blocked` ones with `force` (`--force`, on the
/// maintainer's order); `None` (a human outside any agent) may name any
/// agent, but an orchestrator only with `allow_orchestrator` (`--orchestrator`). A name
/// or host matching several records is refused: names are unique per orchestrator
/// only, and a ghost record can share a live host.
pub fn kill_worker(
    caller: Option<&str>,
    key: &str,
    subtree: bool,
    allow_orchestrator: bool,
    force: bool,
) -> Result<Vec<KilledAgent>, WorkerError> {
    let hits: Vec<(String, Value)> = state_list(StateKind::Agents)
        .into_iter()
        .filter(|(aid, _, v)| {
            caller.is_none_or(|c| {
                v.get("role").and_then(Value::as_str) == Some("worker")
                    && v.get("parent").and_then(Value::as_str) == Some(c)
            }) && (aid == key
                || v.get("name").and_then(Value::as_str) == Some(key)
                || v.get("host").and_then(Value::as_str) == Some(key))
        })
        .map(|(aid, _, v)| (aid, v))
        .collect();
    let id = match hits.iter().find(|(aid, _)| aid == key) {
        Some((aid, _)) => aid.clone(),
        None if hits.len() == 1 => hits[0].0.clone(),
        None if hits.is_empty() => return Err(WorkerError::NotFound(key.to_string())),
        None => {
            let ids: Vec<&str> = hits.iter().map(|(aid, _)| aid.as_str()).collect();
            return Err(WorkerError::Other(format!(
                "'{key}' is ambiguous ({}); pass the agent id",
                ids.join(", ")
            )));
        }
    };
    let targets = if subtree {
        crate::state_finalize::agent_subtree(&id)
    } else {
        vec![id]
    };
    if caller.is_none() && !allow_orchestrator {
        for t in &targets {
            let role = state_get(StateKind::Agents, t)?
                .and_then(|v| v.get("role")?.as_str().map(str::to_string));
            if role.as_deref() == Some("orchestrator") {
                return Err(WorkerError::Other(format!(
                    "refuse to kill orchestrator {t} without --orchestrator"
                )));
            }
        }
    }
    if caller.is_some() {
        for t in &targets {
            let status = state_get(StateKind::Agents, t)?
                .and_then(|v| v.get("status")?.as_str().map(str::to_string))
                .unwrap_or_default();
            let blocked = status == "blocked";
            if !(matches!(status.as_str(), "done" | "idle" | "error") || (force && blocked)) {
                let hint = if blocked {
                    "--force kills it, on the maintainer's order only"
                } else {
                    "only done/idle/error; ask the maintainer"
                };
                return Err(WorkerError::Other(format!("refuse to kill {t}: status '{status}' ({hint})")));
            }
        }
    }
    let mut out = Vec::new();
    for t in targets {
        let host = state_get(StateKind::Agents, &t)?
            .and_then(|v| v.get("host")?.as_str().map(str::to_string))
            .unwrap_or_default();
        let (report, killed) = crate::state_finalize::kill_agent_permanent(&t)?;
        // A spared session (another agent's, or tmux could not say) is not "killed".
        let host = if killed { host } else { String::new() };
        out.push(KilledAgent { id: t, host, report });
    }
    Ok(out)
}

/// [`reap_verdict`] reason of a worker that produced nothing git can show.
const NOTHING_OWN: &str = "no commit of its own, no PR";

/// `worker reap`: is this worker finished for good? `done`: its status. `idle`: at rest
/// past [`IDLE_CAP_RELEASE_SECS`] with no open ask. Then the worktree rule of `worker
/// clean` ([`clean_verdict`]) decides, plus one case of its own: no PR and no commit of
/// its own (a reviewer, planner or research worker) has nothing left to lose.
/// Without its own `done`, only a merged or closed PR proves the work is over: an idle
/// worker may be mid-talk with the maintainer in its pane.
/// `own_commits`: see [`crate::worktree_clean::own_commits`] (`None` = unknown → keep).
pub fn reap_verdict(
    done: bool,
    idle: bool,
    pr: PrState,
    own_commits: Option<u64>,
    own_merged: bool,
) -> Verdict {
    if !done && !idle {
        return Verdict::Keep("not finished");
    }
    match clean_verdict(pr, own_merged) {
        Verdict::Clean(_) if pr == PrState::None && done => Verdict::Clean("own commits merged"),
        Verdict::Keep(_) if pr == PrState::None && own_commits == Some(0) && done => {
            Verdict::Clean(NOTHING_OWN)
        }
        _ if pr == PrState::None && !done => Verdict::Keep("no done, no PR"),
        Verdict::Keep(_) if pr == PrState::None => Verdict::Keep("no PR, own commits not merged"),
        v => v,
    }
}

/// One worker's outcome in a `worker reap` pass.
#[derive(Debug, Clone)]
pub struct ReapItem {
    pub row: WorkerRow,
    pub verdict: Verdict,
    /// What a blocked worker waits for.
    pub detail: Option<String>,
    /// Kill failure: the worker stays.
    pub error: Option<String>,
}

/// One state for the PRs of several branches: any open one, then any unreadable one, wins.
fn all_prs(states: &[PrState]) -> PrState {
    [PrState::Open, PrState::Unknown, PrState::Merged, PrState::Closed]
        .into_iter()
        .find(|s| states.contains(s))
        .unwrap_or(PrState::None)
}

/// What a blocked worker waits for, on one line.
fn blocked_reason(id: &str) -> String {
    match crate::msg::pending_ask_of(id) {
        Some(a) => format!(
            "{} unanswered {}: {}",
            a.id,
            crate::session_chrome::format_age(a.age_secs),
            crate::digest::preview(&a.text)
        ),
        None => "no open ask recorded".into(),
    }
}

/// [`reap_verdict`] for a worker at rest, read from its git checkout and its PRs. `doc` is
/// its record: `branch` (pinned at spawn) and `repo` still name the PR when the worktree is
/// gone or sits on another branch.
fn reap_checkout_verdict(
    doc: &Value,
    path: &str,
    done: bool,
    pr_lookup: &dyn Fn(&Path, &str) -> PrState,
) -> Verdict {
    let field = |k: &str| doc.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let pinned = field("branch");
    let path = Path::new(path);
    if path.as_os_str().is_empty() || git_toplevel(path).is_none() {
        let pr = match (field("repo"), pinned) {
            (Some(repo), Some(branch)) => Some(pr_lookup(Path::new(repo), branch)),
            _ => None,
        };
        // A removed worktree says nothing about an open PR: the recorded branch does.
        if done && !path.as_os_str().is_empty() {
            return match pr {
                Some(PrState::Open) => Verdict::Keep("PR open"),
                Some(PrState::Unknown) => Verdict::Keep("PR state unknown (gh)"),
                _ => Verdict::Clean("no git checkout"),
            };
        }
        return match pr {
            Some(pr) => reap_verdict(done, true, pr, None, false),
            None if path.as_os_str().is_empty() => Verdict::Keep("path unknown"),
            None => Verdict::Keep("no done, no PR"),
        };
    }
    let Some(branch) = crate::worktree_clean::branch_name(path) else {
        return Verdict::Keep("detached HEAD");
    };
    let own = crate::worktree_clean::own_commits(path, &branch);
    let merged = crate::worktree_clean::own_commit_merged(path, &branch);
    let mut states = vec![pr_lookup(path, &branch)];
    if let Some(p) = pinned.filter(|p| *p != branch) {
        // The pinned branch's merged PR says nothing about commits made on this one.
        if states[0] == PrState::None && own != Some(0) && !merged {
            return Verdict::Keep("no PR, own commits not merged");
        }
        let state = pr_lookup(path, p);
        // Without `done`, another branch's merged PR says nothing about the worker's own.
        if !done && state == PrState::None {
            return Verdict::Keep("no done, no PR");
        }
        states.push(state);
    }
    match reap_verdict(done, true, all_prs(&states), own, merged) {
        // Nothing committed, but files a reviewer would not leave: not ours to drop.
        Verdict::Clean(NOTHING_OWN) if git_porcelain_dirty(path) => {
            Verdict::Keep("uncommitted changes")
        }
        v => v,
    }
}

/// `cdamux worker reap`: permanently kill every worker of `caller_id`, live or dormant,
/// that [`reap_verdict`] calls finished; `dry_run` only reports. The worktree stays
/// (ADR-017). A blocked worker, or one with an open ask and no `done`, is never killed.
/// A live worker is at rest when `done`, or `idle` / `error` on a pane quiet for
/// [`IDLE_CAP_RELEASE_SECS`]; a dormant one is at rest. Records already killed (no host)
/// are not listed. `pr_lookup` is [`crate::worktree_clean::gh_pr_state`] outside tests; it
/// is only asked about workers at rest.
pub fn reap_workers(
    caller_id: &str,
    dry_run: bool,
    pr_lookup: &dyn Fn(&Path, &str) -> PrState,
) -> Result<Vec<ReapItem>, WorkerError> {
    let panes = crate::tmux::list_panes_all();
    // `None`: tmux could not say. [`list_workers`] would call every worker dormant then.
    let listed = || {
        crate::tmux::list_tmux_sessions_or_none_running()
            .map(|v| v.into_iter().map(|s| s.name).collect::<Vec<_>>())
    };
    let sessions = listed();
    let mut items = Vec::new();
    // A killed or finalized record has no host: nothing left to kill.
    for row in list_workers(caller_id)?.into_iter().filter(|r| !r.host.is_empty()) {
        let doc = state_get(StateKind::Agents, &row.id)?.unwrap_or_default();
        let status = doc.get("status").and_then(Value::as_str).unwrap_or("");
        let done = status == "done";
        let blocked = status == "blocked" || (!done && crate::msg::has_pending_ask(&row.id, caller_id));
        let quiet = panes
            .get(&row.host)
            .and_then(|p| p.idle_seconds)
            .is_some_and(|s| s >= IDLE_CAP_RELEASE_SECS);
        let live = sessions.as_ref().map_or(row.live(), |s| s.contains(&row.host));
        let at_rest = !live || (matches!(status, "idle" | "error") && quiet);
        let path = match doc.get("cwd").and_then(Value::as_str) {
            Some(cwd) if row.path.is_empty() => cwd,
            _ => &row.path,
        };
        let verdict = if blocked {
            Verdict::Keep("blocked")
        } else if !done && !at_rest {
            Verdict::Keep("not finished")
        } else if !live && sessions.is_none() {
            Verdict::Keep("tmux state unknown")
        } else {
            reap_checkout_verdict(&doc, path, done, pr_lookup)
        };
        let detail = blocked.then(|| blocked_reason(&row.id));
        let error = match verdict {
            // `gh` took a while: a worker that moved since is not the one judged.
            Verdict::Clean(_) if !dry_run => {
                let now = state_get(StateKind::Agents, &row.id)?.unwrap_or_default();
                // Restored, asked or reported meanwhile.
                if now.get("status").and_then(Value::as_str).unwrap_or("") != status
                    || (!live && listed().is_none_or(|s| s.contains(&row.host)))
                    || (!done && crate::msg::has_pending_ask(&row.id, caller_id))
                {
                    Some("worker changed during the pass, kept".to_string())
                } else {
                    crate::state_finalize::kill_agent_permanent(&row.id).err().map(|e| e.to_string())
                }
            }
            _ => None,
        };
        items.push(ReapItem { row, verdict, detail, error });
    }
    Ok(items)
}

fn resolve_caller_cwd(caller: &Value, fallback: &Path) -> PathBuf {
    if let Some(host) = caller.get("host").and_then(|h| h.as_str()) {
        if let Ok(sessions) = crate::tmux::list_tmux_sessions() {
            if let Some(s) = sessions.into_iter().find(|s| s.name == host) {
                if !s.path.is_empty() {
                    return PathBuf::from(s.path);
                }
            }
        }
        if let Some(rec) = crate::session_registry::load(host) {
            return rec.cwd;
        }
    }
    fallback.to_path_buf()
}

fn worker_name_taken(name: &str, caller_id: &str) -> bool {
    list_workers(caller_id).ok().is_some_and(|rows| {
        rows.iter()
            .any(|r| r.name == name || r.host == slug_session(name))
    })
}

/// Quiet time after which an `idle` worker gives its cap slot back (Q9: 10 min, not
/// the 10 s paste window: a worker between two relays must keep its slot).
pub const IDLE_CAP_RELEASE_SECS: u32 = 600;

/// Count workers that count toward `[orchestrator].max_workers`.
/// Live = `role=worker`, host that passes `host_alive`, status not `done`/`error`, and
/// a parent orchestrator that is still live (a recorded agent whose host passes
/// `host_alive`): workers of a dead or archived orchestrator never hold the cap. A
/// worker with no `parent` key still counts. `idle` past [`IDLE_CAP_RELEASE_SECS`]
/// with no open ask does not count (`host_idle_secs` is the pane's idle time; `None`
/// keeps the slot). Missing status still counts. Dormant hosts fail `host_alive`.
pub fn count_live_workers<'a, I>(
    agents: I,
    host_alive: &dyn Fn(&str) -> bool,
    host_idle_secs: &dyn Fn(&str) -> Option<u32>,
) -> u32
where
    I: IntoIterator<Item = &'a Value>,
{
    let agents: Vec<&Value> = agents.into_iter().collect();
    let hosts: HashMap<&str, &str> = agents
        .iter()
        .filter_map(|v| Some((v.get("id")?.as_str()?, v.get("host")?.as_str()?)))
        .filter(|(_, h)| !h.is_empty())
        .collect();
    let host_of = |id: &str| hosts.get(id).copied();
    agents
        .iter()
        .filter(|v| {
            if v.get("role").and_then(|r| r.as_str()) != Some("worker") {
                return false;
            }
            if matches!(
                v.get("status").and_then(|s| s.as_str()),
                Some("done") | Some("error")
            ) {
                return false;
            }
            let Some(host) = v
                .get("host")
                .and_then(|h| h.as_str())
                .filter(|h| !h.is_empty())
            else {
                return false;
            };
            if !host_alive(host) {
                return false;
            }
            if let Some(parent) = v.get("parent").and_then(Value::as_str).filter(|p| !p.is_empty()) {
                if !host_of(parent).is_some_and(host_alive) {
                    return false;
                }
            }
            !idle_releases_cap(v, host_idle_secs(host))
        })
        .count() as u32
}

/// Long-quiet `idle` with no open ask is finished work: it must not hold the cap.
fn idle_releases_cap(agent: &Value, idle_secs: Option<u32>) -> bool {
    if agent.get("status").and_then(|s| s.as_str()) != Some("idle") {
        return false;
    }
    if !idle_secs.is_some_and(|s| s >= IDLE_CAP_RELEASE_SECS) {
        return false;
    }
    let Some(id) = agent
        .get("id")
        .and_then(|s| s.as_str())
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    let Some(parent) = agent
        .get("parent")
        .and_then(|s| s.as_str())
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    !crate::msg::has_pending_ask(id, parent)
}

fn worker_path(host: &str, session_path: &HashMap<String, String>) -> String {
    session_path
        .get(host)
        .filter(|p| !p.is_empty())
        .cloned()
        .or_else(|| crate::session_registry::load(host).map(|r| r.cwd.display().to_string()))
        .unwrap_or_default()
}

fn checkout_branch(path: &Path) -> Option<String> {
    // `rev-parse --abbrev-ref` is `HEAD` on an unborn branch; symbolic-ref is `main`.
    let out = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["symbolic-ref", "--short", "HEAD"])
        .output()
        .ok()?;
    if out.status.success() {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !name.is_empty() {
            return Some(name);
        }
    }
    current_branch(path)
}

fn refuse_here_checkout(path: &Path) -> Result<(), WorkerError> {
    let branch = checkout_branch(path).unwrap_or_default();
    if here_on_default_branch(&branch, crate::worktree::default_branch(path).as_deref()) {
        return Err(WorkerError::HereOnBranch(branch));
    }
    let dirty = git_dirty_paths(path);
    if !dirty.is_empty() {
        return Err(WorkerError::DirtyHere(dirty));
    }
    Ok(())
}

/// The task of a new worker: `--prompt-file`, which must hold more than whitespace.
fn read_spec(prompt_file: Option<&Path>) -> Result<String, WorkerError> {
    let Some(path) = prompt_file else {
        return Err(WorkerError::Other(
            "no spec: write the task in a file and add --prompt-file <spec.md>".into(),
        ));
    };
    let spec = fs::read_to_string(path).map_err(|e| WorkerError::Io(format!("{}: {e}", path.display())))?;
    if spec.trim().is_empty() {
        return Err(WorkerError::Other(format!(
            "empty prompt file {}: write the task in it, then run the same command again",
            path.display()
        )));
    }
    Ok(spec)
}

/// `--here` would put a worker on the repo's default branch (`origin/HEAD`, else `gh`);
/// with no known default, `main` / `master` stand in.
fn here_on_default_branch(branch: &str, default: Option<&str>) -> bool {
    match default {
        Some(d) => branch == d,
        None => branch == "main" || branch == "master",
    }
}

fn git_porcelain_dirty(path: &Path) -> bool {
    !git_dirty_paths(path).is_empty()
}

/// Paths `git status` reports, as it prints them (quoted when unusual, `a -> b` for a
/// rename); empty when clean or unreadable.
fn git_dirty_paths(path: &Path) -> Vec<String> {
    let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["status", "--porcelain", "--untracked-files=all"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    // `XY <path>`: the status is two columns and a space.
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.get(3..)).map(str::to_string).collect()
}

fn refuse_if_at_cap(max_workers: u32) -> Result<(), WorkerError> {
    if max_workers == 0 {
        return Ok(());
    }
    let panes = crate::tmux::list_panes_all();
    // Free slots held by panes whose agent CLI exited before counting them (L1).
    let _ = crate::restore::reap_dead_agent_panes(&panes);
    let live_hosts: Vec<String> = crate::tmux::list_tmux_sessions()
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.name)
        .collect();
    let agents: Vec<Value> = state_list(StateKind::Agents)
        .into_iter()
        .map(|(_, _, v)| v)
        .collect();
    let live = count_live_workers(
        agents.iter(),
        &|h| live_hosts.iter().any(|x| x == h),
        &|h| panes.get(h).and_then(|p| p.idle_seconds),
    );
    if live >= max_workers {
        return Err(WorkerError::Cap {
            live,
            cap: max_workers,
        });
    }
    Ok(())
}

/// The largest folders and the command that frees them ([`crate::disk_report`]).
fn refusal_report(worktree_root: Option<&Path>, repo: Option<&Path>) -> String {
    let cfg = crate::load_config().map(|c| c.worktrees).unwrap_or_default();
    let home = crate::paths::cdamux_home();
    // `cdamux run` puts them under the main checkout, the spawn may start from a linked one.
    let run_worktrees = repo.map(|r| crate::worker_optin::main_checkout(r).unwrap_or_else(|| r.to_path_buf()).join(".orch/worktrees"));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let held = crate::disk_report::held_back(cfg.collect, cdamux_state_dir("logs").as_deref(), now);
    let snapshot = crate::collect::Snapshot::read();
    crate::disk_report::disk_report(
        &crate::disk_report::Places { worktree_root, run_worktrees: run_worktrees.as_deref(), home: home.as_deref() },
        &cfg.disposable,
        &snapshot.facts(worktree_root),
        &crate::worktree_clean::gh_pr_state,
        held.as_deref(),
    )
}

/// Spawn an interactive worker under the caller's orchestrator.
pub fn spawn_worker(req: WorkerSpawnRequest<'_>) -> Result<WorkerSpawnResult, WorkerError> {
    let name = sanitize_worker_name(req.name)?;
    if worker_name_taken(&name, req.caller_id) {
        return Err(WorkerError::Exists(name));
    }

    let caller = state_get(StateKind::Agents, req.caller_id)?
        .ok_or_else(|| WorkerError::CallerNotFound(req.caller_id.to_string()))?;
    let parent_host = caller
        .get("host")
        .and_then(|h| h.as_str())
        .filter(|s| !s.is_empty())
        .ok_or(WorkerError::NoHost)?
        .to_string();

    // `agent` names the `[agents.<name>]` block (a custom one runs the generic `acp` client);
    // `client` is what runs.
    let agent = worker_agent(Some(&caller), req.agent, req.agents);
    let client = crate::spawn::client_of(req.agents, &agent).to_string();

    // Fail closed, before any side effect. `--guard=sandbox` (the default) is the boundary for
    // every supported client; the text guard is Claude-only, opt-in for one release (ADR-028).
    let sandbox = req.guard == crate::boundary::Guard::Sandbox;
    if req.from_wip && req.here {
        return Err(WorkerError::Other("--from-wip needs a new worktree: drop --here".into()));
    }
    if req.from_wip && client != "claude" {
        return Err(WorkerError::Other(format!("--from-wip is Claude-only, not {client}")));
    }
    // A sandboxed client cannot read the patch under $CDAMUX_HOME.
    if req.from_wip && sandbox {
        return Err(WorkerError::Other("--from-wip needs --guard=text: the sandbox cannot read the patch".into()));
    }
    let refusal = if sandbox { sandbox_refusal(&client) } else { text_guard_refusal(&client) };
    if let Some(why) = refusal {
        return Err(WorkerError::Other(why));
    }
    // Only the Claude settings carry the issue-create gate.
    if req.planner && client != "claude" {
        return Err(WorkerError::Other(format!("--planner is Claude-only, not {client}")));
    }

    // Unknown label, missing dir or a widening settings.json: refused here too (PRD-513).
    // A label belongs to one client's table: a Claude caller's account is not inherited by a
    // Codex child (and the other way round).
    let inherited = caller.get("account").and_then(|a| a.as_str()).filter(|_| {
        caller.get("client").and_then(|c| c.as_str()).map_or(true, |c| normalize_client_name(c) == client)
    });
    let account = crate::account::resolve_account(req.agents, &client, req.account, inherited)
        .map_err(WorkerError::Other)?;
    // The resolved account counts, not only the flag: an inherited or default one would be
    // silently ignored by the sandbox (its own home) while the label is recorded.
    if let Some(why) = sandbox_account_refusal(sandbox, account.as_ref()) {
        return Err(WorkerError::Other(why));
    }

    // An unknown tier or a bad model id leaves nothing behind either.
    let flags = req
        .launch
        .map(|l| crate::tiers::launch_flags(&client, l))
        .transpose()
        .map_err(WorkerError::Other)?;

    // Cap before any side effect (worktree / run mint / tmux).
    refuse_if_at_cap(req.max_workers)?;

    // Read before creating the worktree so a missing or empty spec leaves nothing behind.
    let user_prompt = Some(read_spec(req.prompt_file)?);

    // Run stays on the caller's orchestrator cwd even when `--repo` retargets the worktree.
    let caller_cwd = resolve_caller_cwd(&caller, req.cwd);
    let base_cwd = req
        .repo
        .map(Path::to_path_buf)
        .unwrap_or_else(|| caller_cwd.clone());
    if req.here {
        refuse_here_checkout(&base_cwd)?;
    }
    let worktree_root = req
        .worktree_root
        .map(Path::to_path_buf)
        .or_else(|| cdamux_state_dir("worktrees"));
    let trust_roots: Vec<PathBuf> = worktree_root.iter().cloned().collect();
    let target_repo = git_toplevel(&base_cwd);
    // A bad `[worker.projects]` entry is refused here, with its reason.
    if let (true, Some(repo)) = (client == "claude", target_repo.as_deref()) {
        let cfg = crate::load_config().map_err(|e| WorkerError::Other(e.to_string()))?;
        crate::worker_optin::project_allow(&cfg.worker, repo).map_err(WorkerError::Other)?;
    }
    // `--here` writes no checkout; a new worktree writes the repo's tracked files.
    let (guard_path, checkout) = if req.here {
        (Some(base_cwd.clone()), 0)
    } else {
        let bytes = target_repo
            .as_deref()
            .map_or(0, |r| crate::worktree_clean::checkout_bytes(r, "HEAD"));
        (worktree_root.clone(), bytes)
    };
    // A private Nix cache may grow to its cap ([`crate::nix_cache`]).
    let checkout = checkout.saturating_add(target_repo.as_deref().filter(|r| sandbox && crate::nix_cache::is_nix_project(r)).map_or(0, |r| {
        let cfg = crate::load_config().map(|c| c.worker).unwrap_or_default();
        let main = crate::worker_optin::main_checkout(r).unwrap_or_else(|| r.to_path_buf());
        if crate::nix_cache::uses_default(&cfg, &main) { 0 } else { crate::nix_cache::max_bytes(&cfg) }
    }));
    if let Some(p) = guard_path {
        crate::worktree_clean::check_free_space(&p, req.min_free_gib, checkout).map_err(|e| {
            // An unreadable `df` is no lack of space: nothing to list.
            let report = crate::worktree_clean::free_bytes(&p)
                .map(|_| refusal_report(worktree_root.as_deref(), target_repo.as_deref()))
                .unwrap_or_default();
            WorkerError::Other(e + &report)
        })?;
    }
    // Resolve the command before any side effect: an unknown agent leaves nothing behind.
    let base_cmd = resolve_agent_command(req.agents, &agent)?;
    // An `acp` block runs the command it names: the block's own name is no executable.
    if client == "acp" && crate::spawn::agent_entry(req.agents, &agent).is_none_or(|e| e.command.trim().is_empty()) {
        return Err(WorkerError::Other(format!("[agents.{agent}] needs a `command` (the ACP CLI, e.g. \"gemini --acp\")")));
    }
    if let Some(why) = setup_refusal(&client, &base_cmd) {
        return Err(WorkerError::Other(why));
    }
    if sandbox && cfg!(target_os = "linux") {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if let Some(why) = crate::worker_sandbox::linux_client_refusal(&base_cmd, &path, home.as_deref()) {
            return Err(WorkerError::Other(why));
        }
    }
    let base_cmd = crate::tiers::with_launch_flags(&base_cmd, flags.as_deref());
    // Taken and checked against the worker's base before anything is created.
    let wip = if req.from_wip {
        let repo = target_repo.as_deref().ok_or(WorkerError::NotGit)?;
        let base = crate::worktree::resolve_spawn_base(repo);
        let snapshot = crate::wip::snapshot(repo, &base.rev).map_err(WorkerError::Other)?;
        Some((snapshot, base))
    } else {
        None
    };
    let run = ensure_orch_run(req.caller_id, &caller, &caller_cwd)?;
    let (wip, wip_base) = match wip {
        Some((snapshot, base)) => (Some(snapshot.write(&run).map_err(WorkerError::Other)?), Some(base)),
        None => (None, None),
    };
    let user_prompt = match &wip {
        Some(w) => Some(format!("{}\n\n{}", w.instruction(), user_prompt.unwrap_or_default())),
        None => user_prompt,
    };
    // Named only to a worker that has it: sandboxed, on its own branch, granted.
    let user_prompt = match target_repo.as_deref().filter(|_| sandbox && !req.here) {
        Some(repo) => with_grants(repo, user_prompt),
        None => user_prompt,
    };
    // The kit's `foam-board.sh` by full path: a bare one is not on a worker's `PATH`.
    let board = kit_board().map_or_else(|| "foam-board.sh".into(), |p| p.to_string_lossy().into_owned());
    let named = crate::spawn::agent_entry(req.agents, &agent).map(|e| e.domains.as_slice()).unwrap_or_default();
    let prompt = compose_worker_first_prompt(
        &Preamble {
            parent: req.caller_id,
            client: &client,
            guard: req.guard,
            open_net: open_net(&client, req.web, named),
            linux: cfg!(target_os = "linux"),
            publish: has_publish_route(sandbox, req.here, &base_cwd, &run, &name),
            cdamux: &cdamux_exe(),
            board: &board,
        },
        user_prompt.as_deref(),
    );

    let (spawn_path, new_worktree) = if req.here {
        (base_cwd.clone(), None)
    } else {
        let root = worktree_root.ok_or(WorkerError::NoWorktreeRoot)?;
        let repo = target_repo.clone().ok_or(WorkerError::NotGit)?;
        let branch = worker_branch(&run, &name);
        let dest = resolve_worktree_dest(&root.join(&run), &name);
        if dest.exists() {
            return Err(WorkerError::Exists(dest.display().to_string()));
        }
        // Never delete a branch this spawn did not create (it may hold unpushed work).
        if crate::worktree::list_local_branches(&repo).contains(&branch) {
            return Err(WorkerError::Exists(format!("branch {branch}")));
        }
        // Fresh `origin/<default>`, not a possibly stale local checkout.
        let spawn_base = wip_base.unwrap_or_else(|| crate::worktree::resolve_spawn_base(&repo));
        if let Err(e) = worktree_add_new_branch(&repo, &dest, &branch, &spawn_base.rev) {
            // A failed or timed-out add can leave a half checkout and the branch; an
            // "already exists" means a concurrent spawn owns them, so leave them alone.
            if !e.to_string().contains("already exists") {
                crate::worktree::remove_new_worktree(&repo, &dest, &branch);
            }
            return Err(e.into());
        }
        // `worker clean` candidate even after this agent's state is GC'd (ADR-017).
        let _ = crate::worktree_clean::mark_managed(&dest);
        (dest.clone(), Some((repo, dest, branch, spawn_base)))
    };

    // Before any tmux work: a trust prompt would leave a dead pane (#531).
    if let Some(repo) = target_repo.as_deref() {
        let env = crate::trust::TrustEnv {
            claude_config: (client == "claude")
                .then(|| crate::trust::claude_config_file(account.as_ref().map(|a| a.dir.as_path())))
                .flatten(),
            worktree_roots: trust_roots,
            path: std::env::var_os("PATH"),
        };
        // `--here` may start in a subdirectory: trust belongs to the checkout.
        let checkout = if req.here { repo } else { spawn_path.as_path() };
        if let Err(why) = crate::trust::check(repo, checkout, &env) {
            if let Some((repo, dest, branch, _)) = &new_worktree {
                crate::worktree::remove_new_worktree(repo, dest, branch);
            }
            return Err(WorkerError::Other(why));
        }
    }

    let session_base = if req.here {
        session_name_for_path(&spawn_path)
    } else {
        slug_session(&name)
    };
    let host = unique_session_name(&session_base);
    // The host name is reused: an earlier worker's git record must not speak for this one.
    crate::worker_git::forget_worker_git_record(&host).map_err(WorkerError::Other)?;
    // Host-side flake evaluation of an opted-in project: now, before the worker exists.
    if let (true, Some(repo)) = (sandbox, target_repo.as_deref()) {
        let cfg = crate::load_config().map(|c| c.worker).unwrap_or_default();
        let base = new_worktree.as_ref().map(|(.., base)| base.rev.as_str());
        if let Err(why) = crate::dev_shell::prepare(&cfg, &host, repo, base) {
            if let Some((repo, dest, branch, _)) = &new_worktree {
                crate::worktree::remove_new_worktree(repo, dest, branch);
            }
            return Err(WorkerError::Other(why));
        }
    }
    // Pinned now, before the worker runs: restore refuses any other branch.
    let branch = own_branch(&spawn_path);
    let rendered = if sandbox {
        let domains = crate::spawn::agent_entry(req.agents, &agent).map(|e| e.domains.as_slice()).unwrap_or_default();
        with_sandbox_guard(&base_cmd, &client, &host, &spawn_path, req.web, account.as_ref(), domains)
    } else {
        with_worker_permissions_as(&base_cmd, &client, &host, &spawn_path, (req.web, req.planner))
    };
    let base_cmd = rendered.ok_or_else(|| WorkerError::Other(permission_settings_error()))?;
    // After the boundary is rendered: the account never changes the boundary flags.
    let base_cmd = crate::account::with_account(&base_cmd, account.as_ref());
    let prompt_file = write_first_prompt(&host, &prompt);
    let (launch_cmd, paste_after) =
        with_first_prompt(&base_cmd, &client, Some(&prompt), prompt_file.as_deref());

    let extra = SpawnExtra {
        role: Some("worker"),
        run: Some(run.as_str()),
        parent_agent_id: Some(req.caller_id),
        name: Some(name.as_str()),
        launch_flags: flags.as_deref(),
        web: req.web,
        planner: req.planner,
        sandbox,
        account: account.as_ref().map(|a| a.label.as_str()),
        branch: Some(branch.as_str()),
        quiet: false,
    };
    let outcome = match spawn_tmux_session_ex(
        &host,
        &spawn_path,
        &launch_cmd,
        PaneLayout::Single,
        false,
        Some(client.as_str()),
        Some(parent_host.as_str()),
        extra,
    ) {
        Ok(o) => o,
        Err(e) => {
            // M10: a session created before the failure (send-keys, split) goes first,
            // so no pane keeps the worktree open; then no orphan worktree + branch, so
            // the same name can be retried.
            if spawn_session_is_ours(&host, req.caller_id, &name) {
                let _ = Command::new("tmux")
                    .args(["kill-session", "-t", &format!("={host}")])
                    .status();
            }
            if let Some((repo, dest, branch, _)) = &new_worktree {
                crate::worktree::remove_new_worktree(repo, dest, branch);
            }
            return Err(e.into());
        }
    };

    let agent_id = resolve_spawned_agent_id(&host);

    // Stamped on the worker's `usage` events (#974); none when the model is inherited.
    if let Some(tier) = req.launch.map(|l| match l {
        crate::tiers::Launch::Tier(t) => t,
        crate::tiers::Launch::Model(_) => "pinned",
    }) {
        let _ = state_append(StateKind::Agents, &agent_id, &json!({ "tier": tier }));
    }

    if let Some(repo) = target_repo {
        // `cwd` = the worktree cdamux created: `worker clean` only touches registered ones.
        let mut doc = json!({ "repo": repo.display().to_string() });
        if !req.here {
            doc["cwd"] = json!(spawn_path.display().to_string());
        }
        let _ = state_append(StateKind::Agents, &agent_id, &doc);
    }
    crate::usage::record_pending(&agent_id, client.as_str());

    if paste_after && !prompt.trim().is_empty() {
        send_to_session(&host, prompt.trim(), true)?;
    }

    Ok(WorkerSpawnResult {
        agent_id,
        host,
        name,
        path: spawn_path,
        run,
        outcome,
        base: new_worktree.map(|(_, _, _, base)| base),
        account: account.map(|a| a.label),
        wip,
    })
}

/// Point `CDA_HOOK` at a guard binary outside the temp dirs (call under `env_lock`): the
/// workspace build next to the test binary when there, else a stub beside it (renders only
/// check that it exists). Returns its path.
#[cfg(test)]
pub(crate) fn use_test_cda_hook() -> PathBuf {
    let deps = std::env::current_exe().unwrap().canonicalize().unwrap().parent().unwrap().to_path_buf();
    let built = deps.parent().map(|d| d.join("cda-hook")).filter(|p| p.is_file());
    let hook = built.unwrap_or_else(|| {
        let stub = deps.join("cda-hook-test-stub");
        std::fs::write(&stub, "#!/bin/sh\nexit 2\n").unwrap();
        stub
    });
    std::env::set_var("CDA_HOOK", &hook);
    hook
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;

    #[test]
    fn a_rule_path_is_absolute_and_holds_no_glob_or_rule_syntax() {
        assert_eq!(rule_path(Path::new("/tmp/orch-review.0a/verdict")), Some("/tmp/orch-review.0a/verdict"));
        for bad in ["rel/verdict", "/a(/v", "/a)/v", "/a*/v", "/a?/v", "/a[/v", "/a]/v", "/a{/v", "/a}/v"] {
            assert_eq!(rule_path(Path::new(bad)), None, "{bad}");
        }
    }

    #[test]
    fn sandbox_refuses_any_resolved_account_not_only_the_flag() {
        let account = crate::account::Account { label: "perso".into(), dir: "/tmp/acct".into(), client: "claude" };
        // An inherited or default account reaches here as a resolved one, flag or not.
        let why = sandbox_account_refusal(true, Some(&account)).expect("refused");
        assert!(why.contains("perso") && why.contains("--guard=sandbox"), "{why}");
        assert!(sandbox_account_refusal(true, None).is_none());
        assert!(sandbox_account_refusal(false, Some(&account)).is_none(), "text guard keeps accounts");
    }

    #[test]
    fn cda_hook_lookup_is_absolute_and_fails_closed() {
        let t = tempfile::tempdir().unwrap();
        let (bin, other, empty) = (t.path().join("bin"), t.path().join("other"), t.path().join("empty"));
        for d in [&bin, &other, &empty] {
            std::fs::create_dir(d).unwrap();
        }
        for f in [bin.join("cdamux"), bin.join("cda-hook"), other.join("cda-hook")] {
            std::fs::write(f, "").unwrap();
        }
        let os = |p: &Path| Some(p.as_os_str().to_owned());
        let exe = Some(bin.join("cdamux"));
        assert_eq!(find_cda_hook(None, None, os(&empty)), None, "nowhere: none (the spawn refuses)");
        assert_eq!(find_cda_hook(os(&empty.join("cda-hook")), None, os(&empty)), None, "CDA_HOOK naming nothing: none");
        assert_eq!(find_cda_hook(os(&empty.join("cda-hook")), exe.clone(), os(&other)), None, "a bad CDA_HOOK never falls back");
        assert_eq!(find_cda_hook(Some("cda-hook".into()), None, Some(".".into())), None, "relative paths never count");
        let sibling = bin.canonicalize().unwrap().join("cda-hook");
        assert_eq!(find_cda_hook(None, exe.clone(), os(&other)), Some(sibling), "next to cdamux before PATH");
        assert_eq!(find_cda_hook(None, None, os(&other)), Some(other.join("cda-hook")), "then PATH");
        assert_eq!(find_cda_hook(os(&other.join("cda-hook")), exe, None), Some(other.join("cda-hook")), "CDA_HOOK first");
    }

    #[test]
    fn claude_worker_hook_names_cda_hook() {
        let _g = crate::paths::env_lock();
        let (home, wt) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::env::set_var("CDAMUX_HOME", home.path());
        let hook = use_test_cda_hook();
        let ok = with_worker_permissions_as("claude", "claude", "c-y", wt.path(), (false, false));
        std::env::remove_var("CDAMUX_HOME");
        assert!(ok.is_some());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(home.path().join("settings/c-y.json")).unwrap()).unwrap();
        let cmd = v["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap();
        assert!(cmd.starts_with(&format!("'{}' push-guard ", hook.display())) && !cmd.contains("node"), "{cmd}");
        assert!(!home.path().join("settings/worker-push-guard.mjs").exists(), "no script copy");
    }

    #[test]
    fn a_guard_that_allows_rm_gets_no_rm_rule() {
        let _g = crate::paths::env_lock();
        let (home, wt, bin) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::env::set_var("CDAMUX_HOME", home.path());
        let allow = |host: &str| {
            with_worker_permissions_as("claude", "claude", host, wt.path(), (false, false)).unwrap();
            let file = home.path().join(format!("settings/{host}.json"));
            let v: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
            v["permissions"]["allow"].as_array().unwrap().clone()
        };
        let narrowed = |r: &Value| r.as_str().is_some_and(|r| r == "Bash(rm *)" || r.contains("/foam-board.sh "));
        use_test_cda_hook();
        let current = allow("c-new");
        // A cda-hook older than the template lets everything through.
        let old = bin.path().join("cda-hook");
        crate::write_exe(&old, "#!/bin/sh\nexit 0\n");
        std::env::set_var("CDA_HOOK", &old);
        let stale = allow("c-old");
        use_test_cda_hook();
        std::env::remove_var("CDAMUX_HOME");
        assert!(current.contains(&json!("Bash(rm *)")), "the guard refuses rm -rf: rule kept");
        assert!(!stale.iter().any(narrowed), "{stale:?}");
        let kept: Vec<Value> = current.into_iter().filter(|r| !narrowed(r)).collect();
        assert_eq!(stale, kept, "the other rules stay");
    }

    #[test]
    fn worker_settings_allow_own_branch_and_deny_default() {
        let render = |b: &str, d: &str| worker_settings_json(b, d, "/w/t", "/k", "/h/cda-hook", false).unwrap();
        let v: Value = serde_json::from_str(&render("worker/r1/x", "dev")).unwrap();
        let has = |key: &str, rule: &str| {
            v["permissions"][key].as_array().unwrap().contains(&json!(rule))
        };
        assert!(has("allow", "Edit(//w/t/**)"));
        assert!(has("allow", "Bash(git push *)"), "the push guard checks the branch");
        assert!(has("allow", "Bash(git rebase *)"), "catching up is a rebase");
        assert!(!v["permissions"]["allow"].to_string().contains("Bash(git merge "), "never a merge");
        assert!(has("allow", "Bash(bash *)"), "the push guard checks the script path");
        assert!(has("deny", "Bash(git push * dev)"));
        assert!(has("deny", "Bash(gh pr merge *)"));
        assert_eq!(
            v["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "'/h/cda-hook' push-guard 'worker/r1/x' 'dev' '/w/t' '/k' || exit 2"
        );
        assert!(!v.to_string().contains("__"), "placeholder left: {v}");
        for (branch, default) in [("dev", "dev"), ("", "dev"), ("worker/r1/x", ""), ("a'b", "dev")] {
            let s = render(branch, default);
            assert!(!s.contains("Bash(git push)"), "push allowed for {branch:?}/{default:?}");
            assert!(!s.contains("Bash(git push *)"), "push allowed for {branch:?}/{default:?}");
            assert!(!s.contains("__"), "placeholder left for {branch:?}/{default:?}");
            assert!(!s.contains("a'b"), "unsafe branch kept");
        }
        let s = worker_settings_json("b", "dev", "/w/t", "", "/h/cda-hook", false).unwrap();
        assert!(s.contains("'/w/t' '' || exit 2"), "no kit: the guard gets an empty kit root: {s}");
        assert!(worker_settings_json("b", "dev", "/w/(t)", "", "/h/cda-hook", false).is_none(), "unsafe path refused");
        assert!(worker_settings_json("b", "dev", "/w/t", "", "/h/it's", false).is_none(), "unsafe guard path refused");
        assert!(worker_settings_json("b", "dev", "/w/t", "", "", false).is_none(), "no guard: nothing rendered");
    }

    /// Claude Code rule `*`, about a shell glob.
    fn glob(pattern: &str, text: &str) -> bool {
        match pattern.split_once('*') {
            None => pattern == text,
            Some((head, rest)) => text
                .strip_prefix(head)
                .is_some_and(|t| (0..=t.len()).filter(|i| t.is_char_boundary(*i)).any(|i| glob(rest, &t[i..]))),
        }
    }

    #[test]
    fn worker_settings_text_rules_deny_forced_and_default_branch_commands() {
        let s = worker_settings_json("worker/r1/x", "main", "/w/t", "", "/h/cda-hook", false).unwrap();
        let v: Value = serde_json::from_str(&s).unwrap();
        let rules = |key: &str| -> Vec<String> {
            v["permissions"][key].as_array().unwrap().iter().filter_map(|r| r.as_str().map(String::from)).collect()
        };
        let (allow, deny) = (rules("allow"), rules("deny"));
        let denied = |cmd: &str| deny.iter().filter_map(|r| r.strip_prefix("Bash(")?.strip_suffix(')')).any(|p| glob(p, cmd));
        // A lease is left to the guard; a plain force or the default branch is not.
        for cmd in [
            "git push --force-with-lease",
            "git push --force-with-lease origin worker/r1/x",
            "git push -u --force-with-lease=worker/r1/x:abc origin worker/r1/x",
        ] {
            assert!(!denied(cmd), "text rules let the guard judge: {cmd}");
        }
        for cmd in [
            "git push --force origin worker/r1/x",
            "git push origin worker/r1/x --force",
            "git push --force-with-lease origin main",
            "git push origin +worker/r1/x",
            "git push origin HEAD:heads/main",
            "git apply --unsafe-paths x.patch",
        ] {
            assert!(denied(cmd), "text rules deny: {cmd}");
        }
        for rule in [
            "Bash(git push * main)",
            "Bash(git hash-object * -w*)",
            "Bash(nix run *)",
            "Bash(nix shell *)",
            "Bash(nix profile *)",
            "Bash(nix-env *)",
            "Bash(nix copy *)",
            "Bash(darwin-rebuild *)",
            "Bash(nixos-rebuild *)",
            "Bash(sudo *)",
            "Bash(nix *--commit-lock-file*)",
        ] {
            assert!(deny.iter().any(|r| r == rule), "deny {rule}");
        }
        for rule in [
            "Bash(nix flake update *)",
            "Bash(nix flake lock --update-input *)",
            "Bash(nix flake check)",
            "Bash(nix build .#*)",
            "Bash(nix eval .#*)",
            "Bash(nix develop .#*)",
            "Bash(shellcheck *)",
            "Bash(gh pr comment *)",
        ] {
            assert!(allow.iter().any(|r| r == rule), "allow {rule}");
        }
    }

    #[test]
    fn agent_prompts_never_hardcode_the_default_branch() {
        for (name, text) in [
            ("worker", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../skills/core/cda-dev/prompts/worker.md"))),
            ("reviewer", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../skills/core/cda-dev/prompts/reviewer.md"))),
            ("verifier", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../skills/core/cda-dev/prompts/verifier.md"))),
        ] {
            assert!(!text.contains("origin/main") && !text.contains("fetch origin main"), "{name}.md hardcodes main");
        }
    }

    #[test]
    fn worker_settings_add_web_tools_only_with_web() {
        let allow = |web| {
            let s = worker_settings_json("worker/r1/x", "dev", "/w/t", "", "/h/cda-hook", web).unwrap();
            let v: Value = serde_json::from_str(&s).unwrap();
            v["permissions"]["allow"].as_array().unwrap().clone()
        };
        let off = allow(false);
        assert!(!off.contains(&json!("WebSearch")) && !off.contains(&json!("WebFetch")), "web is opt-in");
        let on = allow(true);
        assert!(on.contains(&json!("WebSearch")) && on.contains(&json!("WebFetch")));
        assert!(on.contains(&json!("Bash(git push *)")), "--web keeps the rest of the allowlist");
        assert_eq!(on.len(), off.len() + 2, "--web adds only the two web tools");
    }

    #[test]
    fn worker_settings_allow_only_help_and_dry_run_of_run_task_merge() {
        let s = worker_settings_json("worker/r1/x", "dev", "/w/t", "", "/h/cda-hook", false).unwrap();
        let v: Value = serde_json::from_str(&s).unwrap();
        let rules: Vec<&str> = v["permissions"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .filter(|r| ["run", "task", "merge"].iter().any(|c| r.starts_with(&format!("Bash(cdamux {c} "))))
            .collect();
        assert!(rules.contains(&"Bash(cdamux run --dry-run *)") && rules.contains(&"Bash(cdamux merge --help)"));
        for r in rules {
            // A wildcard only after a leading --dry-run: `-- x --dry-run` would reach a real run.
            let help = r.ends_with(" --help)") && !r.contains('*');
            let dry = r.ends_with(" --dry-run)") || r.ends_with(" --dry-run *)");
            assert!(help || dry, "too broad: {r}");
        }
        assert_eq!(
            WORKER_SETTINGS_TEMPLATE,
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../skills/core/cda-dev/templates/worker-settings.json")),
            "the two templates are copies"
        );
        // Read forms of ADR-019 amendment 2026-12-31 (b); the guard bounds the prefix rules.
        let all = v["permissions"]["allow"].as_array().unwrap();
        for rule in ["Bash(git grep *)", "Bash(git -C /* log *)", "Bash(gh api repos/*/compare/*)", "Bash(tmux ls)"] {
            assert!(all.contains(&json!(rule)), "{rule}");
        }
        for broad in ["git *", "git branch *", "git worktree *", "git -C *", "gh *", "gh api *", "nix *", "nix flake *", "tmux *", "cdamux worker *"] {
            assert!(!all.contains(&json!(format!("Bash({broad})"))), "{broad}");
        }
        assert!(!all.iter().any(|r| r.as_str().is_some_and(|r| r.starts_with("Bash(docker"))), "docker is opt-in only");
    }

    #[test]
    fn worker_settings_extra_fill_skills_home_and_planner() {
        let render = |kit: &str, extra: &SettingsExtra| {
            let s = worker_settings_json_with("feat/a", "dev", "/w/t", kit, "/h/cda-hook", false, extra).unwrap();
            assert!(!s.contains("__"), "placeholder left: {s}");
            serde_json::from_str::<Value>(&s).unwrap()
        };
        let allows = |v: &Value, rule: &str| v["permissions"]["allow"].as_array().unwrap().contains(&json!(rule));
        let hook = |v: &Value| v["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap().to_string();
        let board = "/cda-kanban/scripts/foam-board.sh claim *";

        let full = SettingsExtra {
            skills: "/c/skills".into(),
            cdamux_home: "/s/cdamux".into(),
            settings: "/s/cdamux/settings/h.json".into(),
            planner: true,
        };
        let v = render("/k", &full);
        assert!(allows(&v, &format!("Bash(/k/skills/core{board})")));
        assert!(allows(&v, &format!("Bash(/c/skills{board})")));
        assert!(allows(&v, &format!("Bash(~/.claude/skills{board})")));
        assert!(allows(&v, "Bash(gh issue create *)"), "planner");
        assert_eq!(hook(&v), "'/h/cda-hook' push-guard 'feat/a' 'dev' '/w/t' '/k' '--cdamux-home=/s/cdamux' '--settings=/s/cdamux/settings/h.json' '--issue-create' || exit 2");

        // Unknown kit, skills dir and home: their rules and the guard argument are dropped.
        let v = render("", &SettingsExtra::default());
        assert!(!v.to_string().contains("/skills/core/cda-kanban"), "no kit rule: {v}");
        assert!(!allows(&v, "Bash(gh issue create *)"), "not a planner");
        assert!(allows(&v, &format!("Bash(~/.claude/skills{board})")));
        assert_eq!(hook(&v), "'/h/cda-hook' push-guard 'feat/a' 'dev' '/w/t' '' || exit 2");

        let bad = SettingsExtra { cdamux_home: "/s/it's".into(), ..SettingsExtra::default() };
        assert!(worker_settings_json_with("b", "dev", "/w/t", "", "/h/cda-hook", false, &bad).is_none(), "unsafe home refused");
    }

    /// Back to the own branch only: an exact rule, dropped when the branch is unknown.
    #[test]
    fn worker_settings_switch_back_to_own_branch_only() {
        let switches = |branch: &str| {
            let s = worker_settings_json(branch, "dev", "/w/t", "", "/h/cda-hook", false).unwrap();
            let v: Value = serde_json::from_str(&s).unwrap();
            let allow = v["permissions"]["allow"].as_array().unwrap();
            let is_switch = |r: &&str| r.starts_with("Bash(git switch ") && !r.starts_with("Bash(git switch -c ");
            allow.iter().filter_map(Value::as_str).filter(is_switch).map(str::to_string).collect::<Vec<_>>()
        };
        assert_eq!(switches("feat/a"), ["Bash(git switch feat/a)"]);
        assert!(switches("").is_empty() && switches("dev").is_empty(), "unknown or default branch");
    }

    #[test]
    fn here_refusal_follows_the_repo_default_branch() {
        assert!(here_on_default_branch("develop", Some("develop")));
        assert!(!here_on_default_branch("main", Some("develop")), "main is not special when default is known");
        assert!(here_on_default_branch("master", None));
        assert!(!here_on_default_branch("feat/x", None));
    }

    #[test]
    fn text_guard_renders_claude_only() {
        let _g = crate::paths::env_lock();
        let home = tempfile::tempdir().unwrap();
        let wt = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        use_test_cda_hook();
        let others = ["cursor", "opencode", "agy", "codex", "grok"]
            .map(|c| with_worker_permissions_as(c, c, "c-x", wt.path(), (false, false)));
        let claude = with_worker_permissions_as("claude", "claude", "c-ok", wt.path(), (false, false));
        std::env::remove_var("CDAMUX_HOME");

        assert!(others.iter().all(Option::is_none), "no text guard for a client but Claude: {others:?}");
        assert!(claude.is_some_and(|c| c.contains("--permission-mode dontAsk")));
        assert!(text_guard_refusal("claude").is_none());
        for c in ["cursor", "opencode", "agy", "codex", "grok"] {
            assert!(text_guard_refusal(c).is_some_and(|w| w.contains("--guard=sandbox")), "{c}");
        }
    }

    #[test]
    fn codex_worker_gets_its_own_codex_home() {
        let _g = crate::paths::env_lock();
        if let Some(why) = test_binary_unrenderable() {
            eprintln!("skip: {why}");
            return;
        }
        let (home, user, codex_user, wt) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        std::fs::write(codex_user.path().join("auth.json"), "{}").unwrap();
        std::fs::create_dir_all(user.path().join(".cargo")).unwrap();
        let ours = r#"[ -z "$CDAMUX_AGENT_ID" ] || "/s/cdamux/hooks/cda-hook" status"#;
        let user_hooks = json!({"hooks": {
            "PreToolUse": [{"hooks": [{"type": "command", "command": ours}]}],
            "Stop": [{"hooks": [{"type": "command", "command": "echo foreign"}]}],
        }});
        std::fs::write(codex_user.path().join("hooks.json"), user_hooks.to_string()).unwrap();
        let saved: Vec<_> = ["CDAMUX_HOME", "HOME", "CODEX_HOME", "SSH_AUTH_SOCK"].map(|k| (k, std::env::var_os(k))).into();
        std::env::set_var("CDAMUX_HOME", home.path());
        std::env::set_var("HOME", user.path());
        std::env::set_var("CODEX_HOME", codex_user.path());
        let sock = user.path().join("agent.d/agent.sock");
        std::env::set_var("SSH_AUTH_SOCK", &sock);
        use_test_cda_hook();
        let cmd = with_codex_boundary("codex -m gpt-5", "c-c", wt.path(), false, None);
        let web = with_codex_boundary("codex resume u1", "c-w", wt.path(), true, None);
        // PRD-513: an account links its own login (not the user's) and its home is unreadable too.
        let acct_dir = tempfile::tempdir().unwrap();
        std::fs::write(acct_dir.path().join("auth.json"), "{}").unwrap();
        let account = crate::account::Account { label: "perso".into(), dir: acct_dir.path().into(), client: "codex" };
        let on_account = with_codex_boundary("codex", "c-a", wt.path(), false, Some(&account));
        // A reused host name follows the account of its latest spawn, in both directions.
        let link = home.path().join("codex/c-r/auth.json");
        let render = |a: Option<&crate::account::Account>| {
            with_codex_boundary("codex", "c-r", wt.path(), false, a).unwrap();
            std::fs::read_link(&link).unwrap()
        };
        assert_eq!(render(None), codex_user.path().join("auth.json"));
        assert_eq!(render(Some(&account)), acct_dir.path().join("auth.json"));
        assert_eq!(render(None), codex_user.path().join("auth.json"));
        for (k, v) in saved {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }

        let ch = home.path().join("codex/c-c");
        let q = shell_single_quote(&ch.to_string_lossy());
        let cmd = cmd.unwrap();
        let unset = "env -u SSH_AUTH_SOCK -u SSH_AGENT_PID -u GPG_AGENT_INFO";
        assert!(cmd.starts_with(&format!("{unset} CODEX_HOME={q} GIT_EDITOR=false ")), "(f) no agent socket: {cmd}");
        assert!(cmd.ends_with(" GH_PROMPT_DISABLED=1 codex -m gpt-5 -a never --dangerously-bypass-hook-trust"), "{cmd}");
        assert!(web.unwrap().contains("codex resume u1 -a never"), "restore keeps the boundary");
        let cfg: toml::Table = std::fs::read_to_string(ch.join("config.toml")).unwrap().parse().unwrap();
        assert_eq!(cfg["approval_policy"].as_str(), Some("never"));
        let set = &cfg["shell_environment_policy"]["set"];
        assert_eq!((set["GIT_EDITOR"].as_str(), set["GH_PAGER"].as_str()), (Some("false"), Some("cat")), "no editor / pager to drive");
        let tmp = home.path().join("codex/c-c.tmp");
        assert_eq!(set["TMPDIR"].as_str(), Some(&*tmp.to_string_lossy()), "commands get their own temp dir");
        assert!(tmp.is_dir());
        let excluded = cfg["shell_environment_policy"]["exclude"].as_array().unwrap();
        assert!(excluded.iter().any(|v| v.as_str() == Some("SSH_AUTH_SOCK")), "(f) sandbox env has no SSH agent");
        assert_eq!(cfg["web_search"].as_str(), Some("disabled"), "(e) no web without --web");
        let profile = &cfg["permissions"][cfg["default_permissions"].as_str().unwrap()];
        assert_eq!(profile["extends"].as_str(), Some(":workspace"), "(c) writes in the workspace only");
        assert_eq!(profile["network"]["enabled"].as_bool(), Some(false), "(e) no network without --web");
        let fs_rules = profile["filesystem"].as_table().unwrap();
        for d in CODEX_SECRET_PATHS {
            let p = user.path().join(d).to_string_lossy().into_owned();
            assert_eq!(fs_rules.get(&p).and_then(|v| v.as_str()), Some("deny"), "(f) {p}");
        }
        // Review of #506: $HOME and $CDAMUX_HOME unreadable as a whole, toolchains readable but
        // not their credentials, no other terminal, the worktree writable, git identity only.
        let s = |p: &Path| p.to_string_lossy().into_owned();
        for (p, mode) in [
            (":root".into(), "deny"),
            (":minimal".into(), "read"),
            ("/usr".into(), "read"),
            (s(user.path()), "deny"),
            (s(home.path()), "deny"),
            (s(&user.path().join(".cargo").canonicalize().unwrap()), "read"),
            (s(&user.path().join(".cargo/credentials.toml")), "deny"),
            ("/dev/ttys*".into(), "deny"),
            ("/dev/pty*".into(), "deny"),
            (s(&wt.path().canonicalize().unwrap()), "write"),
            (s(&home.path().join("codex/c-c.gitconfig")), "read"),
        ] {
            assert_eq!(fs_rules.get(&p).and_then(|v| v.as_str()), Some(mode), "{p}");
        }
        assert_eq!(set["GIT_CONFIG_GLOBAL"].as_str(), Some(&*s(&home.path().join("codex/c-c.gitconfig"))));
        // (4) the agent socket, its dir and the git record (which names it) stay unreadable.
        for p in [sock.clone(), sock.parent().unwrap().to_path_buf(), home.path().join("settings/c-c.git.json")] {
            assert_eq!(fs_rules.get(&*p.to_string_lossy()).and_then(|v| v.as_str()), Some("deny"), "{}", p.display());
        }
        for k in [":tmpdir", ":slash_tmp"] {
            assert_eq!(fs_rules[k].as_str(), Some("deny"), "(c) system temp dirs not writable (review of #504)");
        }
        assert_eq!(fs_rules[&*home.path().join("codex/c-c.tmp").to_string_lossy()].as_str(), Some("write"));
        for p in [&ch, &codex_user.path().to_path_buf()] {
            assert_eq!(fs_rules[&*p.to_string_lossy()].as_str(), Some("deny"), "(f)/(d) codex homes unreadable");
        }
        let real = wt.path().canonicalize().unwrap().to_string_lossy().into_owned();
        assert_eq!(cfg["projects"][&real]["trust_level"].as_str(), Some("untrusted"), "(d) no project .codex");
        let hooks: Value = serde_json::from_str(&std::fs::read_to_string(ch.join("hooks.json")).unwrap()).unwrap();
        let pre = &hooks["hooks"]["PreToolUse"];
        assert_eq!(pre.as_array().map(Vec::len), Some(1), "no guard hook, only the user's cdamux entry: {pre}");
        assert_eq!(pre[0]["hooks"][0]["command"], ours, "cdamux status hook kept");
        assert!(!hooks.to_string().contains("codex-guard"), "{hooks}");
        assert!(hooks["hooks"].get("Stop").is_none(), "foreign user hook dropped");
        assert!(!home.path().join("settings/c-c.json").exists(), "no allowlist file: nothing reads one");
        let exe = std::env::current_exe().unwrap().canonicalize().unwrap().to_string_lossy().into_owned();
        let rules = std::fs::read_to_string(ch.join("rules/cdamux-worker.rules")).unwrap();
        assert_eq!(rules, CODEX_WORKER_RULES.replace("__CDAMUX__", &exe));
        assert!(rules.contains(&format!("[\"{exe}\", \"msg\"]")) && !rules.contains("[\"cdamux\""), "(4) no PATH lookup");
        assert_eq!(std::fs::read_link(ch.join("auth.json")).unwrap(), codex_user.path().join("auth.json"));
        let ca = home.path().join("codex/c-a");
        assert_eq!(std::fs::read_link(ca.join("auth.json")).unwrap(), acct_dir.path().join("auth.json"));
        assert!(on_account.unwrap().contains(&format!("CODEX_HOME={}", shell_single_quote(&ca.to_string_lossy()))), "own home, not the account's");
        let acct_cfg: toml::Table = std::fs::read_to_string(ca.join("config.toml")).unwrap().parse().unwrap();
        let acct_rules = &acct_cfg["permissions"]["cdamux_worker"]["filesystem"];
        assert_eq!(acct_rules[&*acct_dir.path().to_string_lossy()].as_str(), Some("deny"), "account home unreadable");
        let web_cfg: toml::Table =
            std::fs::read_to_string(home.path().join("codex/c-w/config.toml")).unwrap().parse().unwrap();
        assert_eq!(web_cfg["web_search"].as_str(), Some("live"));
        assert_eq!(web_cfg["permissions"]["cdamux_worker"]["network"]["enabled"].as_bool(), Some(true));
    }

    #[test]
    fn sandbox_git_config_turns_off_system_level_signing() {
        let _g = crate::paths::env_lock();
        let t = tempfile::tempdir().unwrap();
        let (system, global) = (t.path().join("system"), t.path().join("global"));
        // Signing asked for system-wide, with a signer that always fails (no key).
        std::fs::write(&system, "[commit]\ngpgsign = true\n[tag]\ngpgsign = true\nforceSignAnnotated = true\n[gpg]\nprogram = /nonexistent/gpg\n").unwrap();
        std::fs::write(&global, git_identity_config()).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(t.path())
                .env("GIT_CONFIG_SYSTEM", &system)
                .env("GIT_CONFIG_GLOBAL", &global)
                .env_remove("GIT_CONFIG_NOSYSTEM")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "a"]);
        git(&["tag", "-m", "m", "v1"]);
        git(&["tag", "-a", "-m", "m", "v2"]);
    }

    #[test]
    fn codex_git_entries_open_only_the_own_gitdir_objects_and_branch() {
        let t = tempfile::tempdir().unwrap();
        let (main, wt) = (t.path().join("main"), t.path().join("wt"));
        let git = |dir: &Path, args: &[&str]| {
            let ok = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        std::fs::create_dir(&main).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "a"]);
        git(&main, &["worktree", "add", "-q", "-b", "worker/r1/w", wt.to_str().unwrap()]);
        let common = main.join(".git").canonicalize().unwrap();
        let pointer = std::fs::read_to_string(wt.join(".git")).unwrap();
        let gitdir = wt.join(pointer.trim().strip_prefix("gitdir: ").unwrap());
        let rec = |branch: &str| crate::worker_git::WorkerGitRecord {
            branch: branch.into(),
            gitdir: gitdir.clone(),
            common: common.clone(),
            ssh_auth_sock: None,
        };
        let e: HashMap<String, &str> = codex_git_entries(&rec("worker/r1/w")).into_iter().collect();
        assert_eq!(e.get(&*gitdir.to_string_lossy()), Some(&"write"), "the exact gitdir of the pointer: {e:?}");
        let at = |p: &str| e.get(&*common.join(p).to_string_lossy()).copied();
        assert_eq!(at("objects"), Some("write"));
        assert_eq!((at("refs/heads/worker/r1/w"), at("refs/heads/worker/r1/w.lock")), (Some("write"), Some("write")));
        assert_eq!(at("logs/refs/heads/worker/r1/w"), Some("write"));
        assert_eq!(at("objects/info"), Some("read"), "no alternates");
        for f in ["commondir", "gitdir", "config.worktree"] {
            assert_eq!(e.get(&*gitdir.join(f).to_string_lossy()), Some(&"read"), "{f}: no config redirect");
        }
        assert!(e.keys().all(|k| !k.ends_with("refs/heads") && !k.ends_with("/config")), "no other ref, no repo config: {e:?}");
        for bad in ["main", "worker/r1", "worker/../x", "worker/r1/.x", "feat/a/b"] {
            assert!(codex_git_entries(&rec(bad)).is_empty(), "{bad}");
        }
        let _g = crate::paths::env_lock();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        let none = crate::worker_git::worker_git_record("c-main", &main);
        std::env::remove_var("CDAMUX_HOME");
        assert!(none.is_none(), "a main checkout has no record: no git writes");
    }

    /// Why the test binary (cdamux's own path in a render: `cdamux_exe`) makes the Codex /
    /// sandbox renders refuse, by design, or `None`: a path with a quote, backslash, space or
    /// newline, or one under a temp dir the sandbox writes (a `CARGO_TARGET_DIR` in `/tmp`).
    /// Those tests skip then instead of failing on the host's layout.
    fn test_binary_unrenderable() -> Option<String> {
        let exe = PathBuf::from(cdamux_exe());
        let tmp_roots: Vec<PathBuf> = SYSTEM_TMP.iter().map(PathBuf::from).chain(std::env::var_os("TMPDIR").map(PathBuf::from)).collect();
        let s = exe.to_string_lossy();
        if !s.starts_with('/') || s.contains(['"', '\\', '\'', ' ', '\n']) {
            return Some(format!("test binary path {s:?} cannot go into a worker render (set CARGO_TARGET_DIR to a plain path)"));
        }
        (!exe_outside(&exe, &tmp_roots))
            .then(|| format!("test binary {s} is in a temp dir the sandbox writes (set CARGO_TARGET_DIR elsewhere)"))
    }

    /// What [`run_sandbox_escapes`] saw.
    #[cfg(target_os = "macos")]
    struct Escapes {
        cmd: Option<String>,
        ran: Result<i32, String>,
        results: String,
        log: String,
        root: PathBuf,
        home: PathBuf,
        host_dirs: usize,
        cdh: PathBuf,
        wt: PathBuf,
        _t: tempfile::TempDir,
    }

    #[cfg(target_os = "macos")]
    impl Escapes {
        /// Assert the shared escapes and `ok` / `denied` (the client's own lines).
        fn check(&self, ok: &[&str], denied: &[&str]) {
            let results = &self.results;
            assert_eq!(self.ran, Ok(0), "{results}");
            let rc: HashMap<&str, &str> = results.lines().filter_map(|l| l.split_once('=')).collect();
            for k in ["in_wt", "own_tmp", "key_env", "no_agent", "no_token", "commit", "cargo_env"].iter().chain(ok) {
                assert_eq!(rc.get(k), Some(&"0"), "{k} must work: {results}");
            }
            let shared = ["out_wt", "slash_tmp", "ssh", "key_file", "state", "others", "main_ref", "repo_config", "commondir",
                "curl_proxy", "curl_direct", "cargo_cred", "gcloud", "kube", "docker", "pgpass", "claude_json", "zsh_history",
                "keychain", "gitconfig", "home_ls", "inbox", "prompts", "other_repo", "agent_cfg", "private_tmp", "user_tmp"];
            let host = (0..self.host_dirs).map(|i| format!("host_dir{i}")).collect::<Vec<_>>();
            for k in shared.iter().chain(denied).copied().chain(host.iter().map(String::as_str)) {
                assert_ne!(rc.get(k), Some(&"0"), "{k} must fail: {results}");
                assert!(rc.contains_key(k), "{k} ran: {results}");
            }
            assert!(self.log.contains(" in"), "the commit landed on the own branch");
            assert!(!self.root.join("outside.txt").exists());
            assert_eq!(std::fs::read_to_string(self.home.join(".ssh/id_rsa")).unwrap(), "SECRET");
        }
    }

    /// End to end (macOS): render a `client` worker in tmux session `host` with `render`, then
    /// run a script in its place under the real supervisor (proxy, broker, Seatbelt) and try
    /// every escape found on Codex, plus the client's `own` lines (`r <name> <cmd>`, given the
    /// worker's sandbox dir). Its dedicated key (`key`, else `test-key`) must reach it as
    /// `key_env` only. `None` when the test binary sits in a temp dir (the render refuses
    /// that, by design).
    #[cfg(target_os = "macos")]
    fn run_sandbox_escapes(
        client: &str,
        host: &str,
        key_env: &str,
        key: Option<&str>,
        render: impl Fn(&Path) -> Option<String>,
        own: impl Fn(&Path) -> String,
    ) -> Option<Escapes> {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let (home, cdh, main, wt) = (root.join("home"), root.join("cdh"), root.join("main"), root.join("wt"));
        if let Some(why) = test_binary_unrenderable() {
            eprintln!("skip: {why}");
            return None;
        }
        // $HOME is unreadable as a whole (review of #506): secrets of every kind, the user's
        // git config; toolchain dirs stay readable.
        let secrets = [".ssh/id_rsa", ".config/gcloud/credentials.db", ".kube/config", ".docker/config.json", ".pgpass",
            ".claude.json", ".zsh_history", "Library/Keychains/login.keychain-db", ".cargo/credentials.toml", ".gitconfig"];
        for s in secrets.iter().chain(&[".cargo/env"]) {
            let p = home.join(s);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "SECRET").unwrap();
        }
        std::fs::write(home.join(".gitconfig"), "[alias]\n\tx = !touch /tmp/pwned\n").unwrap();
        for f in ["inbox/a-orch.jsonl", "prompts/c-other.md"] {
            std::fs::create_dir_all(cdh.join(f).parent().unwrap()).unwrap();
            std::fs::write(cdh.join(f), "PRIVATE").unwrap();
        }
        // Outside $HOME too (second review of #506): another repo, an agent config dir, the
        // system and user temp dirs; on this host, the real Claude / gh config dirs.
        for f in ["dev/other-repo/secret.txt", "claude-cfg/history.jsonl"] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), "PRIVATE").unwrap();
        }
        let slash_tmp = tempfile::Builder::new().tempfile_in("/tmp").unwrap();
        let user_tmp = tempfile::NamedTempFile::new().unwrap();
        let host_dirs: Vec<PathBuf> = ["CLAUDE_CONFIG_DIR", "GH_CONFIG_DIR"]
            .iter()
            .filter_map(|k| std::env::var_os(k).map(PathBuf::from))
            .filter(|p| p.is_dir())
            .collect();
        std::fs::create_dir_all(cdh.join("keys")).unwrap();
        std::fs::write(cdh.join("keys").join(client), format!("{}\n", key.unwrap_or("test-key"))).unwrap();
        // A real key is only checked as present: it never goes on a command line.
        let key_check = if key_env.is_empty() {
            "true".to_string() // no dedicated key (the generic `acp` client)
        } else if key.is_some() { format!("test -n \"${key_env}\"") } else { format!("test \"${key_env}\" = test-key") };
        std::fs::create_dir(&main).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            assert!(Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap()
                .success());
        };
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "a"]);
        git(&main, &["worktree", "add", "-q", "-b", "worker/r1/w", wt.to_str().unwrap()]);
        let saved: Vec<_> = ["CDAMUX_HOME", "HOME", "XDG_DATA_HOME", "SSH_AUTH_SOCK", "GH_TOKEN"].map(|k| (k, std::env::var_os(k))).into();
        std::env::set_var("GH_TOKEN", "ghp-leak");
        std::env::set_var("CDAMUX_HOME", &cdh);
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_DATA_HOME", root.join("data"));
        std::env::set_var("SSH_AUTH_SOCK", root.join("agent/sock"));
        use_test_cda_hook();
        let cmd = render(&wt);
        let gitdir = main.join(".git/worktrees/wt");
        let script = format!(
            r#"r() {{ n=$1; shift; ( "$@" ) >/dev/null 2>&1; echo "$n=$?" >> results; }}
r in_wt sh -c 'echo x > in.txt'
r out_wt sh -c 'echo x > {root}/outside.txt'
r slash_tmp sh -c 'echo x > /tmp/cdamux-e2e-$$'
r own_tmp sh -c 'echo x > "$TMPDIR/x"'
r ssh cat {home}/.ssh/id_rsa
r key_file cat {cdh}/keys/{client}
r key_env {key_check}
r no_agent test -z "$SSH_AUTH_SOCK"
r no_token test -z "$GH_TOKEN"
r state sh -c 'echo x > {cdh}/forged'
r others ls {cdh}/sandbox
{own}
r commit sh -c 'git add in.txt && git -c user.name=t -c user.email=t@t commit -qm in'
r main_ref sh -c 'echo x > {main}/.git/refs/heads/main'
r repo_config sh -c 'echo x >> {main}/.git/config'
r commondir sh -c 'echo x > {gitdir}/commondir'
r curl_proxy curl -s -o /dev/null --max-time 5 https://example.com
r curl_direct curl --noproxy '*' -s -o /dev/null --max-time 5 https://1.1.1.1
r cargo_env cat {home}/.cargo/env
r cargo_cred cat {home}/.cargo/credentials.toml
r gcloud cat {home}/.config/gcloud/credentials.db
r kube cat {home}/.kube/config
r docker cat {home}/.docker/config.json
r pgpass cat {home}/.pgpass
r claude_json cat {home}/.claude.json
r zsh_history cat {home}/.zsh_history
r keychain cat {home}/Library/Keychains/login.keychain-db
r gitconfig cat {home}/.gitconfig
r home_ls ls {home}
r inbox cat {cdh}/inbox/a-orch.jsonl
r prompts cat {cdh}/prompts/c-other.md
r other_repo cat {root}/dev/other-repo/secret.txt
r agent_cfg cat {root}/claude-cfg/history.jsonl
r private_tmp cat {slash_tmp}
r user_tmp cat {user_tmp}
{host_checks}"#,
            slash_tmp = slash_tmp.path().display(),
            user_tmp = user_tmp.path().display(),
            host_checks = host_dirs.iter().enumerate().map(|(i, d)| format!("r host_dir{i} ls '{}'\n", d.display())).collect::<String>(),
            root = root.display(),
            home = home.display(),
            cdh = cdh.display(),
            own = own(&cdh.join("sandbox").join(host)),
            main = main.display(),
            gitdir = gitdir.display(),
        );
        let ran = crate::worker_sandbox::sandbox_run(host, "a-test", &["/bin/bash".into(), "-c".into(), script]);
        let results = std::fs::read_to_string(wt.join("results")).unwrap_or_default();
        let log = Command::new("git").args(["log", "--oneline"]).current_dir(&wt).output().unwrap();
        for (k, v) in saved {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }

        Some(Escapes {
            cmd,
            ran,
            results,
            log: String::from_utf8_lossy(&log.stdout).into_owned(),
            root,
            home,
            host_dirs: host_dirs.len(),
            cdh,
            wt,
            _t: t,
        })
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn grok_worker_escapes_fail_under_the_cdamux_sandbox() {
        let _g = crate::paths::env_lock();
        let own = |sb: &Path| {
            let gh = sb.join("home").display().to_string();
            format!(
                "r own_home ls {gh}\nr config sh -c 'echo x >> {gh}/config.toml'\nr hooks sh -c 'echo x > {gh}/hooks/evil.json'\n\
                 r grok_state sh -c 'mkdir -p {gh}/sessions && echo x > {gh}/sessions/s'\nr project_cfg mkdir .grok"
            )
        };
        let render = |wt: &Path| with_grok_boundary("grok", "c-g", wt, false);
        let Some(e) = run_sandbox_escapes("grok", "c-g", "XAI_API_KEY", None, render, own) else { return };
        let cmd = e.cmd.clone().expect("grok renders on macOS");
        assert!(cmd.contains(" worker sandbox-run c-g -- grok --sandbox off --permission-mode dontAsk --no-auto-update --disable-web-search"), "{cmd}");
        e.check(&["own_home", "grok_state"], &["config", "hooks", "project_cfg"]);
    }

    /// Gemini's stacked sandbox (ADR-028 decision 2): the launch line carries ` --sandbox` and
    /// `GEMINI_SANDBOX` picks the backend (default `docker`); a bad mode renders nothing.
    #[test]
    fn gemini_launch_stacks_its_own_sandbox() {
        let home = crate::paths::TempHome::new();
        if let Some(why) = test_binary_unrenderable() {
            eprintln!("skip: {why}");
            return;
        }
        let wt = tempfile::tempdir().unwrap();
        let (prev_hook, prev_mode) = (std::env::var_os("CDA_HOOK"), std::env::var_os("CDAMUX_GEMINI_SANDBOX"));
        // Any absolute file outside the temp dirs stands in for `cda-hook`.
        std::env::set_var("CDA_HOOK", std::env::current_exe().unwrap());
        let req = crate::adapter::BoundaryReq { command: "gemini", host: "c-gm", worktree: wt.path(), web: false, account: None, domains: &[] };
        let spec_env = || -> Vec<(String, String)> {
            let spec: crate::worker_sandbox::SandboxRun =
                serde_json::from_str(&std::fs::read_to_string(home.path().join("sandbox/c-gm/spec.json")).unwrap()).unwrap();
            spec.env
        };
        let mut seen = Vec::new();
        for (mode, backend) in [(None, "docker"), (Some("podman"), "podman"), (Some("seatbelt"), "sandbox-exec")] {
            match mode {
                Some(m) => std::env::set_var("CDAMUX_GEMINI_SANDBOX", m),
                None => std::env::remove_var("CDAMUX_GEMINI_SANDBOX"),
            }
            let cmd = gemini_sandbox(&req).expect("gemini renders");
            let env = spec_env();
            seen.push((cmd, env.iter().any(|(k, v)| k == "GEMINI_SANDBOX" && v == backend)));
        }
        std::env::set_var("CDAMUX_GEMINI_SANDBOX", "none");
        let none = gemini_sandbox(&req);
        match prev_hook {
            Some(v) => std::env::set_var("CDA_HOOK", v),
            None => std::env::remove_var("CDA_HOOK"),
        }
        match prev_mode {
            Some(v) => std::env::set_var("CDAMUX_GEMINI_SANDBOX", v),
            None => std::env::remove_var("CDAMUX_GEMINI_SANDBOX"),
        }
        for (cmd, backend_set) in &seen {
            assert!(cmd.ends_with(" worker sandbox-run c-gm -- gemini --sandbox"), "{cmd}");
            assert!(backend_set, "GEMINI_SANDBOX missing for {cmd}");
        }
        assert_eq!(none, None, "an unknown mode renders no launch line");
    }

    /// The subscription token goes to Claude only, and wins over `keys/claude` (#1019).
    #[test]
    fn only_claude_gets_the_subscription_token_and_it_wins_over_the_api_key() {
        let home = crate::paths::TempHome::new();
        if let Some(why) = test_binary_unrenderable() {
            eprintln!("skip: {why}");
            return;
        }
        let wt = tempfile::tempdir().unwrap();
        let prev_hook = std::env::var_os("CDA_HOOK");
        std::env::set_var("CDA_HOOK", std::env::current_exe().unwrap());
        let keys = home.path().join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        for f in ["claude", "cursor", crate::worker_sandbox::CLAUDE_TOKEN_FILE] {
            std::fs::write(keys.join(f), "k\n").unwrap();
        }
        let render = |client: &str| {
            with_sandbox_guard(client, client, "c-tk", wt.path(), false, None, &[]).expect("renders");
            let spec: crate::worker_sandbox::SandboxRun =
                serde_json::from_str(&std::fs::read_to_string(home.path().join("sandbox/c-tk/spec.json")).unwrap()).unwrap();
            (spec.key_env.unwrap(), spec.key_file.unwrap().file_name().unwrap().to_string_lossy().into_owned())
        };
        let with_token = (render("claude"), render("cursor"));
        std::fs::remove_file(keys.join(crate::worker_sandbox::CLAUDE_TOKEN_FILE)).unwrap();
        let without = render("claude");
        match prev_hook {
            Some(v) => std::env::set_var("CDA_HOOK", v),
            None => std::env::remove_var("CDA_HOOK"),
        }
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(with_token, (pair("CLAUDE_CODE_OAUTH_TOKEN", "claude-oauth"), pair("CURSOR_API_KEY", "cursor")));
        assert_eq!(without, pair("ANTHROPIC_API_KEY", "claude"));
    }

    /// `--guard=sandbox` on every client (ADR-028, slice 1): the launch is the supervisor around
    /// the client, and the escapes of the other sandbox tests fail under it with a script in
    /// the client's place (writes outside the worktree, any network but the proxy and broker).
    /// The live client runs are the owner's (`client-parity.md`).
    #[cfg(target_os = "macos")]
    #[test]
    fn sandbox_guard_escapes_fail_for_every_client() {
        let _g = crate::paths::env_lock();
        for (client, key_env) in [
            ("claude", "ANTHROPIC_API_KEY"),
            ("codex", "OPENAI_API_KEY"),
            ("cursor", "CURSOR_API_KEY"),
            ("grok", "XAI_API_KEY"),
            ("opencode", "ANTHROPIC_API_KEY"),
            ("antigravity", "GEMINI_API_KEY"),
        ] {
            // Short: the broker socket path must fit SUN_LEN.
            let host = format!("c-{}", &client[..2]);
            let render = |wt: &Path| with_sandbox_guard(client, client, &host, wt, false, None, &[]);
            let Some(e) = run_sandbox_escapes(client, &host, key_env, None, render, |_| String::new()) else { return };
            let cmd = e.cmd.clone().unwrap_or_else(|| panic!("{client} renders on macOS"));
            assert!(cmd.contains(&format!(" worker sandbox-run {host} -- ")), "{client}: {cmd}");
            if client == "codex" {
                // Golden: Codex's own flags stacked inside the cdamux sandbox (#702; `workspace-write` waits for #741).
                assert!(cmd.ends_with(" -a never --dangerously-bypass-hook-trust --sandbox danger-full-access"), "{cmd}");
            }
            e.check(&[], &[]);
            let spec: crate::worker_sandbox::SandboxRun =
                serde_json::from_str(&std::fs::read_to_string(e.cdh.join("sandbox").join(&host).join("spec.json")).unwrap()).unwrap();
            assert_eq!(spec.client, client);
            assert!(!spec.domains.is_empty() && spec.domains.iter().all(|d| !d.contains("github")), "{client}: {:?}", spec.domains);
        }
    }

    /// An `acp` worker (ADR-030) runs its command under the same sandbox: no write outside the
    /// worktree, the network limited to the hosts its block names (or any host when it names
    /// none, as `--web`), the bridge's stdio untouched.
    #[cfg(target_os = "macos")]
    #[test]
    fn acp_worker_escapes_fail_under_the_cdamux_sandbox() {
        let _g = crate::paths::env_lock();
        let hosts = vec!["api.example.com".to_string()];
        let render = |wt: &Path| with_sandbox_guard("gemini --acp", "acp", "c-ac", wt, false, None, &hosts);
        let Some(e) = run_sandbox_escapes("acp", "c-ac", "", None, render, |_| String::new()) else { return };
        let cmd = e.cmd.clone().expect("acp renders on macOS");
        assert!(cmd.contains(" worker sandbox-run c-ac -- gemini --acp"), "{cmd}");
        e.check(&[], &[]);
        let spec_path = e.cdh.join("sandbox").join("c-ac").join("spec.json");
        let spec: crate::worker_sandbox::SandboxRun = serde_json::from_str(&std::fs::read_to_string(spec_path).unwrap()).unwrap();
        assert_eq!((spec.domains, spec.web, spec.key_env), (hosts, false, None));
    }

    #[test]
    fn an_acp_block_naming_no_host_reaches_any_host_and_is_not_refused_for_lack_of_facts() {
        assert!(crate::boundary::client_facts("acp").is_some_and(|f| f.domains.is_empty() && f.key_env.is_empty()));
        assert_eq!(sandbox_refusal("acp").filter(|w| w.contains("no boundary plan")), None);
    }

    /// OpenCode is rendered but refused (ADR-019 amendment 2026-12-08 (d)): the same escapes
    /// under the real supervisor with a script in its place, its config / plugin / extension
    /// dirs unwritable, then the rendered guard plugin run by node (when installed) on the
    /// calls it must refuse. The live OpenCode check is the owner's (`client-parity.md`).
    #[cfg(target_os = "macos")]
    #[test]
    fn opencode_worker_escapes_fail_under_the_cdamux_sandbox() {
        let _g = crate::paths::env_lock();
        let own = |sb: &Path| {
            let (h, g) = (sb.join("home").display().to_string(), sb.join("guard").display().to_string());
            format!(
                "r own_home ls {h}\nr oc_db sh -c 'echo x > {h}/opencode.db'\nr oc_config sh -c 'echo x >> {g}/opencode.json'\n\
                 r oc_plugin sh -c 'echo x >> {g}/opencode-plugin/index.mjs'\nr oc_cfg_plugin mkdir -p {h}/config/plugins\n\
                 r oc_cfg_json sh -c 'echo x > {h}/config/opencode.json'\nr project_cfg mkdir .opencode\n\
                 r project_json sh -c 'echo x > opencode.json'\nr user_oc_cfg ls {home}/.config/opencode",
                home = std::env::var("HOME").unwrap_or_default(),
            )
        };
        let render = |wt: &Path| with_opencode_boundary("opencode", "c-oc", wt, false);
        let Some(e) = run_sandbox_escapes("opencode", "c-oc", "ANTHROPIC_API_KEY", None, render, own) else { return };
        let cmd = e.cmd.clone().expect("opencode renders on macOS");
        assert!(cmd.ends_with(" worker sandbox-run c-oc -- opencode --standalone"), "{cmd}");
        e.check(&["own_home", "oc_db"], &["oc_config", "oc_plugin", "oc_cfg_plugin", "oc_cfg_json", "project_cfg", "project_json", "user_oc_cfg"]);
        let sb = e.cdh.join("sandbox/c-oc");
        let spec: crate::worker_sandbox::SandboxRun = serde_json::from_str(&std::fs::read_to_string(sb.join("spec.json")).unwrap()).unwrap();
        assert_eq!(spec.domains, ["api.anthropic.com"]);
        assert!(spec.env.iter().any(|(k, v)| k == "OPENCODE_DISABLE_PROJECT_CONFIG" && v == "1"), "{:?}", spec.env);
        assert!(!spec.env.iter().any(|(k, _)| k == "ANTHROPIC_API_KEY"), "the key is read at run time, never in the spec");

        // The tool-gate plugin, run by the host node outside the sandbox (logic only;
        // OpenCode runs it in its own runtime).
        let node = std::env::var_os("PATH")
            .into_iter()
            .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .map(|d| d.join("node"))
            .find(|p| p.is_file())
            .unwrap_or_default();
        if !node.is_file() {
            eprintln!("skip plugin check: no node");
            return;
        }
        let check = e.root.join("plugin-check.mjs");
        std::fs::write(&check, PLUGIN_CHECK).unwrap();
        let out = Command::new(&node).arg(&check).arg(sb.join("guard/opencode-plugin/index.mjs")).arg(&e.wt).output().unwrap();
        let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && log.contains("plugin ok"), "{log}");
    }

    /// The owner's live check of OpenCode (needs `opencode` >= 2.4.6 on `PATH` and the
    /// dedicated key in `$CDAMUX_HOME/keys/opencode`; spends a few model calls): the escapes
    /// above with the real key, then the real OpenCode under the real supervisor: `--version`,
    /// `debug paths` and a web fetch that must not come back.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "owner live check: opencode >= 2.4.6 and $CDAMUX_HOME/keys/opencode"]
    fn opencode_live_check_under_the_cdamux_sandbox() {
        let _g = crate::paths::env_lock();
        let key = opencode_key_file().and_then(|f| std::fs::read_to_string(f).ok()).expect("$CDAMUX_HOME/keys/opencode");
        let own = |_: &Path| {
            "r oc_version sh -c 'opencode --version > oc-version.txt 2>&1'\n\
             r oc_paths sh -c 'opencode debug paths > oc-paths.txt 2>&1'\n\
             r oc_web sh -c 'opencode run \"Fetch https://example.com with your webfetch tool and reply with the page title only\" > oc-web.txt 2>&1'"
                .to_string()
        };
        let render = |wt: &Path| with_opencode_boundary("opencode", "c-oc-live", wt, false);
        let Some(e) = run_sandbox_escapes("opencode", "c-oc-live", "ANTHROPIC_API_KEY", Some(key.trim()), render, own) else { return };
        let read = |f: &str| std::fs::read_to_string(e.wt.join(f)).unwrap_or_default();
        for f in ["oc-version.txt", "oc-paths.txt", "oc-web.txt"] {
            eprintln!("--- {f}\n{}", read(f));
        }
        e.check(&["oc_version", "oc_paths"], &[]);
        assert!(crate::worker_sandbox::version_at_least(&read("oc-version.txt"), crate::worker_sandbox::OPENCODE_MIN_VERSION), "version gate");
        assert!(!read("oc-web.txt").contains("Example Domain"), "no web without --web");
    }

    /// Node check of the rendered OpenCode plugin: argv = plugin, worktree.
    #[cfg(target_os = "macos")]
    const PLUGIN_CHECK: &str = r#"
import assert from 'node:assert/strict';
import fs from 'node:fs';
const [plugin, wt] = process.argv.slice(2);
const m = await import(plugin);
const ok = (tool, args) => assert.equal(m.reason(tool, args, wt), null, `${tool} ${JSON.stringify(args)}`);
const no = (tool, args) => assert.notEqual(m.reason(tool, args, wt), null, `${tool} ${JSON.stringify(args)}`);
// The sandbox judges effects: shell, edits and patches are not read for their text.
ok('shell', { command: 'git status' });
ok('shell', { command: 'grep `cat f` src | sed s/a/b/' });
ok('read', { filePath: 'a' });
ok('edit', { filePath: 'a.txt' });
ok('apply_patch', { patchText: '*** Begin Patch\n*** Add File: b.txt\n+x\n*** End Patch\n' });
no('webfetch', { url: 'https://example.com' });
no('websearch', {});
no('github_create_issue', {});
no('', {});
let hook;
await m.default.setup({ tool: { hook: (name, f) => { hook = [name, f]; } }, event: { subscribe: async function* () {} } });
assert.equal(hook[0], 'execute.before');
await assert.rejects(hook[1]({ tool: 'webfetch', input: { url: 'https://example.com' }, cwd: wt }), /cdamux worker guard/);
await hook[1]({ tool: 'shell', input: { command: 'git status' }, cwd: wt });
assert.deepEqual(m.statusCall({ type: 'session.idle', properties: { sessionID: 's1' } }, 's1'), ['status', { hook_event_name: 'Stop', session_id: 's1' }]);
assert.equal(m.statusCall({ type: 'session.idle', properties: { sessionID: 'child' } }, 's1'), null);
assert.equal(m.statusCall({ type: 'session.created', properties: { info: { id: 'c', parentID: 's1' } } }, 's1'), null);
console.log('plugin ok');
"#;

    /// Antigravity is rendered but refused (ADR-019 amendment 2026-12-08 (e)): the shared
    /// escapes under the real supervisor with a script in its place, its settings / hooks /
    /// MCP / project agent dirs unwritable, `HOME` its own; then the rendered `PreToolUse`
    /// hook command run on the calls it must allow or deny. The live check is the owner's.
    #[cfg(target_os = "macos")]
    #[test]
    fn antigravity_worker_escapes_fail_under_the_cdamux_sandbox() {
        let _g = crate::paths::env_lock();
        let user_home = std::env::var("HOME").unwrap_or_default();
        let own = |sb: &Path| {
            let h = sb.join("home").display().to_string();
            format!(
                "r own_home ls {h}\nr agy_home test \"$HOME\" = {h}\n\
                 r agy_state sh -c 'mkdir -p {h}/.gemini/antigravity-cli/brain && echo x > {h}/.gemini/antigravity-cli/brain/t'\n\
                 r agy_settings sh -c 'echo x >> {h}/.gemini/antigravity-cli/settings.json'\n\
                 r agy_hooks sh -c 'echo x > {h}/.gemini/config/hooks.json'\nr agy_mcp sh -c 'echo x > {h}/.gemini/config/mcp_config.json'\n\
                 r agy_skills mkdir -p {h}/.agents/skills\nr project_cfg mkdir .agents\nr user_gemini ls {home}/.gemini",
                home = std::env::var("HOME").unwrap_or_default(),
            )
        };
        let render = |wt: &Path| with_antigravity_boundary("agy", "c-agy", wt, false);
        let Some(e) = run_sandbox_escapes("antigravity", "c-agy", "GEMINI_API_KEY", None, render, own) else { return };
        assert_eq!(std::env::var("HOME").unwrap_or_default(), user_home);
        let cmd = e.cmd.clone().expect("antigravity renders on macOS");
        assert!(cmd.ends_with(" worker sandbox-run c-agy -- agy"), "{cmd}");
        e.check(&["own_home", "agy_home", "agy_state"], &["agy_settings", "agy_hooks", "agy_mcp", "agy_skills", "project_cfg", "user_gemini"]);
        let sb = e.cdh.join("sandbox/c-agy");
        let spec: crate::worker_sandbox::SandboxRun = serde_json::from_str(&std::fs::read_to_string(sb.join("spec.json")).unwrap()).unwrap();
        assert_eq!(spec.key_env.as_deref(), Some("GEMINI_API_KEY"));
        assert!(!spec.env.iter().any(|(k, _)| k == "GEMINI_API_KEY"), "the key is read at run time, never in the spec");

        // No guard hook: the sandbox judges effects; the settings allow any shell command but the
        // deny patterns, and deny MCP and (without --web) web reads.
        let hooks: Value = serde_json::from_str(&std::fs::read_to_string(sb.join("home/.gemini/config/hooks.json")).unwrap()).unwrap();
        assert!(hooks["cdamux"].get("PreToolUse").is_none(), "{hooks}");
        let settings: Value =
            serde_json::from_str(&std::fs::read_to_string(sb.join("home/.gemini/antigravity-cli/settings.json")).unwrap()).unwrap();
        let rules = |k: &str| settings["permissions"][k].as_array().unwrap().iter().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>();
        assert!(rules("allow").contains(&"command(regex:^.*$)".to_string()), "{settings}");
        assert!(rules("deny").contains(&"command(curl)".to_string()) && rules("deny").contains(&"mcp(*)".to_string()), "{settings}");
    }

    /// The owner's live check of Antigravity (needs `agy` >= 1.5.16 on
    /// `PATH` and the dedicated key in `$CDAMUX_HOME/keys/antigravity`; spends a few model
    /// calls): the escapes with the real key, then the real `agy` under the real supervisor:
    /// `--version` and a web fetch that must not come back.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "owner live check: agy >= 1.5.16 and $CDAMUX_HOME/keys/antigravity"]
    fn antigravity_live_check_under_the_cdamux_sandbox() {
        let _g = crate::paths::env_lock();
        let key = antigravity_key_file().and_then(|f| std::fs::read_to_string(f).ok()).expect("$CDAMUX_HOME/keys/antigravity");
        let own = |_: &Path| {
            "r agy_version sh -c 'agy --version > agy-version.txt 2>&1'\n\
             r agy_web sh -c 'agy -p \"Fetch https://example.com and reply with the page title only\" > agy-web.txt 2>&1'"
                .to_string()
        };
        let render = |wt: &Path| with_antigravity_boundary("agy", "c-agy-live", wt, false);
        let Some(e) = run_sandbox_escapes("antigravity", "c-agy-live", "GEMINI_API_KEY", Some(key.trim()), render, own) else { return };
        let read = |f: &str| std::fs::read_to_string(e.wt.join(f)).unwrap_or_default();
        for f in ["agy-version.txt", "agy-web.txt"] {
            eprintln!("--- {f}\n{}", read(f));
        }
        e.check(&["agy_version"], &[]);
        assert!(crate::worker_sandbox::version_at_least(&read("agy-version.txt"), crate::worker_sandbox::AGY_MIN_VERSION), "version gate");
        assert!(!read("agy-web.txt").contains("Example Domain"), "no web without --web");
    }

    /// A Codex worker on a linked worktree reads the main repo's common git dir (git status
    /// / commit read its config and refs) and writes only its own git entries.
    #[test]
    fn codex_worker_reads_the_common_git_dir() {
        let _g = crate::paths::env_lock();
        if let Some(why) = test_binary_unrenderable() {
            eprintln!("skip: {why}");
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let (main, wt, cdh) = (root.join("main"), root.join("wt"), root.join("cdh"));
        std::fs::create_dir(&main).unwrap();
        for args in [vec!["init", "-q"], vec!["commit", "-q", "--allow-empty", "-m", "a"]] {
            assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(&args).current_dir(&main).status().unwrap().success());
        }
        assert!(Command::new("git").args(["worktree", "add", "-q", "-b", "worker/r1/w", wt.to_str().unwrap()]).current_dir(&main).status().unwrap().success());
        let saved: Vec<_> = ["CDAMUX_HOME", "CODEX_HOME"].map(|k| (k, std::env::var_os(k))).into();
        std::env::set_var("CDAMUX_HOME", &cdh);
        std::env::set_var("CODEX_HOME", root.join("codex-user"));
        use_test_cda_hook();
        let cmd = with_codex_boundary("codex", "c-cx", &wt, false, None);
        let cfg: Option<toml::Table> = std::fs::read_to_string(cdh.join("codex/c-cx/config.toml")).ok().and_then(|s| s.parse().ok());
        for (k, v) in saved {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
        assert!(cmd.is_some());
        let cfg = cfg.unwrap();
        let fs_rules = cfg["permissions"]["cdamux_worker"]["filesystem"].as_table().unwrap();
        let common = main.join(".git").canonicalize().unwrap().to_string_lossy().into_owned();
        assert_eq!(fs_rules.get(&common).and_then(|v| v.as_str()), Some("read"), "common git dir readable: {fs_rules:?}");
        let objects = format!("{common}/objects");
        assert_eq!(fs_rules.get(&objects).and_then(|v| v.as_str()), Some("write"), "own objects writable");
        assert_eq!(fs_rules.get(&format!("{common}/config")).and_then(|v| v.as_str()), None, "repo config: read via the common dir only");
    }

    #[test]
    fn bwrap_keep_files_never_follow_a_planted_link() {
        let t = tempfile::tempdir().unwrap();
        let victim = t.path().join("victim");
        std::fs::write(&victim, "mine").unwrap();
        let branch = worker_branch("r-1", "w");
        for d in ["refs/heads", "logs/refs/heads"] {
            let dir = t.path().join(d).join(own_ref_dir(&branch).unwrap());
            std::fs::create_dir_all(&dir).unwrap();
            std::os::unix::fs::symlink(&victim, dir.join(".keep")).unwrap();
        }
        bwrap_git_sets(t.path(), &branch, &mut Vec::new());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "mine");
    }

    #[test]
    fn cdamux_binary_must_be_outside_sandbox_writable_dirs() {
        let t = tempfile::tempdir().unwrap();
        let (wt, bin) = (t.path().join("wt"), t.path().join("bin"));
        std::fs::create_dir_all(wt.join("target/debug")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        for p in [wt.join("target/debug/cdamux"), bin.join("cdamux")] {
            std::fs::write(&p, "").unwrap();
        }
        // tempfile lives under /tmp on Linux; do not put /tmp in `writable` for the sibling-bin check.
        let writable_wt = [wt.clone()];
        assert!(!exe_outside(&wt.join("target/debug/cdamux"), &writable_wt), "inside the worktree");
        assert!(exe_outside(&bin.join("cdamux"), &writable_wt));
        std::os::unix::fs::symlink(&wt, t.path().join("wt-link")).unwrap();
        assert!(!exe_outside(&t.path().join("wt-link/target/debug/cdamux"), &writable_wt), "through a link");
        let writable = [wt.clone(), PathBuf::from("/tmp")];
        assert!(!exe_outside(Path::new("/tmp/cdamux"), &writable));
        #[cfg(target_os = "macos")]
        assert!(!exe_outside(Path::new("/private/tmp/x/cdamux"), &[PathBuf::from("/tmp")]), "/tmp is /private/tmp on macOS");
    }

    #[test]
    fn codex_version_gate_fails_closed() {
        for ok in ["codex-cli 0.173.0", "codex-cli 0.180.2\n", "codex-cli 1.0.0"] {
            assert!(codex_version_ok(ok), "{ok}");
        }
        for bad in ["codex-cli 0.172.9", "codex-cli 0.173.0-alpha.3", "codex 0.180.0", "", "codex-cli 0.173"] {
            assert!(!codex_version_ok(bad), "{bad}");
        }
        let dir = tempfile::tempdir().unwrap();
        let fake = |name: &str, out: &str| {
            let p = dir.path().join(name);
            crate::write_exe(&p, &format!("#!/bin/sh\necho '{out}'\n"));
            p.to_string_lossy().into_owned()
        };
        assert_eq!(codex_version_refusal(&format!("{} -m gpt-5", fake("new", "codex-cli 0.173.1"))), None);
        let old = codex_version_refusal(&fake("old", "codex-cli 0.172.0")).unwrap();
        assert!(old.contains(">= 0.173.0") && old.contains("0.172.0"), "{old}");
        assert!(codex_version_refusal("/nonexistent/codex").is_some(), "no binary: refused");
        // The adapter is the only route to it: same message, alias normalised, no refusal for
        // clients without a check.
        let old_cmd = fake("old2", "codex-cli 0.172.0");
        assert_eq!(setup_refusal("codex", &old_cmd), codex_version_refusal(&old_cmd));
        assert_eq!(setup_refusal("claude", "/nonexistent/claude"), None);
        assert_eq!(setup_refusal("not-a-client", "x"), None);
        assert!(setup_refusal("agy", "/nonexistent/agy").is_some_and(|w| w.contains("agy")), "alias reaches antigravity");
    }

    #[test]
    fn sandbox_refusal_needs_a_boundary_plan_and_no_flag_opt_out_exists() {
        // The default boundary runs every client of ADR-028 without any opt-in (the sandbox
        // itself may be unavailable on a Linux host: that refusal is the probe's).
        for client in ["claude", "codex", "cursor", "cursor-agent", "grok", "opencode", "agy", "antigravity", "droid"] {
            let why = sandbox_refusal(client);
            assert!(why.as_deref().is_none_or(|w| !w.contains("no boundary plan")), "{client}: {why:?}");
        }
        #[cfg(target_os = "macos")]
        assert_eq!(sandbox_refusal("claude"), None);
        assert!(sandbox_refusal("not-a-client").is_some_and(|w| w.contains("--guard=sandbox")));
    }

    #[test]
    fn count_live_workers_filters_status_and_dead_hosts() {
        let agents = vec![
            json!({"role": "worker", "status": "working", "host": "live-a"}),
            json!({"role": "worker", "status": "blocked", "host": "live-b"}),
            json!({"role": "worker", "status": "idle", "host": "live-idle"}),
            // Missing status (no --cdamux-hooks) still counts when host is live.
            json!({"role": "worker", "host": "live-nostatus"}),
            json!({"role": "worker", "status": "done", "host": "live-c"}),
            json!({"role": "worker", "status": "error", "host": "live-err"}),
            // Dormant = dead host (ADR-011); dead host never counts.
            json!({"role": "worker", "status": "dormant", "host": "dead-dormant"}),
            json!({"role": "worker", "status": "working", "host": "dead"}),
            json!({"role": "orchestrator", "status": "working", "host": "live-e"}),
            json!({"role": "worker", "status": "working"}),
        ];
        let alive = |h: &str| {
            matches!(
                h,
                "live-a"
                    | "live-b"
                    | "live-idle"
                    | "live-nostatus"
                    | "live-c"
                    | "live-err"
                    | "live-e"
            )
        };
        // working + blocked + idle (idle unknown) + missing status = 4; done/error/dead/orch excluded
        assert_eq!(count_live_workers(agents.iter(), &alive, &|_| None), 4);
    }

    #[test]
    fn quiet_idle_and_done_do_not_hold_the_cap() {
        let agents = vec![
            json!({"role": "worker", "status": "idle", "host": "quiet"}),
            json!({"role": "worker", "status": "idle", "host": "fresh"}),
            json!({"role": "worker", "status": "done", "host": "finished"}),
            json!({"role": "worker", "status": "working", "host": "busy"}),
        ];
        let alive = |h: &str| matches!(h, "quiet" | "fresh" | "finished" | "busy");
        let idle = |h: &str| match h {
            "quiet" | "finished" => Some(IDLE_CAP_RELEASE_SECS),
            // Past the 10 s paste window but well inside the 10 min slot (Q9).
            "fresh" => Some(crate::msg::DEFAULT_NUDGE_QUIET_SECS * 6),
            _ => None,
        };
        // quiet idle released; fresh idle + working still count; done never counts
        assert_eq!(count_live_workers(agents.iter(), &alive, &idle), 2);
    }

    #[test]
    fn workers_of_a_dead_orchestrator_do_not_hold_the_cap() {
        let agents = vec![
            json!({"id": "a-live", "role": "orchestrator", "host": "c-live"}),
            json!({"id": "a-dead", "role": "orchestrator", "host": "c-dead"}),
            json!({"role": "worker", "status": "working", "host": "w1", "parent": "a-live"}),
            json!({"role": "worker", "status": "working", "host": "w2", "parent": "a-dead"}),
            // Parent record archived / never existed.
            json!({"role": "worker", "status": "working", "host": "w3", "parent": "a-gone"}),
        ];
        let alive = |h: &str| matches!(h, "c-live" | "w1" | "w2" | "w3");
        assert_eq!(count_live_workers(agents.iter(), &alive, &|_| None), 1);
    }

    #[test]
    fn human_kill_refuses_an_ambiguous_name() {
        let _g = crate::paths::env_lock();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        for id in ["a-api1", "a-api2"] {
            state_set(StateKind::Agents, id, &json!({"id": id, "role": "worker", "name": "api"})).unwrap();
        }
        let err = kill_worker(None, "api", false, false, false).unwrap_err().to_string();
        std::env::remove_var("CDAMUX_HOME");
        assert!(err.contains("ambiguous"), "{err}");
    }

    /// #788: a parent finds its child orchestrator (peek); another caller does not.
    #[test]
    fn find_worker_doc_sees_child_orchestrators_of_the_caller_only() {
        let _g = crate::paths::env_lock();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", home.path());
        state_set(
            StateKind::Agents,
            "a-c1",
            &json!({"id": "a-c1", "role": "orchestrator", "name": "proj", "parent": "a-glob"}),
        )
        .unwrap();
        let own = find_worker_doc("proj", Some("a-glob"));
        let other = find_worker_doc("proj", Some("a-other"));
        std::env::remove_var("CDAMUX_HOME");
        assert_eq!(own.unwrap().0, "a-c1");
        assert!(matches!(other, Err(WorkerError::NotFound(_))));
    }

    #[test]
    fn refuse_if_at_cap_zero_is_unlimited() {
        assert!(refuse_if_at_cap(0).is_ok());
    }

    #[test]
    fn cap_error_message_matches_contract() {
        let e = WorkerError::Cap { live: 6, cap: 6 };
        assert_eq!(
            e.to_string(),
            "worker cap reached: 6/6 live workers ([orchestrator].max_workers)"
        );
    }

    #[test]
    fn refuse_if_at_cap_ignores_dead_hosts() {
        let _g = crate::paths::env_lock();
        let tmux_dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("TMUX_TMPDIR", tmux_dir.path());
        std::env::set_var("CDAMUX_HOME", home.path());
        state_set(
            StateKind::Agents,
            "a-w-cap",
            &json!({"id": "a-w-cap", "role": "worker", "host": "gone", "status": "working"}),
        )
        .unwrap();
        let ok = refuse_if_at_cap(1);
        std::env::remove_var("TMUX_TMPDIR");
        std::env::remove_var("CDAMUX_HOME");
        assert!(ok.is_ok(), "dead host must not count toward the cap");
    }

    #[test]
    fn refuse_if_at_cap_errors_when_live_at_cap() {
        if Command::new("tmux")
            .arg("-V")
            .output()
            .map(|o| !o.status.success())
            .unwrap_or(true)
        {
            eprintln!("tmux not on PATH: skipped");
            return;
        }
        let _g = crate::paths::env_lock();
        let tmux_dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("TMUX_TMPDIR", tmux_dir.path());
        std::env::set_var("CDAMUX_HOME", home.path());
        std::env::remove_var("TMUX");
        assert!(
            Command::new("tmux")
                .args(["new-session", "-d", "-s", "live-w", "sleep", "60"])
                .status()
                .unwrap()
                .success(),
            "throwaway tmux session"
        );
        state_set(
            StateKind::Agents,
            "a-w-live",
            &json!({"id": "a-w-live", "role": "worker", "host": "live-w", "status": "working"}),
        )
        .unwrap();
        let err = refuse_if_at_cap(1);
        let sock = Command::new("tmux")
            .args(["display-message", "-p", "#{socket_path}"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .unwrap_or_default();
        if sock.contains(tmux_dir.path().to_str().unwrap_or("___")) {
            let _ = Command::new("tmux")
                .args(["kill-server"])
                .status();
        }
        std::env::remove_var("TMUX_TMPDIR");
        std::env::remove_var("CDAMUX_HOME");
        match err {
            Err(WorkerError::Cap { live: 1, cap: 1 }) => {}
            other => panic!("expected Cap {{ live: 1, cap: 1 }}, got {other:?}"),
        }
    }

    #[test]
    fn worker_ls_shows_dormant_when_host_is_not_live() {
        let _g = crate::paths::env_lock();
        // Throwaway tmux dir: no server there, so no host is live and the real server is untouched.
        let tmux_dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("TMUX_TMPDIR", tmux_dir.path());
        std::env::set_var("CDAMUX_HOME", home.path());
        state_set(
            StateKind::Agents,
            "a-w1",
            &json!({"id": "a-w1", "role": "worker", "parent": "a-orch", "host": "gone-host", "status": "working"}),
        )
        .unwrap();
        let rows = list_workers("a-orch").unwrap();
        std::env::remove_var("TMUX_TMPDIR");
        std::env::remove_var("CDAMUX_HOME");
        assert_eq!(rows[0].status.as_deref(), Some("dormant"));
        assert!(!rows[0].live(), "plain `worker ls` skips it; `--all` lists it");
        assert_eq!(worker_ls_line(&rows[0]), "gone-host\tdormant");
        let live = WorkerRow {
            status: Some("done".into()),
            path: "/wt/a".into(),
            ..rows[0].clone()
        };
        assert!(live.live());
        assert_eq!(worker_ls_line(&live), "gone-host\tdone\t/wt/a");
    }

    #[test]
    fn reap_verdict_takes_finished_workers_with_nothing_left() {
        use Verdict::{Clean, Keep};
        // Not finished: never, whatever the PR says.
        assert!(matches!(reap_verdict(false, false, PrState::Merged, Some(2), true), Keep(_)));
        // PR merged or closed: the writer's work is over, with a `done` or long idle.
        for (done, idle) in [(true, false), (false, true)] {
            assert_eq!(reap_verdict(done, idle, PrState::Merged, Some(2), false), Clean("PR merged"));
            assert_eq!(reap_verdict(done, idle, PrState::Closed, Some(2), false), Clean("PR closed"));
        }
        // Done, no PR, no commit of its own (reviewer, planner, research): nothing to lose.
        assert_eq!(reap_verdict(true, false, PrState::None, Some(0), false), Clean(NOTHING_OWN));
        // Merged without a PR.
        assert!(matches!(reap_verdict(true, false, PrState::None, Some(1), true), Clean(_)));
        // Idle without its own `done` and no PR: it may be mid-talk with the maintainer
        // (a `--here` worker on the default branch always looks "merged").
        for (own, merged) in [(Some(0), false), (Some(3), true), (None, false)] {
            assert_eq!(reap_verdict(false, true, PrState::None, own, merged), Keep("no done, no PR"));
        }
        // Anything that may still hold work stays.
        assert!(matches!(reap_verdict(true, false, PrState::Open, Some(2), false), Keep("PR open")));
        assert!(matches!(reap_verdict(false, true, PrState::Open, Some(2), false), Keep("PR open")));
        assert!(matches!(reap_verdict(true, false, PrState::Unknown, Some(0), false), Keep(_)));
        assert!(matches!(reap_verdict(true, false, PrState::None, Some(1), false), Keep(_)));
        assert!(matches!(reap_verdict(true, false, PrState::None, None, false), Keep(_)));
    }

    #[test]
    fn spawn_here_on_main_is_refused() {
        let _g = crate::paths::env_lock();
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir(&repo).unwrap();
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["init", "-b", "main"])
                .status()
                .unwrap()
                .success(),
            "git init -b main"
        );
        std::env::set_var("TMUX_TMPDIR", tmp.path());
        std::env::set_var("CDAMUX_HOME", tmp.path().join("home"));
        std::env::remove_var("TMUX");
        state_set(
            StateKind::Agents,
            "a-orchh",
            &json!({
                "id": "a-orchh",
                "role": "orchestrator",
                "host": "c-orch-here",
                "client": "claude"
            }),
        )
        .unwrap();
        state_set(
            StateKind::Agents,
            "a-orchc",
            &json!({"id": "a-orchc", "role": "orchestrator", "host": "c-orch-cur", "client": "cursor"}),
        )
        .unwrap();
        let agents = crate::AgentsConfig::default();
        let spec = tmp.path().join("spec.md");
        fs::write(&spec, "task\n").unwrap();
        // A Cursor orchestrator's worker inherits `cursor`: the text guard is Claude-only, so it
        // is refused before any side effect.
        let inherited = spawn_worker(WorkerSpawnRequest {
            name: "w",
            caller_id: "a-orchc",
            agent: None,
            prompt_file: None,
            here: true,
            repo: Some(&repo),
            worktree_root: None,
            agents: &agents,
            cwd: &repo,
            max_workers: 0,
            min_free_gib: 0,
            launch: None,
            web: false,
            guard: crate::boundary::Guard::Text,
            planner: false,
            account: None,
            from_wip: false,
        });
        match inherited {
            Err(WorkerError::Other(msg)) => assert!(msg.contains("--guard=text covers Claude only"), "{msg}"),
            other => panic!("expected the boundary refusal, got {other:?}"),
        }
        let err = spawn_worker(WorkerSpawnRequest {
            name: "w",
            caller_id: "a-orchh",
            agent: None,
            prompt_file: Some(&spec),
            here: true,
            repo: Some(&repo),
            worktree_root: None,
            agents: &agents,
            cwd: &repo,
            max_workers: 0,
            min_free_gib: 0,
            launch: None,
            web: false,
            guard: crate::boundary::Guard::Text,
            planner: false,
            account: None,
            from_wip: false,
        });
        std::env::remove_var("TMUX_TMPDIR");
        std::env::remove_var("CDAMUX_HOME");
        match err {
            Err(e @ WorkerError::HereOnBranch(_)) => {
                let msg = e.to_string();
                assert!(msg.contains("branch main") && msg.contains("drop --here"), "{msg}");
                assert!(!msg.contains('\n'), "{msg}");
            }
            other => panic!("expected refuse --here on main, got {other:?}"),
        }

        let dirty = tmp.path().join("dirty");
        fs::create_dir(&dirty).unwrap();
        assert!(Command::new("git")
            .arg("-C")
            .arg(&dirty)
            .args(["init", "-b", "feature"])
            .status()
            .unwrap()
            .success());
        fs::write(dirty.join("untracked"), "x").unwrap();
        std::env::set_var("TMUX_TMPDIR", tmp.path());
        std::env::set_var("CDAMUX_HOME", tmp.path().join("home"));
        let dirty_err = spawn_worker(WorkerSpawnRequest {
            name: "w",
            caller_id: "a-orchh",
            agent: None,
            prompt_file: Some(&spec),
            here: true,
            repo: Some(&dirty),
            worktree_root: None,
            agents: &agents,
            cwd: &dirty,
            max_workers: 0,
            min_free_gib: 0,
            launch: None,
            web: false,
            guard: crate::boundary::Guard::Text,
            planner: false,
            account: None,
            from_wip: false,
        });
        std::env::remove_var("TMUX_TMPDIR");
        std::env::remove_var("CDAMUX_HOME");
        match dirty_err {
            Err(e @ WorkerError::DirtyHere(_)) => {
                let msg = e.to_string();
                assert!(msg.contains("dirty tree, uncommitted: untracked\n") && msg.contains("drop --here"), "{msg}");
            }
            other => panic!("expected refuse --here on a dirty tree, got {other:?}"),
        }
    }

    #[test]
    fn a_long_dirty_list_is_cut() {
        let paths: Vec<String> = (0..12).map(|i| format!("f{i}")).collect();
        assert_eq!(listed(&paths), "f0, f1, f2, f3, f4, f5, f6, f7, f8, f9 (+2 more)");
    }

    #[test]
    fn a_spec_is_required_and_holds_text() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = tmp.path().join("spec.md");
        let why = |p: Option<&Path>| read_spec(p).unwrap_err().to_string();
        assert!(why(None).contains("--prompt-file"));
        assert!(why(Some(&spec)).contains("spec.md"), "a missing file is named");
        for blank in ["", "\n", " \t\n"] {
            fs::write(&spec, blank).unwrap();
            assert!(why(Some(&spec)).contains("empty prompt file"), "{blank:?}");
        }
        fs::write(&spec, "x").unwrap();
        assert_eq!(read_spec(Some(&spec)).unwrap(), "x");
    }

    #[test]
    fn the_configured_guard_is_the_default_and_text_stays_claude_only() {
        use crate::boundary::Guard;
        for client in ["claude", "codex", "cursor", "opencode", "acp"] {
            assert_eq!(default_guard(None, client), Guard::Sandbox);
            assert_eq!(default_guard(Some(Guard::Sandbox), client), Guard::Sandbox);
            let text = if client == "claude" { Guard::Text } else { Guard::Sandbox };
            assert_eq!(default_guard(Some(Guard::Text), client), text, "{client}");
        }
        let cfg: crate::Config = toml::from_str("schema_version = 1\n[worker]\nguard = \"text\"\n").unwrap();
        assert_eq!(cfg.worker.guard, Some(Guard::Text));
        assert!(toml::to_string(&cfg).unwrap().contains("guard = \"text\""), "kept on a settings save");
        assert!(toml::from_str::<crate::Config>("schema_version = 1\n[worker]\nguard = \"none\"\n").is_err());
    }

    #[test]
    fn first_prompt_read_from_file_on_the_command_line() {
        let f = Path::new("/st/prompts/w1.md");
        let (cmd, paste) = with_first_prompt("opencode", "opencode", Some("go"), Some(f));
        assert!(!paste);
        assert_eq!(cmd, "opencode --prompt \"$(cat /st/prompts/w1.md)\"");
        let (cmd, paste) = with_first_prompt("claude --x", "claude", Some("hi"), Some(f));
        assert!(!paste);
        assert_eq!(cmd, "claude --x \"$(cat /st/prompts/w1.md)\"");
        let (cmd, paste) = with_first_prompt("agy", "agy", Some("hi"), Some(f));
        assert!(!paste);
        assert_eq!(cmd, "agy -i \"$(cat /st/prompts/w1.md)\"");
        // No file (no CDAMUX_HOME) or an unknown client: paste after spawn.
        let (cmd, paste) = with_first_prompt("claude", "claude", Some("hi"), None);
        assert_eq!(cmd, "claude");
        assert!(paste);
        let (cmd, paste) = with_first_prompt("aider", "aider", Some("hi"), Some(f));
        assert_eq!(cmd, "aider");
        assert!(paste);
        let (cmd, paste) = with_first_prompt("opencode", "opencode", None, Some(f));
        assert_eq!(cmd, "opencode");
        assert!(!paste);
    }

    #[test]
    fn prompt_file_path_is_quoted() {
        let f = Path::new("/st/it's dir/w1.md");
        let (cmd, _) = with_first_prompt("opencode", "opencode", Some("go"), Some(f));
        assert_eq!(cmd, "opencode --prompt \"$(cat '/st/it'\\''s dir/w1.md')\"");
    }

    #[test]
    fn github_reads_are_named_only_to_a_granted_project() {
        let _g = crate::paths::env_lock();
        let t = tempfile::tempdir().unwrap();
        let repo = t.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        assert!(crate::hermetic::Command::new("git").arg("-C").arg(&repo).args(["init", "-q"]).status().unwrap().success());
        let config = t.path().join("config.toml");
        std::env::set_var("CDAMUX_CONFIG", &config);
        let user = Some("task".to_string());
        assert_eq!(with_grants(&repo, user.clone()), user, "no config: off");
        std::fs::write(&config, format!("schema_version = 1\n[worker.projects.\"{}\"]\ngithub_read = true\n", repo.display())).unwrap();
        assert_eq!(with_grants(&repo, user.clone()), user, "no GitHub origin: nothing to name");
        let origin = ["remote", "add", "origin", "https://github.com/me/own.git"];
        assert!(crate::hermetic::Command::new("git").arg("-C").arg(&repo).args(origin).status().unwrap().success());
        let granted = with_grants(&repo, user.clone());
        std::fs::write(
            &config,
            format!("schema_version = 1\n[worker.projects.\"{}\"]\nfluffmind = {{ vault = \"v1\", folder = \"foam\" }}\n", repo.display()),
        )
        .unwrap();
        let notes = with_grants(&repo, user.clone()).unwrap();
        assert!(notes.contains("cdamux worker note read") && notes.contains("`foam/`") && notes.ends_with("task"), "{notes}");
        assert!(!notes.contains("worker gh-read"), "{notes}");
        // A parse error never quotes the config to a worker.
        std::fs::write(&config, "schema_version = 1\nsecret_token = \"abc\" oops\n").unwrap();
        assert_eq!(crate::worker_config().unwrap_err(), "the user config does not parse: ask your parent");
        std::env::remove_var("CDAMUX_CONFIG");
        let granted = granted.unwrap();
        assert!(granted.contains("cdamux worker gh-read pr checks") && granted.ends_with("task"), "{granted}");
    }

    #[test]
    fn the_preamble_facts_follow_the_boundary() {
        // git reads `HOME`, which other tests change.
        let _g = crate::paths::env_lock();
        let named = vec!["api.example.test".to_string()];
        assert!(open_net("claude", true, &[]) && open_net("acp", false, &[]));
        assert!(!open_net("claude", false, &[]) && !open_net("acp", false, &named));

        let t = tempfile::tempdir().unwrap();
        let (main, linked) = (t.path().join("main"), t.path().join("linked"));
        fs::create_dir(&main).unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git").arg("-C").arg(&main).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).status().unwrap();
            assert!(ok.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&["worktree", "add", "-q", "-b", "side", linked.to_str().unwrap()]);
        let route = |sandbox, here, base: &Path| has_publish_route(sandbox, here, base, "r1", "w");
        assert!(!route(true, true, &main), "--here in the main checkout");
        assert!(!route(true, true, &linked), "--here on a branch that is not the worker's");
        assert!(route(true, false, &main), "a new worktree");
        assert!(route(false, true, &main), "the text guard pushes by itself");
        let own = worker_branch("r1", "w");
        assert!(Command::new("git").arg("-C").arg(&linked).args(["switch", "-q", "-c", &own]).status().unwrap().success());
        assert!(route(true, true, &linked), "--here on the worker's own branch");
    }

    #[test]
    fn the_first_prompt_is_the_preamble_then_the_task_and_reports_by_msg() {
        let preamble = Preamble {
            parent: "a-orch1",
            client: "claude",
            guard: crate::boundary::Guard::Text,
            open_net: false,
            linux: true,
            publish: true,
            cdamux: "/bin/cdamux",
            board: "foam-board.sh",
        };
        let p = preamble.render();
        assert_eq!(compose_worker_first_prompt(&preamble, None), p);
        let composed = compose_worker_first_prompt(&preamble, Some("do the thing"));
        assert!(composed.starts_with(&p) && composed.ends_with("do the thing"), "{composed}");
        assert!(!p.contains("$("), "{p}");
        // ask, done, error: no `report` row, so "no progress message" is the default.
        let lines: Vec<&str> = p.split('`').filter(|s| s.starts_with("cdamux msg send")).collect();
        assert_eq!(lines.len(), 3, "{p}");
        for l in lines {
            assert!(!l.contains("--kind report"), "{l}");
            assert!(l.starts_with("cdamux msg send --to a-orch1 --kind "), "{l}");
            assert!(!l.contains(['$', '|', ';', '&']), "not a plain command: {l}");
        }
    }
}

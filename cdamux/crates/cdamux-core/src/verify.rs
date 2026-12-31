//! `cdamux verify` (PLAN-679 slice 1, ADR-031 §3): the verify command of a repo, resolved
//! and classified by the rules of the former bash harness (`orch_resolve_verify`,
//! `_orch_verify_is_allowed`, `orch_verify_failure_class`, `orch_print_verify`, the two retry
//! prompts).

use crate::log::{emit, NewEvent};
use serde_json::json;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A command body inlined on an event stays under the log's 2 KB pointer rule (ADR-027).
const MAX_INLINE_CMD: usize = 2048;
/// Lines of a failed log put in a retry prompt (`tail -n 40`).
const RETRY_TAIL_LINES: usize = 40;
/// How long a bounded run waits for the output of processes its command left behind.
const LEFTOVER_GRACE: Duration = Duration::from_secs(2);

/// Verify level of a role: `worker` is `slice`, so a forgotten role never
/// selects the merge gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Slice,
    Pr,
    Gate,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Slice => "slice",
            Level::Pr => "pr",
            Level::Gate => "gate",
        }
    }

    /// `_orch_verify_role_level`: anything but `pr` and `gate|merge` is `slice`.
    pub fn from_role(role: &str) -> Self {
        match role {
            "pr" => Level::Pr,
            "gate" | "merge" => Level::Gate,
            _ => Level::Slice,
        }
    }
}

/// Inputs verify reads from the environment (`ORCH_VERIFY`, `ORCH_VERIFY_TRUST`,
/// `ORCH_ALLOW_NO_VERIFY`), explicit so a test never touches the process environment.
#[derive(Debug, Clone, Default)]
pub struct VerifyEnv {
    pub orch_verify: Option<String>,
    pub untrusted: bool,
    pub allow_no_verify: bool,
}

impl VerifyEnv {
    pub fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Self {
            orch_verify: var("ORCH_VERIFY"),
            untrusted: var("ORCH_VERIFY_TRUST").as_deref() == Some("untrusted"),
            allow_no_verify: var("ORCH_ALLOW_NO_VERIFY").as_deref() == Some("1"),
        }
    }
}

/// A resolved command and where it came from (`cmd_ref` on the events).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub cmd: String,
    pub source: String,
}

fn resolved(cmd: impl Into<String>, source: impl Into<String>) -> Resolved {
    Resolved { cmd: cmd.into(), source: source.into() }
}

fn strip_ticks_trim(s: &str) -> String {
    s.replace('`', "").trim().to_string()
}

/// Value of a `[- ]<key>:` line (key case-insensitive, `-` bullet optional); `None` when
/// the line is not one. Not stripped of backticks.
fn key_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = line.trim_start();
    if let Some(r) = rest.strip_prefix('-') {
        rest = r.trim_start();
    }
    let head = rest.get(..key.len())?;
    if !head.eq_ignore_ascii_case(key) {
        return None;
    }
    rest[key.len()..].trim_start().strip_prefix(':').map(str::trim_start)
}

/// Command of the first `<key>:` line of `text`; `None` when absent or empty.
fn line_cmd(text: &str, key: &str) -> Option<String> {
    let v = text.lines().find_map(|l| key_value(l, key))?;
    Some(strip_ticks_trim(v)).filter(|c| !c.is_empty())
}

/// `_orch_extract_agents_verify`: the declared forms ([`declared_agents_verify`]), else a
/// guess from prose: a fenced `nix develop` / `npm test` / `pnpm test` line, then inline.
fn extract_agents_verify(text: &str) -> Option<String> {
    declared_agents_verify(text).or_else(|| prose_verify(text))
}

/// The legacy forms an author writes on purpose: a fenced block under a `Verify` heading,
/// else a `verify:` line.
fn declared_agents_verify(text: &str) -> Option<String> {
    // Depth of the heading that opened the Verify section; a bold line counts as the deepest.
    let (mut seen, mut in_fence) = (None::<usize>, false);
    let mut block = Vec::new();
    // A fence outside the section: its `#` comments are not headings.
    let mut other_fence = false;
    for line in text.lines() {
        let fence = line.starts_with("```");
        if in_fence {
            if fence {
                break;
            }
            if !line.trim().is_empty() && !line.trim_start().starts_with('#') {
                block.push(line);
            }
            continue;
        }
        if other_fence || (fence && seen.is_none()) {
            other_fence ^= fence;
            continue;
        }
        let depth = if is_md_heading(line) { Some(line.len() - line.trim_start_matches('#').len()) } else { line.starts_with("**").then_some(usize::MAX) };
        if depth.is_some() && line.contains("Verify") {
            seen = depth;
        } else if depth.is_some() && depth <= seen {
            // The next section: its blocks are not the verify.
            seen = None;
        } else if fence {
            in_fence = true;
        }
    }
    if !block.is_empty() {
        return Some(block.join("\n"));
    }
    line_cmd(text, "verify")
}

fn prose_verify(text: &str) -> Option<String> {
    let mut fenced = false;
    for line in text.lines() {
        if line.starts_with("```") {
            fenced = !fenced;
        } else if fenced && ["nix develop", "npm test", "pnpm test"].iter().any(|p| line.contains(p)) {
            return Some(line.trim().to_string());
        }
    }
    text.lines().find_map(inline_verify)
}

/// `^#+ ` (the awk heading test).
fn is_md_heading(line: &str) -> bool {
    let rest = line.trim_start_matches('#');
    rest.len() < line.len() && rest.starts_with(' ')
}

/// First `` `nix develop…` ``, `` `npm test` `` or `` `pnpm test` `` of a line, without ticks.
fn inline_verify(line: &str) -> Option<String> {
    line.match_indices('`').find_map(|(i, _)| {
        let rest = &line[i + 1..];
        let end = rest.find('`')?;
        let body = &rest[..end];
        (body.starts_with("nix develop") || body == "npm test" || body == "pnpm test")
            .then(|| body.to_string())
    })
}

/// `_orch_verify_toml_cmd`: `slice|pr|gate` (or `verify-` prefixed) `= "command"`, one per line.
fn toml_cmd(text: &str, level: Level) -> Option<String> {
    text.lines().find_map(|line| {
        let (key, val) = line.split_once('=')?;
        let key = key.trim().to_ascii_lowercase();
        let want = level.as_str();
        if key != want && key.strip_prefix("verify-") != Some(want) || line.trim_start().starts_with('#') {
            return None;
        }
        let mut val = val.trim();
        for q in ['"', '\''] {
            if val.len() >= 2 && val.starts_with(q) && val.ends_with(q) {
                val = &val[1..val.len() - 1];
                break;
            }
        }
        Some(val.to_string()).filter(|v| !v.is_empty())
    })
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// `_orch_verify_explicit`: the `verify-<level>:` line of AGENTS.md, else `.cda/verify.toml`.
/// Never the legacy `verify:`.
fn explicit(file: Reader, level: Level) -> Option<Resolved> {
    let key = format!("verify-{}", level.as_str());
    if let Some(c) = file("AGENTS.md").and_then(|t| line_cmd(&t, &key)) {
        return Some(resolved(c, format!("AGENTS.md:{key}")));
    }
    file(".cda/verify.toml")
        .and_then(|t| toml_cmd(&t, level))
        .map(|c| resolved(c, format!(".cda/verify.toml:{}", level.as_str())))
}

/// The text of a repo file by relative path, from a checkout or from a commit.
pub type Reader<'a> = &'a dyn Fn(&str) -> Option<String>;

/// `orch_verify_level_declared`: the level is declared, not merely inherited from `verify:`.
pub fn level_declared(dir: &Path, level: Level) -> bool {
    explicit(&|f| read(&dir.join(f)), level).is_some()
}

/// The repo states a command that `level` runs: that level, or the `verify:` it falls back to.
/// Guesses from prose and heuristics do not count.
pub fn command_declared(file: Reader, level: Level) -> bool {
    explicit(file, level).is_some() || file("AGENTS.md").as_deref().and_then(declared_agents_verify).is_some()
}

/// `_orch_verify_is_allowed`:the commands a pr-fix run on an untrusted tree may execute.
pub fn is_allowed(cmd: &str) -> bool {
    // A trailing shell comment of a one-line command (as written in AGENTS.md) runs nothing
    // (#1091). Every allowed command is quote-free, so ` #` before a match always starts one.
    let cmd = match cmd.find(" #").or_else(|| cmd.find("\t#")) {
        Some(i) if !cmd.contains('\n') => cmd[..i].trim_end(),
        _ => cmd,
    };
    matches!(
        cmd,
        "true"
            | "npm test"
            | "pnpm test"
            | "make test"
            | "cargo test"
            | "nix develop -c npm test"
            | "nix develop -c pnpm test"
            | "nix develop -c make test"
            | "nix develop -c cargo test"
            | "nix develop -c bash scripts/verify.sh"
            | "bash scripts/verify.sh"
            | "bash scripts/check.sh"
    )
}

fn marker_rest(trimmed: &str) -> Option<&str> {
    if trimmed == "heavy" {
        return Some("");
    }
    if let Some(r) = trimmed.strip_prefix("heavy:") {
        return Some(r.trim_start());
    }
    let r = trimmed.strip_prefix("heavy")?;
    r.starts_with(char::is_whitespace).then(|| r.trim_start())
}

/// `orch_step_is_heavy`: the gate always, else any line led by the `heavy` marker.
pub fn is_heavy(level: Level, cmd: &str) -> bool {
    level == Level::Gate || cmd.lines().any(|l| marker_rest(l.trim_start()).is_some())
}

/// `orch_heavy_strip`: drop the marker (and empty lines) so no command is named `heavy`.
pub fn heavy_strip(cmd: &str) -> String {
    cmd.lines()
        .filter_map(|l| {
            let kept = marker_rest(l.trim_start()).unwrap_or(l);
            (!kept.is_empty()).then_some(kept)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `orch_resolve_verify`: `ORCH_VERIFY` > AGENTS.md levels > `.cda/verify.toml` > AGENTS.md
/// `verify` > heuristics > fail closed (ADR-006: `Err`, unless `allow_no_verify`).
pub fn resolve(dir: &Path, level: Level, env: &VerifyEnv) -> Result<Resolved, String> {
    resolve_with(&|f| read(&dir.join(f)), &|f| dir.join(f).exists(), level, env, true)
}

/// [`resolve`] over any tree. `prose` false never reads a command out of running text.
pub fn resolve_with(file: Reader, has: &dyn Fn(&str) -> bool, level: Level, env: &VerifyEnv, prose: bool) -> Result<Resolved, String> {
    if let Some(c) = &env.orch_verify {
        return Ok(resolved(c.clone(), "env:ORCH_VERIFY"));
    }
    let agents = file("AGENTS.md");
    let legacy = || agents.as_deref().and_then(if prose { extract_agents_verify } else { declared_agents_verify });
    if let Some(found) = explicit(file, level) {
        if env.untrusted && !is_allowed(&found.cmd) {
            // A free-form level must not hide an allowlisted legacy command; the `heavy`
            // marker is kept on the line (#637) when the stripped command is allowed.
            let stripped = heavy_strip(&found.cmd);
            if !stripped.is_empty() && stripped != found.cmd && is_allowed(&stripped) {
                return Ok(found);
            }
            if let Some(l) = legacy().filter(|l| *l != found.cmd && is_allowed(l)) {
                return Ok(resolved(l, "AGENTS.md:verify"));
            }
        }
        return Ok(found);
    }
    if let Some(c) = legacy().filter(|c| !c.is_empty()) {
        return Ok(resolved(c, "AGENTS.md:verify"));
    }
    let nix = has("flake.nix") || has(".envrc");
    let heuristic = if nix && has("package.json") {
        Some("nix develop -c npm test")
    } else if nix && has("Makefile") {
        Some("nix develop -c make test")
    } else if has("pnpm-lock.yaml") {
        Some("pnpm test")
    } else if has("package.json") {
        Some("npm test")
    } else if has("Makefile") {
        Some("make test")
    } else if has("Cargo.toml") {
        Some("cargo test")
    } else {
        None
    };
    if let Some(c) = heuristic {
        return Ok(resolved(c, "heuristic"));
    }
    if env.allow_no_verify {
        eprintln!("orch_resolve_verify: no verify command; allow-no-verify set, using true");
        return Ok(resolved("true", "allow-no-verify"));
    }
    Err("orch_resolve_verify: no verify command found (add 'orch: allow-no-verify' to the issue body, or set ORCH_VERIFY)".into())
}

/// `orch_print_verify`: one `verify[<role>]: <cmd>` line per role; `(none)` when unresolved.
pub fn print_lines(dir: &Path, env: &VerifyEnv) -> Vec<String> {
    [("worker", Level::Slice), ("pr", Level::Pr), ("gate", Level::Gate)]
        .iter()
        .map(|(role, level)| match resolve(dir, *level, env) {
            Ok(r) => format!("verify[{role}]: {}", r.cmd.replace('\n', "; ")),
            Err(_) => format!("verify[{role}]: (none)"),
        })
        .collect()
}

/// `_orch_verify_step_class`: a named `ci-local` step; anything that is not a lab or compose
/// step is a test, so product.
fn step_class(name: &str) -> &'static str {
    let n = name.to_lowercase().replace(['_', '-'], " ");
    match n.split_whitespace().collect::<Vec<_>>().join(" ").as_str() {
        "lab up" => "lab-up",
        "lab down" => "lab-down",
        "compose" | "docker compose" | "podman compose" => "compose",
        _ => "product",
    }
}

/// `_orch_verify_cmd_class`: the command is the failing step only when it is that one step.
fn cmd_class(cmd: &str) -> &'static str {
    if cmd.contains('\n') || cmd.contains("&&") || cmd.contains(';') {
        return "product";
    }
    let mut c = cmd.trim_start();
    if c.starts_with("bash ") || c.starts_with("sh ") {
        c = c.split_once(' ').map_or(c, |(_, r)| r);
    }
    let is_script = |p: &str| {
        c == p || c.starts_with(&format!("{p} ")) || c.ends_with(&format!("/{p}")) || c.contains(&format!("/{p} "))
    };
    if is_script("lab/up.sh") {
        "lab-up"
    } else if is_script("lab/down.sh") {
        "lab-down"
    } else if ["podman compose", "docker compose", "podman-compose", "docker-compose"].iter().any(|p| c.starts_with(p)) {
        "compose"
    } else {
        "product"
    }
}

/// Name of `step "<name>" failed` on a line (the last one on it).
fn failed_step(line: &str) -> Option<&str> {
    line.rmatch_indices("step \"").find_map(|(i, _)| {
        let rest = &line[i + 6..];
        let end = rest.find('"')?;
        (end > 0 && rest[end + 1..].starts_with(" failed")).then(|| &rest[..end])
    })
}

/// Name of a ci-local summary line `FAIL  <name> (<n>s)`, not a test runner's `FAIL path`.
fn summary_step(line: &str) -> Option<&str> {
    let body = line.strip_prefix("FAIL  ")?.strip_suffix("s)")?;
    let (name, secs) = body.rsplit_once(" (")?;
    (!name.is_empty() && !secs.is_empty() && secs.bytes().all(|b| b.is_ascii_digit())).then_some(name)
}

fn compose_exec_line(line: &str) -> bool {
    line.find("executing ")
        .and_then(|i| line[i..].find("compose").map(|j| &line[i + j + 7..]))
        .is_some_and(|r| r.contains("exit status"))
}

/// `orch_verify_failure_class`: `lab-up`, `lab-down`, `compose`, `containers`, `daemon` or
/// `product`, from the failed command and its log text. A named product step stays product
/// even when the log mentions a runtime; empty or unknown text is product.
pub fn failure_class(cmd: &str, log: &str) -> &'static str {
    if log.is_empty() {
        return "product";
    }
    let lines = || log.lines();
    if let Some(name) = lines().filter_map(failed_step).last() {
        return step_class(name);
    }
    if let Some(name) = lines().filter_map(summary_step).last() {
        return step_class(name);
    }
    let any = |pats: &[&str]| lines().any(|l| pats.iter().any(|p| l.contains(p)));
    let fail_path = |l: &str| l.strip_prefix("FAIL ").is_some_and(|r| !r.starts_with(' ') && !r.is_empty());
    if any(&["test result: FAILED", "assertion failed", "AssertionError", "panicked at"]) || lines().any(fail_path) {
        return "product";
    }
    if any(&[
        "Cannot connect to the Docker daemon",
        "Is the docker daemon running",
        "cannot connect to Podman",
        "cannot connect to the Podman socket",
        "failed to connect to the docker daemon",
    ]) {
        return "daemon";
    }
    if any(&["No such container", "no such container", "no container with name or ID"]) {
        return "containers";
    }
    if any(&["failed to start containers:", "error while interpolating services"]) || lines().any(compose_exec_line) {
        return "compose";
    }
    cmd_class(cmd)
}

/// `verify.end.class` (ADR-031 §4): every host-lab class of the bash table is `hostlab`.
pub fn event_class(rc: i32, failure: &str) -> &'static str {
    match (rc, failure) {
        (0, _) => "ok",
        (_, "product") => "product",
        _ => "hostlab",
    }
}

/// Last [`RETRY_TAIL_LINES`] lines of `text`, as `tail -n 40`.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    lines[lines.len().saturating_sub(RETRY_TAIL_LINES)..].concat()
}

/// `orch_verify_retry_prompt` / `orch_verifier_retry_prompt`: `<prompt>` plus the tail of a
/// failed log, written to `<wt>/.orch/worker-prompt-retry.md`; returns that path.
pub fn write_retry_prompt(prompt: &Path, wt: &Path, log: &Path, verifier: bool) -> std::io::Result<std::path::PathBuf> {
    let (title, tail_src) = if verifier {
        ("Previous verifier findings (grounding failed)", wt.join(".orch/verifier-fail"))
    } else {
        ("Previous verify output (failed)", log.to_path_buf())
    };
    let tail_text = tail(&std::fs::read_to_string(tail_src).unwrap_or_default());
    let dest = wt.join(".orch/worker-prompt-retry.md");
    crate::orch_dir::create(&wt.join(".orch"))?;
    let body = format!("{}\n\n## {title}\n\n```\n{tail_text}```\n", std::fs::read_to_string(prompt)?);
    std::fs::write(&dest, body)?;
    Ok(dest)
}

/// Outcome of [`run`].
#[derive(Debug, PartialEq, Eq)]
pub struct Ran {
    pub rc: i32,
    pub class: &'static str,
    /// The [`Limit`] was reached and the command was killed; `rc` says nothing then.
    pub timed_out: bool,
}

/// Bounds of one run: the command gets its own process group, killed after `time` or when
/// `stop` answers true.
pub struct Limit<'a> {
    pub time: Duration,
    pub stop: &'a dyn Fn() -> bool,
}

/// `orch_run_verify` + the `verify.*` events. The command runs under
/// `bash -euo pipefail -c` in `dir` (a multi-line block stops at its first failure); its
/// output goes to `out` and to `log`. `Err`: refused (no command, empty heavy marker,
/// untrusted and not allowlisted) or not runnable; nothing ran and no event is written.
/// The event appends are fail-open.
pub fn run(dir: &Path, level: Level, env: &VerifyEnv, log: &Path) -> Result<Ran, String> {
    run_with(dir, level, env, log, true)
}

/// [`run`] with the output of the command going to `log` only (`echo` false), for a caller
/// whose own stdout is a contract.
pub fn run_with(dir: &Path, level: Level, env: &VerifyEnv, log: &Path, echo: bool) -> Result<Ran, String> {
    let found = resolve(dir, level, env)?;
    run_resolved(dir, level, found, env, log, echo, None)
}

/// [`run_with`] for a command already resolved, possibly from another tree than `dir`.
pub fn run_resolved(dir: &Path, level: Level, found: Resolved, env: &VerifyEnv, log: &Path, echo: bool, limit: Option<&Limit>) -> Result<Ran, String> {
    let heavy = is_heavy(level, &found.cmd);
    let exec = if heavy { heavy_strip(&found.cmd) } else { found.cmd.clone() };
    if exec.is_empty() {
        return Err("orch_run_verify: heavy marker left no command".into());
    }
    if env.untrusted && !is_allowed(&exec) {
        return Err(format!(
            "orch_run_verify: refusing non-allowlisted verify (untrusted): {exec}\norch_run_verify: set ORCH_VERIFY to an allowlisted command if needed"
        ));
    }
    // The slot is taken before `verify.start`, so start..end times the run, not the queue.
    let _slot = if heavy {
        // The queue is not counted in the time limit, but it stops with the run.
        Some(crate::heavy::acquire_until(&|| limit.is_some_and(|l| (l.stop)())).map_err(|e| format!("orch_run_verify: heavy lock: {e}"))?)
    } else {
        None
    };
    let mut base = json!({"level": level.as_str(), "heavy": heavy, "cmd_ref": found.source});
    if found.cmd.len() <= MAX_INLINE_CMD {
        base["cmd"] = json!(found.cmd);
    }
    let event = |kind: &str, data: serde_json::Value| {
        let mut ev = NewEvent::new(kind, data);
        ev.run = std::env::var("ORCH_RUN_ID").ok().filter(|r| !r.is_empty());
        ev.repo = Some(dir.display().to_string());
        ev.client("cdamux-verify")
    };
    let start = emit(event("verify.start", base.clone()));
    let end = |data: serde_json::Value| {
        let mut ev = event("verify.end", data);
        ev.cause = start.as_ref().map(|s| s.id.clone());
        emit(ev);
    };
    match exec_logged(dir, &exec, log, echo, limit) {
        // Killed by us: the exit status says nothing about the code under test.
        Ok((rc, Some(killed))) => {
            let mut data = base;
            data["rc"] = json!(rc);
            data["class"] = json!("infra");
            data["detail"] = json!(killed.detail());
            data["log_ref"] = json!(log.display().to_string());
            end(data);
            Ok(Ran { rc, class: "infra", timed_out: killed == Killed::TimeLimit })
        }
        Ok((rc, None)) => {
            let failure = if rc == 0 {
                "product"
            } else {
                let text = std::fs::read(log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                failure_class(&exec, &text)
            };
            let class = event_class(rc, failure);
            let mut data = base;
            data["rc"] = json!(rc);
            data["class"] = json!(class);
            data["log_ref"] = json!(log.display().to_string());
            if class == "hostlab" {
                data["detail"] = json!(failure);
            }
            end(data);
            Ok(Ran { rc, class, timed_out: false })
        }
        Err(e) => {
            let mut data = base;
            data["class"] = json!("infra");
            data["detail"] = json!(e.to_string());
            end(data);
            Err(format!("orch_run_verify: cannot run verify: {e}"))
        }
    }
}

/// Why a bounded run killed its command before it exited.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Killed {
    TimeLimit,
    Stopped,
}

impl Killed {
    fn detail(self) -> &'static str {
        match self {
            Killed::TimeLimit => "time limit reached",
            Killed::Stopped => "stopped by a signal",
        }
    }
}

/// Kills the process group `pgid` if we die without doing it (SIGKILL): its stdin is a pipe
/// only we hold, and it runs in its own group, out of reach of a kill of ours.
#[cfg(unix)]
fn watchdog(pgid: u32) -> std::io::Result<std::process::Child> {
    let mut command = Command::new("bash");
    command.args(["-c", "read -r _ || kill -KILL -- \"-$1\"", "verify-watchdog", &pgid.to_string()]);
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}

/// Run `cmd` in `dir`, copying stdout and stderr to `log` and, with `echo`, to ours; the exit
/// code (`128 + signal` when killed) and, if `limit` ended it before it exited, why.
fn exec_logged(dir: &Path, cmd: &str, log: &Path, echo: bool, limit: Option<&Limit>) -> std::io::Result<(i32, Option<Killed>)> {
    if let Some(parent) = log.parent() {
        crate::orch_dir::create(parent)?;
    }
    let file = Arc::new(Mutex::new(std::fs::File::create(log)?));
    let mut command = Command::new("bash");
    command.args(["-euo", "pipefail", "-c", cmd]).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    if limit.is_some() {
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    let started = Instant::now();
    let mut child = command.spawn()?;
    #[cfg(unix)]
    let watchdog = limit.map(|_| watchdog(child.id()));
    fn pump(mut from: impl Read, mut to: impl Write, log: Arc<Mutex<std::fs::File>>) {
        let mut buf = [0u8; 8192];
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 {
                break;
            }
            let _ = to.write_all(&buf[..n]).and_then(|()| to.flush());
            if let Ok(mut f) = log.lock() {
                let _ = f.write_all(&buf[..n]);
            }
        }
    }
    let out = child.stdout.take().map(|s| {
        let log = Arc::clone(&file);
        std::thread::spawn(move || if echo { pump(s, std::io::stdout(), log) } else { pump(s, std::io::sink(), log) })
    });
    let err = child.stderr.take().map(|s| {
        let log = Arc::clone(&file);
        std::thread::spawn(move || if echo { pump(s, std::io::stderr(), log) } else { pump(s, std::io::sink(), log) })
    });
    let pumps: Vec<_> = [out, err].into_iter().flatten().collect();
    let mut killed = None;
    if let Some(limit) = limit {
        // A leftover process holding the pipes would block the joins below: once bash has
        // exited it gets a short grace, then the group is killed and bash's status stands.
        let mut exited: Option<Instant> = None;
        loop {
            if child.try_wait()?.is_some() {
                if pumps.iter().all(|t| t.is_finished()) {
                    break;
                }
                exited.get_or_insert_with(Instant::now);
            }
            let over = started.elapsed() >= limit.time;
            let stop = (limit.stop)();
            if over || stop || exited.is_some_and(|t| t.elapsed() >= LEFTOVER_GRACE) {
                if exited.is_none() {
                    killed = Some(if stop { Killed::Stopped } else { Killed::TimeLimit });
                }
                #[cfg(unix)]
                // SAFETY: a signal to the process group this function created.
                unsafe {
                    libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
                }
                let _ = child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let status = child.wait()?;
    // Killed before `wait`, which closes its stdin: it must not fire on a finished run.
    #[cfg(unix)]
    if let Some(Ok(mut w)) = watchdog {
        let _ = w.kill();
        let _ = w.wait();
    }
    // A process that left the group may still hold a pipe: a bounded run does not wait for it.
    let grace = Instant::now();
    while limit.is_some() && !pumps.iter().all(|t| t.is_finished()) && grace.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(20));
    }
    for t in pumps {
        if limit.is_none() || t.is_finished() {
            let _ = t.join();
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return Ok((128 + sig, killed));
        }
    }
    Ok((status.code().unwrap_or(1), killed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (name, body) in files {
            let p = d.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        d
    }

    fn cmd(d: &tempfile::TempDir, level: Level, env: &VerifyEnv) -> Result<String, String> {
        resolve(d.path(), level, env).map(|r| r.cmd)
    }

    const LEVELS: &str = "# Agents\n\n**Verify (run before every PR):**\n\n```bash\necho GATE_FENCE\n```\n\n\
- verify-slice: echo slice-cmd\nverify-pr: echo pr-cmd\nverify-gate: echo gate-cmd\nverify: echo legacy-line\n";

    #[test]
    fn each_level_reads_its_line_and_the_fence_does_not_win() {
        let d = repo(&[("AGENTS.md", LEVELS)]);
        let e = VerifyEnv::default();
        assert_eq!(cmd(&d, Level::from_role("worker"), &e).unwrap(), "echo slice-cmd");
        assert_eq!(cmd(&d, Level::from_role("pr-fix"), &e).unwrap(), "echo slice-cmd");
        assert_eq!(cmd(&d, Level::Pr, &e).unwrap(), "echo pr-cmd");
        assert_eq!(cmd(&d, Level::from_role("merge"), &e).unwrap(), "echo gate-cmd");
        let over = VerifyEnv { orch_verify: Some("echo override".into()), ..e };
        assert_eq!(cmd(&d, Level::Gate, &over).unwrap(), "echo override");
    }

    #[test]
    fn a_missing_level_falls_back_to_legacy_and_never_borrows_another() {
        let d = repo(&[("AGENTS.md", "## Verify\n```bash\necho FENCE\n```\nverify-slice: echo only-slice\nverify: echo legacy-line\n")]);
        let e = VerifyEnv::default();
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "echo only-slice");
        assert_eq!(cmd(&d, Level::Gate, &e).unwrap(), "echo FENCE");
        let d = repo(&[("AGENTS.md", "verify-gate: echo gate-only\nverify: echo legacy-line\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "echo legacy-line");
        assert_eq!(cmd(&d, Level::Gate, &e).unwrap(), "echo gate-only");
        let d = repo(&[("AGENTS.md", "verify-slice: echo s\nverify-gate: echo g\n")]);
        assert!(cmd(&d, Level::Pr, &e).is_err(), "undeclared pr borrows neither slice nor gate");
        assert!(level_declared(d.path(), Level::Slice) && !level_declared(d.path(), Level::Pr));
    }

    #[test]
    fn toml_fills_what_agents_omits_and_agents_wins() {
        let toml = "# comment\nslice = \"echo toml-slice\"\npr = 'echo toml-pr'\nverify-gate = \"echo toml-gate\"\n";
        let d = repo(&[(".cda/verify.toml", toml)]);
        let e = VerifyEnv::default();
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "echo toml-slice");
        assert_eq!(cmd(&d, Level::Pr, &e).unwrap(), "echo toml-pr");
        assert_eq!(cmd(&d, Level::Gate, &e).unwrap(), "echo toml-gate");
        let d = repo(&[(".cda/verify.toml", toml), ("AGENTS.md", "verify-slice: echo agents-slice\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "echo agents-slice");
        assert_eq!(cmd(&d, Level::Pr, &e).unwrap(), "echo toml-pr");
    }

    #[test]
    fn legacy_resolution_order_step_by_step() {
        let e = VerifyEnv::default();
        // 0: a fenced Verify block beats a trailing verify: line and keeps every line, comments dropped.
        let d = repo(&[("AGENTS.md", "# Guide\n\n**Verify (run before every PR):**\n\n```bash\n# note\nbash tests/a.sh\n\nbash tests/b.sh\n```\n\nverify: echo shadow-line\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "bash tests/a.sh\nbash tests/b.sh");
        let d = repo(&[("AGENTS.md", "## Verify\n```bash\nfor t in tests/*.sh; do bash \"$t\"; done\n```\nverify: echo shadow-line\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "for t in tests/*.sh; do bash \"$t\"; done");
        // 1: a verify: line, bullet and backticks tolerated.
        let d = repo(&[("AGENTS.md", "- Verify: `echo only-line`  \n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "echo only-line");
        // 2: a fenced line naming a known runner, outside any Verify heading.
        let d = repo(&[("AGENTS.md", "```sh\nls\n  pnpm test -r  \n```\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "pnpm test -r");
        // 3: inline.
        let d = repo(&[("AGENTS.md", "Run `nix develop -c make check` or `npm test`.\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "nix develop -c make check");
        // 4: heuristics, in order.
        for (files, want) in [
            (vec![("flake.nix", ""), ("package.json", "")], "nix develop -c npm test"),
            (vec![("flake.nix", ""), ("Makefile", "")], "nix develop -c make test"),
            (vec![("pnpm-lock.yaml", ""), ("package.json", "")], "pnpm test"),
            (vec![("package.json", ""), ("Makefile", "")], "npm test"),
            (vec![("Makefile", ""), ("Cargo.toml", "")], "make test"),
            (vec![("Cargo.toml", "")], "cargo test"),
        ] {
            assert_eq!(cmd(&repo(&files), Level::Slice, &e).unwrap(), want);
        }
        // 5: fail closed; allow-no-verify keeps `true`; ORCH_VERIFY wins over everything.
        let empty = repo(&[]);
        let err = cmd(&empty, Level::Slice, &e).unwrap_err();
        assert!(err.contains("orch: allow-no-verify"), "{err}");
        let allow = VerifyEnv { allow_no_verify: true, ..VerifyEnv::default() };
        assert_eq!(cmd(&empty, Level::Slice, &allow).unwrap(), "true");
        let over = VerifyEnv { orch_verify: Some("make check".into()), ..VerifyEnv::default() };
        assert_eq!(resolve(empty.path(), Level::Gate, &over).unwrap(), resolved("make check", "env:ORCH_VERIFY"));
        // An AGENTS.md without any verify command falls through to the heuristics.
        let d = repo(&[("AGENTS.md", "# nothing\n"), ("Cargo.toml", "")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "cargo test");
    }

    #[test]
    fn a_verify_section_ends_at_the_next_heading() {
        let e = VerifyEnv::default();
        let d = repo(&[("AGENTS.md", "## Verify\nverify: echo line\n## Release\n```bash\necho publish\n```\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "echo line");
        let d = repo(&[("AGENTS.md", "## Verify\n### Steps\n```bash\necho sub\n```\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "echo sub");
        let d = repo(&[("AGENTS.md", "**Verify**\nverify: echo line\n**Release**\n```bash\necho publish\n```\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "echo line");
        let d = repo(&[("AGENTS.md", "```bash\n# Verify the install\n```\nsome prose\n```\necho other\n```\nverify: echo line\n")]);
        assert_eq!(cmd(&d, Level::Slice, &e).unwrap(), "echo line");
    }

    #[test]
    fn untrusted_free_form_level_falls_through_to_an_allowlisted_legacy_command() {
        let untrusted = VerifyEnv { untrusted: true, ..VerifyEnv::default() };
        let d = repo(&[("AGENTS.md", "verify-slice: bash scripts/check.sh\nverify: bash scripts/verify.sh\n")]);
        assert_eq!(cmd(&d, Level::Slice, &untrusted).unwrap(), "bash scripts/check.sh");
        let d = repo(&[("AGENTS.md", "verify-slice: printf 'pwned\\n' >> pwned.log\nverify: bash scripts/verify.sh\n")]);
        assert_eq!(cmd(&d, Level::Slice, &untrusted).unwrap(), "bash scripts/verify.sh");
        assert_eq!(cmd(&d, Level::Slice, &VerifyEnv::default()).unwrap(), "printf 'pwned\\n' >> pwned.log");
        // Neither is allowed: the free-form level is returned and the run refuses it.
        let d = repo(&[("AGENTS.md", "verify-slice: echo a\nverify: echo b\n")]);
        assert_eq!(cmd(&d, Level::Slice, &untrusted).unwrap(), "echo a");
        // `heavy` is a marker: the original line is kept when the stripped command is allowed (#637).
        let d = repo(&[("AGENTS.md", "verify-gate: heavy bash scripts/verify.sh\nverify: echo b\n")]);
        assert_eq!(cmd(&d, Level::Gate, &untrusted).unwrap(), "heavy bash scripts/verify.sh");
    }

    /// #381 (bash): comment lines in the AGENTS.md verify block made the untrusted pr-fix
    /// verify refuse the whole block. The comments are dropped before the allowlist check.
    #[test]
    fn untrusted_verify_block_with_comment_lines_resolves() {
        let untrusted = VerifyEnv { untrusted: true, ..VerifyEnv::default() };
        let block = "# Agents\n\n## Verify\n\n```bash\n# slice checks first\nbash scripts/verify.sh\n  # trailing note\n```\n";
        let d = repo(&[("AGENTS.md", block)]);
        for level in [Level::Slice, Level::Pr] {
            let r = resolve(d.path(), level, &untrusted).unwrap();
            assert_eq!((r.cmd.as_str(), r.source.as_str()), ("bash scripts/verify.sh", "AGENTS.md:verify"));
        }
        // A real command next to a comment is still refused when it is not allowlisted.
        let d = repo(&[("AGENTS.md", "## Verify\n\n```bash\n# note\necho a\n```\n")]);
        let r = resolve(d.path(), Level::Slice, &untrusted).unwrap();
        assert!(!is_allowed(&r.cmd), "{}", r.cmd);
    }

    #[test]
    fn heavy_marker_forms() {
        assert!(is_heavy(Level::Gate, "echo"));
        assert!(!is_heavy(Level::Slice, "echo heavy"));
        for c in ["heavy", "heavy cargo test", "x\nheavy: cargo test", "  heavy\tmake"] {
            assert!(is_heavy(Level::Slice, c), "{c}");
        }
        assert!(!is_heavy(Level::Slice, "heavyweight"));
        assert_eq!(heavy_strip("heavy\nheavy: cargo test\nheavy  make\nplain  "), "cargo test\nmake\nplain  ");
        assert_eq!(heavy_strip("heavy"), "");
    }

    #[test]
    fn allowlist_is_exact() {
        for ok in ["true", "cargo test", "bash scripts/check.sh", "nix develop -c bash scripts/verify.sh"] {
            assert!(is_allowed(ok), "{ok}");
        }
        for no in ["cargo test --all", "bash scripts/verify.sh; id", "heavy cargo test", ""] {
            assert!(!is_allowed(no), "{no}");
        }
        // #1091: a trailing comment is fine; a second line or a glued `#` is not.
        assert!(is_allowed("bash scripts/verify.sh   # full run") && is_allowed("cargo test\t# x"));
        for no in ["cargo test # x\nid", "cargo test#x", "cargo test --all # x", "# cargo test"] {
            assert!(!is_allowed(no), "{no}");
        }
    }

    #[test]
    fn print_lines_name_every_role() {
        let d = repo(&[("AGENTS.md", "verify-slice: echo s\nverify-gate: echo g1\necho x\n")]);
        let lines = print_lines(d.path(), &VerifyEnv::default());
        assert_eq!(lines, ["verify[worker]: echo s", "verify[pr]: (none)", "verify[gate]: echo g1"]);
        let d = repo(&[("AGENTS.md", "## Verify\n```\na\nb\n```\n")]);
        assert_eq!(print_lines(d.path(), &VerifyEnv::default())[0], "verify[worker]: a; b");
    }

    #[test]
    fn failure_class_table() {
        let c = |cmd: &str, log: &str| failure_class(cmd, log);
        let ci = "bash scripts/ci-local.sh --e2e";
        let lab_up = "check: ok\n\n==> lab up: lab_up\nError: cannot connect to Podman socket\nci-local: step \"lab up\" failed\n\n== ci-local summary (abc, 4s) ==\npass  fmt (1s)\nFAIL  lab up (2s)\nresult: FAIL\n";
        assert_eq!(c(ci, lab_up), "lab-up");
        assert_eq!(c(ci, "== ci-local summary (abc, 4s) ==\npass  lab e2e (3s)\nFAIL  lab down (1s)\nresult: FAIL\n"), "lab-down");
        assert_eq!(c("bash scripts/ci-local.sh", "ci-local: step \"compose\" failed\n"), "compose");
        assert_eq!(c("docker info", "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?\n"), "daemon");
        assert_eq!(c("podman info", "Error: cannot connect to Podman socket at unix:///run/podman/podman.sock\n"), "daemon");
        assert_eq!(c("docker start x", "Error: No such container: neomind-lab-vps\n"), "containers");
        assert_eq!(c("bash scripts/ci-local.sh", "Error: executing /usr/bin/podman-compose up: exit status 125\n"), "compose");
        let product = "check: ok\ntest result: FAILED\nassertion failed: container web was mentioned in passing\ndocker socket path looked wrong\nNo such container showed up in the fixture text\n";
        assert_eq!(c(ci, product), "product");
        let nextest = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock\nci-local: step \"nextest\" failed\nFAIL  nextest (8s)\n";
        assert_eq!(c("bash scripts/ci-local.sh", nextest), "product");
        assert_eq!(c("docker compose up -d", ""), "product", "empty log");
        assert_eq!(c("docker compose up -d", "network failed\n"), "compose", "the command is the failing step");
        assert_eq!(c(ci, "network failed\n"), "product", "unknown ci-local text");
        assert_eq!(c("lab/up.sh", "boom\n"), "lab-up");
        assert_eq!(c("bash ./x/lab/down.sh --now", "boom\n"), "lab-down");
        assert_eq!(c("lab/up.sh && cargo test", "boom\n"), "product", "a suite is product");
        assert_eq!(c("x", "FAIL tests/a.rs\ndocker socket\nCannot connect to the Docker daemon\n"), "product", "test runner FAIL line");
    }

    #[test]
    fn event_class_maps_every_host_lab_class_to_hostlab() {
        assert_eq!(event_class(0, "daemon"), "ok");
        assert_eq!(event_class(1, "product"), "product");
        for f in ["lab-up", "lab-down", "compose", "containers", "daemon"] {
            assert_eq!(event_class(2, f), "hostlab", "{f}");
        }
    }

    #[test]
    fn retry_prompts_carry_the_tail_of_the_log() {
        let d = repo(&[("prompt.md", "fix it"), ("verify.log", &(1..=50).map(|n| format!("l{n}\n")).collect::<String>()), (".orch/verifier-fail", "no work\n")]);
        let p = d.path().join("prompt.md");
        let dest = write_retry_prompt(&p, d.path(), &d.path().join("verify.log"), false).unwrap();
        let body = std::fs::read_to_string(&dest).unwrap();
        assert!(body.starts_with("fix it\n\n## Previous verify output (failed)\n\n```\nl11\n"), "{body}");
        assert!(body.ends_with("l50\n```\n") && !body.contains("l10\n"));
        write_retry_prompt(&p, d.path(), &d.path().join("none.log"), true).unwrap();
        let body = std::fs::read_to_string(&dest).unwrap();
        assert!(body.contains("## Previous verifier findings (grounding failed)\n\n```\nno work\n```\n"), "{body}");
    }
}

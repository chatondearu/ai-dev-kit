//! Antigravity worker hook (ADR-019 amendment 2026-12-08 (e)): the `PreToolUse` hook of a
//! cdamux `agy` worker, rendered into the worker's own ~/.gemini/config/hooks.json
//! (read-only in the cdamux OS sandbox) as
//! `cda-hook agy-hook <web 0|1> <guard argv: cda-hook codex-guard …>`.
//! It answers on stdout with `{"decision": "allow" | "deny", "reason"}`
//! (antigravity.google/docs/hooks.md); every path that is not a clear allow is a deny.
//! - run_command: the command goes through the worker guard (the Claude allowlist + push
//!   guard); a guard that fails or times out denies;
//! - web tools: only with --web; file tools: allowed (the sandbox confines them), but a
//!   write under a Fluffmind mapped folder is denied (ADR-019 amendment 2026-12-16, K3);
//! - anything else (MCP, terminal input, browser, unknown): denied.
//!
//! UNVERIFIED against a live agy (docs of 2026-12-08): the args field names of
//! run_command, the web fetch tool name, and what agy does when this hook crashes
//! (fail-open assumed: settings.json repeats the allowlist as `command(…)` rules).

use crate::js;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const FILE_TOOLS: [&str; 15] = [
    "read_file", "write_file", "edit_file", "view_file", "view_file_outline", "view_code_item", "list_dir",
    "grep_search", "find_by_name", "codebase_search", "write_to_file", "replace_file_content",
    "multi_replace_file_content", "command_status", "invoke_subagent",
];
/// The file tools that write, and the arg names their target path may come under.
const WRITE_TOOLS: [&str; 5] = ["write_file", "edit_file", "write_to_file", "replace_file_content", "multi_replace_file_content"];
const PATH_ARGS: [&str; 8] = ["TargetFile", "targetFile", "AbsolutePath", "absolutePath", "file_path", "filePath", "path", "Path"];
const WEB_TOOLS: [&str; 4] = ["search_web", "read_url", "read_url_content", "view_content_chunk"];
const GUARD_TIMEOUT: Duration = Duration::from_secs(25);

/// Run the worker guard on `input`; `None` only when it exits 0 in time.
fn guard_verdict(argv: &[String], input: &str) -> Option<String> {
    let failed = |e: String| Some(format!("worker guard failed: {e}"));
    let spawned = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => return failed(e.to_string()),
    };
    // Threads: a guard that never reads or floods a pipe must not block the deadline.
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.to_string();
        std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    }
    let drain = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = pipe.read_to_end(&mut out);
            String::from_utf8_lossy(&out).into_owned()
        })
    };
    let stdout = child.stdout.take().map(|p| drain(Box::new(p)));
    let stderr = child.stderr.take().map(|p| drain(Box::new(p)));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < GUARD_TIMEOUT => std::thread::sleep(Duration::from_millis(5)),
            waited => {
                let _ = child.kill();
                let _ = child.wait();
                return failed(waited.err().map_or("timed out".into(), |e| e.to_string()));
            }
        }
    };
    if status.success() {
        return None;
    }
    let read = |t: Option<std::thread::JoinHandle<String>>| t.and_then(|t| t.join().ok()).unwrap_or_default();
    let said = Some(read(stderr)).filter(|s| !s.is_empty()).unwrap_or_else(|| read(stdout));
    let said = js::trim(&said);
    Some(if said.is_empty() { "worker guard failed".into() } else { said.to_string() })
}

/// Why the call `name(args)` from `cwd` may not run, or `None`.
fn reason(web: bool, guard: &[String], name: &str, args: &Value, cwd: &Value) -> Option<String> {
    if name == "run_command" {
        let command = js::or(js::or(&args["command"], &args["CommandLine"]), &args["commandLine"]);
        let Some(command) = command.as_str().filter(|c| !js::trim(c).is_empty()) else {
            return Some("no command in the run_command call".into());
        };
        let workdir = js::or(js::or(&args["cwd"], &args["Cwd"]), &args["workdir"]);
        let cwd = if js::truthy(cwd) { js::string(cwd) } else { js::current_dir() };
        let input = json!({ "tool_name": "Bash", "tool_input": { "command": command, "workdir": workdir }, "cwd": cwd });
        if guard.is_empty() {
            return Some("no worker guard".into());
        }
        return guard_verdict(guard, &input.to_string());
    }
    if WEB_TOOLS.contains(&name) {
        return (!web).then(|| format!("{name} needs --web"));
    }
    if WRITE_TOOLS.contains(&name) {
        // Fluffmind mapped folder (K3). Path field names UNVERIFIED: every known spelling is
        // checked; a call naming none is left to the sandbox.
        let cwd = if js::truthy(cwd) { js::string(cwd) } else { js::current_dir() };
        let mut paths = PATH_ARGS.iter().filter_map(|k| args[*k].as_str());
        if let Some(why) = paths.find_map(|p| crate::fluffmind::tool_reason("Write", &json!({ "file_path": p }), &cwd)) {
            return Some(why);
        }
    }
    if FILE_TOOLS.contains(&name) {
        return None;
    }
    let name = if name.is_empty() { "this tool" } else { name };
    Some(format!("{name} is not available to workers"))
}

/// The hook: always exit 0, the decision is on stdout.
pub fn run(args: &[String]) -> u8 {
    let web = args.first().is_some_and(|w| w == "1");
    let guard = args.get(1..).unwrap_or_default();
    let why = match js::parse(&js::read_stdin()) {
        Some(input) => {
            let call = &input["toolCall"];
            reason(web, guard, &js::string(&call["name"]), &call["args"], &input["cwd"])
        }
        None => Some("no hook payload".into()),
    };
    let decision = match why {
        Some(why) => json!({ "decision": "deny", "reason": format!("cdamux worker guard: {why}") }),
        None => json!({ "decision": "allow" }),
    };
    println!("{decision}");
    0
}

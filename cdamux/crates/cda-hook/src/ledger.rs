//! Shared writers of the cdamux session hooks (was `hooks/ledger.js`): the sub-agent ledger
//! (schema: cdamux/docs/subagents.md), the agent session id in the restore registry
//! (ADR-009), agent status / turn through `cdamux state append` (ADR-011, ADR-018), the inbox
//! hand-over and the production hook log. Local files only; every function is fail-open.

use crate::proc::{self, Ran};
use crate::{js, sha1};
use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const MAX_LINES: usize = 500;
const SHELLS: [&str; 10] = ["sh", "bash", "zsh", "fish", "dash", "ksh", "mksh", "tcsh", "csh", "nu"];
const MAX_HOPS: usize = 8;
const HOOK_LOG_MAX_BYTES: u64 = 256 * 1024;
/// Consecutive Stop blocks per turn: past it the stop goes through and the rest waits for
/// the wake line, so a peer sending faster than turns end cannot keep an agent running.
const MAX_STOP_BLOCKS: i64 = 3;
/// Inbox JSON handed over per hook call: well under Claude Code's hook output cap; the rest
/// stays unread for the next Stop / prompt.
const HANDOVER_MAX_BYTES: &str = "8000";
const DIGEST_MAX_IDS: usize = 5;

/// An environment variable as node reads it (`''` when unset).
pub fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_default()
}

/// `os.homedir()`: `HOME`, else the passwd entry (never a relative `""`).
#[allow(deprecated)]
pub fn home() -> String {
    std::env::home_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Write one line to stdout, ignoring a closed pipe (node never threw there; `println!`
/// would panic).
pub fn print_line(s: &str) {
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = out.write_all(format!("{s}\n").as_bytes());
    let _ = out.flush();
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The hook's parent: the CLI, or the `sh -c` running the hook (`process.ppid`).
pub fn ppid() -> i64 {
    i64::from(std::os::unix::process::parent_id())
}

/// `parseInt(s, 10)`: leading white space, a sign, then digits; `None` for NaN.
pub fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim_start_matches(js::is_space);
    let (neg, digits) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    let n: i64 = digits[..end].parse().ok()?;
    Some(if neg { -n } else { n })
}

/// `Number(v) || 0`.
pub fn number_or_zero(v: &Value) -> f64 {
    let n = match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => {
            let t = js::trim(s);
            if t.is_empty() {
                0.0
            } else {
                t.parse().unwrap_or(f64::NAN)
            }
        }
        _ => f64::NAN,
    };
    if n.is_nan() {
        0.0
    } else {
        n
    }
}

/// `p` with a leading `~/` expanded; `None` for a missing or empty value.
pub fn expand_home(p: &Value) -> Option<String> {
    let p = p.as_str().filter(|p| !p.is_empty())?;
    Some(match p.strip_prefix("~/") {
        Some(rest) => js::resolve(&home(), rest),
        None => p.to_string(),
    })
}

/// `path.basename(p)`.
pub fn basename(p: &str) -> &str {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

fn tmux_display(format: &str) -> Option<String> {
    let pane = env("TMUX_PANE");
    let mut args = vec!["display-message", "-p"];
    if !pane.is_empty() {
        // The pane the CLI runs in, not the active one.
        args.extend(["-t", pane.as_str()]);
    }
    args.push(format);
    proc::output("tmux", &args, 1000)
}

pub fn state_dir(sub: &str) -> PathBuf {
    let cdh = env("CDAMUX_HOME");
    let root = if !cdh.is_empty() {
        PathBuf::from(cdh)
    } else {
        let xdg = env("XDG_STATE_HOME");
        let state = if xdg.is_empty() { Path::new(&home()).join(".local/state") } else { PathBuf::from(xdg) };
        state.join("cdamux")
    };
    root.join(sub)
}

/// `{"k":v,…}` in the given key order (serde_json sorts keys); `Null` values are left out,
/// as node drops `undefined`.
fn ordered(fields: &[(&str, Value)]) -> String {
    let body: Vec<String> = fields
        .iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| format!("{}:{v}", Value::from(*k)))
        .collect();
    format!("{{{}}}", body.join(","))
}

/// Production hook log, same file and line shape as the Rust writer (cdamux-core
/// hooklog.rs, docs/events.md): {ts, src, agent, decision, ...extra}. Ids, kinds and counts
/// only, never message text. 0600, rotated to hooks.log.1 past HOOK_LOG_MAX_BYTES.
pub fn hook_log(agent: Option<&str>, decision: &str, extra: &[(&str, Value)]) {
    let dir = state_dir("logs");
    if std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).is_err() {
        return;
    }
    let file = dir.join("hooks.log");
    if std::fs::metadata(&file).is_ok_and(|m| m.len() >= HOOK_LOG_MAX_BYTES) {
        let _ = std::fs::rename(&file, dir.join("hooks.log.1"));
    }
    let agent = agent.map_or(Value::Null, Value::from);
    let mut line = format!("{{\"ts\":{},\"src\":\"hook\",\"agent\":{agent},\"decision\":{}", now(), Value::from(decision));
    for (k, v) in extra {
        line.push_str(&format!(",{}:{v}", Value::from(*k)));
    }
    line.push('}');
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(&file) {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

fn trim_ledger(file: &Path) {
    let Ok(raw) = std::fs::read(file) else { return };
    let text = String::from_utf8_lossy(&raw);
    let lines: Vec<&str> = text.split('\n').filter(|l| !l.is_empty()).collect();
    if lines.len() <= MAX_LINES {
        return;
    }
    // shortcut: two hooks trimming at the same instant can drop one line; fine for a status view.
    let tmp = PathBuf::from(format!("{}.{}.tmp", file.display(), std::process::id()));
    if std::fs::write(&tmp, lines[lines.len() - MAX_LINES..].join("\n") + "\n").is_ok() {
        let _ = std::fs::rename(&tmp, file);
    }
}

/// Append {ts, …fields} to the ledger of the tmux session this hook runs in. Not in tmux:
/// nothing to attach the sub-agent to, nothing written.
pub fn append(fields: &[(&str, Value)]) {
    if env("TMUX").is_empty() {
        return;
    }
    let Some(session) = tmux_display("#S").filter(|s| !s.is_empty()) else { return };
    let dir = state_dir("agents");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let file = dir.join(format!("{}.jsonl", session.replace('/', "_")));
    let mut all = vec![("ts", json!(now()))];
    all.extend(fields.iter().cloned());
    let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(&file) else { return };
    if f.write_all(format!("{}\n", ordered(&all)).as_bytes()).is_ok() {
        trim_ledger(&file);
    }
}

/// True when `pid` (the CLI itself, or the hook it spawned) belongs to the pane's top-level
/// agent: on the way up to the pane's pid, at most one process is not a shell (the CLI;
/// pane, login and `sh -c` hook shells are skipped). A nested CLI (`claude -p` or `cdamux run`
/// from a tool call) also passes the top CLI on the way, so it sees two. A ps error: false.
// shortcut: a non-shell launcher that stays alive (npm's node wrapper of opencode) also
// counts, so such an agent is skipped; add it here if one shows up.
fn is_pane_top_level(pane_pid: i64, mut pid: i64) -> bool {
    let mut others = 0;
    for _ in 0..MAX_HOPS {
        if pid <= 1 {
            break;
        }
        if pid == pane_pid {
            return true;
        }
        let Some(out) = proc::output("ps", &["-o", "ppid=,comm=", "-p", &pid.to_string()], 1000) else { return false };
        let Some((ppid, comm)) = out.split_once(js::is_space) else { return false };
        let Ok(ppid) = ppid.parse::<i64>() else { return false };
        let comm = js::trim(comm);
        let name = basename(comm);
        if !SHELLS.contains(&name.strip_prefix('-').unwrap_or(name)) {
            others += 1;
            if others > 1 {
                return false;
            }
        }
        pid = ppid;
    }
    false
}

/// Set agent_session_id (and updated_ts) in the restore record of the tmux session this
/// hook runs in. Only an existing record is updated (cdamux-spawned sessions); other keys are
/// kept. Only the pane's top-level CLI may set it (a nested CLI would point restore at a
/// worker): `from_pid` is the first process to check.
pub fn set_agent_session_id(id: &Value, from_pid: i64) {
    if env("TMUX").is_empty() || !js::truthy(id) {
        return;
    }
    let Some(out) = tmux_display("#{pane_pid} #S") else { return };
    let Some(sp) = out.find(' ').filter(|&sp| sp >= 1) else { return };
    let pane_pid = parse_int(&out[..sp]).unwrap_or(0);
    let session = &out[sp + 1..];
    if pane_pid <= 1 || session.is_empty() || !is_pane_top_level(pane_pid, from_pid) {
        return;
    }
    let file = state_dir("sessions").join(format!("{}.json", session.replace('/', "_")));
    let Some(Value::Object(mut rec)) = std::fs::read_to_string(&file).ok().and_then(|s| js::parse(&s)) else { return };
    let sid = js::string(id);
    if rec.get("agent_session_id").and_then(Value::as_str) == Some(sid.as_str()) {
        return;
    }
    rec.insert("agent_session_id".into(), Value::from(sid));
    rec.insert("updated_ts".into(), json!(now()));
    // Same tmp + rename as the Rust writer.
    let tmp = PathBuf::from(format!("{}.tmp.{}", file.display(), std::process::id()));
    let body = serde_json::to_string_pretty(&Value::Object(rec)).unwrap_or_default();
    if std::fs::write(&tmp, body).and_then(|()| std::fs::rename(&tmp, &file)).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// True when this hook belongs to the pane's top-level CLI, or runs outside tmux. A nested
/// CLI (`claude -p` from a tool call) inherits CDAMUX_AGENT_ID and TMUX: it must not take
/// the parent's inbox nor rewrite its status / turn. tmux or ps errors: false (no effect).
pub fn is_top_level_hook(from_pid: i64) -> bool {
    if env("TMUX").is_empty() {
        return true;
    }
    let pane_pid = tmux_display("#{pane_pid}").and_then(|s| parse_int(&s)).unwrap_or(0);
    pane_pid > 1 && is_pane_top_level(pane_pid, from_pid)
}

/// Agent id for status writes: env first, else tmux `@cdamux_id` of this pane. Rejects
/// empty / placeholder expansions (tmux prints the format literally when unset).
pub fn resolve_agent_id() -> Option<String> {
    let from_env = env("CDAMUX_AGENT_ID");
    let from_env = js::trim(&from_env);
    if !from_env.is_empty() {
        return Some(from_env.to_string());
    }
    if env("TMUX").is_empty() {
        return None;
    }
    let id = tmux_display("#{@cdamux_id}")?;
    (!id.is_empty() && id != "#{@cdamux_id}" && !id.contains('/')).then_some(id)
}

fn agent_record(id: &str) -> Option<Value> {
    js::parse(&std::fs::read_to_string(state_dir("agents").join(format!("{id}.json"))).ok()?)
}

/// A string field of the agent record, trimmed and lower-cased; `None` when empty or absent.
pub fn read_agent_field(id: Option<&str>, key: &str) -> Option<String> {
    let rec = agent_record(id?)?;
    let s = js::trim(rec[key].as_str()?).to_lowercase();
    (!s.is_empty()).then_some(s)
}

pub fn read_agent_status(id: Option<&str>) -> Option<String> {
    read_agent_field(id, "status")
}

/// The agent of this turn when its role has a reply in the feed and takes `say`: an
/// orchestrator, a worker or a plain agent (no role recorded).
fn turn_end_agent() -> Option<String> {
    let id = resolve_agent_id()?;
    agent_record(&id)?;
    let role = read_agent_field(Some(&id), "role");
    matches!(role.as_deref(), None | Some("orchestrator" | "worker" | "agent")).then_some(id)
}

/// Turn end: hand the hook payload to `cdamux events reply`, which records the last assistant
/// prose (`reply`, or `agent_reply` for a worker / agent), or an orchestrator's tool-only
/// line when there is none (docs/events.md). A 1 s
/// timeout must not leave the journal empty: retry once without the transcript (the slow
/// read). Never fails the turn.
pub fn record_reply(input: &Value) {
    let Some(id) = turn_end_agent() else { return };
    let call = |payload: &Value| proc::run("cdamux", &["events", "reply", &id], Some(&payload.to_string()), false, 1000);
    let payload = if input.is_null() { json!({}) } else { input.clone() };
    let exit = |r: &Ran| match r {
        Ran::Exit(code, _) => Some(code.map_or(Value::Null, Value::from)),
        Ran::TimedOut => Some(Value::Null),
        _ => None,
    };
    let first = call(&payload);
    if first.ok() {
        return;
    }
    if !matches!(first, Ran::TimedOut | Ran::Exit(None, _)) {
        hook_log(Some(&id), "reply_failed", &[("exit", exit(&first).unwrap_or(Value::Null))]);
        return;
    }
    let mut fast = payload;
    if let Some(m) = fast.as_object_mut() {
        m.remove("transcript_path");
    } else {
        fast = json!({});
    }
    let second = call(&fast);
    if second.ok() {
        hook_log(Some(&id), "reply_retried_without_transcript", &[]);
    } else {
        let timed_out = matches!(second, Ran::TimedOut | Ran::Exit(None, _));
        hook_log(Some(&id), "reply_failed", &[("exit", exit(&second).unwrap_or(Value::Null)), ("timeout", json!(timed_out))]);
    }
}

/// Turn end of a Claude agent: hand the transcript path to `cdamux events usage` (tokens of
/// the turn). Never fails the turn; a timed-out call is caught up by the next one.
pub fn record_usage(input: &Value) {
    let Some(id) = resolve_agent_id() else { return };
    if input["transcript_path"].as_str().is_none_or(str::is_empty) {
        return;
    }
    let ran = proc::run("cdamux", &["events", "usage", &id], Some(&input.to_string()), false, 1000);
    if !ran.ok() {
        hook_log(Some(&id), "usage_failed", &[]);
    }
}

/// Turn end: paste the next queued `cdamux say` prompt (docs/say.md). The queue file is
/// checked first so an empty queue costs no process.
pub fn drain_say() {
    let Some(id) = turn_end_agent() else { return };
    match std::fs::metadata(state_dir("say").join(format!("{id}.jsonl"))) {
        Ok(m) if m.len() > 0 => {}
        _ => return,
    }
    // The paste waits 300 ms between its tmux writes: leave room.
    let r = proc::run("cdamux", &["msg", "drain", &id], None, false, 3000);
    if !r.ok() && !matches!(r, Ran::Missing) {
        hook_log(Some(&id), "drain_failed", &[("timeout", json!(matches!(r, Ran::TimedOut)))]);
    }
}

/// A pending ask (`blocked`) must survive the asker's own turn-end hook.
fn sticky_ok(current: Option<&str>, next: &str) -> bool {
    match current {
        Some("done" | "error" | "blocked") => next == "working",
        _ => true,
    }
}

/// Fire-and-forget `cdamux state tick` (blocked-worker reminder, throttled in cdamux): hooks
/// are the only periodic signal while no Fleet is open. Never waits. An older binary without
/// `state tick` just exits 2.
fn kick_tick() {
    use std::os::unix::process::CommandExt;
    let _ = std::process::Command::new("cdamux")
        .args(["state", "tick"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn();
}

/// One `tool` line per worker tool call: name plus a hash of the input, never the input
/// itself. The stuck detector (cdamux `state tick`, ADR-023 guard 6b) counts identical
/// consecutive ones; the kick makes it run while a looping worker is the only one active.
/// Every client's pre/post-tool hook feeds it (docs/client-parity.md).
pub fn log_tool_call(tool: &Value, input: &Value) {
    let id = resolve_agent_id();
    if !js::truthy(tool) || read_agent_field(id.as_deref(), "role").as_deref() != Some("worker") {
        return;
    }
    let tool = js::string(tool);
    let sig = sha1::hex(format!("{tool}\0{input}").as_bytes());
    let name: String = tool.chars().take(64).collect();
    hook_log(id.as_deref(), "tool", &[("tool", json!(name)), ("sig", json!(&sig[..12]))]);
    kick_tick();
}

/// One `state append` with `status` (when stickiness allows it) and `turn` (`running` /
/// `ended` / `exited`, never sticky: msg wake reads it to know a pane is safe to type into,
/// ADR-018). `--sticky` re-checks stickiness under the record lock (it drops only `status`,
/// so `turn` still lands); an older binary without it exits 2 and gets the plain append.
/// 2.5 s budget (hooks get 5 s): a dropped `turn` write leaves a stale value. `turn_kind`:
/// another non-sticky key of the same write.
pub fn set_agent_state(status: Option<&str>, turn: Option<&str>, turn_kind: Option<&str>) {
    let Some(id) = resolve_agent_id() else { return };
    let mut patch = serde_json::Map::new();
    if let Some(s) = status.filter(|s| sticky_ok(read_agent_status(Some(&id)).as_deref(), s)) {
        patch.insert("status".into(), json!(s));
    }
    if let Some(t) = turn {
        patch.insert("turn".into(), json!(t));
    }
    if let Some(k) = turn_kind {
        patch.insert("turn_kind".into(), json!(k));
    }
    if patch.is_empty() {
        return;
    }
    kick_tick();
    let patch = Value::Object(patch).to_string();
    let args = ["state", "append", "agents", id.as_str(), patch.as_str()];
    let sticky = [&args[..], &["--sticky"]].concat();
    if matches!(proc::run("cdamux", &sticky, None, false, 2500), Ran::Exit(Some(2), _)) {
        proc::run("cdamux", &args, None, false, 2500);
    }
}

/// May this Stop block? `continued` (stop_hook_active): the stop follows a block, so count
/// it; a fresh stop resets. Counter: `inbox/<id>.stopblocks`. Fail-open to "may block".
pub fn take_stop_block(continued: bool) -> bool {
    let Some(id) = resolve_agent_id() else { return false };
    let file = state_dir("inbox").join(format!("{id}.stopblocks"));
    let n = if continued { std::fs::read_to_string(&file).ok().and_then(|s| parse_int(&s)).unwrap_or(0) } else { 0 };
    if n >= MAX_STOP_BLOCKS {
        return false;
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&file, (n + 1).to_string());
    true
}

fn read_cursor(file: &Path) -> u64 {
    let n = std::fs::read_to_string(file).ok().and_then(|s| parse_int(js::trim(&s))).unwrap_or(0);
    u64::try_from(n).unwrap_or(0)
}

/// JSON lines, the unparsable and falsy ones dropped.
fn parse_lines(text: &str) -> Vec<Value> {
    text.split('\n').filter(|l| !l.is_empty()).filter_map(js::parse).filter(js::truthy).collect()
}

/// Unread inbox lines after the ack cursor (direct read: hooks stay fast / fail-open).
pub fn read_unread_messages(id: Option<&str>) -> Vec<Value> {
    let Some(id) = id else { return Vec::new() };
    let dir = state_dir("inbox");
    let cursor = read_cursor(&dir.join(format!("{id}.cursor")));
    let Ok(mut f) = std::fs::File::open(dir.join(format!("{id}.jsonl"))) else { return Vec::new() };
    let len = f.metadata().map_or(0, |m| m.len());
    if cursor >= len || f.seek(SeekFrom::Start(cursor)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if f.take(len - cursor).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    parse_lines(&String::from_utf8_lossy(&buf))
}

/// Turn-end hand-over gate (ADR-018 amendment 2026-12-07): false while every unread line is a
/// `done` / `report` still inside its wake window (`cdamux msg due` > 0), so a turn end
/// starts no new turn for them. Any other kind is due at once (no process spawned). Fails
/// open to "due": an older binary, a timeout or junk output hands over as before.
pub fn inbox_due(id: Option<&str>, msgs: &[Value]) -> bool {
    if msgs.is_empty() || msgs.iter().any(|m| m["kind"] != "done" && m["kind"] != "report") {
        return true;
    }
    match proc::output("cdamux", &["msg", "due", "--agent", id.unwrap_or("")], 1000) {
        Some(out) => !out.parse::<f64>().is_ok_and(|n| n > 0.0),
        None => true,
    }
}

/// Read and ack unread lines (up to HANDOVER_MAX_BYTES) through `cdamux msg read --ack`
/// (Rust owns the cursor, acks only what it prints). Empty on any failure, so a hook never
/// hands over what it could not ack.
pub fn take_unread() -> Vec<Value> {
    let id = resolve_agent_id();
    let Some(id) = id.filter(|id| !read_unread_messages(Some(id)).is_empty()) else { return Vec::new() };
    let args = ["msg", "read", "--ack", "--agent", id.as_str(), "--max-bytes", HANDOVER_MAX_BYTES];
    match proc::run("cdamux", &args, None, true, 2000) {
        Ran::Exit(Some(0), out) => parse_lines(&out),
        _ => Vec::new(),
    }
}

/// `String(v || '?')`.
fn or_unknown(v: &Value) -> String {
    if js::truthy(v) {
        js::string(v)
    } else {
        "?".into()
    }
}

/// Full message bodies for a Stop `reason` / UserPromptSubmit context, oldest first.
pub fn format_messages(msgs: &[Value]) -> String {
    let n = if msgs.len() == 1 { "1 message".to_string() } else { format!("{} messages", msgs.len()) };
    let mut lines = vec![format!("cdamux: {n} from your inbox (already acked; act on them):")];
    for m in msgs {
        let r = if js::truthy(&m["ref"]) { format!(" · ref {}", js::string(&m["ref"])) } else { String::new() };
        let text = if js::truthy(&m["text"]) { js::string(&m["text"]) } else { String::new() };
        lines.push(String::new());
        lines.push(format!("[{} from {} · {}{r}]", or_unknown(&m["kind"]), or_unknown(&m["from"]), or_unknown(&m["id"])));
        lines.push(text);
    }
    lines.join("\n")
}

/// `/📨 \d+ messages?$/` (unanchored at the start).
fn ends_with_wake(p: &str) -> bool {
    let Some(rest) = p.strip_suffix("messages").or_else(|| p.strip_suffix("message")) else { return false };
    let Some(rest) = rest.strip_suffix(' ') else { return false };
    let digits = rest.trim_end_matches(|c: char| c.is_ascii_digit());
    digits.len() < rest.len() && digits.ends_with("📨 ")
}

/// What started a turn (ADR-023 rules 2–3), from the submitted prompt: `wake` for the fixed
/// wake line (`msg.rs` `wake_text`), `say` for a `cdamux say` paste (`[label] text`, the
/// label has no brackets), else `human`. A draft the wake line was appended to is a wake: the
/// waker that typed it has exited, so its lines must ride this turn.
pub fn turn_kind(prompt: &Value) -> &'static str {
    let p = if js::truthy(prompt) { js::string(prompt) } else { String::new() };
    let p = js::trim(&p);
    if ends_with_wake(p) || p.strip_suffix(" — cdamux msg read --ack").is_some_and(ends_with_wake) {
        return "wake";
    }
    let label = p.strip_prefix('[').and_then(|r| r.split_once("] ")).map(|(l, _)| l);
    if label.is_some_and(|l| !l.is_empty() && !l.contains(['[', ']', '\n'])) {
        return "say";
    }
    "human"
}

/// One digest line for a human / `say` prompt (ADR-023 rule 2): counts by kind and the ask
/// ids, never a body. Empty when nothing unread. Kinds outside the four count in `n` only.
pub fn digest_line(msgs: &[Value]) -> String {
    if msgs.is_empty() {
        return String::new();
    }
    let of = |kind: &str| msgs.iter().filter(|m| m["kind"] == kind).collect::<Vec<_>>();
    let asks: Vec<String> = of("ask").into_iter().map(|m| or_unknown(&m["id"])).collect();
    let more = if asks.len() > DIGEST_MAX_IDS { " …" } else { "" };
    let shown = asks.iter().take(DIGEST_MAX_IDS).cloned().collect::<Vec<_>>().join(" ") + more;
    let ask = if asks.is_empty() { "0 ask".to_string() } else { format!("{} ask ({shown})", asks.len()) };
    format!(
        "inbox: {} unread — {ask}, {} error, {} done, {} report",
        msgs.len(),
        of("error").len(),
        of("done").len(),
        of("report").len()
    )
}

/// One-line-ish digest for turn-end / prompt-submit hooks. Empty when nothing unread.
pub fn unread_digest() -> String {
    let msgs = read_unread_messages(resolve_agent_id().as_deref());
    if msgs.is_empty() {
        return String::new();
    }
    let mut lines = vec![format!("cdamux: {} unread message(s) — run: cdamux msg read --ack", msgs.len())];
    for m in msgs.iter().take(5) {
        let text = if js::truthy(&m["text"]) { js::string(&m["text"]) } else { String::new() };
        let text: String = text.chars().take(80).collect();
        lines.push(format!("- [{}] from {}: {text}", or_unknown(&m["kind"]), or_unknown(&m["from"])));
    }
    if msgs.len() > 5 {
        lines.push(format!("- …and {} more", msgs.len() - 5));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_kind_like_the_hook_regexes() {
        for (p, want) in [
            ("📨 1 message", "wake"),
            ("📨 12 messages", "wake"),
            ("📨 2 messages — cdamux msg read --ack", "wake"),
            ("my-draft📨 1 message", "wake"),
            ("📨 1 message please", "human"),
            ("📨 message", "human"),
            ("[alice] hi", "say"),
            ("[a]b", "human"),
            ("[] x", "human"),
            ("[a[b] x", "human"),
            ("fix the build", "human"),
            ("", "human"),
        ] {
            assert_eq!(turn_kind(&json!(p)), want, "{p}");
        }
        assert_eq!(turn_kind(&Value::Null), "human");
    }

    #[test]
    fn digest_line_matches_the_shared_cases() {
        let cases: Value = serde_json::from_str(include_str!("../../../hooks/digest-line.cases.json")).unwrap();
        for c in cases.as_array().unwrap() {
            let msgs: Vec<Value> = c["msgs"].as_array().unwrap().iter().map(|p| json!({"id": p[0], "kind": p[1]})).collect();
            assert_eq!(digest_line(&msgs), c["line"].as_str().unwrap());
        }
    }

    #[test]
    fn parse_int_and_number_like_node() {
        assert_eq!(parse_int(" 42abc"), Some(42));
        assert_eq!(parse_int("-3"), Some(-3));
        assert_eq!(parse_int("x"), None);
        assert_eq!(parse_int(""), None);
        assert_eq!(number_or_zero(&json!("1")), 1.0);
        assert_eq!(number_or_zero(&json!("x")), 0.0);
        assert_eq!(number_or_zero(&Value::Null), 0.0);
        assert_eq!(number_or_zero(&json!(true)), 1.0);
    }

    #[test]
    fn ordered_keeps_key_order_and_drops_null() {
        let line = ordered(&[("ts", json!(1)), ("cli", json!("claude")), ("parent_id", Value::Null), ("id", json!("a"))]);
        assert_eq!(line, r#"{"ts":1,"cli":"claude","id":"a"}"#);
    }

    #[test]
    fn format_messages_shape() {
        let m = format_messages(&[json!({"id": "m-1", "kind": "relay", "from": "a-w", "text": "hi", "ref": "/r"})]);
        assert_eq!(m, "cdamux: 1 message from your inbox (already acked; act on them):\n\n[relay from a-w · m-1 · ref /r]\nhi");
    }
}

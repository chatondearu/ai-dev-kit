//! Inbox messages under `$CDAMUX_HOME/inbox/` (ADR-011 §4).
//! JSONL ≤ 2 KB per line; ack cursor is `<agent-id>.cursor` (byte offset).

use crate::agent_status::{may_overwrite, parse_reported_status};
use crate::paths::cdamux_state_dir;
use crate::send::send_to_session;
use crate::session::SessionState;
use crate::session_registry;
use crate::state::{
    random_chars, state_append, state_get, state_list, try_entity_lock, valid_state_id,
    with_entity_lock, write_atomic, StateKind, BASE36,
};
use crate::tmux::{list_panes_all, pane_tail, pane_tail_looks_like_input};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;

/// Max serialised JSON line size (ADR-011 §4).
pub const MAX_MSG_BYTES: usize = 2048;

/// Quiet pane window before `say` pastes a human prompt, and of the worker cap (seconds).
pub const DEFAULT_NUDGE_QUIET_SECS: u32 = 10;

/// Quiet pane window before the wake line is typed into an agent at rest (seconds).
/// `CDAMUX_WAKE_QUIET_SECS` overrides it (tuning, tmux e2e tests); the idle time itself is
/// always read from tmux.
pub const DEFAULT_WAKE_QUIET_SECS: u32 = 60;

/// A background waker gives up after this long; the agent's next prompt or turn end
/// still hands the inbox over through its hooks. The cap bounds a waker stuck on a turn
/// that never ends. Wakers are plain processes: a reboot ends them, and nothing restarts
/// one; the next `msg send` to that agent (or `cdamux msg wake <id>`) arms a new one.
/// shortcut: no supervisor, upgrade to a launchd/systemd unit if held inboxes get lost.
const WAKER_MAX: Duration = Duration::from_secs(6 * 3600);

/// Effective wake quiet window: `CDAMUX_WAKE_QUIET_SECS` when set to a positive number.
pub fn wake_quiet_secs() -> u32 {
    std::env::var("CDAMUX_WAKE_QUIET_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|s| *s > 0)
        .unwrap_or(DEFAULT_WAKE_QUIET_SECS)
}

/// How long a keystroke of a tmux client attached to the host session holds any typed
/// paste (ADR-023 rule 1).
pub const DEFAULT_WAKE_PRESENCE_SECS: u32 = 30;

/// Set while this process has logged the current presence hold (`presence_held`).
static PRESENCE_LOGGED: AtomicBool = AtomicBool::new(false);

/// Effective presence window: `CDAMUX_WAKE_PRESENCE_SECS` (tuning, tests), else
/// `[orchestrator].wake_presence_secs`, else the default. `0` turns the hold off.
pub fn wake_presence_secs() -> u32 {
    std::env::var("CDAMUX_WAKE_PRESENCE_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or_else(|| {
            crate::load_config().map_or(DEFAULT_WAKE_PRESENCE_SECS, |c| c.orchestrator.wake_presence_secs)
        })
}

/// Seconds a human at the host session still holds a typed paste: `window - client_idle`
/// when an attached client's newest keystroke is younger than `window`, else 0 (no
/// client, a quiet client, or `window == 0`). Pane output cannot tell a human draft from
/// ghost text (#402); a client keystroke can.
pub fn presence_hold(client_idle: Option<u32>, window: u32) -> u32 {
    client_idle.filter(|&s| s < window).map_or(0, |s| window - s)
}

/// [`presence_hold`] for tmux session `host`, read live.
pub fn host_presence_hold(host: &str) -> u32 {
    match wake_presence_secs() {
        0 => 0,
        window => presence_hold(crate::tmux::client_idle_seconds(host), window),
    }
}

/// Coalescing window of an unread `done`: a batch of them arrives as one wake.
pub const DEFAULT_WAKE_DONE_SECS: u32 = 300;

/// Ceiling of an unread `report`: it never wakes on its own before that.
pub const DEFAULT_WAKE_REPORT_SECS: u32 = 1800;

/// Wake policy per message kind (ADR-018 amendment 2026-12-07, #278): `ask`, `error`,
/// `answer` and `relay` are due at once; a `done` after `done_secs`; a `report` after
/// `report_secs`. `0` makes that kind due at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WakePolicy {
    pub done_secs: u32,
    pub report_secs: u32,
}

impl Default for WakePolicy {
    fn default() -> Self {
        Self { done_secs: DEFAULT_WAKE_DONE_SECS, report_secs: DEFAULT_WAKE_REPORT_SECS }
    }
}

impl WakePolicy {
    /// `CDAMUX_WAKE_DONE_SECS` / `CDAMUX_WAKE_REPORT_SECS` (tuning, tests), else
    /// `[orchestrator].done_wake_secs` / `report_wake_secs`, else the defaults. Read on
    /// the sender's side: the config file, not a pane's env, is what every sender shares.
    pub fn load() -> Self {
        let cfg = crate::load_config().map(|c| c.orchestrator).unwrap_or_default();
        let env = |k: &str| std::env::var(k).ok().and_then(|s| s.trim().parse::<u32>().ok());
        Self {
            done_secs: env("CDAMUX_WAKE_DONE_SECS").unwrap_or(cfg.done_wake_secs),
            report_secs: env("CDAMUX_WAKE_REPORT_SECS").unwrap_or(cfg.report_wake_secs),
        }
    }

    /// Seconds until `unread` is due for a wake or a turn-end hand-over: 0 as soon as one
    /// line is due (then the whole inbox rides that wake). Windows run from each line's
    /// `ts`, so the oldest `done` opens the batch and a `report` cannot wait forever.
    pub fn hold(self, unread: &[Message], now: u64) -> u32 {
        self.due_at(unread)
            .map_or(0, |due| u32::try_from(due.saturating_sub(now)).unwrap_or(u32::MAX))
    }

    /// When `unread` became (or becomes) due; `None` when it is empty.
    pub(crate) fn due_at(self, unread: &[Message]) -> Option<u64> {
        unread
            .iter()
            .map(|m| {
                let window = match m.kind.as_str() {
                    "done" => self.done_secs,
                    "report" => self.report_secs,
                    _ => 0,
                };
                m.ts.saturating_add(window.into())
            })
            .min()
    }
}

/// Seconds until `agent_id`'s unread inbox is due (`cdamux msg due`; 0 = due or empty).
pub fn inbox_due_in(agent_id: &str) -> Result<u32, MsgError> {
    Ok(WakePolicy::load().hold(&read_messages(agent_id, false)?, now_ts()))
}

/// Unread lines one sender may hold in one inbox before `msg send` refuses the next
/// (ADR-023 guard 6a, F8). Claude Code queues at most 50; a healthy worker ↔ orchestrator
/// exchange holds a handful, a ping-pong loop thousands.
pub const DEFAULT_SENDER_MAX_UNREAD: u32 = 20;

/// Effective per-sender cap: `CDAMUX_SENDER_MAX_UNREAD` (tests), else
/// `[orchestrator].sender_max_unread`, else the default. `0` turns the cap off.
pub fn sender_max_unread() -> u32 {
    std::env::var("CDAMUX_SENDER_MAX_UNREAD")
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or_else(|| {
            crate::load_config().map_or(DEFAULT_SENDER_MAX_UNREAD, |c| c.orchestrator.sender_max_unread)
        })
}

/// Why `line` from `line.from` may not join an inbox whose unread lines are `unread`
/// (ADR-023 guard 6a): it repeats the sender's newest unread line (same kind, trimmed
/// text and ref: one answer text to two different asks is not a repeat), or the sender
/// already holds `max` unread lines there (`0` = no cap). The cap never refuses an `ask`
/// / `error` (the urgent lane) nor a note to the sender's own inbox (`cdamux run` heartbeats
/// pile up there while the owner is away; its run-end line must still land). The
/// recipient's ack lifts both. `None` = accepted.
pub fn sender_bound(unread: &[Message], line: &Message, max: u32) -> Option<String> {
    let from = line.from.as_str();
    let mine: Vec<&Message> = unread.iter().filter(|m| m.from == from).collect();
    if let Some(last) = mine.last().filter(|m| {
        m.kind == line.kind && m.text.trim() == line.text.trim() && m.r#ref == line.r#ref
    }) {
        return Some(format!("repeats unread {} (same kind and text)", last.id));
    }
    let capped = max > 0 && line.to != from && !matches!(line.kind.as_str(), "ask" | "elevate" | "error");
    (capped && mine.len() >= max as usize)
        .then(|| format!("{} unread lines from {from} already (max {max})", mine.len()))
}

const KINDS: &[&str] = &["report", "ask", "elevate", "done", "error", "relay", "answer"];

/// `ask` and `elevate` both block their sender until answered.
pub(crate) fn is_ask_kind(kind: &str) -> bool {
    matches!(kind, "ask" | "elevate")
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MsgError {
    #[error("{0}")]
    Invalid(String),
    #[error("message exceeds {MAX_MSG_BYTES} bytes")]
    TooLarge,
    #[error("agent not found: {0}")]
    NotFound(String),
    #[error("ambiguous target '{0}' (multiple agents); use an agent id")]
    Ambiguous(String),
    /// Per-sender inbox bound (ADR-023 guard 6a): nothing was appended.
    #[error("refused: {0}")]
    Refused(String),
    #[error("io: {0}")]
    Io(String),
}

impl From<io::Error> for MsgError {
    fn from(e: io::Error) -> Self {
        MsgError::Io(e.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    pub ts: u64,
    pub from: String,
    pub to: String,
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<String>,
}

/// What `msg send` did beyond the inbox append (Q21: a message body is never typed into
/// a pane; only the fixed wake line is).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// The agent was at rest on a quiet pane: the wake line was typed.
    Woken,
    /// At rest but the pane is not quiet yet, or the message is not due yet
    /// ([`WakePolicy`]): a background waker retries.
    Scheduled,
    /// Mid-turn: the agent's turn-end hook hands the messages over once they are due.
    TurnEnd,
    /// No live pane, or no safe moment known: the message waits in the inbox.
    Inbox,
}

impl Delivery {
    pub fn as_str(self) -> &'static str {
        match self {
            Delivery::Woken => "woken",
            Delivery::Scheduled => "scheduled",
            Delivery::TurnEnd => "turn-end",
            Delivery::Inbox => "inbox",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendOutcome {
    pub message: Message,
    pub delivery: Delivery,
    /// A `relay` / `answer` reached an agent that was `done`: seconds since it finished
    /// (0 when unknown). The CLI warns; the message is delivered all the same.
    pub target_done_secs: Option<u64>,
}

impl SendOutcome {
    pub fn delivery_word(&self) -> &'static str {
        self.delivery.as_str()
    }
}

fn inbox_dir() -> io::Result<PathBuf> {
    cdamux_state_dir("inbox").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "CDAMUX_HOME / XDG_STATE_HOME / HOME unset",
        )
    })
}

pub(crate) fn inbox_path(agent_id: &str) -> io::Result<PathBuf> {
    if !valid_state_id(agent_id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid agent id '{agent_id}'"),
        ));
    }
    Ok(inbox_dir()?.join(format!("{agent_id}.jsonl")))
}

fn cursor_path(agent_id: &str) -> io::Result<PathBuf> {
    if !valid_state_id(agent_id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid agent id '{agent_id}'"),
        ));
    }
    Ok(inbox_dir()?.join(format!("{agent_id}.cursor")))
}

/// Mint `m-ttttttrrrrr`: 6 base36 chars of seconds since 2024-01-01 (sortable, good until
/// 2093) and 5 random ones, so two ids can collide only within the same second (1 in
/// 60 M per pair). `None` without `/dev/urandom`.
pub fn generate_msg_id() -> Option<String> {
    Some(format!("m-{}{}", base36_secs(now_ts()), random_chars::<5>()?))
}

/// Seconds since 2024-01-01 UTC as 6 base36 chars.
fn base36_secs(ts: u64) -> String {
    let mut n = ts.saturating_sub(1_704_067_200);
    let mut out = [b'0'; 6];
    for slot in out.iter_mut().rev() {
        *slot = BASE36[(n % 36) as usize];
        n /= 36;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn valid_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Resolve `--to` as an agent id or a tmux / registry session name.
///
/// Logical `name` is unique only under a parent orchestrator, so a bare name that
/// matches several agents is an error unless `$CDAMUX_AGENT_ID` narrows it to one child.
pub fn resolve_agent_id(to: &str) -> Result<String, MsgError> {
    let to = to.trim();
    if to.is_empty() || !valid_state_id(to) {
        return Err(MsgError::Invalid(format!("invalid target '{to}'")));
    }
    if state_get(StateKind::Agents, to)
        .map_err(|e| MsgError::Io(e.to_string()))?
        .is_some()
    {
        return Ok(to.to_string());
    }
    if let Some(rec) = session_registry::load(to) {
        if let Some(id) = rec.cdamux_id.filter(|s| !s.is_empty()) {
            return Ok(id);
        }
    }
    // Scan agents for matching host (session name) or logical worker name.
    let matches: Vec<(String, Option<String>)> = state_list(StateKind::Agents)
        .into_iter()
        .filter(|(_, _, v)| {
            let host = v.get("host").and_then(|h| h.as_str());
            let name = v.get("name").and_then(|n| n.as_str());
            host == Some(to) || name == Some(to)
        })
        .map(|(id, _, v)| {
            let parent = v
                .get("parent")
                .and_then(|p| p.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            (id, parent)
        })
        .collect();
    match matches.as_slice() {
        [] => Err(MsgError::NotFound(to.to_string())),
        [(id, _)] => Ok(id.clone()),
        many => {
            let caller = std::env::var("CDAMUX_AGENT_ID")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if let Some(caller) = caller.as_deref() {
                let kids: Vec<&str> = many
                    .iter()
                    .filter(|(_, p)| p.as_deref() == Some(caller))
                    .map(|(id, _)| id.as_str())
                    .collect();
                if kids.len() == 1 {
                    return Ok(kids[0].to_string());
                }
            }
            Err(MsgError::Ambiguous(to.to_string()))
        }
    }
}

pub(crate) fn agent_role_and_host(id: &str) -> Result<(String, Option<String>), MsgError> {
    let v = state_get(StateKind::Agents, id)
        .map_err(|e| MsgError::Io(e.to_string()))?
        .ok_or_else(|| MsgError::NotFound(id.to_string()))?;
    let role = v
        .get("role")
        .and_then(|r| r.as_str())
        .unwrap_or("agent")
        .to_string();
    let host = v
        .get("host")
        .and_then(|h| h.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((role, host))
}

/// The recorded role of `id`; `agent` when it has none.
pub(crate) fn agent_role(id: &str) -> String {
    agent_role_and_host(id).map_or_else(|_| "agent".into(), |(role, _)| role)
}

/// `say` pastes a human prompt into an orchestrator only after a finished turn (`idle`, or
/// sticky `done` / `error`; no status = no hooks, so the quiet pane alone decides) and the
/// quiet window: the paste ends with Enter, so on a busy, a just-active or a
/// permission-prompt pane it would merge with (and submit) what the user is typing, or
/// answer the prompt.
pub fn should_paste(
    status: Option<SessionState>,
    idle_seconds: Option<u32>,
    quiet_secs: u32,
) -> bool {
    matches!(
        status,
        None | Some(SessionState::Idle | SessionState::Done | SessionState::Error)
    ) && idle_seconds.is_some_and(|s| s >= quiet_secs.max(1))
}

/// The fixed wake line. `injected`: the agent's `UserPromptSubmit` hook adds the bodies to
/// the prompt (and acks them); otherwise the line tells the agent to read its inbox.
pub fn wake_text(unread: usize, injected: bool) -> String {
    let n = if unread == 1 { "1 message".to_string() } else { format!("{unread} messages") };
    if injected {
        format!("📨 {n}")
    } else {
        format!("📨 {n} — cdamux msg read --ack")
    }
}

fn read_cursor(path: &Path) -> io::Result<u64> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
        Ok(s) => Ok(s.trim().parse::<u64>().unwrap_or(0)),
    }
}

fn write_cursor(path: &Path, offset: u64) -> io::Result<()> {
    write_atomic(path, format!("{offset}\n").as_bytes())
}

/// Append one message line (O_APPEND). Rejects lines over [`MAX_MSG_BYTES`].
/// Returns the byte offset just past the appended line.
pub fn append_message(msg: &Message) -> Result<u64, MsgError> {
    append_message_max(msg, MAX_MSG_BYTES)
}

fn append_message_max(msg: &Message, max: usize) -> Result<u64, MsgError> {
    let line = serde_json::to_string(msg).map_err(|e| MsgError::Io(e.to_string()))?;
    if line.len() > max {
        return Err(MsgError::TooLarge);
    }
    let path = inbox_path(&msg.to)?;
    if let Some(dir) = path.parent() {
        crate::paths::create_private_dir(dir)?;
    }
    let mut f = crate::paths::private_file_options().append(true).open(&path)?;
    // One write(2) so concurrent O_APPEND senders cannot interleave line and newline.
    f.write_all(format!("{line}\n").as_bytes())?;
    // Every kind and every inbox is journaled (ADR-027); the inbox file is the cache the
    // waker reads. Fail-open, idempotent by message id.
    crate::log::journal_msg(&serde_json::to_value(msg).unwrap_or_default());
    // O_APPEND leaves the fd offset at the end of this write, even with concurrent writers.
    Ok(f.stream_position()?)
}

/// Read unread messages after the ack cursor. When `ack`, advance the cursor past the
/// last complete line read; a trailing partial line (no newline yet) stays unread.
pub fn read_messages(agent_id: &str, ack: bool) -> Result<Vec<Message>, MsgError> {
    read_messages_max(agent_id, ack, None)
}

/// [`read_messages`] stopping before the line that would pass `max_bytes` of inbox JSON
/// (always at least one line); `ack` acks only the lines returned. Hooks use it so a hook
/// output cap never drops a line that was already acked.
pub fn read_messages_max(
    agent_id: &str,
    ack: bool,
    max_bytes: Option<usize>,
) -> Result<Vec<Message>, MsgError> {
    if !valid_state_id(agent_id) {
        return Err(MsgError::Invalid(format!("invalid agent id '{agent_id}'")));
    }
    let path = inbox_path(agent_id)?;
    let cur_path = cursor_path(agent_id)?;
    let offset = read_cursor(&cur_path)?;
    let mut f = match OpenOptions::new().read(true).open(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
        Ok(f) => f,
    };
    let meta = f.metadata()?;
    let len = meta.len();
    if offset > len {
        // Truncated inbox: reset cursor.
        if ack {
            write_cursor(&cur_path, len)?;
        }
        return Ok(Vec::new());
    }
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let mut consumed = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    if let Some(max) = max_bytes {
        let mut end = 0;
        for (i, _) in buf[..consumed].iter().enumerate().filter(|(_, &b)| b == b'\n') {
            if end > 0 && i + 1 > max {
                break;
            }
            end = i + 1;
        }
        consumed = end;
    }
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(&buf[..consumed]).lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<Message>(line) {
            Ok(m) => out.push(m),
            Err(_) => continue,
        }
    }
    if ack {
        write_cursor(&cur_path, offset + consumed as u64)?;
        for m in &out {
            crate::log::journal_msg_ack(&m.id, agent_id);
        }
    }
    Ok(out)
}

/// Byte offset `agent_id` has read up to (0 when unknown).
pub(crate) fn ack_cursor(agent_id: &str) -> u64 {
    cursor_path(agent_id).and_then(|p| read_cursor(&p)).unwrap_or(0)
}

/// Count unread messages (no ack).
pub fn unread_count(agent_id: &str) -> Result<usize, MsgError> {
    Ok(read_messages(agent_id, false)?.len())
}

/// Every inbox line for `agent_id` (ignores the ack cursor; does not advance it).
pub fn read_inbox_all(agent_id: &str) -> Result<Vec<Message>, MsgError> {
    if !valid_state_id(agent_id) {
        return Err(MsgError::Invalid(format!("invalid agent id '{agent_id}'")));
    }
    let path = inbox_path(agent_id)?;
    let text = match fs::read_to_string(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
        Ok(t) => t,
    };
    Ok(text
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            (!line.is_empty())
                .then(|| serde_json::from_str::<Message>(line).ok())
                .flatten()
        })
        .collect())
}

/// Parent agent id from `agents/<id>.json`, when set.
pub fn agent_parent_id(agent_id: &str) -> Option<String> {
    state_get(StateKind::Agents, agent_id)
        .ok()
        .flatten()
        .and_then(|v| {
            v.get("parent")
                .and_then(|p| p.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
}

/// True when the worker's inbox answers `ask`: an `answer` or `relay` whose `ref` is a
/// message id answers that ask only (`msg answer`); any other one (no `ref`, or a `--ref`
/// path) from the asked agent answers every ask the worker sent it up to then (TUI /
/// tailnet reply, or an orchestrator replying with `relay`; it also lifts `blocked`).
/// An `elevate` ask is the exception (#663): only an `answer` naming its id counts.
pub fn ask_answered(ask: &Message, worker_msgs: &[Message]) -> bool {
    let elevate = ask.kind == "elevate";
    worker_msgs.iter().any(|ans| {
        (ans.kind == "answer" || (ans.kind == "relay" && !elevate))
            && (!elevate || ans.r#ref.as_deref() == Some(ask.id.as_str()))
            && match ans.r#ref.as_deref().filter(|r| r.starts_with("m-")) {
                Some(r) => r == ask.id,
                None => ans.from == ask.to && ans.ts >= ask.ts,
            }
    })
}

/// The oldest `ask` / `elevate` of `worker_id` in `parent_msgs` that nothing answers.
fn oldest_open_ask<'a>(
    worker_id: &str,
    parent_msgs: &'a [Message],
    worker_msgs: &[Message],
) -> Option<&'a Message> {
    parent_msgs
        .iter()
        .filter(|a| is_ask_kind(&a.kind) && a.from == worker_id && !ask_answered(a, worker_msgs))
        .min_by_key(|a| a.ts)
}

fn load_open_ask(worker_id: &str, parent_id: &str) -> Option<Message> {
    let parent_msgs = read_inbox_all(parent_id).ok()?;
    let worker_msgs = read_inbox_all(worker_id).ok()?;
    oldest_open_ask(worker_id, &parent_msgs, &worker_msgs).cloned()
}

/// True when `worker` sent an `ask` to `parent` with no later `answer` back.
pub fn has_pending_ask(worker_id: &str, parent_id: &str) -> bool {
    load_open_ask(worker_id, parent_id).is_some()
}

/// The oldest unanswered ask of an agent, as Fleet shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAsk {
    pub id: String,
    /// `ask` or `elevate`.
    pub kind: String,
    pub text: String,
    pub age_secs: u64,
}

pub fn pending_ask_of(agent_id: &str) -> Option<PendingAsk> {
    let m = load_open_ask(agent_id, &agent_parent_id(agent_id)?)?;
    Some(PendingAsk { age_secs: now_ts().saturating_sub(m.ts), id: m.id, kind: m.kind, text: m.text })
}

/// The inbox line with this message id, wherever it was delivered.
pub fn find_message(id: &str) -> Result<Option<Message>, MsgError> {
    if !valid_state_id(id) {
        return Err(MsgError::Invalid(format!("invalid message id '{id}'")));
    }
    let entries = match fs::read_dir(inbox_dir()?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "jsonl") {
            let owner = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            if let Some(m) = read_inbox_all(owner)?.into_iter().find(|m| m.id == id) {
                return Ok(Some(m));
            }
        }
    }
    Ok(None)
}

/// Inbox badges for one agent: unread in its own inbox, and (for workers) a
/// pending ask in the parent's inbox (any cursor position; not only unread).
pub fn inbox_badges(agent_id: &str) -> (usize, bool) {
    let unread = unread_count(agent_id).unwrap_or(0);
    let pending_ask = agent_parent_id(agent_id)
        .map(|p| has_pending_ask(agent_id, &p))
        .unwrap_or(false);
    (unread, pending_ask)
}

/// Orchestrator answers a worker ask (`kind=answer`); `from` is the parent id.
pub fn reply_to_ask(worker_id: &str, text: &str) -> Result<SendOutcome, MsgError> {
    reply_to_ask_ref(worker_id, None, text)
}

/// [`reply_to_ask`] for one ask: with `ask_id`, the other open asks of the worker stay open.
pub fn reply_to_ask_ref(worker_id: &str, ask_id: Option<&str>, text: &str) -> Result<SendOutcome, MsgError> {
    let parent = agent_parent_id(worker_id).ok_or_else(|| {
        MsgError::Invalid(format!(
            "agent '{worker_id}' has no parent; cannot answer ask"
        ))
    })?;
    // Fleet and the tailnet API: a human types, in the parent's name.
    let sender = Sender { id: &parent, human_max: None, answered_by: Some(("human", "human")) };
    msg_send_inner(sender, worker_id, "answer", text, ask_id, None)
}

/// The open asks that `msg` closes, by the [`ask_answered`] rule. Read before `msg` is
/// appended, so an ask that was already answered is not closed twice.
fn asks_closed_by(msg: &Message) -> Vec<Message> {
    if !matches!(msg.kind.as_str(), "answer" | "relay") {
        return Vec::new();
    }
    let before = read_inbox_all(&msg.to).unwrap_or_default();
    let asks = match msg.r#ref.as_deref().filter(|r| r.starts_with("m-")) {
        Some(id) => find_message(id).ok().flatten().into_iter().collect(),
        None => read_inbox_all(&msg.from).unwrap_or_default(),
    };
    asks.into_iter()
        .filter(|a| is_ask_kind(&a.kind) && a.from == msg.to)
        .filter(|a| !ask_answered(a, &before) && ask_answered(a, std::slice::from_ref(msg)))
        .collect()
}

fn agent_status(id: &str) -> Result<Option<SessionState>, MsgError> {
    Ok(state_get(StateKind::Agents, id)
        .map_err(|e| MsgError::Io(e.to_string()))?
        .and_then(|v| v.get("status").and_then(|s| s.as_str()).and_then(parse_reported_status)))
}

fn set_status(id: &str, status: &str) -> Result<(), MsgError> {
    state_append(StateKind::Agents, id, &json!({ "status": status }))
        .map_err(|e| MsgError::Io(e.to_string()))
}

/// Status side effects of a message. `ask` sets the sender `blocked` (shown as `?`); a
/// parent's `answer` or `relay` lifts the recipient's `blocked` / `done` / `error` to
/// `idle` (follow-up on a finished live pane, ADR-018 amendment); the blocked agent's
/// own `done` replaces `blocked` (it finished anyway). `error` keeps a sticky status:
/// `cdamux run` reports a blocked run as kind=error.
fn apply_kind_status(kind: &str, from: &str, to: &str) -> Result<(), MsgError> {
    match kind {
        // Sticky: an ask never turns a finished `done`/`error` back into `blocked`.
        "ask" | "elevate" => {
            crate::state::state_append_sticky(StateKind::Agents, from, &json!({ "status": "blocked" }))
                .map_err(|e| MsgError::Io(e.to_string()))?;
            rearm_blocked_alert(from)?;
        }
        "done" | "error" => {
            let known = state_get(StateKind::Agents, from)
                .map_err(|e| MsgError::Io(e.to_string()))?
                .is_some();
            let cur = agent_status(from)?;
            let next = if kind == "done" { SessionState::Done } else { SessionState::Error };
            let own_done = kind == "done" && cur == Some(SessionState::Blocked);
            if known && (own_done || may_overwrite(cur, next)) {
                set_status(from, kind)?;
            }
        }
        "answer" | "relay"
            if matches!(
                agent_status(to)?,
                Some(SessionState::Blocked | SessionState::Done | SessionState::Error)
            ) =>
        {
            set_status(to, "idle")?;
        }
        _ => {}
    }
    Ok(())
}

/// A new ask after `msg escalated`: drop the mark and restart the 15 min clock, so this
/// ask is alerted like any other. Without an escalation nothing changes.
fn rearm_blocked_alert(id: &str) -> Result<(), MsgError> {
    crate::state::state_update(StateKind::Agents, id, |cur| {
        let mut cur = cur?;
        let m = cur.as_object_mut()?;
        m.remove("escalated_ask")?;
        m.remove("blocked_alert_ts");
        if m.get("status").and_then(|s| s.as_str()) == Some("blocked") {
            m.insert("status_ts".into(), crate::session_registry::now_secs().into());
        }
        Some(cur)
    })
    .map(|_| ())
    .map_err(|e| MsgError::Io(e.to_string()))
}

/// Background wakers are spawned only from the `cdamux` binary (it calls
/// [`enable_background_waker`]); library callers and tests get `scheduled` without one.
static BACKGROUND_WAKER: AtomicBool = AtomicBool::new(false);

/// Let [`msg_send`] start `cdamux msg wake <id>` (the current executable) when an agent at
/// rest is not quiet yet.
pub fn enable_background_waker() {
    BACKGROUND_WAKER.store(true, Ordering::Relaxed);
}

pub(crate) fn spawn_waker(agent_id: &str) {
    spawn_background(&["msg", "wake", agent_id]);
}

/// Start the current executable with `args` as a detached background process (wakers,
/// the `say` drain retry); a no-op unless [`enable_background_waker`] was called.
pub(crate) fn spawn_background(args: &[&str]) {
    if !BACKGROUND_WAKER.load(Ordering::Relaxed) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let child = background_command(exe, args).spawn();
    // Reap it in a long-lived caller (TUI); a short CLI exits first, init reaps it then.
    if let Ok(mut child) = child {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Command for a detached helper: own process group, no stdio, and no inherited fd from
/// 3 up. A caller's open fd (e.g. a repo lock held on fd 8 by a shell, #550) would otherwise
/// stay open for the helper's whole life and keep a flock held long after the caller exits.
fn background_command(
    program: impl AsRef<std::ffi::OsStr>,
    args: &[&str],
) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    detach_background(&mut cmd);
    cmd
}

/// Apply the [`background_command`] setup to `cmd` (its pre_exec hook runs after any
/// hook added before this call).
fn detach_background(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // Bound computed before fork: pre_exec must stay async-signal-safe.
    let max_fd = open_fd_limit();
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0);
    // SAFETY: the closure only calls close_range/fcntl, both async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            mark_fds_cloexec_from_3(max_fd);
            Ok(())
        });
    }
}

/// Highest fd number to scan when `close_range` is unavailable (soft RLIMIT_NOFILE, capped).
pub(crate) fn open_fd_limit() -> libc::c_int {
    // SAFETY: sysconf has no preconditions.
    let n = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    if n <= 0 {
        1024
    } else {
        n.min(65_536) as libc::c_int
    }
}

/// Set close-on-exec on fds 3.. in the forked child. Mark rather than close, so the
/// exec error pipe of `Command` keeps working.
pub(crate) fn mark_fds_cloexec_from_3(max_fd: libc::c_int) {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: raw syscall with plain integer arguments.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_close_range,
                3 as libc::c_uint,
                libc::c_uint::MAX,
                libc::CLOSE_RANGE_CLOEXEC as libc::c_uint,
            )
        };
        if rc == 0 {
            return;
        }
    }
    // Kernel before 5.11, or not Linux (macOS): one fcntl per fd.
    for fd in 3..max_fd {
        // SAFETY: fcntl on a closed fd only fails with EBADF.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    }
}

/// Validate, append, apply status side effects, then wake the recipient when it is at rest.
/// The body is never typed into a pane (Q21): mid-turn the `Stop` hook hands it over, an
/// agent at rest gets only the wake line ([`wake_once`]), retried in the background
/// until its pane has been quiet for [`wake_quiet_secs`].
///
/// `idle_override` injects pane idle seconds in unit tests (`None` → read from tmux).
pub fn msg_send(
    from: &str,
    to_raw: &str,
    kind: &str,
    text: &str,
    r#ref: Option<&str>,
    idle_override: Option<Option<u32>>,
) -> Result<SendOutcome, MsgError> {
    let sender = Sender { id: from, human_max: None, answered_by: None };
    msg_send_inner(sender, to_raw, kind, text, r#ref, idle_override)
}

/// Who sends a line: `id` is its `from`.
pub(crate) struct Sender<'a> {
    pub id: &'a str,
    /// The human side's privilege: `Some(line cap)` only for `msg answer`. It may answer an
    /// `elevate` ask, which no agent can (#663), and its line may exceed [`MAX_MSG_BYTES`]
    /// up to that cap.
    pub human_max: Option<usize>,
    /// Id and role of who really answers, when the line is sent in `id`'s name (#653).
    pub answered_by: Option<(&'a str, &'a str)>,
}

/// [`msg_send`] for a [`Sender`].
pub(crate) fn msg_send_inner(
    sender: Sender<'_>,
    to_raw: &str,
    kind: &str,
    text: &str,
    r#ref: Option<&str>,
    idle_override: Option<Option<u32>>,
) -> Result<SendOutcome, MsgError> {
    let Sender { id: from, human_max, answered_by } = sender;
    if !valid_kind(kind) {
        return Err(MsgError::Invalid(format!(
            "kind must be one of {}",
            KINDS.join("|")
        )));
    }
    let max = human_max.unwrap_or(MAX_MSG_BYTES);
    check_text_max(text, max)?;
    if kind == "elevate" {
        crate::elevate::ElevateRequest::parse(text)?;
    }
    if human_max.is_none() && matches!(kind, "answer" | "relay") {
        if let Some(ask) = r#ref.filter(|r| r.starts_with("m-")).map(find_message).transpose()?.flatten() {
            if ask.kind == "elevate" {
                return Err(MsgError::Invalid(format!(
                    "elevate ask {} is answered by a human only (cdamux msg answer, outside any agent)",
                    ask.id
                )));
            }
        }
    }
    if !valid_state_id(from) {
        return Err(MsgError::Invalid(format!("invalid from id '{from}'")));
    }
    let to = resolve_agent_id(to_raw)?;
    let id = generate_msg_id().ok_or_else(|| MsgError::Io("urandom unavailable".into()))?;
    let msg = Message {
        id,
        ts: now_ts(),
        from: from.to_string(),
        to: to.clone(),
        kind: kind.to_string(),
        text: text.to_string(),
        r#ref: r#ref.map(str::to_string),
    };
    // Size check before side-effects.
    let line = serde_json::to_string(&msg).map_err(|e| MsgError::Io(e.to_string()))?;
    if line.len() > max {
        return Err(MsgError::TooLarge);
    }
    // Per-sender bound before any side effect: a refused line changes nothing.
    // shortcut: unlocked read-then-append, two concurrent identical sends can both pass;
    // add the inbox lock here if a loop ever exploits that window.
    if let Some(why) = sender_bound(&read_messages(&to, false)?, &msg, sender_max_unread()) {
        crate::hooklog::hook_log("msg", &to, "refused", json!({ "kind": kind, "from": from, "why": why }));
        return Err(MsgError::Refused(why));
    }

    // Before the status side effect: a relay / answer lifts `done` to `idle`.
    let target_done_secs = matches!(kind, "relay" | "answer")
        .then(|| state_get(StateKind::Agents, &to).ok().flatten())
        .flatten()
        .filter(|v| v.get("status").and_then(|s| s.as_str()) == Some("done"))
        .map(|v| {
            v.get("status_ts")
                .and_then(|t| t.as_u64())
                .map_or(0, |since| msg.ts.saturating_sub(since))
        });
    let closed = asks_closed_by(&msg);
    append_message_max(&msg, max)?;
    // The feed mirrors orchestrator inboxes only, so the answer to a worker shows there as
    // one line per ask it closes. An asked agent with no record left may have been one.
    for ask in &closed {
        if agent_role_and_host(&ask.to).map_or(true, |(r, _)| r == "orchestrator") {
            let role = agent_role(from);
            crate::events::emit_answered(ask, &msg, answered_by.unwrap_or((from, &role)));
        }
    }
    apply_kind_status(kind, from, &to)?;
    let (role, _) = agent_role_and_host(&to)?;
    let from_orchestrator =
        || agent_role_and_host(from).is_ok_and(|(r, _)| r == "orchestrator");
    if role == "orchestrator" && journaled(kind, from_orchestrator) {
        crate::events::emit_msg(&msg);
    }

    // Inbox append is the source of truth; the wake line is best-effort.
    let delivery = match wake_once(&to, wake_quiet_secs(), idle_override) {
        Ok(WakePlan::Now) => Delivery::Woken,
        Ok(WakePlan::After(_)) => {
            spawn_waker(&to);
            Delivery::Scheduled
        }
        Ok(WakePlan::TurnEnd) => {
            // Backstop: a line appended while the Stop hook already ran waits for a wake.
            spawn_waker(&to);
            Delivery::TurnEnd
        }
        Ok(WakePlan::Never) | Err(_) => Delivery::Inbox,
    };
    // Hooks may never fire again: watch the line until it is read.
    crate::liveness::kick();
    crate::hooklog::hook_log(
        "msg",
        &to,
        delivery.as_str(),
        serde_json::json!({ "id": msg.id, "kind": msg.kind, "from": msg.from }),
    );
    Ok(SendOutcome { message: msg, delivery, target_done_secs })
}

/// Which messages to an orchestrator inbox reach the events journal, the human surface
/// (ADR-018 amendment 2026-12-07): never a `report`; a `done` only when its sender is an
/// orchestrator (a finished batch). A worker's `done` is intermediate: its orchestrator
/// folds it into one digest reply. `ask`, `error`, `relay`, `answer` always.
fn journaled(kind: &str, from_orchestrator: impl FnOnce() -> bool) -> bool {
    match kind {
        "report" => false,
        "done" => from_orchestrator(),
        _ => true,
    }
}

/// Non-empty, at most [`MAX_MSG_BYTES`], and free of control characters other than `\n` /
/// `\t` (an ESC would drive a terminal that prints the inbox).
pub(crate) fn check_text(s: &str) -> Result<(), MsgError> {
    check_text_max(s, MAX_MSG_BYTES)
}

fn check_text_max(s: &str, max: usize) -> Result<(), MsgError> {
    if s.len() > max {
        return Err(MsgError::TooLarge);
    }
    if s.trim().is_empty() || s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(MsgError::Invalid(
            "text must be non-empty, without control characters other than newline and tab"
                .into(),
        ));
    }
    Ok(())
}

/// What a wake attempt does for an agent with unread messages and a live pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakePlan {
    /// Type the wake line now.
    Now,
    /// Retry after that many seconds (not quiet yet, or busy without turn hooks).
    After(u32),
    /// Mid-turn: the `Stop` hook delivers (a waker still polls as a backstop).
    TurnEnd,
    /// Nothing to wake, or no safe moment is knowable.
    Never,
}

/// Wake decision (Q21, ADR-018 amendment). `turn` is the hook-written field: `running`
/// from prompt submit or a permission request until `Stop`, then `ended`; `exited` after
/// the CLI's session end (the pane may be a shell now). When `turn` is `Some`, every
/// client uses the same branch: `running` is never typed into (permission dialogs too;
/// `Stop` / a later ended turn delivers), `ended` is at rest except `working` /
/// `needs_input`. A Claude agent with a status but no `turn` yet has not submitted its
/// first prompt (startup dialogs): wait. Other clients with no `turn`: `idle` / `done` /
/// `error` / unset are at rest on a live pane; `blocked` stays inbox until `relay` /
/// `answer`. `working` / `needs_input` / `pane_input` still hold the wake. `presence`
/// ([`presence_hold`], ADR-023 rule 1): a human typing at the host session turns `Now`
/// into `After(presence)` and stretches a shorter `After` to it.
pub fn wake_plan(
    claude: bool,
    turn: Option<&str>,
    status: Option<SessionState>,
    pane_input: bool,
    idle: Option<u32>,
    quiet: u32,
    presence: u32,
) -> WakePlan {
    let quiet = quiet.max(1);
    let at_rest = match (claude, turn) {
        (_, Some("exited")) => return WakePlan::Never,
        (_, Some("running")) => return WakePlan::TurnEnd,
        (_, Some(_)) => !matches!(status, Some(SessionState::NeedsInput | SessionState::Working)),
        (true, None) if status.is_some() => false,
        _ => match status {
            None | Some(SessionState::Idle | SessionState::Done | SessionState::Error) => true,
            Some(SessionState::Working | SessionState::NeedsInput) => false,
            Some(_) => return WakePlan::Never,
        },
    };
    let wait = match idle {
        _ if !at_rest || pane_input => quiet,
        Some(s) if s >= quiet => 0,
        Some(s) => quiet - s,
        None => quiet,
    };
    match wait.max(presence) {
        0 => WakePlan::Now,
        s => WakePlan::After(s),
    }
}

fn inbox_len(agent_id: &str) -> Result<u64, MsgError> {
    match fs::metadata(inbox_path(agent_id)?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        r => Ok(r?.len()),
    }
}

/// `inbox/<id>.<ext>`: lock entities next to the inbox (validated id).
fn inbox_sibling(agent_id: &str, ext: &str) -> Result<PathBuf, MsgError> {
    Ok(inbox_path(agent_id)?.with_extension(ext))
}

/// One wake attempt under the agent's wake lock: reads unread lines, record and pane, then
/// types [`wake_text`] (never a body, never `C-u`) when the inbox is due ([`WakePolicy`])
/// and [`wake_plan`] says `Now`. A typed
/// line refreshes the pane's activity, so a concurrent attempt waits for the next quiet
/// window. Returns the plan acted on; a failed type is an error.
pub fn wake_once(
    agent_id: &str,
    quiet: u32,
    idle_override: Option<Option<u32>>,
) -> Result<WakePlan, MsgError> {
    let lock = inbox_sibling(agent_id, "wake")?;
    with_entity_lock(&lock, || {
        let msgs = read_messages(agent_id, false).map_err(|e| io::Error::other(e.to_string()))?;
        let unread = msgs.len();
        let rec = state_get(StateKind::Agents, agent_id)?.unwrap_or_default();
        let field = |k: &str| rec.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        // A gone pane ends the waker too: the inbox waits for a restore.
        let Some(host) = field("host")
            .filter(|h| unread > 0 && crate::send::tmux_has_session(h).unwrap_or(false))
        else {
            return Ok(WakePlan::Never);
        };
        let claude = field("client") == Some("claude");
        let turn = field("turn");
        if turn == Some("running") {
            return Ok(WakePlan::TurnEnd);
        }
        // Only `done` / `report` lines inside their window: not due yet. Re-checked every
        // quiet window at most, so an urgent line that arrives meanwhile is not held.
        let hold = WakePolicy::load().hold(&msgs, now_ts());
        if hold > 0 {
            return Ok(WakePlan::After(hold.min(quiet.max(1))));
        }
        let status = field("status").and_then(parse_reported_status);
        let idle = idle_override
            .unwrap_or_else(|| list_panes_all().get(host).and_then(|p| p.idle_seconds));
        let pane_input = pane_tail(host).is_some_and(|t| pane_tail_looks_like_input(&t));
        let presence = host_presence_hold(host);
        let plan = wake_plan(claude, turn, status, pane_input, idle, quiet, presence);
        // Once per hold, not per waker poll (a waker serves one agent per process).
        if presence > 0 && !PRESENCE_LOGGED.swap(true, Ordering::Relaxed) {
            crate::hooklog::hook_log("msg", agent_id, "presence_held", json!({ "secs": presence }));
        } else if presence == 0 {
            PRESENCE_LOGGED.store(false, Ordering::Relaxed);
        }
        if plan == WakePlan::Now {
            // Only Claude's UserPromptSubmit hook injects bodies (a `turn` proves its hooks).
            let injected = claude && turn.is_some();
            send_to_session(host, &wake_text(unread, injected), true)
                .map_err(|e| io::Error::other(e.to_string()))?;
        }
        Ok(plan)
    })
    .map_err(MsgError::from)
}

/// `cdamux msg wake <id>`: retry [`wake_once`] until it types the wake line or the inbox is
/// read; mid-turn it polls every `quiet` seconds, so a line that missed the `Stop` hook
/// still gets a wake once the turn ended. One waker per agent (a held lock); a waker that
/// finds the lock taken exits, and the holder re-checks the inbox after releasing it, so a
/// message appended meanwhile is not left without a waker.
pub fn run_waker(agent_id: &str, quiet: u32) -> Result<(), MsgError> {
    let lock = inbox_sibling(agent_id, "waker")?;
    let start = Instant::now();
    loop {
        let Some(held) = try_entity_lock(&lock)? else {
            return Ok(());
        };
        // Inbox length, not unread count: an ack plus an arrival leave the count unchanged.
        let mut seen = 0;
        while start.elapsed() < WAKER_MAX {
            seen = inbox_len(agent_id)?;
            match wake_once(agent_id, quiet, None) {
                Ok(WakePlan::After(s)) => std::thread::sleep(Duration::from_secs(s.into())),
                Ok(WakePlan::TurnEnd) => std::thread::sleep(Duration::from_secs(quiet.into())),
                _ => break,
            }
        }
        drop(held);
        if start.elapsed() >= WAKER_MAX || inbox_len(agent_id)? <= seen {
            return Ok(());
        }
    }
}

/// Format a short digest for hooks (one line per message, capped).
pub fn format_unread_digest(msgs: &[Message]) -> String {
    if msgs.is_empty() {
        return String::new();
    }
    let mut lines = vec![format!(
        "cdamux: {} unread message(s) — run: cdamux msg read --ack",
        msgs.len()
    )];
    for m in msgs.iter().take(5) {
        let preview: String = m.text.chars().take(80).collect();
        lines.push(format!("- [{}] from {}: {}", m.kind, m.from, preview));
    }
    if msgs.len() > 5 {
        lines.push(format!("- …and {} more", msgs.len() - 5));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
    use crate::paths::TempHome;
    use crate::state::{initial_agent_value, state_set};

    // #550: a background helper must not keep a flock its caller held on an inherited fd.
    #[test]
    fn background_child_does_not_keep_inherited_flock() {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("orch.lock");
        let held = std::fs::File::create(&path).unwrap();
        let fd = held.as_raw_fd();
        // SAFETY: plain flock on an fd this test owns.
        assert_eq!(unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) }, 0);
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        // Like a shell `exec 8>lock`, but only in this child: dup2 leaves fd 8 inheritable
        // across exec. Clearing close-on-exec in the test process would leak the fd into
        // children of tests running on other threads.
        // SAFETY: dup2 is async-signal-safe.
        unsafe {
            cmd.pre_exec(move || {
                if libc::dup2(fd, 8) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        detach_background(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        drop(held);
        let probe = std::fs::File::open(&path).unwrap();
        // A child forked by a test on another thread holds a copy of `held` until its own
        // exec closes it: poll briefly. The leak this guards against lasts the 30 s sleep.
        let mut rc = -1;
        for _ in 0..100 {
            // SAFETY: as above.
            rc = unsafe { libc::flock(probe.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(rc, 0, "the background child still holds the caller's flock");
    }

    #[test]
    fn append_read_ack_round_trip() {
        TempHome::with(|home| {
            state_set(
                StateKind::Agents,
                "a-orch1",
                &initial_agent_value("a-orch1", "claude", "c-orch", "orchestrator", None),
            )
            .unwrap();
            state_set(
                StateKind::Agents,
                "a-work1",
                &initial_agent_value("a-work1", "claude", "c-w1", "worker", Some("a-orch1")),
            )
            .unwrap();

            let msg = Message {
                id: "m-test1".into(),
                ts: 1,
                from: "a-work1".into(),
                to: "a-orch1".into(),
                kind: "report".into(),
                text: "done".into(),
                r#ref: Some("/tmp/r.json".into()),
            };
            append_message(&msg).unwrap();
            assert!(home.join("inbox/a-orch1.jsonl").is_file());

            let unread = read_messages("a-orch1", false).unwrap();
            assert_eq!(unread.len(), 1);
            assert_eq!(unread[0].text, "done");
            assert_eq!(unread[0].r#ref.as_deref(), Some("/tmp/r.json"));

            let again = read_messages("a-orch1", true).unwrap();
            assert_eq!(again.len(), 1);
            assert!(read_messages("a-orch1", false).unwrap().is_empty());
            assert_eq!(
                fs::read_to_string(home.join("inbox/a-orch1.cursor"))
                    .unwrap()
                    .trim()
                    .parse::<u64>()
                    .unwrap(),
                home.join("inbox/a-orch1.jsonl").metadata().unwrap().len()
            );
        });
    }

    fn test_msg(id: String, to: &str) -> Message {
        Message {
            id,
            ts: 1,
            from: "a-x".into(),
            to: to.into(),
            kind: "report".into(),
            text: "t".repeat(200),
            r#ref: None,
        }
    }

    #[test]
    fn concurrent_appends_keep_every_line() {
        TempHome::with(|_| {
            const THREADS: usize = 8;
            const PER: usize = 200;
            std::thread::scope(|s| {
                for t in 0..THREADS {
                    s.spawn(move || {
                        for i in 0..PER {
                            append_message(&test_msg(format!("m-{t}-{i}"), "a-conc1")).unwrap();
                        }
                    });
                }
            });
            assert_eq!(read_inbox_all("a-conc1").unwrap().len(), THREADS * PER);
        });
    }

    #[test]
    fn ack_stops_before_partial_line() {
        TempHome::with(|home| {
            append_message(&test_msg("m-p1".into(), "a-part1")).unwrap();
            append_message(&test_msg("m-p2".into(), "a-part1")).unwrap();
            let inbox = home.join("inbox/a-part1.jsonl");
            let two_lines = inbox.metadata().unwrap().len();
            let third = serde_json::to_string(&test_msg("m-p3".into(), "a-part1")).unwrap();
            let (head, tail) = third.split_at(10);
            OpenOptions::new()
                .append(true)
                .open(&inbox)
                .unwrap()
                .write_all(head.as_bytes())
                .unwrap();

            let got = read_messages("a-part1", true).unwrap();
            assert_eq!(got.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m-p1", "m-p2"]);
            let cursor: u64 = fs::read_to_string(home.join("inbox/a-part1.cursor"))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            assert_eq!(cursor, two_lines);

            OpenOptions::new()
                .append(true)
                .open(&inbox)
                .unwrap()
                .write_all(format!("{tail}\n").as_bytes())
                .unwrap();
            let got = read_messages("a-part1", true).unwrap();
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].id, "m-p3");
            assert!(read_messages("a-part1", false).unwrap().is_empty());
        });
    }

    #[test]
    fn rejects_oversized_line() {
        TempHome::with(|_| {
            state_set(
                StateKind::Agents,
                "a-big1",
                &initial_agent_value("a-big1", "claude", "c-b", "orchestrator", None),
            )
            .unwrap();
            let big = "x".repeat(MAX_MSG_BYTES);
            let msg = Message {
                id: "m-big01".into(),
                ts: 1,
                from: "a-x".into(),
                to: "a-big1".into(),
                kind: "report".into(),
                text: big,
                r#ref: None,
            };
            assert_eq!(append_message(&msg), Err(MsgError::TooLarge));
        });
    }

    #[test]
    fn oldest_open_ask_skips_answered_and_keeps_elevate_until_named() {
        let m = |id: &str, ts, from: &str, to: &str, kind: &str, r: Option<&str>| Message {
            id: id.into(),
            ts,
            from: from.into(),
            to: to.into(),
            kind: kind.into(),
            text: String::new(),
            r#ref: r.map(Into::into),
        };
        let asks = [m("m-2", 20, "w", "o", "ask", None), m("m-1", 10, "w", "o", "ask", None)];
        let oldest = |asks: &[Message], answers: &[Message]| {
            oldest_open_ask("w", asks, answers).map(|a| a.id.clone())
        };
        assert_eq!(oldest(&asks, &[]).as_deref(), Some("m-1"), "two open: the oldest");
        let one = [m("m-3", 30, "o", "w", "answer", Some("m-1"))];
        assert_eq!(oldest(&asks, &one).as_deref(), Some("m-2"));
        let all = [m("m-4", 40, "o", "w", "answer", None)];
        assert_eq!(oldest(&asks, &all), None, "answered");
        let elevate = [m("m-5", 10, "w", "o", "elevate", None)];
        assert_eq!(oldest(&elevate, &all).as_deref(), Some("m-5"), "a plain reply does not answer it");
        assert_eq!(oldest(&elevate, &[m("m-6", 50, "o", "w", "answer", Some("m-5"))]), None);
    }

    #[test]
    fn answering_one_ask_leaves_the_other_open() {
        TempHome::with(|_| {
            for (id, role, parent) in [("a-o2", "orchestrator", None), ("a-w2", "worker", Some("a-o2"))] {
                state_set(StateKind::Agents, id, &initial_agent_value(id, "claude", id, role, parent)).unwrap();
            }
            for (id, ts) in [("m-q1", 1), ("m-q2", 2)] {
                append_message(&Message {
                    id: id.into(),
                    ts,
                    from: "a-w2".into(),
                    to: "a-o2".into(),
                    kind: "ask".into(),
                    text: id.into(),
                    r#ref: None,
                })
                .unwrap();
            }
            reply_to_ask_ref("a-w2", Some("m-q1"), "yes").unwrap();
            assert_eq!(pending_ask_of("a-w2").map(|a| a.id).as_deref(), Some("m-q2"));
        });
    }

    #[test]
    fn inbox_badges_unread_and_pending_ask() {
        TempHome::with(|_| {
            state_set(
                StateKind::Agents,
                "a-orchb",
                &initial_agent_value("a-orchb", "claude", "c-ob", "orchestrator", None),
            )
            .unwrap();
            state_set(
                StateKind::Agents,
                "a-wbad",
                &initial_agent_value("a-wbad", "claude", "c-wb", "worker", Some("a-orchb")),
            )
            .unwrap();
            assert_eq!(inbox_badges("a-orchb"), (0, false));
            append_message(&Message {
                id: "m-u1".into(),
                ts: 1,
                from: "a-wbad".into(),
                to: "a-orchb".into(),
                kind: "ask".into(),
                text: "pick one?".into(),
                r#ref: None,
            })
            .unwrap();
            assert_eq!(inbox_badges("a-orchb"), (1, false));
            assert_eq!(inbox_badges("a-wbad"), (0, true));
            assert!(has_pending_ask("a-wbad", "a-orchb"));
            reply_to_ask("a-wbad", "option A").unwrap();
            assert!(!has_pending_ask("a-wbad", "a-orchb"));
            assert_eq!(inbox_badges("a-wbad"), (1, false));
            // Orch still has the ask unread until ack; badge is unread only.
            assert_eq!(inbox_badges("a-orchb"), (1, false));
        });
    }

    #[test]
    fn ask_sets_sender_blocked_answer_clears() {
        TempHome::with(|_| {
            state_set(
                StateKind::Agents,
                "a-orch2",
                &initial_agent_value("a-orch2", "claude", "c-o2", "orchestrator", None),
            )
            .unwrap();
            state_set(
                StateKind::Agents,
                "a-ask1",
                &initial_agent_value("a-ask1", "claude", "c-a1", "worker", Some("a-orch2")),
            )
            .unwrap();

            // No live tmux: worker paste fails — exercise status only via apply + append.
            append_message(&Message {
                id: "m-ask01".into(),
                ts: 1,
                from: "a-ask1".into(),
                to: "a-orch2".into(),
                kind: "ask".into(),
                text: "which schema?".into(),
                r#ref: None,
            })
            .unwrap();
            apply_kind_status("ask", "a-ask1", "a-orch2").unwrap();
            assert_eq!(
                state_get(StateKind::Agents, "a-ask1").unwrap().unwrap()["status"],
                "blocked"
            );

            append_message(&Message {
                id: "m-ans01".into(),
                ts: 2,
                from: "a-orch2".into(),
                to: "a-ask1".into(),
                kind: "answer".into(),
                text: "use v2".into(),
                r#ref: None,
            })
            .unwrap();
            apply_kind_status("answer", "a-orch2", "a-ask1").unwrap();
            assert_eq!(
                state_get(StateKind::Agents, "a-ask1").unwrap().unwrap()["status"],
                "idle"
            );

            state_append(
                StateKind::Agents,
                "a-ask1",
                &json!({ "status": "working" }),
            )
            .unwrap();
            apply_kind_status("answer", "a-orch2", "a-ask1").unwrap();
            assert_eq!(
                state_get(StateKind::Agents, "a-ask1").unwrap().unwrap()["status"],
                "working"
            );
        });
    }

    /// Q21 truth table: when the wake line may be typed.
    #[test]
    fn wake_plan_truth_table() {
        use SessionState::*;
        use WakePlan::*;
        type Row = (bool, Option<&'static str>, Option<SessionState>, bool, Option<u32>, WakePlan);
        let q = 60;
        let rows: &[Row] = &[
            // Claude at rest (turn ended after its Stop hook): quiet window only.
            (true, Some("ended"), Some(Idle), false, Some(60), Now),
            (true, Some("ended"), Some(Idle), false, Some(4), After(56)), // answer inside the window
            (true, Some("ended"), Some(Blocked), false, Some(90), Now), // relay to a blocked worker
            (true, Some("ended"), Some(Done), false, Some(90), Now),
            (true, Some("ended"), Some(Idle), false, None, After(60)),
            (true, Some("ended"), Some(NeedsInput), false, Some(900), After(60)),
            (true, Some("ended"), Some(Working), false, Some(900), After(60)),
            // Claude mid-turn: the Stop hook delivers, whatever the status or pane (dialog).
            (true, Some("running"), Some(Working), false, Some(900), TurnEnd),
            (true, Some("running"), Some(NeedsInput), true, Some(900), TurnEnd),
            (true, Some("running"), Some(Blocked), false, Some(900), TurnEnd),
            // Claude with hooks but before its first prompt (startup dialogs): wait.
            (true, None, Some(Idle), false, Some(900), After(60)),
            // The CLI exited: the pane may be a shell.
            (true, Some("exited"), Some(Idle), false, Some(900), Never),
            (false, Some("exited"), Some(Idle), false, Some(900), Never),
            // No reliable turn signal (Claude without hooks, Cursor, codex, opencode):
            // idle / no status and a pane not waiting for an answer.
            (true, None, None, false, Some(60), Now),
            (false, None, Some(Idle), false, Some(61), Now),
            (false, Some("ended"), Some(Idle), false, Some(61), Now),
            (false, Some("ended"), Some(Working), false, Some(900), After(60)), // working still holds
            // A running turn is TurnEnd for every client that wrote `turn` (Cursor dialogs).
            (false, Some("running"), Some(Idle), false, Some(900), TurnEnd),
            (false, Some("running"), None, false, Some(900), TurnEnd),
            (false, Some("running"), Some(Done), false, Some(900), TurnEnd),
            (false, None, None, true, Some(900), After(60)), // pane looks like a prompt
            (false, None, Some(NeedsInput), false, Some(900), After(60)),
            (false, Some("ended"), Some(NeedsInput), false, Some(900), After(60)),
            // No turn: sticky done/error on a live pane is at rest like idle; blocked stays inbox.
            (false, None, Some(Blocked), false, Some(900), Never),
            (false, None, Some(Done), false, Some(900), Now),
            (false, None, Some(Error), false, Some(900), Now),
            (false, Some("ended"), Some(Done), false, Some(900), Now),
            (false, Some("ended"), Some(Error), false, Some(900), Now),
            (true, None, Some(Error), false, Some(900), After(60)),
        ];
        for &(claude, turn, status, pane_input, idle, want) in rows {
            let got = wake_plan(claude, turn, status, pane_input, idle, q, 0);
            assert_eq!(got, want, "claude={claude} turn={turn:?} status={status:?} input={pane_input} idle={idle:?}");
        }
    }

    /// ADR-023 rule 1 (F5): a keystroke younger than the presence window holds the wake
    /// line; an older one, or no attached client, leaves the plan unchanged.
    #[test]
    fn wake_plan_presence_rows() {
        use SessionState::*;
        use WakePlan::*;
        let (q, window) = (60, 30);
        // (client_idle, pane idle, want) for a Claude agent at rest.
        let rows: &[(Option<u32>, Option<u32>, WakePlan)] = &[
            (Some(0), Some(900), After(30)),  // typing now: After(presence)
            (Some(25), Some(900), After(5)),  // last key 25 s ago
            (Some(29), Some(900), After(1)),
            (Some(30), Some(900), Now),       // window over: today's rule
            (Some(400), Some(900), Now),      // client attached but quiet
            (None, Some(900), Now),           // no attached client: today's rule
            (Some(10), Some(10), After(50)),  // the longer of presence and pane quiet
            (Some(0), Some(50), After(30)),
            (None, Some(10), After(50)),
        ];
        for &(client, idle, want) in rows {
            let p = presence_hold(client, window);
            let got = wake_plan(true, Some("ended"), Some(Idle), false, idle, q, p);
            assert_eq!(got, want, "client={client:?} idle={idle:?}");
        }
        // Presence never turns TurnEnd / Never into a typed wake, nor shortens a hold.
        assert_eq!(wake_plan(true, Some("running"), Some(Working), false, Some(900), q, 30), TurnEnd);
        assert_eq!(wake_plan(true, Some("exited"), Some(Idle), false, Some(900), q, 30), Never);
        assert_eq!(wake_plan(false, None, Some(Blocked), false, Some(900), q, 30), Never);
        assert_eq!(wake_plan(true, Some("ended"), Some(Working), false, Some(900), q, 5), After(60));
        // A window of 0 turns the hold off.
        assert_eq!(presence_hold(Some(0), 0), 0);
    }

    /// GO 1 (#278): which unread kinds are due, and when.
    #[test]
    fn wake_policy_holds_done_and_report_only() {
        let p = WakePolicy { done_secs: 300, report_secs: 1800 };
        let m = |kind: &str, ts: u64| Message { kind: kind.into(), ts, ..test_msg("m-h".into(), "a-h") };
        let now = 10_000;
        assert_eq!(p.hold(&[], now), 0);
        for urgent in ["ask", "error", "answer", "relay"] {
            assert_eq!(p.hold(&[m(urgent, now)], now), 0, "{urgent}");
        }
        assert_eq!(p.hold(&[m("done", now)], now), 300);
        assert_eq!(p.hold(&[m("done", now - 300)], now), 0);
        // The oldest done opens the batch; later ones ride its wake.
        assert_eq!(p.hold(&[m("done", now - 200), m("done", now)], now), 100);
        // A report never wakes on its own before its ceiling, but rides anything due.
        assert_eq!(p.hold(&[m("report", now)], now), 1800);
        assert_eq!(p.hold(&[m("report", now - 1800)], now), 0);
        assert_eq!(p.hold(&[m("report", now), m("done", now - 290)], now), 10);
        assert_eq!(p.hold(&[m("report", now), m("done", now), m("ask", now)], now), 0);
        // 0 = that kind wakes at once; a clock that went backwards never underflows.
        assert_eq!(WakePolicy { done_secs: 0, report_secs: 0 }.hold(&[m("done", now), m("report", now)], now), 0);
        assert_eq!(p.hold(&[m("done", now + 50)], now), 350);
    }

    /// GO 7: what reaches the human's journal from an orchestrator inbox.
    #[test]
    fn journal_skips_reports_and_worker_dones() {
        TempHome::with(|home| {
            for (id, role, parent) in [
                ("a-jg", "orchestrator", None),
                ("a-jp", "orchestrator", Some("a-jg")),
                ("a-jw", "worker", Some("a-jg")),
            ] {
                state_set(StateKind::Agents, id, &json!({"id": id, "role": role, "parent": parent}))
                    .unwrap();
            }
            for (from, kind, text) in [
                ("a-jw", "report", "progress"),
                ("a-jw", "done", "worker-done"),
                ("a-jw", "ask", "which-db"),
                ("a-jw", "error", "boom"),
                ("a-jp", "done", "batch-done"),
            ] {
                msg_send(from, "a-jg", kind, text, None, Some(None)).unwrap();
            }
            let journal = fs::read_to_string(home.join("events.jsonl")).unwrap();
            let msgs: Vec<&str> = journal.lines().filter(|l| l.contains("\"type\":\"msg\"")).collect();
            assert_eq!(msgs.len(), 3, "{journal}");
            for kept in ["which-db", "boom", "batch-done"] {
                assert!(journal.contains(kept), "{kept}: {journal}");
            }
            // The inbox still holds all five: only the journal copy is dropped.
            assert_eq!(read_messages("a-jg", false).unwrap().len(), 5);
        });
    }

    /// #653: each answered ask is closed once, by one line naming who answered, and the same
    /// lines come out of the feed file and of the event log.
    #[test]
    fn answered_asks_are_closed_in_the_feed_and_the_log() {
        TempHome::with(|_| {
            for (id, role, parent) in [("a-ro", "orchestrator", None), ("a-rw", "worker", Some("a-ro"))] {
                state_set(StateKind::Agents, id, &json!({"id": id, "role": role, "parent": parent})).unwrap();
            }
            let send = |from: &str, to: &str, kind: &str, text: &str, r: Option<&str>| {
                msg_send(from, to, kind, text, r, Some(None)).unwrap().message
            };
            let ask = |text: &str| send("a-rw", "a-ro", "ask", text, None).id;
            // The closing lines, without `cursor` and `ts`: the file and the log set their own.
            let closing = |items: Vec<serde_json::Value>| -> Vec<serde_json::Value> {
                let mut lines: Vec<_> = items.into_iter().filter(|v| v.get("answered_by").is_some()).collect();
                for v in &mut lines {
                    v.as_object_mut().unwrap().retain(|k, _| k != "cursor" && k != "ts");
                }
                lines
            };
            let feed = || closing(crate::events::read_events(0).unwrap());

            let one = ask("which schema?");
            send("a-ro", "a-rw", "report", "looking", None);
            assert!(feed().is_empty(), "a report answers nothing");
            let ans = send("a-ro", "a-rw", "answer", "secret v2", Some(&one));
            let want = json!({
                "v": 1, "type": "msg", "id": ans.id, "from": "a-ro", "to": "a-ro",
                "kind": "answer", "ref": one, "answered_by": {"id": "a-ro", "role": "orchestrator"},
            });
            assert_eq!(feed(), [want]);
            // A second answer to a closed ask, and a ref that is no ask, close nothing.
            send("a-ro", "a-rw", "answer", "really v2", Some(&one));
            send("a-ro", "a-rw", "answer", "?", Some("m-zzzzz"));
            assert_eq!(feed().len(), 1);

            // No ref: every open ask, one line each. A human typing in Fleet is named so.
            let (two, three) = (ask("branch?"), ask("remote?"));
            send("a-ro", "a-rw", "relay", "main, origin", None);
            let refs: Vec<String> = feed()[1..].iter().map(|v| v["ref"].as_str().unwrap().into()).collect();
            assert_eq!(refs, [two, three]);

            // Another worker: the loose relay above would close an ask of the same second.
            state_set(StateKind::Agents, "a-rx", &json!({"id": "a-rx", "role": "worker", "parent": "a-ro"})).unwrap();
            let four = send("a-rx", "a-ro", "ask", "deploy?", None).id;
            reply_to_ask_ref("a-rx", Some(&four), "no").unwrap();
            let last = feed().pop().unwrap();
            assert_eq!((&last["ref"], &last["answered_by"]), (&json!(four), &json!({"id": "human", "role": "human"})));
            assert_eq!(last["from"], "human", "not the orchestrator it is sent for");

            // The event log gives the same lines, and the answer stays in the worker's inbox only.
            let view = crate::fold::V1View::new(0).unwrap().poll().unwrap();
            assert!(view.iter().filter(|v| v["kind"] == "ask").all(|v| v["needs_human"] == false), "{view:?}");
            assert_eq!(closing(view), feed());
            assert!(read_inbox_all("a-ro").unwrap().iter().all(|m| m.kind == "ask"));
            let items = crate::events::read_events(0).unwrap();
            let asks: Vec<_> = items.iter().filter(|v| v["kind"] == "ask").collect();
            assert!(asks.len() == 4 && asks.iter().all(|v| v["needs_human"] == false), "{asks:?}");
        });
    }

    #[test]
    fn relay_to_a_done_agent_is_flagged_and_still_delivered() {
        TempHome::with(|_| {
            state_set(StateKind::Agents, "a-fo", &json!({"id": "a-fo", "role": "orchestrator"})).unwrap();
            state_set(StateKind::Agents, "a-fw", &json!({"id": "a-fw", "role": "worker", "status": "working"}))
                .unwrap();
            let send = |kind: &str| msg_send("a-fo", "a-fw", kind, "more", None, Some(None)).unwrap();
            assert_eq!(send("relay").target_done_secs, None, "working target");
            state_append(StateKind::Agents, "a-fw", &json!({"status": "done"})).unwrap();
            assert_eq!(send("report").target_done_secs, None, "only relay / answer");
            assert!(send("answer").target_done_secs.is_some_and(|s| s < 60));
            // The answer lifted done to idle (ADR-018 #444): the next relay is not flagged.
            assert_eq!(send("relay").target_done_secs, None);
            assert_eq!(read_messages("a-fw", false).unwrap().len(), 4);
        });
    }

    #[test]
    fn say_paste_requires_finished_turn_and_quiet() {
        for s in [SessionState::Idle, SessionState::Done, SessionState::Error] {
            assert!(should_paste(Some(s), Some(10), 10));
            assert!(!should_paste(Some(s), Some(5), 10));
        }
        for s in [SessionState::Working, SessionState::NeedsInput, SessionState::Blocked] {
            assert!(!should_paste(Some(s), Some(60), 10));
        }
        assert!(should_paste(None, Some(60), 10));
        assert!(!should_paste(None, Some(5), 10));
        assert!(!should_paste(Some(SessionState::Idle), None, 10));
    }

    #[test]
    fn wake_text_is_fixed_and_counts() {
        assert_eq!(wake_text(1, true), "📨 1 message");
        assert_eq!(wake_text(3, true), "📨 3 messages");
        assert_eq!(wake_text(1, false), "📨 1 message — cdamux msg read --ack");
    }

    #[test]
    fn delivery_words() {
        let words: Vec<_> = [Delivery::Woken, Delivery::Scheduled, Delivery::TurnEnd, Delivery::Inbox]
            .iter()
            .map(|d| d.as_str())
            .collect();
        assert_eq!(words, ["woken", "scheduled", "turn-end", "inbox"]);
    }

    #[test]
    fn msg_ids_are_time_prefixed_and_distinct() {
        assert_eq!(base36_secs(1_704_067_200), "000000");
        assert_eq!(base36_secs(1_704_067_200 + 36), "000010");
        assert!(base36_secs(now_ts()) > base36_secs(now_ts() - 86_400));
        let ids: std::collections::HashSet<_> = (0..50).filter_map(|_| generate_msg_id()).collect();
        assert_eq!(ids.len(), 50);
        assert!(ids.iter().all(|id| id.len() == 13 && id.starts_with("m-") && valid_state_id(id)));
    }

    #[test]
    fn read_max_bytes_acks_only_what_it_returns() {
        TempHome::with(|_| {
            let mut ends = vec![];
            for i in 0..3 {
                ends.push(append_message(&test_msg(format!("m-mx{i}"), "a-mx")).unwrap() as usize);
            }
            // Budget fits the first line only.
            let got = read_messages_max("a-mx", true, Some(ends[0] + 1)).unwrap();
            assert_eq!(got.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m-mx0"]);
            // A budget smaller than one line still returns one (never stuck).
            assert_eq!(read_messages_max("a-mx", true, Some(1)).unwrap()[0].id, "m-mx1");
            assert_eq!(read_messages("a-mx", true).unwrap()[0].id, "m-mx2");
            assert_eq!(unread_count("a-mx").unwrap(), 0);
        });
    }

    #[test]
    fn msg_send_refuses_control_characters() {
        TempHome::with(|_| {
            state_set(StateKind::Agents, "a-cc1", &json!({"id": "a-cc1", "role": "worker"})).unwrap();
            for bad in ["\x1b[31mred", "a\rb", "  "] {
                let e = msg_send("a-x", "a-cc1", "relay", bad, None, Some(None)).unwrap_err();
                assert!(matches!(e, MsgError::Invalid(_)), "{bad:?}: {e}");
            }
            assert!(msg_send("a-x", "a-cc1", "relay", "two\nlines\tok", None, Some(None)).is_ok());
        });
    }

    /// ADR-023 guard 6a (F8): an identical unread repeat is refused and changes nothing.
    #[test]
    fn identical_repeat_is_refused_and_inbox_unchanged() {
        TempHome::with(|home| {
            state_set(StateKind::Agents, "a-ro", &json!({"id": "a-ro", "role": "orchestrator"})).unwrap();
            state_set(StateKind::Agents, "a-rw", &json!({"id": "a-rw", "role": "worker", "status": "working"}))
                .unwrap();
            let send = |kind: &str, text: &str| msg_send("a-rw", "a-ro", kind, text, None, Some(None));
            let first = send("relay", "thanks!").unwrap().message.id;
            let inbox = fs::read_to_string(home.join("inbox/a-ro.jsonl")).unwrap();
            let e = send("relay", "thanks!").unwrap_err();
            assert_eq!(e, MsgError::Refused(format!("repeats unread {first} (same kind and text)")));
            assert_eq!(fs::read_to_string(home.join("inbox/a-ro.jsonl")).unwrap(), inbox);
            // No side effect either: a refused ask does not set the sender blocked.
            send("ask", "which db?").unwrap();
            state_append(StateKind::Agents, "a-rw", &json!({"status": "working"})).unwrap();
            assert!(matches!(send("ask", "which db?"), Err(MsgError::Refused(_))));
            assert_eq!(state_get(StateKind::Agents, "a-rw").unwrap().unwrap()["status"], "working");
            // ask / error with a new text pass; so does the same text once another line
            // came in between, or once the recipient acked.
            send("ask", "which db, really?").unwrap();
            send("error", "boom").unwrap();
            send("relay", "thanks!").unwrap();
            read_messages("a-ro", true).unwrap();
            send("relay", "thanks!").unwrap();
        });
    }

    /// ADR-023 guard 6a (F8): N + 1 unread lines from one sender are refused, except an
    /// `ask` / `error`; the recipient's ack lets the sender resume; other senders are not
    /// affected.
    #[test]
    fn sender_cap_refuses_until_ack() {
        TempHome::with(|_| {
            std::env::set_var("CDAMUX_SENDER_MAX_UNREAD", "3");
            state_set(StateKind::Agents, "a-co", &json!({"id": "a-co", "role": "orchestrator"})).unwrap();
            let send = |from: &str, kind: &str, i: u32| {
                msg_send(from, "a-co", kind, &format!("line {i}"), None, Some(None))
            };
            for i in 0..3 {
                send("a-cw", "report", i).unwrap();
            }
            for kind in ["report", "done", "relay", "answer"] {
                let e = send("a-cw", kind, 9).unwrap_err();
                assert_eq!(e, MsgError::Refused("3 unread lines from a-cw already (max 3)".into()), "{kind}");
            }
            // The urgent lane passes the cap (the dedupe still holds it).
            send("a-cw", "ask", 7).unwrap();
            send("a-cw", "error", 8).unwrap();
            assert!(matches!(send("a-cw", "error", 8), Err(MsgError::Refused(_))));
            send("a-cx", "ask", 0).unwrap();
            assert_eq!(read_messages("a-co", true).unwrap().len(), 6);
            send("a-cw", "report", 4).unwrap();
            std::env::set_var("CDAMUX_SENDER_MAX_UNREAD", "0");
            for i in 5..10 {
                send("a-cw", "report", i).unwrap();
            }
            std::env::remove_var("CDAMUX_SENDER_MAX_UNREAD");
        });
    }

    /// A run writes heartbeats into its own parent inbox every 300 s: after a long
    /// absence its run-end line must still land (a refused one is never retried).
    #[test]
    fn self_notes_are_not_capped() {
        TempHome::with(|_| {
            std::env::remove_var("CDAMUX_SENDER_MAX_UNREAD");
            state_set(StateKind::Agents, "a-so", &json!({"id": "a-so", "role": "orchestrator"})).unwrap();
            for i in 0..25 {
                msg_send("a-so", "a-so", "report", &format!("heartbeat {i}"), None, Some(None)).unwrap();
            }
            msg_send("a-so", "a-so", "report", "run r-1 finished", None, Some(None)).unwrap();
            msg_send("a-so", "a-so", "error", "run r-1 blocked", None, Some(None)).unwrap();
            assert_eq!(read_messages("a-so", false).unwrap().len(), 27);
        });
    }

    #[test]
    fn sender_bound_rules() {
        let m = |id: &str, from: &str, kind: &str, text: &str, r: Option<&str>| Message {
            id: id.into(),
            ts: 0,
            from: from.into(),
            to: "a-o".into(),
            kind: kind.into(),
            text: text.into(),
            r#ref: r.map(str::to_string),
        };
        let unread = [m("m-1", "a-w", "ask", "q", None), m("m-2", "a-x", "ask", "q", None)];
        let bound = |from, kind, text, max| sender_bound(&unread, &m("m-new", from, kind, text, None), max);
        // The repeat is checked against the sender's own newest line only.
        assert!(bound("a-w", "ask", "q", 0).is_some());
        assert!(bound("a-w", "ask", " q\n", 0).is_some(), "whitespace is not a new line");
        assert_eq!(bound("a-w", "error", "q", 0), None);
        assert_eq!(bound("a-y", "ask", "q", 1), None);
        // The cap: an ask / error and a note to the sender's own inbox always pass it.
        assert!(bound("a-w", "report", "other", 1).is_some());
        assert_eq!(bound("a-w", "report", "other", 2), None);
        assert_eq!(bound("a-w", "ask", "other", 1), None);
        assert_eq!(bound("a-w", "error", "other", 1), None);
        let to_self = Message { to: "a-w".into(), ..m("m-new", "a-w", "report", "other", None) };
        assert_eq!(sender_bound(&unread, &to_self, 1), None);
        // One answer text to two different asks (`msg answer`) is not a repeat.
        let answered = [m("m-3", "a-o", "answer", "yes", Some("m-a1"))];
        assert_eq!(sender_bound(&answered, &m("m-4", "a-o", "answer", "yes", Some("m-a2")), 0), None);
        assert!(sender_bound(&answered, &m("m-4", "a-o", "answer", "yes", Some("m-a1")), 0).is_some());
    }

    #[test]
    fn done_and_error_set_sender_status_sticky() {
        TempHome::with(|_| {
            let orch = json!({
                "id": "a-orchd", "client": "claude", "host": "missing-session",
                "role": "orchestrator", "status": "working"
            });
            state_set(StateKind::Agents, "a-orchd", &orch).unwrap();
            let status =
                |id: &str| state_get(StateKind::Agents, id).unwrap().unwrap()["status"].clone();
            for (id, kind, before, after) in [
                ("a-wd1", "done", "working", "done"),
                ("a-wd2", "error", "idle", "error"),
                // A blocked run is sent as kind=error: blocked stays.
                ("a-wd3", "error", "blocked", "blocked"),
                // A worker that asked, then finished anyway: its own done wins.
                ("a-wd4", "done", "blocked", "done"),
                ("a-wd5", "done", "error", "error"),
            ] {
                state_set(
                    StateKind::Agents,
                    id,
                    &json!({ "id": id, "role": "worker", "parent": "a-orchd", "status": before }),
                )
                .unwrap();
                msg_send(id, "a-orchd", kind, "x", None, Some(None)).unwrap();
                assert_eq!(status(id), after, "{id}");
            }
            assert_eq!(status("a-orchd"), "working");
        });
    }

    #[test]
    fn resolve_by_host_name() {
        TempHome::with(|_| {
            state_set(
                StateKind::Agents,
                "a-host1",
                &initial_agent_value("a-host1", "cursor", "fleet-demo", "orchestrator", None),
            )
            .unwrap();
            assert_eq!(resolve_agent_id("fleet-demo").unwrap(), "a-host1");
            assert_eq!(resolve_agent_id("a-host1").unwrap(), "a-host1");
        });
    }

    #[test]
    fn resolve_name_ambiguous_unless_caller_child() {
        TempHome::with(|_| {
            state_set(
                StateKind::Agents,
                "a-o1",
                &initial_agent_value("a-o1", "claude", "c-o1", "orchestrator", None),
            )
            .unwrap();
            state_set(
                StateKind::Agents,
                "a-o2",
                &initial_agent_value("a-o2", "claude", "c-o2", "orchestrator", None),
            )
            .unwrap();
            state_set(
                StateKind::Agents,
                "a-w1",
                &json!({
                    "id": "a-w1",
                    "client": "claude",
                    "host": "c-w1",
                    "role": "worker",
                    "name": "api",
                    "parent": "a-o1",
                    "run": "r-1",
                    "status": "idle"
                }),
            )
            .unwrap();
            state_set(
                StateKind::Agents,
                "a-w2",
                &json!({
                    "id": "a-w2",
                    "client": "claude",
                    "host": "c-w2",
                    "role": "worker",
                    "name": "api",
                    "parent": "a-o2",
                    "run": "r-2",
                    "status": "idle"
                }),
            )
            .unwrap();

            std::env::remove_var("CDAMUX_AGENT_ID");
            assert_eq!(
                resolve_agent_id("api"),
                Err(MsgError::Ambiguous("api".into()))
            );

            std::env::set_var("CDAMUX_AGENT_ID", "a-o1");
            assert_eq!(resolve_agent_id("api").unwrap(), "a-w1");
            std::env::set_var("CDAMUX_AGENT_ID", "a-o2");
            assert_eq!(resolve_agent_id("api").unwrap(), "a-w2");
            std::env::remove_var("CDAMUX_AGENT_ID");
        });
    }

    #[test]
    fn msg_send_delivery_without_live_pane() {
        TempHome::with(|_| {
            let to = |id: &str, extra: serde_json::Value| {
                let mut v = json!({"id": id, "client": "claude", "role": "worker", "parent": "a-o"});
                v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
                state_set(StateKind::Agents, id, &v).unwrap();
            };
            let send = |id: &str, idle| msg_send("a-o", id, "relay", "hi", None, idle).unwrap();
            // No host, or a gone pane, whatever the turn: inbox only, no waker.
            // (Live panes: tests/delivery_tmux.rs in cdamux-cli.)
            to("a-nh", json!({"status": "idle"}));
            assert_eq!(send("a-nh", Some(Some(900))).delivery, Delivery::Inbox);
            to("a-mt", json!({"host": "missing-session", "status": "blocked", "turn": "running"}));
            assert_eq!(send("a-mt", Some(Some(900))).delivery, Delivery::Inbox);
            to("a-nq", json!({"host": "missing-session", "status": "idle", "turn": "ended"}));
            assert_eq!(send("a-nq", Some(Some(3))).delivery, Delivery::Inbox);
            assert_eq!(read_messages("a-nq", false).unwrap().len(), 1);
        });
    }

    #[test]
    fn relay_and_answer_lift_blocked_and_answer_the_ask() {
        TempHome::with(|_| {
            for id in ["a-ob", "a-wb"] {
                let role = if id == "a-ob" { "orchestrator" } else { "worker" };
                state_set(StateKind::Agents, id, &json!({"id": id, "role": role, "parent": "a-ob"}))
                    .unwrap();
            }
            let status = || state_get(StateKind::Agents, "a-wb").unwrap().unwrap()["status"].clone();
            msg_send("a-wb", "a-ob", "ask", "which db?", None, Some(None)).unwrap();
            assert_eq!(status(), "blocked");
            assert!(has_pending_ask("a-wb", "a-ob"));
            // A plain report does not answer.
            msg_send("a-ob", "a-wb", "report", "fyi", None, Some(None)).unwrap();
            assert_eq!(status(), "blocked");
            msg_send("a-ob", "a-wb", "relay", "postgres", None, Some(None)).unwrap();
            assert_eq!(status(), "idle");
            assert!(!has_pending_ask("a-wb", "a-ob"));
        });
    }

    #[test]
    fn relay_and_answer_lift_done_and_error_to_idle() {
        TempHome::with(|_| {
            state_set(
                StateKind::Agents,
                "a-od",
                &json!({"id": "a-od", "role": "orchestrator"}),
            )
            .unwrap();
            for (id, before, kind) in [("a-wdone", "done", "relay"), ("a-werr", "error", "answer")] {
                state_set(
                    StateKind::Agents,
                    id,
                    &json!({"id": id, "role": "worker", "parent": "a-od", "status": before}),
                )
                .unwrap();
                msg_send("a-od", id, kind, "continue", None, Some(None)).unwrap();
                assert_eq!(
                    state_get(StateKind::Agents, id).unwrap().unwrap()["status"],
                    "idle",
                    "{id}"
                );
            }
        });
    }

    #[test]
    fn digest_format() {
        let msgs = vec![Message {
            id: "m-1".into(),
            ts: 1,
            from: "a-w".into(),
            to: "a-o".into(),
            kind: "done".into(),
            text: "ok".into(),
            r#ref: None,
        }];
        let d = format_unread_digest(&msgs);
        assert!(d.contains("1 unread"));
        assert!(d.contains("cdamux msg read --ack"));
        assert!(d.contains("[done] from a-w: ok"));
    }
}

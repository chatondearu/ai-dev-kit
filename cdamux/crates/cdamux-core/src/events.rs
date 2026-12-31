//! Read-only events feed: append-only `$CDAMUX_HOME/events.jsonl` journal (ADR-011 §2).
//! Schema `v: 1` in `docs/events.md`. Writers are fail-open: a journal error never
//! breaks `msg send`, a state write or a hook. Readers never touch inbox cursors.

use crate::msg::Message;
use crate::paths::cdamux_home;
use crate::session_links::read_tail;
use crate::state::{state_append, state_get, with_entity_lock, StateKind};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

pub const EVENTS_SCHEMA_VERSION: u64 = 1;
/// `reply` / `agent_reply` text cap (bytes, cut on a char boundary); longer text sets
/// `truncated: true`. A `reply` keeps the start of the text, an `agent_reply` its end.
pub const MAX_REPLY_BYTES: usize = 8 * 1024;
/// Item type of a worker's or plain agent's turn-end text.
const AGENT_REPLY: &str = "agent_reply";
/// How an `agent_reply` line reads in the journal (inside a string the quotes are escaped).
const AGENT_REPLY_MARK: &[u8] = br#""type":"agent_reply""#;
/// The live segment rotates to `events.1.jsonl` past this size; two segments are kept.
const SEGMENT_MAX_BYTES: u64 = 2 * 1024 * 1024;
/// Transcript bytes read at turn end to find the last turn's assistant text.
const REPLY_TRANSCRIPT_TAIL_BYTES: u64 = 512 * 1024;
/// Bytes read from a segment end to find its last cursor (one line is ≤ ~9 KiB).
const LAST_CURSOR_TAIL_BYTES: u64 = 64 * 1024;

/// Exit code of `cdamux events` when it refuses `--since` ([`EventsError::is_cursor_refused`]);
/// stderr then starts with `events: cursor refused: `. Pinned for clients (`docs/events.md`).
pub const EXIT_CURSOR_REFUSED: u8 = 3;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EventsError {
    #[error("invalid cursor '{0}'")]
    BadCursor(String),
    #[error("cursor {since} expired: oldest retained item is {oldest}; replay with --since 0")]
    Expired { since: u64, oldest: u64 },
    #[error("cursor {since} is ahead of the journal (last item {last}); was it reset? replay with --since 0")]
    Ahead { since: u64, last: u64 },
    #[error("io: {0}")]
    Io(String),
}

impl EventsError {
    /// The cursor itself is refused (expired, or ahead of a reset journal), not an I/O error.
    pub fn is_cursor_refused(&self) -> bool {
        matches!(self, EventsError::Expired { .. } | EventsError::Ahead { .. })
    }
}

impl From<io::Error> for EventsError {
    fn from(e: io::Error) -> Self {
        EventsError::Io(e.to_string())
    }
}

fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn journal_path() -> io::Result<PathBuf> {
    cdamux_home().map(|h| h.join("events.jsonl")).ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "CDAMUX_HOME / XDG_STATE_HOME / HOME unset")
    })
}

fn rotated_path(live: &Path) -> PathBuf {
    live.with_file_name("events.1.jsonl")
}

fn line_cursor(v: &Value) -> Option<u64> {
    v.get("cursor")?.as_str()?.parse().ok()
}

/// Cursor of the last parseable line of `path` (`None`: missing or no item).
fn last_cursor(path: &Path) -> io::Result<Option<u64>> {
    let tail = match read_tail(path, LAST_CURSOR_TAIL_BYTES) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    Ok(tail
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok().as_ref().and_then(line_cursor)))
}

fn ends_without_newline(path: &Path) -> io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = match std::fs::File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        r => r?,
    };
    if f.metadata()?.len() == 0 {
        return Ok(false);
    }
    let mut last = [0u8; 1];
    f.seek(SeekFrom::End(-1))?;
    f.read_exact(&mut last)?;
    Ok(last[0] != b'\n')
}

fn is_agent_reply_line(line: &[u8]) -> bool {
    line.windows(AGENT_REPLY_MARK.len()).any(|w| w == AGENT_REPLY_MARK)
}

/// Bytes of a segment held by `agent_reply` lines.
fn agent_reply_bytes(segment: &[u8]) -> u64 {
    segment
        .split_inclusive(|&b| b == b'\n')
        .filter(|l| is_agent_reply_line(l))
        .map(|l| l.len() as u64)
        .sum()
}

/// `segment` without its oldest `agent_reply` lines, so that at most `keep` bytes of them
/// remain. Every other line stays, and so does the first one: it is the oldest cursor.
fn drop_old_agent_replies(segment: &[u8], keep: u64) -> Vec<u8> {
    let mut excess = agent_reply_bytes(segment).saturating_sub(keep);
    let mut out = Vec::with_capacity(segment.len());
    for (i, line) in segment.split_inclusive(|&b| b == b'\n').enumerate() {
        if i > 0 && excess > 0 && is_agent_reply_line(line) {
            excess = excess.saturating_sub(line.len() as u64);
        } else {
            out.extend_from_slice(line);
        }
    }
    out
}

/// Append one item under the journal lock; returns its cursor. The cursor is a
/// sequence number kept across rotation (read back from the last line).
///
/// `agent_reply` lines do not count towards `segment_max`, so they never push an
/// orchestrator's history out; past `segment_max` of their own, the oldest are dropped.
fn append_at(live: &Path, mut item: Map<String, Value>, segment_max: u64) -> io::Result<u64> {
    with_entity_lock(live, || {
        let old = rotated_path(live);
        let last = match last_cursor(live)? {
            Some(c) => c,
            None => last_cursor(&old)?.unwrap_or(0),
        };
        if std::fs::metadata(live).is_ok_and(|m| m.len() >= segment_max) {
            let segment = std::fs::read(live)?;
            let replies = agent_reply_bytes(&segment);
            if segment.len() as u64 - replies >= segment_max {
                std::fs::rename(live, &old)?;
            } else if replies >= segment_max && item.get("type").is_some_and(|t| t == AGENT_REPLY) {
                crate::state::write_atomic(live, &drop_old_agent_replies(&segment, segment_max / 2))?;
            }
        }
        let cursor = last + 1;
        let mut obj = Map::new();
        obj.insert("v".into(), json!(EVENTS_SCHEMA_VERSION));
        obj.insert("cursor".into(), json!(cursor.to_string()));
        obj.append(&mut item);
        // A torn last line (failed write) stays its own unparseable line.
        let sep = if ends_without_newline(live)? { "\n" } else { "" };
        let mut f = crate::paths::private_file_options().append(true).open(live)?;
        f.write_all(format!("{sep}{}\n", Value::Object(obj)).as_bytes())?;
        Ok(cursor)
    })
}

/// Fail-open append of one item (`type`, `ts` and the type's fields); `false` when
/// the journal could not be written.
pub fn emit(item: Value) -> bool {
    // Every feed item is also a `v: 2` event (ADR-027); the two writes are independent.
    crate::log::mirror_v1(&item);
    let (Ok(live), Value::Object(map)) = (journal_path(), item) else {
        return false;
    };
    append_at(&live, map, SEGMENT_MAX_BYTES).is_ok()
}

/// `msg` item for a message appended to an orchestrator's inbox.
pub fn emit_msg(m: &Message) {
    let mut item = json!({
        "type": "msg", "ts": m.ts, "id": m.id, "from": m.from, "to": m.to,
        "kind": m.kind, "text": m.text,
    });
    if let Some(r) = &m.r#ref {
        item["ref"] = json!(r);
    }
    if let Some(h) = needs_human(&m.kind) {
        item["needs_human"] = json!(h);
    }
    emit(item);
}

/// `msg` item for the human about `m.to`, which has no parent: in the feed only, never an
/// inbox line, also in the projections rebuilt from the log (`msg.alert`).
pub(crate) fn emit_alert(m: &Message) {
    emit(json!({
        "type": "msg", "ts": m.ts, "id": m.id, "from": m.from, "to": m.to,
        "kind": m.kind, "text": m.text, "no_inbox": true,
    }));
}

/// `needs_human` of an ask line, `None` for any other kind: an `elevate` is answerable by a
/// human only (#663); a plain `ask` is its orchestrator's to answer (#653).
pub(crate) fn needs_human(kind: &str) -> Option<bool> {
    crate::msg::is_ask_kind(kind).then_some(kind == "elevate")
}

/// `msg` item that closes `ask` (#653): `to` is the asked orchestrator and `ref` the ask id,
/// whatever inbox `answer` went to. `by`: id and role of who answered; its id is also `from`,
/// since `answer.from` is the orchestrator even when a human answered in its name. The
/// answer's text stays in the worker's inbox.
pub(crate) fn emit_answered(ask: &Message, answer: &Message, by: (&str, &str)) {
    emit(json!({
        "type": "msg", "ts": answer.ts, "id": answer.id, "from": by.0, "to": ask.to,
        "kind": "answer", "ref": ask.id, "answered_by": { "id": by.0, "role": by.1 },
    }));
}

/// `status` item when an agent record's `status` changes (`record`: the merged record).
pub fn emit_status(agent: &str, status: &str, prev: Option<&str>, record: &Value) {
    let mut item = json!({
        "type": "status", "ts": now_ts(), "agent": agent, "status": status, "prev": prev,
    });
    for key in ["role", "parent"] {
        if let Some(v) = record.get(key).and_then(Value::as_str) {
            item[key] = json!(v);
        }
    }
    emit(item);
}

/// Additive `board.card` (schema `v: 1`). `live` is the snapshot object or `null`.
pub fn emit_board_card(
    card: &str,
    column: &str,
    foam_status: &str,
    live: &Value,
    pr: Option<u32>,
) {
    let mut item = json!({
        "type": "board.card", "ts": now_ts(),
        "card": card, "column": column, "foam_status": foam_status, "live": live,
    });
    if let Some(n) = pr {
        item["pr"] = json!(n);
    }
    emit(item);
}

/// Additive `board.scope` when the Fleet Board tab cycles scope (`card` is always null).
pub fn emit_board_scope(scope: &str) {
    emit(json!({
        "type": "board.scope", "ts": now_ts(), "card": Value::Null, "scope": scope,
    }));
}

/// Lifecycle verbs of a `lifecycle` item (#398).
pub const LIFECYCLE_EVENTS: &[&str] = &["spawn", "finalize", "dismiss", "kill", "archive"];

/// `lifecycle` item: `event` is one of [`LIFECYCLE_EVENTS`] for agent `agent`
/// (`record`: its document, for `role` / `parent` / `host`; `None` when unknown).
pub fn emit_lifecycle(event: &str, agent: &str, record: Option<&Value>) {
    debug_assert!(LIFECYCLE_EVENTS.contains(&event));
    let mut item = json!({ "type": "lifecycle", "ts": now_ts(), "event": event, "agent": agent });
    for key in ["role", "parent", "host"] {
        if let Some(v) = record
            .and_then(|r| r.get(key))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            item[key] = json!(v);
        }
    }
    emit(item);
}

/// Every retained item with a cursor strictly after `since` (`0`: all retained).
/// Lock-free so a follower never stalls a hook's write: the live segment is read
/// before the rotated one, so a rotation in between duplicates items (merged by
/// cursor) instead of hiding them.
fn read_at(live: &Path, since: u64) -> Result<Vec<Value>, EventsError> {
    read_with_pos(live, since).map(|(items, _)| items)
}

/// Where the next incremental read of the live segment starts: its inode and the offset
/// just past its last complete line.
type LivePos = (u64, u64);

/// Items of a byte range. A line still being written or torn by a failed write (even
/// mid UTF-8 sequence) does not parse and is skipped; the rest stays readable.
fn parse_lines(bytes: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect()
}

/// Length of `bytes` up to and including its last newline.
fn complete_len(bytes: &[u8]) -> usize {
    bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1)
}

/// [`read_at`], plus the live segment position the bytes read end at.
fn read_with_pos(live: &Path, since: u64) -> Result<(Vec<Value>, Option<LivePos>), EventsError> {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    let mut items = BTreeMap::new();
    let mut pos = None;
    for p in [live.to_path_buf(), rotated_path(live)] {
        let mut f = match std::fs::File::open(&p) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            r => r?,
        };
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes)?;
        if p == live {
            pos = Some((f.metadata()?.ino(), complete_len(&bytes) as u64));
        }
        for v in parse_lines(&bytes) {
            if let Some(c) = line_cursor(&v) {
                items.insert(c, v);
            }
        }
    }
    let oldest = items.keys().next().copied().unwrap_or(0);
    let last = items.keys().next_back().copied().unwrap_or(0);
    if since > last {
        return Err(EventsError::Ahead { since, last });
    }
    if since > 0 && oldest > since + 1 {
        return Err(EventsError::Expired { since, oldest });
    }
    let items = items.into_iter().filter(|(c, _)| *c > since).map(|(_, v)| v).collect();
    Ok((items, pos))
}

/// Complete lines appended to the live segment since `pos`, and the new position;
/// `None` when the segment was rotated or replaced: other inode, shorter, gone, or
/// rewritten in place (reused inode, regrown past `off`) — the line at `off` does not
/// parse, or a cursor is not after `since`.
fn read_appended(
    live: &Path,
    (ino, off): LivePos,
    since: u64,
) -> io::Result<Option<(Vec<Value>, LivePos)>> {
    use std::io::{Read, Seek, SeekFrom};
    use std::os::unix::fs::MetadataExt;
    let mut f = match std::fs::File::open(live) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    let meta = f.metadata()?;
    if meta.ino() != ino || meta.len() < off {
        return Ok(None);
    }
    if meta.len() == off {
        return Ok(Some((Vec::new(), (ino, off))));
    }
    f.seek(SeekFrom::Start(off))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    let end = complete_len(&bytes);
    let mut items = Vec::new();
    for (i, line) in String::from_utf8_lossy(&bytes[..end]).lines().enumerate() {
        match serde_json::from_str::<Value>(line) {
            Ok(v) if line_cursor(&v).is_some_and(|c| c > since) => items.push(v),
            // A cursor not after `since`, or `off` mid-line: rewritten in place.
            Ok(_) => return Ok(None),
            Err(_) if i == 0 => return Ok(None),
            Err(_) => {} // torn line, skipped like a full read does
        }
    }
    Ok(Some((items, (ino, off + end as u64))))
}

/// `events --follow` reader: one full read, then only the lines appended to the live
/// segment (one `open` + `fstat` per poll when nothing changed). A rotation or a replaced
/// journal falls back to a full read, which reports an expired / ahead cursor.
pub struct EventTail {
    live: PathBuf,
    since: u64,
    pos: Option<LivePos>,
}

impl EventTail {
    pub fn new(since: u64) -> Result<Self, EventsError> {
        Ok(Self::at(journal_path()?, since))
    }

    fn at(live: PathBuf, since: u64) -> Self {
        Self { live, since, pos: None }
    }

    /// Items with a cursor after the last one returned (after `since` on the first call).
    pub fn poll(&mut self) -> Result<Vec<Value>, EventsError> {
        let appended = match self.pos {
            Some(pos) => read_appended(&self.live, pos, self.since)?,
            None => None,
        };
        let items = match appended {
            Some((items, pos)) => {
                self.pos = Some(pos);
                items
            }
            None => {
                let (items, pos) = read_with_pos(&self.live, self.since)?;
                self.pos = pos;
                items
            }
        };
        // A line parsed at the end of a full read is read again once its newline lands.
        let since = self.since;
        let items: Vec<Value> =
            items.into_iter().filter(|v| line_cursor(v).is_some_and(|c| c > since)).collect();
        if let Some(c) = items.last().and_then(line_cursor) {
            self.since = c;
        }
        Ok(items)
    }
}

/// Parse a `--since` cursor (`0` replays every retained item).
pub fn parse_cursor(s: &str) -> Result<u64, EventsError> {
    s.trim().parse().map_err(|_| EventsError::BadCursor(s.to_string()))
}

pub fn read_events(since: u64) -> Result<Vec<Value>, EventsError> {
    read_at(&journal_path()?, since)
}

/// `role` and `parent` of a `human` / `delivered` item aimed at a worker or plain agent;
/// an orchestrator's items carry neither.
pub(crate) fn add_agent_scope(item: &mut Value, agent: &str) {
    let Ok(Some(rec)) = state_get(StateKind::Agents, agent) else {
        return;
    };
    let role = rec.get("role").and_then(Value::as_str).unwrap_or("agent");
    if role != "orchestrator" {
        item["role"] = json!(role);
        if let Some(p) = rec.get("parent").and_then(Value::as_str).filter(|p| !p.is_empty()) {
            item["parent"] = json!(p);
        }
    }
}

/// Feed filter: `agent` keeps that agent's items, its inbox traffic and its workers'
/// items; `orchestrators` keeps msg / reply items, `human` / `delivered` items of
/// orchestrators and orchestrator status items (never an `agent_reply`).
#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub agent: Option<String>,
    pub orchestrators: bool,
}

impl EventFilter {
    pub fn matches(&self, v: &Value) -> bool {
        let field = |k: &str| v.get(k).and_then(Value::as_str);
        if let Some(id) = &self.agent {
            let id = Some(id.as_str());
            if ![field("agent"), field("to"), field("from"), field("parent")].contains(&id) {
                return false;
            }
        }
        if !self.orchestrators {
            return true;
        }
        match field("type") {
            Some("status" | "lifecycle") => field("role") == Some("orchestrator"),
            Some("human" | "delivered") => field("role").is_none_or(|r| r == "orchestrator"),
            Some(AGENT_REPLY) => false,
            _ => true,
        }
    }
}

/// Assistant text of the last turn of a Claude / Cursor JSONL transcript, and the
/// id of its last text entry. A turn starts at a user line holding text (tool
/// results do not count); tool calls, tool results and thinking are skipped.
pub fn last_turn_reply(jsonl: &str) -> Option<(String, String)> {
    let mut texts: Vec<String> = Vec::new();
    let mut turn_id = String::new();
    for line in jsonl.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["isSidechain"] == true || v["isMeta"] == true {
            continue;
        }
        let role = v["message"]["role"].as_str().or(v["role"].as_str()).unwrap_or_default();
        let text = match &v["message"]["content"] {
            Value::String(s) => s.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => continue,
        };
        let text = text.trim();
        match role {
            "user" if !text.is_empty() => {
                texts.clear();
                turn_id.clear();
            }
            "assistant" if !text.is_empty() => {
                texts.push(text.to_string());
                turn_id = v["uuid"]
                    .as_str()
                    .or(v["message"]["id"].as_str())
                    .map_or_else(|| format!("h-{:016x}", fnv1a(text)), str::to_string);
            }
            _ => {}
        }
    }
    (!texts.is_empty()).then(|| (texts.join("\n\n"), turn_id))
}

fn fnv1a(s: &str) -> u64 {
    s.bytes()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Cap `text` at [`MAX_REPLY_BYTES`] on a char boundary; `true` when cut.
fn cap_text(text: &str) -> (String, bool) {
    if text.len() <= MAX_REPLY_BYTES {
        return (text.to_string(), false);
    }
    let mut end = MAX_REPLY_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

/// The last [`MAX_REPLY_BYTES`] of `text`, on a char boundary; `true` when cut.
fn cap_tail(text: &str) -> (String, bool) {
    let mut start = text.len().saturating_sub(MAX_REPLY_BYTES);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    (text[start..].to_string(), start > 0)
}

fn text_field<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Per-turn id when a stop has no assistant prose. Cursor's `generation_id`
/// changes every user message, so each stop is one line and a retry of the
/// same stop matches `last_reply_turn`.
fn tool_only_turn_id(payload: &Value) -> String {
    if let Some(id) = text_field(payload, "generation_id") {
        return id.to_string();
    }
    if let Some(p) = payload["transcript_path"].as_str().filter(|s| !s.is_empty()) {
        if let Ok(tail) = read_tail(Path::new(p), REPLY_TRANSCRIPT_TAIL_BYTES) {
            let tail = tail.trim();
            if !tail.is_empty() {
                return format!("h-{:016x}", fnv1a(tail));
            }
        }
    }
    // shortcut: identical payloads and no transcript share one tool-only line.
    format!("h-{:016x}", fnv1a(&payload.to_string()))
}

/// Turn-end hook (`cdamux events reply`): emit one `reply` item for an orchestrator, or
/// one `agent_reply` (the end of the text) for a worker or plain agent, which gets nothing
/// for a turn without prose. `payload` is the client hook JSON (`transcript_path`, else `last_assistant_message`).
/// No prose (empty last message, transcript missing or without assistant text) writes a
/// `status` item with `tool_only: true` instead, never a `reply`. A turn already recorded
/// (same `turn_id` in `last_reply_turn`) is skipped, including a real reply stored under
/// the same `generation_id`.
/// Returns whether an item was written.
pub fn record_reply(agent: &str, payload: &Value) -> io::Result<bool> {
    let Some((decision, turn_id)) = record_reply_inner(agent, payload)? else {
        return Ok(false);
    };
    crate::hooklog::hook_log("reply", agent, decision, json!({ "turn_id": turn_id }));
    Ok(matches!(decision, "reply" | "tool_only"))
}

/// [`record_reply`]'s decision (`reply`, `tool_only`, `duplicate`, `unwritten`) and turn id;
/// `None` for another role, and for a worker / agent turn without prose.
fn record_reply_inner(agent: &str, payload: &Value) -> io::Result<Option<(&'static str, String)>> {
    let Some(rec) = state_get(StateKind::Agents, agent)? else {
        return Ok(None);
    };
    let role = rec.get("role").and_then(Value::as_str).unwrap_or("agent");
    let orchestrator = role == "orchestrator";
    if !orchestrator && !matches!(role, "worker" | "agent") {
        return Ok(None);
    }
    let last_msg = text_field(payload, "last_assistant_message");
    let from_transcript = payload["transcript_path"]
        .as_str()
        .filter(|p| !p.is_empty())
        .and_then(|p| read_tail(Path::new(p), REPLY_TRANSCRIPT_TAIL_BYTES).ok())
        .and_then(|t| last_turn_reply(&t))
        // The transcript may lag the Stop hook: trust it only when it already ends
        // with the client's last assistant message.
        .filter(|(text, _)| last_msg.is_none_or(|m| text.ends_with(m)));
    let reply = from_transcript
        .or_else(|| last_msg.map(|t| (t.to_string(), format!("h-{:016x}", fnv1a(t)))));
    // generation_id is the turn key, so a tool-only retry dedupes a real reply.
    let Some((text, turn_id)) = reply.map(|(text, turn_id)| {
        let id = text_field(payload, "generation_id").unwrap_or(&turn_id).to_string();
        (text, id)
    }) else {
        if !orchestrator {
            return Ok(None);
        }
        return record_tool_only(agent, tool_only_turn_id(payload));
    };
    if rec.get("last_reply_turn").and_then(Value::as_str) == Some(turn_id.as_str()) {
        return Ok(Some(("duplicate", turn_id)));
    }
    let (kind, (text, truncated)) = if orchestrator {
        ("reply", cap_text(&text))
    } else {
        (AGENT_REPLY, cap_tail(&text))
    };
    let mut item = json!({
        "type": kind, "ts": now_ts(), "agent": agent, "text": text, "turn_id": turn_id,
    });
    if truncated {
        item["truncated"] = json!(true);
    }
    if !orchestrator {
        item["role"] = json!(role);
        if let Some(p) = rec.get("parent").and_then(Value::as_str).filter(|p| !p.is_empty()) {
            item["parent"] = json!(p);
        }
    }
    // Unwritten item: leave the turn unrecorded so a later turn end can retry it.
    if !emit(item) {
        return Ok(Some(("unwritten", turn_id)));
    }
    state_append(StateKind::Agents, agent, &json!({ "last_reply_turn": turn_id }))?;
    Ok(Some(("reply", turn_id)))
}

/// A turn with no assistant prose: one `status` item (`tool_only: true`, `status` = `prev`
/// = the recorded status) so no client renders it as prose. Emitted and recorded under
/// the agent record lock, so it never lands between a status change and its own item.
fn record_tool_only(agent: &str, turn_id: String) -> io::Result<Option<(&'static str, String)>> {
    let mut decision = "duplicate";
    crate::state::state_update(StateKind::Agents, agent, |rec| {
        let mut rec = rec?;
        if rec.get("last_reply_turn").and_then(Value::as_str) == Some(turn_id.as_str()) {
            return None;
        }
        let status = rec.get("status").and_then(Value::as_str).unwrap_or("idle").to_string();
        let mut item = json!({
            "type": "status", "ts": now_ts(), "agent": agent, "status": status, "prev": status,
            "turn_id": turn_id, "tool_only": true,
        });
        for key in ["role", "parent"] {
            if let Some(v) = rec.get(key).and_then(Value::as_str) {
                item[key] = json!(v);
            }
        }
        if !emit(item) {
            decision = "unwritten";
            return None;
        }
        decision = "tool_only";
        rec.as_object_mut()?.insert("last_reply_turn".into(), json!(turn_id));
        Some(rec)
    })?;
    Ok(Some((decision, turn_id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::env_lock;
    use crate::state::state_set;

    fn item(t: &str) -> Map<String, Value> {
        json!({ "type": t, "ts": 1 }).as_object().unwrap().clone()
    }

    #[test]
    fn cursor_replay_is_strictly_after() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("events.jsonl");
        assert_eq!(read_at(&live, 0).unwrap(), Vec::<Value>::new());
        for t in ["msg", "status", "reply"] {
            append_at(&live, item(t), SEGMENT_MAX_BYTES).unwrap();
        }
        let all = read_at(&live, 0).unwrap();
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|v| v["v"] == 1 && v["cursor"].is_string()));
        assert_eq!(all[2]["type"], "reply");
        let last = parse_cursor(all[2]["cursor"].as_str().unwrap()).unwrap();
        assert!(read_at(&live, last).unwrap().is_empty());
        append_at(&live, item("msg"), SEGMENT_MAX_BYTES).unwrap();
        assert_eq!(read_at(&live, last).unwrap().len(), 1);
        assert_eq!(read_at(&live, 99), Err(EventsError::Ahead { since: 99, last: 4 }));
        assert!(parse_cursor("x").is_err());
    }

    #[test]
    fn rotation_keeps_cursors_and_reports_expired() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("events.jsonl");
        // Tiny segments: every append past the first rotates.
        for _ in 0..5 {
            append_at(&live, item("msg"), 1).unwrap();
        }
        assert!(rotated_path(&live).exists());
        let kept: Vec<u64> =
            read_at(&live, 0).unwrap().iter().map(|v| line_cursor(v).unwrap()).collect();
        assert_eq!(kept, [4, 5], "cursors keep counting across rotation");
        assert_eq!(read_at(&live, 3).unwrap().len(), 2, "cursor just before oldest is fine");
        assert_eq!(read_at(&live, 2), Err(EventsError::Expired { since: 2, oldest: 4 }));
    }

    #[test]
    fn torn_line_neither_breaks_reads_nor_swallows_the_next_item() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("events.jsonl");
        append_at(&live, item("msg"), SEGMENT_MAX_BYTES).unwrap();
        // A failed write left half an item, cut inside a UTF-8 sequence, no newline.
        let mut f = std::fs::OpenOptions::new().append(true).open(&live).unwrap();
        f.write_all(b"{\"v\":1,\"cursor\":\"2\",\"text\":\"\xc3").unwrap();
        assert_eq!(read_at(&live, 0).unwrap().len(), 1);
        assert_eq!(append_at(&live, item("reply"), SEGMENT_MAX_BYTES).unwrap(), 2);
        let all = read_at(&live, 0).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1]["type"], "reply");
    }

    #[test]
    fn concurrent_writers_get_unique_contiguous_cursors() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("events.jsonl");
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let live = live.clone();
                // Small segments so rotation races with appends too.
                std::thread::spawn(move || {
                    (0..25).map(|_| append_at(&live, item("msg"), 4096).unwrap()).collect::<Vec<_>>()
                })
            })
            .collect();
        let mut got: Vec<u64> = threads.into_iter().flat_map(|t| t.join().unwrap()).collect();
        got.sort_unstable();
        assert_eq!(got, (1..=200).collect::<Vec<u64>>());
        let kept: Vec<u64> =
            read_at(&live, 0).unwrap().iter().map(|v| line_cursor(v).unwrap()).collect();
        let first = kept[0];
        assert_eq!(kept, (first..=200).collect::<Vec<u64>>(), "retained items are contiguous");
    }

    #[test]
    fn filter_by_agent_and_orchestrators() {
        let f = EventFilter { agent: Some("a-o".into()), orchestrators: false };
        assert!(f.matches(&json!({"type":"msg","from":"a-w","to":"a-o"})));
        assert!(f.matches(&json!({"type":"status","agent":"a-w","parent":"a-o"})));
        assert!(!f.matches(&json!({"type":"reply","agent":"a-x"})));
        let o = EventFilter { agent: None, orchestrators: true };
        assert!(o.matches(&json!({"type":"reply","agent":"a-x"})));
        assert!(o.matches(&json!({"type":"status","agent":"a-o","role":"orchestrator"})));
        assert!(!o.matches(&json!({"type":"status","agent":"a-w","role":"worker"})));
    }

    const TRANSCRIPT: &[&str] = &[
        r#"{"type":"user","uuid":"u0","message":{"role":"user","content":"old prompt"}}"#,
        r#"{"type":"assistant","uuid":"x0","message":{"role":"assistant","content":[{"type":"text","text":"old answer"}]}}"#,
        r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"status?"}}"#,
        r#"{"type":"assistant","uuid":"x1","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hm"}]}}"#,
        r#"{"type":"assistant","uuid":"x2","message":{"role":"assistant","content":[{"type":"text","text":"Checking."},{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#,
        r#"{"type":"user","uuid":"u2","message":{"role":"user","content":[{"type":"tool_result","content":"secret tool output"}]}}"#,
        r#"{"type":"user","uuid":"u3","isMeta":true,"message":{"role":"user","content":"meta caveat"}}"#,
        r#"{"type":"assistant","uuid":"x3","message":{"role":"assistant","content":[{"type":"text","text":"Two workers done."}]}}"#,
    ];

    #[test]
    fn last_turn_reply_is_assistant_prose_only() {
        let (text, turn) = last_turn_reply(&TRANSCRIPT.join("\n")).unwrap();
        assert_eq!(text, "Checking.\n\nTwo workers done.");
        assert_eq!(turn, "x3");
        assert_eq!(last_turn_reply(TRANSCRIPT[2]), None, "no assistant text yet");
    }

    #[test]
    fn turn_end_writes_exactly_one_reply_for_orchestrators() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let tp = dir.path().join("t.jsonl");
        std::fs::write(&tp, TRANSCRIPT.join("\n")).unwrap();
        state_set(StateKind::Agents, "a-o", &json!({"id":"a-o","role":"orchestrator"})).unwrap();
        state_set(StateKind::Agents, "a-w", &json!({"id":"a-w","role":"worker"})).unwrap();
        let payload = json!({ "hook_event_name": "Stop", "transcript_path": tp });

        assert!(record_reply("a-o", &payload).unwrap());
        assert!(!record_reply("a-o", &payload).unwrap(), "same turn twice → one item");
        let replies: Vec<Value> =
            read_events(0).unwrap().into_iter().filter(|v| v["type"] == "reply").collect();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0]["agent"], "a-o");
        assert_eq!(replies[0]["text"], "Checking.\n\nTwo workers done.");
        assert!(!replies[0]["text"].as_str().unwrap().contains("secret"));

        // No transcript: fall back to the payload's last message; long text is capped.
        let long = "é".repeat(MAX_REPLY_BYTES);
        let p2 = json!({ "last_assistant_message": long });
        assert!(record_reply("a-o", &p2).unwrap());
        let last = read_events(0).unwrap().pop().unwrap();
        assert_eq!(last["truncated"], true);
        assert!(last["text"].as_str().unwrap().len() <= MAX_REPLY_BYTES);

        // Transcript lags the Stop hook (final message not flushed yet): use the payload's.
        let lag = json!({ "transcript_path": tp, "last_assistant_message": "All merged." });
        assert!(record_reply("a-o", &lag).unwrap());
        assert_eq!(read_events(0).unwrap().pop().unwrap()["text"], "All merged.");
        // Caught-up transcript: its full turn text wins over the last message alone.
        let synced = json!({ "transcript_path": tp, "last_assistant_message": "Two workers done." });
        assert!(record_reply("a-o", &synced).unwrap());
        assert_eq!(read_events(0).unwrap().pop().unwrap()["text"], "Checking.\n\nTwo workers done.");

        // Journal write fails: the turn stays unrecorded so a later turn end can retry.
        let before = state_get(StateKind::Agents, "a-o").unwrap().unwrap()["last_reply_turn"].clone();
        let live = dir.path().join("events.jsonl");
        std::fs::rename(&live, dir.path().join("saved.jsonl")).unwrap();
        std::fs::create_dir(&live).unwrap();
        assert!(!record_reply("a-o", &json!({ "last_assistant_message": "lost?" })).unwrap());
        assert_eq!(state_get(StateKind::Agents, "a-o").unwrap().unwrap()["last_reply_turn"], before);
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn worker_and_agent_turn_end_writes_the_tail_as_agent_reply() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        state_set(StateKind::Agents, "a-w", &json!({"id":"a-w","role":"worker","parent":"a-o"})).unwrap();
        state_set(StateKind::Agents, "a-f", &json!({"id":"a-f","role":"agent"})).unwrap();
        state_set(StateKind::Agents, "a-n", &json!({"id":"a-n"})).unwrap();
        state_set(StateKind::Agents, "a-s", &json!({"id":"a-s","role":"shell"})).unwrap();
        let last = || read_events(0).unwrap().into_iter().rfind(|v| v["type"] == "agent_reply").unwrap();

        // Cut from the start: the 2-byte chars put the 8 KiB mark mid-char ("end." is 4 bytes,
        // then one more ASCII byte makes the tail length odd).
        let long = format!("head {}!end.", "é".repeat(MAX_REPLY_BYTES));
        assert!(record_reply("a-w", &json!({ "last_assistant_message": long })).unwrap());
        let w = last();
        let text = w["text"].as_str().unwrap();
        assert!(text.ends_with("é!end.") && !text.contains("head"));
        assert_eq!(text.len(), MAX_REPLY_BYTES - 1, "cut on a char boundary");
        assert_eq!(w["truncated"], true);
        assert_eq!((w["agent"].as_str(), w["role"].as_str(), w["parent"].as_str()), (Some("a-w"), Some("worker"), Some("a-o")));
        assert!(!record_reply("a-w", &json!({ "last_assistant_message": long })).unwrap(), "same turn twice");

        for agent in ["a-f", "a-n"] {
            assert!(record_reply(agent, &json!({ "last_assistant_message": "short" })).unwrap());
            let a = last();
            assert_eq!((a["agent"].as_str(), a["role"].as_str(), a["text"].as_str()), (Some(agent), Some("agent"), Some("short")));
            assert!(a.get("truncated").is_none() && a.get("parent").is_none());
        }
        assert!(!record_reply("a-s", &json!({ "last_assistant_message": "x" })).unwrap());
        let all = read_events(0).unwrap();
        assert!(all.iter().all(|v| v["type"] != "reply" && v["tool_only"] != true), "{all:?}");

        // The log view (`events --v1`) keeps the type.
        let view = crate::fold::V1View::new(0).unwrap().poll().unwrap();
        let v = view.iter().find(|v| v["type"] == "agent_reply").expect("agent_reply in --v1");
        assert_eq!((v["role"].as_str(), v["parent"].as_str(), v["truncated"].as_bool()), (Some("worker"), Some("a-o"), Some(true)));
        assert!(view.iter().all(|v| v["type"] != "reply"));

        let o = EventFilter { agent: None, orchestrators: true };
        assert!(!o.matches(&w));
        assert!(!o.matches(&json!({"type":"human","agent":"a-w","role":"worker"})));
        assert!(o.matches(&json!({"type":"human","agent":"a-o"})));
        assert!(EventFilter { agent: Some("a-o".into()), orchestrators: false }.matches(&w));
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn agent_replies_never_shorten_the_other_history() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("events.jsonl");
        let max = 4096;
        let reply = || {
            let mut m = item(AGENT_REPLY);
            m.insert("text".into(), json!("x".repeat(900)));
            m
        };
        let types = |t: &str| {
            let all = read_at(&live, 0).unwrap();
            all.iter().filter(|v| v["type"] == t).map(|v| line_cursor(v).unwrap()).collect::<Vec<_>>()
        };
        // A text quoting the mark is no agent reply.
        let mut quoting = item("msg");
        quoting.insert("text".into(), json!(r#""type":"agent_reply""#));
        assert!(!is_agent_reply_line(Value::Object(quoting).to_string().as_bytes()));

        append_at(&live, item("msg"), max).unwrap();
        for _ in 0..40 {
            append_at(&live, reply(), max).unwrap();
        }
        assert_eq!(append_at(&live, item("msg"), max).unwrap(), 42, "cursors keep counting");
        assert!(!rotated_path(&live).exists(), "replies alone never rotate");
        assert_eq!(types("msg"), [1, 42]);
        let kept = types(AGENT_REPLY);
        assert_eq!(kept.last(), Some(&41), "the newest replies stay: {kept:?}");
        assert!(kept.len() < 10 && std::fs::metadata(&live).unwrap().len() < 3 * max);
        assert!(read_at(&live, 1).is_ok(), "dropped replies expire no cursor");

        // Orchestrator history rotates on its own bytes only.
        let mut others = 0;
        while !rotated_path(&live).exists() {
            append_at(&live, item("msg"), max).unwrap();
            others += 1;
        }
        // Its own dir: the rotated segment's name does not depend on the live one.
        let other = tempfile::tempdir().unwrap();
        let plain = other.path().join("events.jsonl");
        let mut alone = 2;
        while !rotated_path(&plain).exists() {
            append_at(&plain, item("msg"), max).unwrap();
            alone += 1;
        }
        // The same count as a journal without replies (give or take longer cursor digits).
        assert!(others + 2 >= alone - 3, "{others} vs {alone}");
        assert_eq!(types("msg").len(), others + 2);
    }

    #[test]
    fn tool_only_stop_writes_one_status_never_a_reply() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        let orch = json!({"id":"a-o","role":"orchestrator","status":"idle","parent":"a-g"});
        state_set(StateKind::Agents, "a-o", &orch).unwrap();
        state_set(StateKind::Agents, "a-w", &json!({"id":"a-w","role":"worker"})).unwrap();

        // Cursor stop: no assistant prose, no transcript.
        let stop = json!({
            "hook_event_name": "stop",
            "generation_id": "g-tool",
            "last_assistant_message": "",
            "status": "completed",
        });
        assert!(!record_reply("a-w", &stop).unwrap(), "workers emit nothing without prose");
        assert!(record_reply("a-o", &stop).unwrap(), "tool-only stop writes one item");
        assert!(!record_reply("a-o", &stop).unwrap(), "same turn twice → one item");
        let all = read_events(0).unwrap();
        assert!(all.iter().all(|v| v["type"] != "reply"), "{all:?}");
        let tool: Vec<&Value> = all.iter().filter(|v| v["tool_only"] == true).collect();
        assert_eq!(tool.len(), 1, "{all:?}");
        assert_eq!(tool[0]["type"], "status");
        assert_eq!(tool[0]["agent"], "a-o");
        assert_eq!((tool[0]["status"].as_str(), tool[0]["prev"].as_str()), (Some("idle"), Some("idle")));
        assert_eq!((tool[0]["role"].as_str(), tool[0]["parent"].as_str()), (Some("orchestrator"), Some("a-g")));
        assert_eq!(tool[0]["turn_id"], "g-tool");
        assert!(tool[0].get("text").is_none());

        // Transcript of a tool call only: still no assistant prose.
        let tp = dir.path().join("tools.jsonl");
        std::fs::write(
            &tp,
            "{\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"name\":\"Bash\"}]}}\n",
        )
        .unwrap();
        let tools = json!({
            "hook_event_name": "stop",
            "generation_id": "g-bash",
            "last_assistant_message": "  ",
            "transcript_path": tp,
        });
        assert!(record_reply("a-o", &tools).unwrap(), "tool transcript still leaves a status");

        // Real prose for a generation wins; a later empty stop of that turn does not.
        let prose = json!({
            "hook_event_name": "stop",
            "generation_id": "g-prose",
            "last_assistant_message": "All merged.",
        });
        assert!(record_reply("a-o", &prose).unwrap());
        let again = json!({
            "hook_event_name": "stop",
            "generation_id": "g-prose",
            "last_assistant_message": "",
        });
        assert!(!record_reply("a-o", &again).unwrap(), "real reply already recorded");
        let kinds: Vec<String> = read_events(0)
            .unwrap()
            .into_iter()
            .filter(|v| v["type"] == "reply" || v["tool_only"] == true)
            .map(|v| match v["type"].as_str() {
                Some("reply") => v["text"].as_str().unwrap().to_string(),
                _ => format!("status:{}", v["turn_id"].as_str().unwrap_or("-")),
            })
            .collect();
        assert_eq!(kinds, ["status:g-tool", "status:g-bash", "All merged."]);

        // Every decision lands in the hook log, without the reply text.
        let log = std::fs::read_to_string(dir.path().join("logs/hooks.log")).unwrap();
        let decisions: Vec<String> = log
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap()["decision"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(decisions, ["tool_only", "duplicate", "tool_only", "reply", "duplicate"]);
        assert!(!log.contains("All merged."));
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn tail_refuses_an_in_place_reset_regrown_past_its_offset() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("events.jsonl");
        for _ in 0..3 {
            append_at(&live, item("msg"), SEGMENT_MAX_BYTES).unwrap();
        }
        let mut tail = EventTail::at(live.clone(), 0);
        assert_eq!(tail.poll().unwrap().len(), 3);
        // Same inode, longer than the old offset: `off` lands mid-line.
        let long = format!("{{\"v\":1,\"cursor\":\"1\",\"type\":\"msg\",\"ts\":1,\"text\":\"{}\"}}\n", "x".repeat(400));
        std::fs::write(&live, long).unwrap();
        assert_eq!(tail.poll().unwrap_err(), EventsError::Ahead { since: 3, last: 1 });

        // Regrown on a line boundary with old cursors: refused too.
        let mut tail = EventTail::at(live.clone(), 0);
        assert_eq!(tail.poll().unwrap().len(), 1);
        let line = |c: u64| format!("{{\"v\":1,\"cursor\":\"{c}\",\"type\":\"msg\",\"ts\":1}}\n");
        let text = std::fs::read_to_string(&live).unwrap();
        std::fs::write(&live, text + &line(1)).unwrap();
        assert!(tail.poll().unwrap().is_empty(), "full read: nothing after cursor 1");
    }

    #[test]
    fn tail_reads_only_appended_lines_and_survives_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("events.jsonl");
        let cursors = |v: Vec<Value>| v.iter().map(|v| line_cursor(v).unwrap()).collect::<Vec<_>>();
        for _ in 0..3 {
            append_at(&live, item("msg"), SEGMENT_MAX_BYTES).unwrap();
        }
        let mut tail = EventTail::at(live.clone(), 1);
        assert_eq!(cursors(tail.poll().unwrap()), [2, 3]);
        assert_eq!(tail.pos.unwrap().1, std::fs::metadata(&live).unwrap().len());
        assert!(tail.poll().unwrap().is_empty());

        // Incremental: rewriting an already-read line in place is not seen again.
        let text = std::fs::read_to_string(&live).unwrap();
        std::fs::write(&live, text.replacen("\"msg\"", "\"xxx\"", 1)).unwrap();
        append_at(&live, item("reply"), SEGMENT_MAX_BYTES).unwrap();
        let got = tail.poll().unwrap();
        assert_eq!(cursors(got.clone()), [4]);
        assert_eq!(got[0]["type"], "reply");

        // A line without its newline yet waits for the next poll.
        let mut f = std::fs::OpenOptions::new().append(true).open(&live).unwrap();
        f.write_all(br#"{"v":1,"cursor":"5","type":"msg","ts":1}"#).unwrap();
        assert!(tail.poll().unwrap().is_empty());
        f.write_all(b"\n").unwrap();
        assert_eq!(cursors(tail.poll().unwrap()), [5]);

        // Rotation (new live inode): full read from the last cursor, nothing lost or doubled.
        append_at(&live, item("msg"), 1).unwrap();
        append_at(&live, item("msg"), 1).unwrap();
        assert_eq!(cursors(tail.poll().unwrap()), [6, 7]);

        // Journal emptied (reset home): the cursor is refused.
        std::fs::remove_file(rotated_path(&live)).unwrap();
        std::fs::write(&live, b"").unwrap();
        let e = tail.poll().unwrap_err();
        assert_eq!(e, EventsError::Ahead { since: 7, last: 0 });
        assert!(e.is_cursor_refused());
        assert!(!EventsError::Io("x".into()).is_cursor_refused());
    }
}

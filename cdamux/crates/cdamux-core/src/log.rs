//! Event log v2 (ADR-027): one append path for every writer. Journal `v: 2` under
//! `$CDAMUX_HOME/log/`: a live segment, sealed segments named by their first `seq`, the
//! append lock and `idem/` (one file per key-hash bucket). Writers are fail-open (500 ms lock budget). Readers never
//! lock; a torn line is skipped and the next writer starts on its own line.

use crate::paths::{cdamux_home, create_private_dir, private_file_options};
use crate::session_links::read_tail;
use crate::state::{random_bytes, try_entity_lock};
use serde_json::{json, Map, Value};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const LOG_SCHEMA_VERSION: u64 = 2;
/// One envelope line, newline included, never exceeds this.
pub const MAX_EVENT_BYTES: usize = 16 * 1024;
/// The live segment seals past this size.
const SEAL_BYTES: u64 = 8 * 1024 * 1024;
/// Time retention of a sealed segment (and of an `idem` key).
const RETENTION_DAYS: u64 = 30;
/// Lock wait before a writer gives up (fail-open).
const LOCK_BUDGET: Duration = Duration::from_millis(500);
/// Bytes read from a segment end to find its last `seq`.
const TAIL_BYTES: u64 = 64 * 1024;
const DAY_MS: u64 = 86_400_000;

/// Event types of the audit §5.1 table. Readers ignore types they do not know, so a
/// type outside this list is still appended (`Unknown`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventType {
    TaskCreate,
    TaskEdge,
    TaskUpdate,
    TaskClaim,
    TaskRelease,
    TaskSteer,
    AgentSpawn,
    AgentStatus,
    AgentTurn,
    AgentExit,
    AgentArchive,
    Msg,
    MsgAck,
    MsgAnswered,
    MsgAlert,
    MsgRefused,
    ToolCall,
    Usage,
    VerifyStart,
    VerifyEnd,
    ReviewVerdict,
    Pr,
    Lock,
    Queue,
    RunStart,
    RunEnd,
    Human,
    Delivered,
    BoardCard,
    BoardScope,
    TierDecide,
    Unknown(String),
}

const KNOWN: &[(&str, EventType)] = &[
    ("task.create", EventType::TaskCreate),
    ("task.edge", EventType::TaskEdge),
    ("task.update", EventType::TaskUpdate),
    ("task.claim", EventType::TaskClaim),
    ("task.release", EventType::TaskRelease),
    ("task.steer", EventType::TaskSteer),
    ("agent.spawn", EventType::AgentSpawn),
    ("agent.status", EventType::AgentStatus),
    ("agent.turn", EventType::AgentTurn),
    ("agent.exit", EventType::AgentExit),
    ("agent.archive", EventType::AgentArchive),
    ("msg", EventType::Msg),
    ("msg.ack", EventType::MsgAck),
    ("msg.answered", EventType::MsgAnswered),
    ("msg.alert", EventType::MsgAlert),
    ("msg.refused", EventType::MsgRefused),
    ("tool.call", EventType::ToolCall),
    ("usage", EventType::Usage),
    ("verify.start", EventType::VerifyStart),
    ("verify.end", EventType::VerifyEnd),
    ("review.verdict", EventType::ReviewVerdict),
    ("pr", EventType::Pr),
    ("lock", EventType::Lock),
    ("queue", EventType::Queue),
    ("run.start", EventType::RunStart),
    ("run.end", EventType::RunEnd),
    ("human", EventType::Human),
    ("delivered", EventType::Delivered),
    ("board.card", EventType::BoardCard),
    ("board.scope", EventType::BoardScope),
    ("tier.decide", EventType::TierDecide),
];

impl EventType {
    pub fn parse(s: &str) -> Self {
        KNOWN
            .iter()
            .find(|(name, _)| *name == s)
            .map_or_else(|| Self::Unknown(s.to_string()), |(_, t)| t.clone())
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Unknown(s) => s,
            known => KNOWN.iter().find(|(_, t)| t == known).map_or("", |(n, _)| n),
        }
    }
}

/// A type is lowercase dotted words (`task.create`, `msg`): it names a file-safe key.
pub fn valid_type(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.split('.').all(|p| {
            !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// What a writer hands to [`append`]; `seq`, `id`, `ts` and `v` are assigned here.
#[derive(Debug, Clone, Default)]
pub struct NewEvent {
    pub kind: String,
    pub data: Value,
    /// `{agent?, client?, role?, pid?}`; `pid` is added when missing.
    pub actor: Map<String, Value>,
    pub task: Option<String>,
    pub run: Option<String>,
    pub repo: Option<String>,
    pub cause: Option<String>,
    pub idem: Option<String>,
}

impl NewEvent {
    pub fn new(kind: &str, data: Value) -> Self {
        Self { kind: kind.to_string(), data, ..Self::default() }
    }

    pub fn client(mut self, client: &str) -> Self {
        self.actor.insert("client".into(), json!(client));
        self
    }

    pub fn actor_agent(mut self, agent: &str) -> Self {
        self.actor.insert("agent".into(), json!(agent));
        self
    }

    pub fn idem(mut self, key: impl Into<String>) -> Self {
        self.idem = Some(key.into());
        self
    }
}

/// Result of an append; `duplicate` when `idem` already named an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appended {
    pub seq: u64,
    pub id: String,
    pub duplicate: bool,
}

pub fn log_dir() -> io::Result<PathBuf> {
    cdamux_home().map(|h| h.join("log")).ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "CDAMUX_HOME / XDG_STATE_HOME / HOME unset")
    })
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// ULID: 48-bit ms timestamp then 80 random bits, Crockford base32 (26 chars, sortable).
fn new_ulid(ms: u64) -> String {
    let rand = random_bytes::<10>().unwrap_or_else(|| {
        // No /dev/urandom: pid and nanos still keep ids distinct across processes.
        let n = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let mut b = [0u8; 10];
        b[..4].copy_from_slice(&n.to_be_bytes());
        b[4..8].copy_from_slice(&std::process::id().to_be_bytes());
        b
    });
    let r = rand.iter().fold(0u128, |acc, &b| (acc << 8) | u128::from(b));
    let v = (u128::from(ms & 0xFFFF_FFFF_FFFF) << 80) | r;
    (0..26).rev().map(|i| CROCKFORD[((v >> (i * 5)) & 31) as usize] as char).collect()
}

fn live_path(dir: &Path) -> PathBuf {
    dir.join("events.jsonl")
}

/// Buckets of the idempotency index: a lookup reads one file, ~1/256 of the keys.
const IDEM_BUCKETS: u64 = 256;

fn idem_dir(dir: &Path) -> PathBuf {
    dir.join("idem")
}

fn idem_path(dir: &Path, key: &str) -> PathBuf {
    let h = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    idem_dir(dir).join(format!("{:02x}.jsonl", h % IDEM_BUCKETS))
}

/// Sealed segments, oldest first (names embed the first `seq`, zero padded).
pub fn sealed_segments(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.strip_prefix("events.")
                    .and_then(|r| r.strip_suffix(".jsonl"))
                    .is_some_and(|mid| !mid.is_empty() && mid.bytes().all(|b| b.is_ascii_digit()))
            })
        })
        .collect();
    out.sort();
    out
}

fn lines_of(path: &Path) -> Vec<Value> {
    std::fs::read(path)
        .map(|b| {
            String::from_utf8_lossy(&b)
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn seq_of(v: &Value) -> Option<u64> {
    v.get("seq")?.as_u64()
}

/// `seq` of the last parseable line of `path`.
fn last_seq_of(path: &Path) -> Option<u64> {
    read_tail(path, TAIL_BYTES)
        .ok()?
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok().as_ref().and_then(seq_of))
}

fn last_ts_of(path: &Path) -> Option<u64> {
    read_tail(path, TAIL_BYTES)
        .ok()?
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok()?.get("ts")?.as_u64())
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

/// Highest `seq` written so far: the live tail, else the newest sealed segment.
pub(crate) fn last_seq(dir: &Path) -> u64 {
    last_seq_of(&live_path(dir))
        .or_else(|| sealed_segments(dir).iter().rev().find_map(|p| last_seq_of(p)))
        .unwrap_or(0)
}

/// Lowest `seq` still retained: the head of the oldest sealed segment, else of the live one.
pub(crate) fn first_seq(dir: &Path) -> Option<u64> {
    sealed_segments(dir)
        .first()
        .and_then(|p| lines_of(p).first().and_then(seq_of))
        .or_else(|| lines_of(&live_path(dir)).first().and_then(seq_of))
}

/// `(seq, id)` of the event that `key` named; the index is rebuilt from the segments when
/// `idem/` is missing so a lost cache never lets a retry append twice.
fn idem_lookup(dir: &Path, key: &str) -> Option<(u64, String)> {
    if !idem_dir(dir).is_dir() {
        rebuild_idem(dir);
    }
    std::fs::read_to_string(idem_path(dir, key)).ok()?.lines().find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        (v.get("k")?.as_str()? == key).then(|| (v["seq"].as_u64().unwrap_or(0), v["id"].as_str().unwrap_or("").to_string()))
    })
}

fn rebuild_idem(dir: &Path) {
    let mut out: std::collections::BTreeMap<PathBuf, String> = std::collections::BTreeMap::new();
    let segs = sealed_segments(dir).into_iter().chain([live_path(dir)]);
    for seg in segs {
        for v in lines_of(&seg) {
            if let Some(k) = v.get("idem").and_then(Value::as_str) {
                let text = out.entry(idem_path(dir, k)).or_default();
                text.push_str(&json!({"k": k, "seq": v["seq"], "id": v["id"], "ts": v["ts"]}).to_string());
                text.push('\n');
            }
        }
    }
    // The (possibly empty) directory marks the index as built.
    let _ = create_private_dir(&idem_dir(dir));
    for (path, text) in out {
        let _ = crate::state::write_atomic(&path, text.as_bytes());
    }
}

/// Seal the live segment when it is full or its last event is from an earlier UTC day.
fn seal_if_due(dir: &Path, now: u64, seal_bytes: u64) -> io::Result<bool> {
    let live = live_path(dir);
    let Ok(meta) = std::fs::metadata(&live) else {
        return Ok(false);
    };
    if meta.len() == 0 {
        return Ok(false);
    }
    let old_day = last_ts_of(&live).is_some_and(|ts| ts / DAY_MS < now / DAY_MS);
    if meta.len() < seal_bytes && !old_day {
        return Ok(false);
    }
    let Some(first) = lines_of(&live).first().and_then(seq_of) else {
        return Ok(false);
    };
    std::fs::rename(&live, dir.join(format!("events.{first:09}.jsonl")))?;
    Ok(true)
}

/// Append one event; see the module doc. `now` and `seal_bytes` are injectable for tests.
pub fn append_at(dir: &Path, ev: NewEvent, now: u64, seal_bytes: u64) -> io::Result<Appended> {
    append_guarded_at(dir, ev, now, seal_bytes, &|_| true)
}

/// [`append_at`] that first asks `guard(dir)` under the append lock (after the `idem`
/// check): `false` refuses with [`io::ErrorKind::AlreadyExists`] and writes nothing. A
/// guard reads the log (`read_since`), so a check-then-append cannot interleave with
/// another writer.
pub fn append_guarded_at(
    dir: &Path,
    ev: NewEvent,
    now: u64,
    seal_bytes: u64,
    guard: &dyn Fn(&Path) -> bool,
) -> io::Result<Appended> {
    if !valid_type(&ev.kind) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("invalid event type '{}'", ev.kind)));
    }
    create_private_dir(dir)?;
    let lock_target = dir.join("events");
    let acquire = || {
        let started = Instant::now();
        loop {
            if let Some(l) = try_entity_lock(&lock_target)? {
                return Ok::<_, io::Error>(l);
            }
            if started.elapsed() >= LOCK_BUDGET {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "log lock busy"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let lock = acquire()?;
    if let Some(key) = &ev.idem {
        if let Some((seq, id)) = idem_lookup(dir, key) {
            return Ok(Appended { seq, id, duplicate: true });
        }
    }
    if !guard(dir) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "append guard refused"));
    }
    let sealed = seal_if_due(dir, now, seal_bytes)?;
    let seq = last_seq(dir) + 1;
    let id = new_ulid(now);
    let mut actor = ev.actor;
    actor.entry("pid").or_insert_with(|| json!(std::process::id()));
    let mut obj = Map::new();
    obj.insert("v".into(), json!(LOG_SCHEMA_VERSION));
    obj.insert("seq".into(), json!(seq));
    obj.insert("id".into(), json!(id));
    obj.insert("ts".into(), json!(now));
    obj.insert("type".into(), json!(ev.kind));
    obj.insert("actor".into(), Value::Object(actor));
    for (k, v) in [("task", ev.task), ("run", ev.run), ("repo", ev.repo), ("cause", ev.cause), ("idem", ev.idem.clone())] {
        if let Some(v) = v {
            obj.insert(k.into(), json!(v));
        }
    }
    obj.insert("data".into(), if ev.data.is_null() { json!({}) } else { ev.data });
    let live = live_path(dir);
    // A torn last line (failed write) stays its own unparseable line.
    let sep = if ends_without_newline(&live)? { "\n" } else { "" };
    let line = format!("{sep}{}\n", Value::Object(obj));
    if line.len() - sep.len() > MAX_EVENT_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "event over 16 KiB"));
    }
    // One write(2) so a crash leaves at most one torn line.
    private_file_options().append(true).open(&live)?.write_all(line.as_bytes())?;
    if let Some(key) = ev.idem {
        let rec = format!("{}\n", json!({"k": key, "seq": seq, "id": id, "ts": now}));
        let _ = create_private_dir(&idem_dir(dir))
            .and_then(|()| private_file_options().append(true).open(idem_path(dir, &key)))
            .and_then(|mut f| f.write_all(rec.as_bytes()));
    }
    if sealed {
        // Weekly measures are kept first: retention may drop what they are read from. They
        // read the whole log, so other writers must not wait for them.
        drop(lock);
        crate::measures::snapshot(dir, now);
        if let Ok(_lock) = acquire() {
            let _ = retain_at(dir, now, RETENTION_DAYS, snapshot_cursor(dir));
        }
    }
    Ok(Appended { seq, id, duplicate: false })
}

/// Append to `$CDAMUX_HOME/log`.
pub fn append(mut ev: NewEvent) -> io::Result<Appended> {
    if ev.kind == "usage" {
        if let Some(agent) = ev.actor.get("agent").and_then(|a| a.as_str()) {
            crate::usage::stamp(&mut ev.data, agent);
        }
        crate::usage::estimate(&mut ev.data, &crate::usage::PriceTable::load());
    }
    append_at(&log_dir()?, ev, now_ms(), SEAL_BYTES)
}

/// [`append_guarded_at`] on `$CDAMUX_HOME/log`.
pub fn append_guarded(ev: NewEvent, guard: &dyn Fn(&Path) -> bool) -> io::Result<Appended> {
    append_guarded_at(&log_dir()?, ev, now_ms(), SEAL_BYTES, guard)
}

/// Milliseconds since the epoch, as the `ts` of an event.
pub fn now_millis() -> u64 {
    now_ms()
}

/// A fresh ULID stamped now: the id of a task (ADR-029).
pub fn new_id() -> String {
    new_ulid(now_ms())
}

/// Fail-open [`append`]: `None` (and nothing else) when the event could not be written.
pub fn emit(ev: NewEvent) -> Option<Appended> {
    append(ev).ok()
}

/// Cursor of `proj/snapshot.json`; `0` when no snapshot exists, which keeps every segment.
fn snapshot_cursor(dir: &Path) -> u64 {
    dir.parent()
        .and_then(|home| std::fs::read_to_string(home.join("proj/snapshot.json")).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("cursor")?.as_u64())
        .unwrap_or(0)
}

/// Ids of tasks created and not yet terminal (`task::is_terminal`).
fn open_tasks(dir: &Path) -> std::collections::HashSet<String> {
    let mut open = std::collections::HashSet::new();
    for seg in sealed_segments(dir).into_iter().chain([live_path(dir)]) {
        for v in lines_of(&seg) {
            let id = v["data"]["id"].as_str().or(v["task"].as_str());
            match (v["type"].as_str(), id) {
                (Some("task.create"), Some(id)) => {
                    open.insert(id.to_string());
                }
                (Some("task.update"), Some(id)) => {
                    let st = v["data"]["status"].as_str();
                    if st.is_some_and(crate::task::is_terminal) {
                        open.remove(id);
                    }
                }
                _ => {}
            }
        }
    }
    open
}

/// Delete sealed segments past `days`, never one the snapshot has not folded
/// (`snapshot_cursor` < its last `seq`), one holding the `task.create` of an open task,
/// or the newest (it carries the `seq` counter). Prunes expired `idem` keys. Returns the
/// number of segments removed. Call it holding the append lock.
pub fn retain_at(dir: &Path, now: u64, days: u64, snapshot_cursor: u64) -> io::Result<usize> {
    let cutoff = now.saturating_sub(days * DAY_MS);
    let open = open_tasks(dir);
    let segs = sealed_segments(dir);
    let mut removed = 0;
    for seg in segs.iter().take(segs.len().saturating_sub(1)) {
        let events = lines_of(seg);
        let Some(last) = events.last() else { continue };
        let expired = last["ts"].as_u64().is_some_and(|ts| ts < cutoff);
        let folded = seq_of(last).is_some_and(|s| s <= snapshot_cursor);
        let holds_open = events.iter().any(|v| {
            v["type"] == "task.create"
                && v["data"]["id"].as_str().or(v["task"].as_str()).is_some_and(|id| open.contains(id))
        });
        if expired && folded && !holds_open {
            std::fs::remove_file(seg)?;
            removed += 1;
        }
    }
    for path in std::fs::read_dir(idem_dir(dir)).into_iter().flatten().flatten().map(|e| e.path()) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let kept: String = text
            .lines()
            .filter(|l| serde_json::from_str::<Value>(l).ok().and_then(|v| v["ts"].as_u64()).is_none_or(|ts| ts >= cutoff))
            .flat_map(|l| [l, "\n"])
            .collect();
        if kept.len() != text.len() {
            crate::state::write_atomic(&path, kept.as_bytes())?;
        }
    }
    Ok(removed)
}

/// `ts` of the oldest retained event.
pub(crate) fn first_ts(dir: &Path) -> Option<u64> {
    let path = sealed_segments(dir).first().cloned().unwrap_or_else(|| live_path(dir));
    lines_of(&path).first()?.get("ts")?.as_u64()
}

/// Every event with `seq` strictly after `since`, across segments; torn lines skipped.
pub fn read_since(dir: &Path, since: u64) -> Vec<Value> {
    // Read the live file first, then list sealed segments: a seal in between moves live
    // lines into a segment that the later listing still sees (duplicates are deduped).
    let live = lines_of(&live_path(dir));
    let mut out: Vec<Value> = sealed_segments(dir)
        .into_iter()
        .flat_map(|p| lines_of(&p))
        .chain(live)
        .filter(|v| seq_of(v).is_some_and(|s| s > since))
        .collect();
    out.sort_by_key(|v| seq_of(v).unwrap_or(0));
    out.dedup_by_key(|v| seq_of(v));
    out
}

/// A reading position in the log, for a projection kept in memory: only the bytes appended
/// to the live segment are read, except on the first call and after a seal.
#[derive(Debug, Default)]
pub struct LogTail {
    cursor: u64,
    /// Bytes of the live segment already read.
    pub(crate) offset: u64,
}

impl LogTail {
    /// Read on after `seq` `cursor`.
    pub fn at(cursor: u64) -> Self {
        Self { cursor, offset: 0 }
    }

    /// The events `dir` gained since the last call. `true` when the log was reset: the
    /// caller drops its state, and the events are all of it.
    pub fn read(&mut self, dir: &Path) -> (bool, Vec<Value>) {
        let last = last_seq(dir);
        let reset = last < self.cursor;
        if reset {
            *self = Self::default();
        }
        if last == self.cursor {
            return (reset, Vec::new());
        }
        let live = live_path(dir);
        let mut tail = Vec::new();
        if let Ok(mut f) = std::fs::File::open(&live) {
            if f.seek(SeekFrom::Start(self.offset)).is_ok() {
                let _ = f.read_to_end(&mut tail);
            }
        }
        // A line still being written waits for the next call.
        let end = tail.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let mut new: Vec<Value> = String::from_utf8_lossy(&tail[..end]).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        if self.cursor > 0 && new.first().and_then(seq_of) == Some(self.cursor + 1) {
            self.offset += end as u64;
        } else {
            // First call, or the live segment was sealed: read across segments.
            new = read_since(dir, self.cursor);
            self.offset = std::fs::read(&live).map_or(0, |b| b.iter().rposition(|&c| c == b'\n').map_or(0, |i| i as u64 + 1));
        }
        // Events appended between the two reads above are read again next call.
        self.cursor = new.iter().filter_map(seq_of).max().unwrap_or(self.cursor);
        (reset, new)
    }
}

/// Map a `v: 1` feed item (`events::emit`) to its v2 event; `None` for an item with no
/// v2 counterpart. Kept next to the table it implements (audit §5.1).
pub fn from_v1(item: &Value) -> Option<NewEvent> {
    let s = |k: &str| item.get(k).and_then(Value::as_str);
    let copy = |keys: &[&str]| -> Value {
        let mut m = Map::new();
        for k in keys {
            if let Some(v) = item.get(*k).filter(|v| !v.is_null()) {
                m.insert((*k).to_string(), v.clone());
            }
        }
        Value::Object(m)
    };
    let mut ev = match s("type")? {
        // Its own type: the answer itself is already a `msg` event, to the worker.
        "msg" if item.get("answered_by").is_some() => {
            NewEvent::new("msg.answered", copy(&["id", "from", "to", "ref", "answered_by"]))
                .idem(format!("msg.answered:{}", s("ref")?))
        }
        // Its own type: a `msg` event is folded into its recipient's inbox.
        "msg" if item["no_inbox"] == true => {
            NewEvent::new("msg.alert", copy(&["id", "from", "to", "kind", "text", "no_inbox"]))
                .idem(format!("msg.alert:{}", s("id")?))
        }
        "msg" => {
            let mut d = copy(&["id", "from", "to", "kind", "text", "ref", "needs_human"]);
            add_reply_to(&mut d);
            NewEvent::new("msg", d).idem(format!("msg:{}", s("id")?))
        }
        "status" if item["tool_only"] == true => {
            let mut d = copy(&["turn_id", "tool_only", "parent", "status"]);
            d["phase"] = json!("end");
            NewEvent::new("agent.turn", d).actor_agent(s("agent")?)
        }
        "status" => {
            let mut d = copy(&["status", "prev", "parent"]);
            d["source"] = json!("cli");
            NewEvent::new("agent.status", d).actor_agent(s("agent")?)
        }
        "lifecycle" => {
            let agent = s("agent")?;
            let mut d = copy(&["role", "parent", "host"]);
            d["agent"] = json!(agent);
            match s("event")? {
                "spawn" => NewEvent::new("agent.spawn", d),
                "archive" => NewEvent::new("agent.archive", d),
                other => {
                    d["event"] = json!(other);
                    if other != "finalize" {
                        d["class"] = json!("killed");
                    }
                    NewEvent::new("agent.exit", d)
                }
            }
            .actor_agent(agent)
        }
        "reply" => {
            let mut d = copy(&["turn_id", "text", "truncated"]);
            d["phase"] = json!("end");
            NewEvent::new("agent.turn", d).actor_agent(s("agent")?)
        }
        "agent_reply" => {
            let mut d = copy(&["turn_id", "text", "truncated", "parent"]);
            d["phase"] = json!("end");
            d["feed"] = json!("agent_reply");
            NewEvent::new("agent.turn", d).actor_agent(s("agent")?)
        }
        "human" => NewEvent::new("human", copy(&["id", "agent", "from", "text", "role", "parent", "by_agent"])),
        "delivered" => NewEvent::new("delivered", copy(&["id", "agent", "role", "parent"])),
        "board.card" => NewEvent::new("board.card", copy(&["card", "column", "foam_status", "live", "pr"])),
        "board.scope" => NewEvent::new("board.scope", copy(&["scope"])),
        _ => return None,
    };
    if let Some(role) = s("role") {
        ev.actor.insert("role".into(), json!(role));
    }
    ev.actor.entry("client").or_insert(json!("cdamux"));
    Some(ev)
}

/// An `answer` names the ask it closes in `ref`; v2 readers get it as `reply_to`.
fn add_reply_to(data: &mut Value) {
    if data["kind"] == "answer" {
        if let Some(r) = data.get("ref").filter(|r| r.is_string()).cloned() {
            data["reply_to"] = r;
        }
    }
}

/// Fail-open: journal an inbox line (`msg.rs::Message` as JSON), whatever its kind or inbox.
pub fn journal_msg(m: &Value) {
    let Some(id) = m.get("id").and_then(Value::as_str) else { return };
    let mut data = Map::new();
    for k in ["id", "from", "to", "kind", "text", "ref"] {
        if let Some(v) = m.get(k).filter(|v| !v.is_null()) {
            data.insert(k.into(), v.clone());
        }
    }
    let mut data = Value::Object(data);
    add_reply_to(&mut data);
    if let Some(h) = data["kind"].as_str().and_then(crate::events::needs_human) {
        data["needs_human"] = json!(h);
    }
    let mut ev = NewEvent::new("msg", data).client("cdamux").idem(format!("msg:{id}"));
    if let Some(from) = m.get("from").and_then(Value::as_str) {
        ev.actor.insert("agent".into(), json!(from));
    }
    let _ = emit(ev);
}

/// Fail-open: `msg.ack` for message `id` read by `by`.
pub fn journal_msg_ack(id: &str, by: &str) {
    let ev = NewEvent::new("msg.ack", json!({ "id": id, "by": by }))
        .client("cdamux")
        .idem(format!("msg.ack:{id}"));
    let _ = emit(ev);
}

/// Fail-open: journal a `v: 1` feed item into the v2 log.
pub fn mirror_v1(item: &Value) {
    if let Some(ev) = from_v1(item) {
        let _ = emit(ev);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str) -> NewEvent {
        NewEvent::new(kind, json!({}))
    }

    #[test]
    fn seq_is_strictly_increasing_across_threads_and_seals() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let log = log.clone();
                std::thread::spawn(move || {
                    (0..25)
                        .map(|i| {
                            // Tiny seal size: appends race with sealing too.
                            append_at(&log, ev("msg").idem(format!("k{t}-{i}")), 1_000, 2048).unwrap().seq
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut got: Vec<u64> = threads.into_iter().flat_map(|t| t.join().unwrap()).collect();
        got.sort_unstable();
        assert_eq!(got, (1..=200).collect::<Vec<u64>>());
        let all = read_since(&log, 0);
        assert_eq!(all.len(), 200);
        let mut idems: Vec<&str> = all.iter().map(|v| v["idem"].as_str().unwrap()).collect();
        idems.sort_unstable();
        idems.dedup();
        assert_eq!(idems.len(), 200, "no duplicate idem");
        assert!(!sealed_segments(&log).is_empty());
    }

    #[test]
    fn idem_returns_the_first_seq_and_survives_a_lost_cache() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let a = append_at(&log, ev("msg").idem("msg:m-1"), 1, SEAL_BYTES).unwrap();
        let b = append_at(&log, ev("msg").idem("msg:m-1"), 2, SEAL_BYTES).unwrap();
        assert!(!a.duplicate && b.duplicate);
        assert_eq!((a.seq, &a.id), (b.seq, &b.id));
        std::fs::remove_dir_all(idem_dir(&log)).unwrap();
        assert!(append_at(&log, ev("msg").idem("msg:m-1"), 3, SEAL_BYTES).unwrap().duplicate);
        assert_eq!(read_since(&log, 0).len(), 1);
    }

    #[test]
    fn torn_line_is_skipped_and_the_next_event_starts_on_its_own_line() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        append_at(&log, ev("msg"), 1, SEAL_BYTES).unwrap();
        let mut f = std::fs::OpenOptions::new().append(true).open(live_path(&log)).unwrap();
        f.write_all(b"{\"v\":2,\"seq\":2,\"text\":\"\xc3").unwrap();
        assert_eq!(read_since(&log, 0).len(), 1);
        assert_eq!(append_at(&log, ev("msg"), 2, SEAL_BYTES).unwrap().seq, 2);
        assert_eq!(read_since(&log, 0).len(), 2);
    }

    #[test]
    fn seals_on_a_new_utc_day_and_keeps_counting() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        append_at(&log, ev("msg"), 10, SEAL_BYTES).unwrap();
        append_at(&log, ev("msg"), 20, SEAL_BYTES).unwrap();
        assert!(sealed_segments(&log).is_empty());
        assert_eq!(append_at(&log, ev("msg"), DAY_MS + 5, SEAL_BYTES).unwrap().seq, 3);
        let sealed = sealed_segments(&log);
        assert_eq!(sealed.len(), 1);
        assert!(sealed[0].ends_with("events.000000001.jsonl"));
    }

    #[test]
    fn envelope_is_over_16_kib_refused_and_unknown_types_pass() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let big = NewEvent::new("msg", json!({"text": "x".repeat(MAX_EVENT_BYTES)}));
        assert!(append_at(&log, big, 1, SEAL_BYTES).is_err());
        assert!(append_at(&log, ev("Bad Type"), 1, SEAL_BYTES).is_err());
        append_at(&log, ev("future.thing"), 1, SEAL_BYTES).unwrap();
        assert_eq!(EventType::parse("future.thing"), EventType::Unknown("future.thing".into()));
        assert_eq!(EventType::parse("task.create").as_str(), "task.create");
        let v = &read_since(&log, 0)[0];
        assert_eq!((v["v"].as_u64(), v["id"].as_str().map(str::len)), (Some(2), Some(26)));
    }

    #[test]
    fn retention_never_removes_a_segment_with_an_open_task_or_an_unfolded_one() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let create = |id: &str| NewEvent::new("task.create", json!({ "id": id }));
        let mut t = 0;
        let mut put = |e: NewEvent| {
            t += DAY_MS; // one segment per UTC day
            append_at(&log, e, t, SEAL_BYTES).unwrap();
        };
        put(create("open"));
        put(create("closed"));
        put(NewEvent::new("task.update", json!({"id": "closed", "status": "done"})));
        put(ev("msg"));
        put(ev("msg"));
        let now = 100 * DAY_MS;
        assert_eq!(sealed_segments(&log).len(), 4);
        // Nothing folded yet: every segment stays.
        assert_eq!(retain_at(&log, now, 30, 0).unwrap(), 0);
        // Folded and expired: only the segments without the open task.create go; the
        // newest sealed one stays for the seq counter.
        let removed = retain_at(&log, now, 30, 99).unwrap();
        let left: Vec<u64> = read_since(&log, 0).iter().filter_map(seq_of).collect();
        assert!(left.contains(&1), "open task.create kept, got {left:?}");
        assert!(!left.contains(&2), "closed task segment removed, got {left:?}");
        assert_eq!(removed, 2);
        assert_eq!(append_at(&log, ev("msg"), now, SEAL_BYTES).unwrap().seq, 6);
    }

    #[test]
    fn v1_items_map_to_v2_types() {
        let m = from_v1(&json!({"type":"msg","id":"m-1","from":"a","to":"b","kind":"ask","text":"hi"})).unwrap();
        assert_eq!((m.kind.as_str(), m.idem.as_deref()), ("msg", Some("msg:m-1")));
        let s = from_v1(&json!({"type":"status","agent":"a-w","status":"done","prev":"working","role":"worker"})).unwrap();
        assert_eq!(s.kind, "agent.status");
        assert_eq!(s.actor["agent"], "a-w");
        assert_eq!(s.actor["role"], "worker");
        let t = from_v1(&json!({"type":"status","agent":"a-o","status":"idle","prev":"idle","tool_only":true,"turn_id":"g"})).unwrap();
        assert_eq!(t.kind, "agent.turn");
        assert_eq!(from_v1(&json!({"type":"lifecycle","event":"spawn","agent":"a"})).unwrap().kind, "agent.spawn");
        assert_eq!(from_v1(&json!({"type":"lifecycle","event":"kill","agent":"a"})).unwrap().data["class"], "killed");
        assert!(from_v1(&json!({"type":"unheard-of"})).is_none());
    }

    #[test]
    fn an_idem_lookup_reads_its_own_bucket_only() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let first = append_at(&log, ev("msg").idem("k-0"), 1, SEAL_BYTES).unwrap();
        // Decoys of the same key in every other bucket: a lookup that scanned them would
        // report a duplicate, and its cost would grow with the whole index.
        let own = idem_path(&log, "k-new");
        let decoy = format!("{}\n", json!({"k": "k-new", "seq": 99, "id": "x", "ts": 1}));
        for n in 0..IDEM_BUCKETS {
            let p = idem_dir(&log).join(format!("{n:02x}.jsonl"));
            if p != own {
                std::fs::write(&p, decoy.repeat(1000)).unwrap();
            }
        }
        let b = append_at(&log, ev("msg").idem("k-new"), 2, SEAL_BYTES).unwrap();
        assert!(!b.duplicate && b.seq == first.seq + 1);
        assert!(append_at(&log, ev("msg").idem("k-new"), 3, SEAL_BYTES).unwrap().duplicate);
    }

    #[test]
    fn a_cursor_reader_sees_every_seq_once_across_sealing() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let deadline = Instant::now() + Duration::from_secs(60);
        let writers: Vec<_> = (0..4)
            .map(|_| {
                let log = log.clone();
                std::thread::spawn(move || {
                    for _ in 0..60 {
                        // Tiny seal size: nearly every append seals the live segment.
                        // A loaded host can exceed the lock budget; nothing is written then.
                        while let Err(e) = append_at(&log, ev("msg"), 1_000, 512) {
                            assert!(e.kind() == io::ErrorKind::TimedOut && Instant::now() < deadline, "append: {e}");
                        }
                    }
                })
            })
            .collect();
        let mut seen: Vec<u64> = Vec::new();
        let mut cursor = 0;
        loop {
            // Asked before reading, so the last pass starts after the last writer ended.
            let done = writers.iter().all(|w| w.is_finished());
            for v in read_since(&log, cursor) {
                let s = seq_of(&v).unwrap();
                assert_eq!(s, cursor + 1, "a seq was skipped after {cursor}");
                seen.push(s);
                cursor = s;
            }
            if done {
                break;
            }
            assert!(Instant::now() < deadline, "writers still running, reader at seq {cursor}");
        }
        writers.into_iter().for_each(|w| w.join().expect("a writer thread failed"));
        assert_eq!(seen, (1..=240).collect::<Vec<u64>>());
        assert!(!sealed_segments(&log).is_empty());
        assert_eq!(first_seq(&log), Some(1));
    }
}

//! Unified agent/run state under `CDAMUX_HOME` (ADR-011 §2).
//! Single write path for hooks / orch / workers: `set` (atomic replace) and
//! `append` (shallow JSON object merge). Format stays private.

use crate::paths::cdamux_state_dir;
use serde_json::{Map, Value};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Entity kind under `$CDAMUX_HOME/<kind>/<id>.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateKind {
    Agents,
    Runs,
}

impl StateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::Runs => "runs",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "agents" | "agent" => Some(Self::Agents),
            "runs" | "run" => Some(Self::Runs),
            _ => None,
        }
    }
}

/// Validate an id so it cannot leave its directory (`a-xxxxx`, run ids, …).
pub fn valid_state_id(id: &str) -> bool {
    !id.is_empty()
        && !id.contains('/')
        && !id.contains('\\')
        && id != "."
        && id != ".."
        && id.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn entity_path(kind: StateKind, id: &str) -> io::Result<PathBuf> {
    if !valid_state_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid state id '{id}'"),
        ));
    }
    let dir = cdamux_state_dir(kind.as_str()).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "CDAMUX_HOME / XDG_STATE_HOME / HOME unset",
        )
    })?;
    Ok(dir.join(format!("{id}.json")))
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Atomic write: tmp + rename. The tmp name is unique per call, since `cdamuxd`
/// writes from several threads of one pid.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        crate::paths::create_private_dir(dir)?;
    }
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing file name"))?;
    let tmp = path.with_file_name(format!(
        "{}.tmp.{}.{}",
        name.to_string_lossy(),
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    crate::paths::private_file_options()
        .write(true)
        .truncate(true)
        .open(&tmp)
        .and_then(|mut f| f.write_all(bytes))?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

extern "C" {
    fn flock(fd: std::os::raw::c_int, operation: std::os::raw::c_int) -> std::os::raw::c_int;
}

/// Run `f` holding an exclusive advisory lock on the sidecar `<path>.lock`, so the
/// read-merge-write of concurrent writers (hooks, answer, restore, …) never loses a key.
/// The lock dies with the fd, a crashed writer cannot wedge it. The sidecar is never
/// removed: unlinking it would let two writers lock different inodes.
pub(crate) fn with_entity_lock<T>(path: &Path, f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    use std::os::unix::io::AsRawFd;
    if let Some(dir) = path.parent() {
        crate::paths::create_private_dir(dir)?;
    }
    let mut lock_name = path.as_os_str().to_owned();
    lock_name.push(".lock");
    let lock = crate::paths::private_file_options()
        .write(true)
        .truncate(false)
        .open(lock_name)?;
    const LOCK_EX: std::os::raw::c_int = 2; // same value on Linux and macOS
    loop {
        // SAFETY: valid open fd for the whole call.
        if unsafe { flock(lock.as_raw_fd(), LOCK_EX) } == 0 {
            break;
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
    f()
}

/// Non-blocking [`with_entity_lock`]: the held lock file, or `None` when another process
/// holds it. The lock lasts until the returned file is dropped.
pub(crate) fn try_entity_lock(path: &Path) -> io::Result<Option<std::fs::File>> {
    use std::os::unix::io::AsRawFd;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut lock_name = path.as_os_str().to_owned();
    lock_name.push(".lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(lock_name)?;
    const LOCK_EX_NB: std::os::raw::c_int = 2 | 4; // LOCK_EX | LOCK_NB, Linux and macOS
    loop {
        // SAFETY: valid open fd for the whole call.
        if unsafe { flock(lock.as_raw_fd(), LOCK_EX_NB) } == 0 {
            return Ok(Some(lock));
        }
        let err = io::Error::last_os_error();
        match err.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => return Ok(None),
            _ => return Err(err),
        }
    }
}

/// Replace the entity file with `value` (pretty JSON).
pub fn state_set(kind: StateKind, id: &str, value: &Value) -> io::Result<()> {
    // Lenient read: a blind replace must still repair an empty or corrupt file.
    update_locked(kind, id, true, |_| Some(value.clone())).map(|_| ())
}

/// Read the entity file; `None` when missing.
pub fn state_get(kind: StateKind, id: &str) -> io::Result<Option<Value>> {
    let path = entity_path(kind, id)?;
    read_entity(&path)
}

fn read_entity(path: &Path) -> io::Result<Option<Value>> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
    }
}

/// Shallow-merge object keys from `patch` into the existing document (or create it).
/// Non-object existing values are replaced by `patch` when `patch` is an object.
pub fn state_append(kind: StateKind, id: &str, patch: &Value) -> io::Result<()> {
    state_update(kind, id, |prev| {
        Some(match prev {
            None => patch.clone(),
            Some(existing) => merge_shallow(existing, patch),
        })
    })
    .map(|_| ())
}

/// [`state_append`] honouring status stickiness under the lock (ADR-011 §3): a `status`
/// the current one may not be replaced by is dropped, the other keys still merge.
/// Unknown status strings are refused (`InvalidInput`). A missing record is left
/// missing: a stray hook (wrong home, unknown id) must not mint a ghost agent.
pub fn state_append_sticky(kind: StateKind, id: &str, patch: &Value) -> io::Result<()> {
    use crate::agent_status::{may_overwrite, parse_reported_status};
    let next = match patch.get("status").and_then(Value::as_str) {
        None => None,
        Some(s) => Some(parse_reported_status(s).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("unknown status '{s}'"))
        })?),
    };
    state_update(kind, id, |prev| {
        let existing = prev?;
        let current = existing
            .get("status")
            .and_then(Value::as_str)
            .and_then(parse_reported_status);
        let mut patch = patch.clone();
        if next.is_some_and(|n| !may_overwrite(current, n)) {
            patch.as_object_mut().map(|m| m.remove("status"));
        }
        Some(merge_shallow(existing, &patch))
    })
    .map(|_| ())
}

/// Read-modify-write under the entity lock: `f` gets the current document (`None` when
/// missing) and returns the new one, or `None` to leave the file untouched. Returns
/// whether it wrote. Every agent write path goes through here, so a status change
/// stamps `status_ts` and emits one events `status` item (fail-open), in write order.
pub fn state_update(
    kind: StateKind,
    id: &str,
    f: impl FnOnce(Option<Value>) -> Option<Value>,
) -> io::Result<bool> {
    update_locked(kind, id, false, f)
}

/// `lenient`: an unparseable record reads as missing instead of failing.
fn update_locked(
    kind: StateKind,
    id: &str,
    lenient: bool,
    f: impl FnOnce(Option<Value>) -> Option<Value>,
) -> io::Result<bool> {
    let path = entity_path(kind, id)?;
    let mut board_emit: Option<(Option<String>, Value)> = None;
    let wrote = with_entity_lock(&path, || {
        let prev = match read_entity(&path) {
            // serde maps a syntax error to InvalidData and an empty file to UnexpectedEof.
            Err(e)
                if lenient
                    && matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) =>
            {
                None
            }
            r => r?,
        };
        let prev_status = prev
            .as_ref()
            .and_then(|v| v.get("status")?.as_str().map(str::to_string));
        let Some(mut next) = f(prev) else {
            return Ok(false);
        };
        let status = next.get("status").and_then(Value::as_str).map(str::to_string);
        let changed = kind == StateKind::Agents && status.is_some() && status != prev_status;
        if changed {
            if let Some(m) = next.as_object_mut() {
                m.insert("status_ts".into(), Value::from(crate::session_registry::now_secs()));
            }
        }
        write_atomic(&path, &serde_json::to_vec_pretty(&next)?)?;
        if let (true, Some(status)) = (changed, status.as_deref()) {
            crate::events::emit_status(id, status, prev_status.as_deref(), &next);
            board_emit = Some((prev_status, next));
        }
        Ok(true)
    })?;
    if let Some((prev, next)) = board_emit {
        crate::live_board::emit_on_agent_status(id, prev.as_deref(), &next);
    }
    Ok(wrote)
}

fn merge_shallow(existing: Value, patch: &Value) -> Value {
    match (existing, patch) {
        (Value::Object(mut base), Value::Object(extra)) => {
            for (k, v) in extra {
                base.insert(k.clone(), v.clone());
            }
            Value::Object(base)
        }
        (_, patch) => patch.clone(),
    }
}

/// Every readable `$CDAMUX_HOME/<kind>/*.json` as `(id, path, value)`. Skips other
/// files (the agents dir also holds `<session>.jsonl` ledgers) and invalid JSON.
/// `id` is the `id` field, else `run_id`, else the file stem.
pub fn state_list(kind: StateKind) -> Vec<(String, PathBuf, Value)> {
    let Some(dir) = cdamux_state_dir(kind.as_str()) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|ent| {
            let path = ent.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                return None;
            }
            let value: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            let id = value
                .get("id")
                .or_else(|| value.get("run_id"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    path.file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            Some((id, path, value))
        })
        .collect()
}

/// `N` bytes from `/dev/urandom`; `None` when unavailable.
pub(crate) fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    use std::io::Read;
    let mut b = [0u8; N];
    std::fs::File::open("/dev/urandom").ok()?.read_exact(&mut b).ok()?;
    Some(b)
}

pub(crate) const BASE36: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";

/// `N` random lowercase alphanumeric chars.
pub(crate) fn random_chars<const N: usize>() -> Option<String> {
    Some(
        random_bytes::<N>()?
            .iter()
            .map(|x| BASE36[(*x as usize) % BASE36.len()] as char)
            .collect(),
    )
}

/// Mint `<prefix>-xxxxx` (5 lowercase alphanumeric chars).
pub(crate) fn random_id(prefix: &str) -> Option<String> {
    Some(format!("{prefix}-{}", random_chars::<5>()?))
}

/// True when `id` already owns an agent file or an inbox.
fn agent_id_taken(id: &str) -> bool {
    entity_path(StateKind::Agents, id).is_ok_and(|p| p.exists())
        || cdamux_state_dir("inbox").is_some_and(|d| d.join(format!("{id}.jsonl")).exists())
}

/// Mint an unused `a-xxxxx`. `None` without `/dev/urandom` or after 8 collisions.
pub fn generate_agent_id() -> Option<String> {
    (0..8)
        .map_while(|_| random_id("a"))
        .find(|id| !agent_id_taken(id))
}

/// Mint a long-lived run id `r-xxxxx` (same entropy as [`generate_agent_id`]).
pub fn generate_run_id() -> Option<String> {
    random_id("r")
}

/// Initial agent document written at spawn (private shape).
pub fn initial_agent_value(
    id: &str,
    client: &str,
    host: &str,
    role: &str,
    parent: Option<&str>,
) -> Value {
    let mut map = Map::new();
    map.insert("id".into(), Value::String(id.into()));
    map.insert("client".into(), Value::String(client.into()));
    map.insert("host".into(), Value::String(host.into()));
    map.insert("role".into(), Value::String(role.into()));
    map.insert(
        "parent".into(),
        parent.map_or(Value::Null, |p| Value::String(p.into())),
    );
    map.insert("run".into(), Value::Null);
    Value::Object(map)
}

/// Path of `agents/<id>.json` when the home resolves (tests / callers).
pub fn agent_state_path(id: &str) -> Option<PathBuf> {
    entity_path(StateKind::Agents, id).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::env_lock;

    fn with_temp_home<F: FnOnce(&Path)>(f: F) {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        f(dir.path());
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn set_get_append_round_trip_and_atomic() {
        with_temp_home(|home| {
            let id = "a-test1";
            let v = serde_json::json!({"id": id, "client": "claude"});
            state_set(StateKind::Agents, id, &v).unwrap();
            let path = home.join("agents").join(format!("{id}.json"));
            assert!(path.is_file());
            assert_eq!(state_get(StateKind::Agents, id).unwrap().unwrap()["client"], "claude");

            state_append(StateKind::Agents, id, &serde_json::json!({"status": "idle"})).unwrap();
            let got = state_get(StateKind::Agents, id).unwrap().unwrap();
            assert_eq!(got["client"], "claude");
            assert_eq!(got["status"], "idle");

            state_set(
                StateKind::Runs,
                "run-1",
                &serde_json::json!({"id": "run-1", "repo": "/tmp/p"}),
            )
            .unwrap();
            assert!(home.join("runs/run-1.json").is_file());

            let leftovers = std::fs::read_dir(home.join("agents"))
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
                .count();
            assert_eq!(leftovers, 0);
        });
    }

    #[test]
    fn every_write_path_emits_one_status_item_on_change() {
        with_temp_home(|_| {
            let id = "a-ev1";
            state_set(StateKind::Agents, id, &serde_json::json!({"id": id, "role": "worker"})).unwrap();
            state_set(StateKind::Agents, id, &serde_json::json!({"id": id, "status": "working"})).unwrap();
            state_append(StateKind::Agents, id, &serde_json::json!({"status": "working"})).unwrap();
            state_update(StateKind::Agents, id, |v| {
                let mut v = v?;
                v["status"] = "error".into();
                Some(v)
            })
            .unwrap();
            // `None` from the closure writes nothing.
            assert!(!state_update(StateKind::Agents, id, |_| None).unwrap());
            let items: Vec<(String, Value)> = crate::events::read_events(0)
                .unwrap()
                .into_iter()
                .filter(|v| v["type"] == "status")
                .map(|v| (v["status"].as_str().unwrap().to_string(), v["prev"].clone()))
                .collect();
            assert_eq!(
                items,
                [
                    ("working".to_string(), Value::Null),
                    ("error".to_string(), Value::from("working"))
                ]
            );
            let rec = state_get(StateKind::Agents, id).unwrap().unwrap();
            assert!(rec["status_ts"].as_u64().is_some_and(|t| t > 0));
        });
    }

    #[test]
    fn sticky_append_keeps_finished_status_and_skips_missing_records() {
        with_temp_home(|_| {
            let id = "a-st1";
            state_set(StateKind::Agents, id, &serde_json::json!({"id": id, "status": "done"})).unwrap();
            state_append_sticky(StateKind::Agents, id, &serde_json::json!({"status": "blocked", "k": 1}))
                .unwrap();
            let rec = state_get(StateKind::Agents, id).unwrap().unwrap();
            assert_eq!((rec["status"].as_str(), rec["k"].as_i64()), (Some("done"), Some(1)));
            state_append_sticky(StateKind::Agents, id, &serde_json::json!({"status": "working"})).unwrap();
            assert_eq!(state_get(StateKind::Agents, id).unwrap().unwrap()["status"], "working");
            let bad = state_append_sticky(StateKind::Agents, id, &serde_json::json!({"status": "nope"}));
            assert_eq!(bad.unwrap_err().kind(), io::ErrorKind::InvalidInput);
            state_append_sticky(StateKind::Agents, "a-ghost", &serde_json::json!({"status": "idle"})).unwrap();
            assert!(state_get(StateKind::Agents, "a-ghost").unwrap().is_none());
        });
    }

    #[test]
    fn state_set_repairs_a_corrupt_record() {
        with_temp_home(|home| {
            std::fs::create_dir_all(home.join("agents")).unwrap();
            std::fs::write(home.join("agents/a-bad.json"), "").unwrap();
            assert!(state_append(StateKind::Agents, "a-bad", &serde_json::json!({"k": 1})).is_err());
            state_set(StateKind::Agents, "a-bad", &serde_json::json!({"id": "a-bad"})).unwrap();
            assert_eq!(state_get(StateKind::Agents, "a-bad").unwrap().unwrap()["id"], "a-bad");
        });
    }

    #[test]
    fn rejects_path_escape_ids() {
        with_temp_home(|_| {
            assert!(state_set(StateKind::Agents, "../x", &serde_json::json!({})).is_err());
            assert!(state_set(StateKind::Agents, "a/b", &serde_json::json!({})).is_err());
        });
    }

    #[test]
    fn generate_agent_id_shape() {
        let id = generate_agent_id().unwrap();
        assert!(id.starts_with("a-"));
        assert_eq!(id.len(), 7);
        assert!(valid_state_id(&id));
        assert_ne!(id, generate_agent_id().unwrap());
    }

    #[test]
    fn agent_id_taken_by_entity_or_inbox() {
        with_temp_home(|home| {
            assert!(!agent_id_taken("a-free1"));
            state_set(StateKind::Agents, "a-used1", &serde_json::json!({})).unwrap();
            assert!(agent_id_taken("a-used1"));
            std::fs::create_dir_all(home.join("inbox")).unwrap();
            std::fs::write(home.join("inbox/a-used2.jsonl"), "").unwrap();
            assert!(agent_id_taken("a-used2"));
            assert!(!agent_id_taken(&generate_agent_id().unwrap()));
        });
    }

    #[test]
    fn state_list_reads_json_only_with_id_fallbacks() {
        with_temp_home(|home| {
            state_set(StateKind::Agents, "a-one", &serde_json::json!({"id": "a-one"})).unwrap();
            state_set(StateKind::Agents, "a-stem", &serde_json::json!({"x": 1})).unwrap();
            state_set(StateKind::Runs, "r-1", &serde_json::json!({"run_id": "r-run"})).unwrap();
            std::fs::write(home.join("agents/c-sess.jsonl"), "{}\n").unwrap();
            std::fs::write(home.join("agents/bad.json"), "{").unwrap();

            let mut ids: Vec<String> =
                state_list(StateKind::Agents).into_iter().map(|(id, _, _)| id).collect();
            ids.sort();
            assert_eq!(ids, ["a-one", "a-stem"]);
            let runs = state_list(StateKind::Runs);
            assert_eq!(runs.len(), 1);
            assert_eq!(runs[0].0, "r-run");
            assert_eq!(runs[0].1, home.join("runs/r-1.json"));
        });
    }

    #[test]
    fn concurrent_appends_keep_every_key() {
        with_temp_home(|_| {
            let id = "a-race2";
            std::thread::scope(|s| {
                for w in 0..4 {
                    s.spawn(move || {
                        for i in 0..50 {
                            let patch = serde_json::json!({ format!("k{w}_{i}"): i });
                            state_append(StateKind::Agents, id, &patch).unwrap();
                        }
                    });
                }
            });
            let got = state_get(StateKind::Agents, id).unwrap().unwrap();
            assert_eq!(got.as_object().unwrap().len(), 200);
        });
    }

    #[test]
    fn concurrent_write_atomic_same_file() {
        with_temp_home(|home| {
            let path = home.join("agents/a-race.json");
            std::thread::scope(|s| {
                for i in 0..8 {
                    let path = &path;
                    s.spawn(move || {
                        for _ in 0..50 {
                            write_atomic(path, format!("{{\"n\":{i}}}").as_bytes()).unwrap();
                        }
                    });
                }
            });
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert!(v["n"].is_u64());
            let leftovers = std::fs::read_dir(home.join("agents"))
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
                .count();
            assert_eq!(leftovers, 0);
        });
    }

    #[test]
    fn rename_does_not_move_agent_file() {
        with_temp_home(|home| {
            use crate::session_registry::{self, SessionRecord};
            use crate::spawn::PaneLayout;

            let id = "a-stay1";
            state_set(
                StateKind::Agents,
                id,
                &initial_agent_value(id, "cursor", "c-old", "agent", None),
            )
            .unwrap();
            session_registry::record(&SessionRecord {
                name: "c-old".into(),
                cwd: "/tmp/p".into(),
                agent: "cursor".into(),
                agent_session_id: None,
                cdamux_id: Some(id.into()),
                parent: None,
                role: "agent".into(),
                layout: PaneLayout::Single,
                created_ts: 1,
                updated_ts: 1,
            })
            .unwrap();

            session_registry::rename("c-old", "c-new").unwrap();

            let after_path = home.join("agents").join(format!("{id}.json"));
            assert!(after_path.is_file());
            assert!(!home.join("agents/c-new.json").exists());
            assert!(!home.join("agents/c-old.json").exists());
            let after: Value = serde_json::from_str(&std::fs::read_to_string(&after_path).unwrap()).unwrap();
            assert_eq!(after["host"], "c-new");
            assert_eq!(after["id"], id);
        });
    }
}

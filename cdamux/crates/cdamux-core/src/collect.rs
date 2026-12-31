//! What finished work may give back to the disk (`cdamux worker clean`, ADR-017 amendment D2):
//! who is finished, the temp folders of ended sessions, and the dry-run week. The worktree
//! pass itself is [`crate::clean_worktrees`]. Everything is read from cdamux state, tmux and
//! git, so it holds for any agent client.

use crate::session_registry::SessionRecord;
use crate::state::{state_list, StateKind};
use crate::worktree_clean::dir_size;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How long the worktree of a failed worker is kept.
pub const FAILED_KEEP_SECS: u64 = 7 * 24 * 60 * 60;
/// How long the first passes of a host only list what they would remove.
pub const DRY_RUN_SECS: u64 = 7 * 24 * 60 * 60;
/// File under `$CDAMUX_HOME/logs` holding the time of the first pass.
pub const FIRST_PASS_STAMP: &str = "collect-first-pass";

/// `[worktrees].collect`: the one setting over everything `worker clean` removes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CollectMode {
    /// Dry runs for [`DRY_RUN_SECS`] after the first pass, then removal.
    #[default]
    Auto,
    /// Only list.
    DryRun,
    /// Remove nothing.
    Off,
}

/// One agent record, live or archived.
#[derive(Debug, Clone)]
pub struct AgentFact {
    pub doc: Value,
    /// Seconds since the record was last written: a failed worker failed at least that long ago.
    pub quiet_secs: u64,
}

/// What the cleanup knows beside git.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    pub agents: &'a [AgentFact],
    /// Session restore records (ADR-009): a session with one can be resumed.
    pub resumable: &'a [SessionRecord],
    /// `(name, path)` of the live tmux sessions; `None` when tmux could not be listed.
    pub sessions: Option<&'a [(String, PathBuf)]>,
    /// Where `worker spawn` creates worktrees.
    pub spawn_root: Option<&'a Path>,
}

/// Who still needs a worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    Live,
    Resumable,
    /// A worker ended without `done` less than [`FAILED_KEEP_SECS`] ago.
    Failed,
    /// `worker spawn` created it for a worker, and every agent that ran in it is over.
    Finished,
    /// No worker record says it is its own.
    Unowned,
}

/// Canonical form of `p`; a missing tail is kept after its canonical existing ancestor.
pub(crate) fn canonical_lossy(p: &Path) -> PathBuf {
    match (p.canonicalize(), p.parent(), p.file_name()) {
        (Ok(c), _, _) => c,
        (Err(_), Some(parent), Some(name)) => canonical_lossy(parent).join(name),
        _ => p.to_path_buf(),
    }
}

fn text<'a>(doc: &'a Value, key: &str) -> Option<&'a str> {
    doc.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

impl Facts<'_> {
    /// The worktree `worker spawn` made for this record.
    fn spawn_dest(&self, doc: &Value) -> Option<PathBuf> {
        let (run, name) = (text(doc, "run")?, text(doc, "name")?);
        let dest = crate::worktree::resolve_worktree_dest(&self.spawn_root?.join(run), name);
        Some(canonical_lossy(&dest))
    }

    pub(crate) fn use_of(&self, wt: &Path) -> Use {
        let wt = canonical_lossy(wt);
        let inside = |p: &Path| canonical_lossy(p).starts_with(&wt);
        let ran_here: Vec<&AgentFact> = self
            .agents
            .iter()
            .filter(|a| {
                text(&a.doc, "cwd").is_some_and(|c| inside(Path::new(c)))
                    || self.spawn_dest(&a.doc).as_ref() == Some(&wt)
            })
            .collect();
        let sessions = self.sessions.unwrap_or_default();
        if sessions.iter().any(|(name, path)| {
            inside(path) || ran_here.iter().any(|a| text(&a.doc, "host") == Some(name))
        }) {
            return Use::Live;
        }
        if self.resumable.iter().any(|r| {
            inside(&r.cwd)
                || ran_here.iter().any(|a| {
                    (r.cdamux_id.is_some() && r.cdamux_id.as_deref() == text(&a.doc, "id"))
                        || text(&a.doc, "host") == Some(r.name.as_str())
                })
        }) {
            return Use::Resumable;
        }
        if ran_here.iter().any(|a| text(&a.doc, "status") != Some("done") && a.quiet_secs < FAILED_KEEP_SECS) {
            return Use::Failed;
        }
        let owned = ran_here
            .iter()
            .any(|a| text(&a.doc, "role") == Some("worker") && self.spawn_dest(&a.doc).as_ref() == Some(&wt));
        if owned {
            Use::Finished
        } else {
            Use::Unowned
        }
    }
}

fn quiet_secs(path: &Path, now: SystemTime) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| now.duration_since(m).ok())
        .map_or(0, |d| d.as_secs())
}

/// Every agent record, live then archived. An unreadable age counts as just written.
pub fn agent_facts() -> Vec<AgentFact> {
    let now = SystemTime::now();
    let mut out: Vec<AgentFact> = state_list(StateKind::Agents)
        .into_iter()
        .map(|(_, path, doc)| AgentFact { quiet_secs: quiet_secs(&path, now), doc })
        .collect();
    let Some(archive) = crate::paths::cdamux_home().map(|h| h.join("archive/agents")) else {
        return out;
    };
    for path in fs::read_dir(archive).into_iter().flatten().flatten().map(|e| e.path()) {
        let doc = fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok());
        if let Some(doc) = doc {
            out.push(AgentFact { quiet_secs: quiet_secs(&path, now), doc });
        }
    }
    out
}

/// The state and tmux as read at one moment. A pass takes one to decide, and another just
/// before each removal: sessions start while it walks trees.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub agents: Vec<AgentFact>,
    pub resumable: Vec<SessionRecord>,
    /// `None` when tmux could not be listed.
    pub sessions: Option<Vec<(String, PathBuf)>>,
}

impl Snapshot {
    pub fn read() -> Self {
        // Fail closed: when tmux cannot be listed (no server, another socket), keep everything.
        let sessions = crate::tmux::list_tmux_sessions_strict()
            .map(|v| v.into_iter().map(|s| (s.name, PathBuf::from(s.path))).collect());
        Self { agents: agent_facts(), resumable: crate::session_registry::load_all(), sessions }
    }

    pub fn facts<'a>(&'a self, spawn_root: Option<&'a Path>) -> Facts<'a> {
        Facts { agents: &self.agents, resumable: &self.resumable, sessions: self.sessions.as_deref(), spawn_root }
    }
}

/// One temp folder [`sweep_temp`] handled.
#[derive(Debug)]
pub struct TempItem {
    pub dir: PathBuf,
    pub bytes: u64,
    /// Why something is still there.
    pub error: Option<String>,
}

/// `base/parts…` when every part is a real directory, never a link.
fn real_dir(base: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut path = base.to_path_buf();
    for part in parts {
        path.push(part);
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            return None;
        }
    }
    Some(path)
}

fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    out.sort();
    out
}

/// The checkouts the worker hosted in `host` was given: its sandbox spec and its git record.
fn checkouts_of(home: &Path, host: &str) -> Vec<PathBuf> {
    let json = |p: PathBuf| -> Option<Value> { serde_json::from_str(&fs::read_to_string(p).ok()?).ok() };
    let spec = json(home.join("sandbox").join(host).join("spec.json"))
        .and_then(|v| text(&v, "worktree").map(PathBuf::from));
    let record = json(home.join("settings").join(format!("{host}.git.json"))).and_then(|v| {
        // `<gitdir>/gitdir` names `<worktree>/.git`.
        let pointer = fs::read_to_string(Path::new(text(&v, "gitdir")?).join("gitdir")).ok()?;
        Path::new(pointer.trim()).parent().map(Path::to_path_buf)
    });
    spec.into_iter().chain(record).collect()
}

/// Is the session `host` over for good? Fails closed: an unknown checkout means no, since a
/// renamed session is only recognised by where it works.
fn ended(home: &Path, host: &str, facts: &Facts<'_>) -> bool {
    let Some(sessions) = facts.sessions else {
        return false;
    };
    if sessions.iter().any(|(n, _)| n == host) || facts.resumable.iter().any(|r| r.name == host) {
        return false;
    }
    let checkouts = checkouts_of(home, host);
    !checkouts.is_empty() && checkouts.iter().all(|c| !matches!(facts.use_of(c), Use::Live | Use::Resumable))
}

/// Empty (unless `dry_run`) the temp folders cdamux gave to sessions that ended:
/// `sandbox/<host>/tmp` and `codex/<host>.tmp` under `home`. The folder itself stays, a new
/// session of the same name uses it. No link is followed. `look_again` is asked just before
/// each folder is emptied: a new session may have taken the name since `facts`.
pub fn sweep_temp(home: &Path, facts: &Facts<'_>, dry_run: bool, look_again: &dyn Fn() -> Snapshot) -> Vec<TempItem> {
    let sandboxed = real_dir(home, &["sandbox"]).into_iter().flat_map(|d| names(&d)).filter_map(|host| {
        let dir = real_dir(home, &["sandbox", &host, "tmp"])?;
        Some((host, dir))
    });
    let codex = real_dir(home, &["codex"]).into_iter().flat_map(|d| names(&d)).filter_map(|name| {
        let host = name.strip_suffix(".tmp")?.to_string();
        Some((host, real_dir(home, &["codex", &name])?))
    });
    let mut out = Vec::new();
    for (host, dir) in sandboxed.chain(codex) {
        let entries = names(&dir);
        if fs::read_dir(&dir).is_ok_and(|mut r| r.next().is_none()) || !ended(home, &host, facts) {
            continue;
        }
        let bytes = entries.iter().map(|n| dir_size(&dir.join(n))).sum();
        if !dry_run && !ended(home, &host, &look_again().facts(facts.spawn_root)) {
            continue;
        }
        let error = (!dry_run)
            .then(|| crate::nix_cache::empty(&dir).err().map(|e| e.to_string()))
            .flatten();
        out.push(TempItem { dir, bytes, error });
    }
    out
}

/// `Some(end)` while the dry-run week lasts, counted from the first call that found no stamp
/// in `logs`. A stamp that cannot be written keeps the week open.
pub fn dry_run_until(logs: &Path, now: u64) -> Option<u64> {
    let stamp = logs.join(FIRST_PASS_STAMP);
    let first = fs::read_to_string(&stamp).ok().and_then(|s| s.trim().parse::<u64>().ok());
    let first = match first {
        Some(first) => first,
        None => {
            let written = crate::paths::create_private_dir(logs)
                .and_then(|()| crate::state::write_atomic(&stamp, now.to_string().as_bytes()));
            if written.is_err() {
                return Some(now.saturating_add(DRY_RUN_SECS));
            }
            now
        }
    };
    let end = first.saturating_add(DRY_RUN_SECS);
    (now < end).then_some(end)
}

/// Why this process is not on the host, where alone anything is removed: a sandbox sees a
/// partial disk and no tmux server, and a worker must not collect the others.
pub fn off_host_reason(agents: &[AgentFact]) -> Option<&'static str> {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    if var("CDAMUX_BROKER").is_some() {
        return Some("inside a worker sandbox");
    }
    let id = var("CDAMUX_AGENT_ID")?;
    agents
        .iter()
        .any(|a| text(&a.doc, "id") == Some(id.trim()) && text(&a.doc, "role") == Some("worker"))
        .then_some("run by a worker")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn put(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn temp_folders_of_ended_sessions_only_and_no_link_followed() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("cdh");
        let outside = t.path().join("outside");
        put(&outside.join("keep"), "x");
        for host in ["c-gone", "c-live", "c-dorm", "c-renamed", "c-unknown", "c-linked"] {
            let sb = home.join("sandbox").join(host);
            put(&sb.join("home/transcript"), "t");
            if host != "c-unknown" {
                let wt = t.path().join("wt").join(host);
                put(&sb.join("spec.json"), &json!({ "worktree": wt }).to_string());
            }
            if host != "c-linked" {
                put(&sb.join("tmp/deep/big"), &"x".repeat(8192));
                std::os::unix::fs::symlink(&outside, sb.join("tmp/link")).unwrap();
            }
        }
        std::os::unix::fs::symlink(&outside, home.join("sandbox/c-linked/tmp")).unwrap();
        // A link in place of a whole session folder is not entered either.
        put(&outside.join("as-host/tmp/keep"), "x");
        std::os::unix::fs::symlink(outside.join("as-host"), home.join("sandbox/c-hostlink")).unwrap();
        // Codex: the git record names the checkout.
        let gitdir = t.path().join("gitdir");
        put(&gitdir.join("gitdir"), &format!("{}/.git\n", t.path().join("wt/c-codex").display()));
        put(&home.join("settings/c-codex.git.json"), &json!({ "gitdir": gitdir }).to_string());
        put(&home.join("codex/c-codex.tmp/big"), "x");
        put(&home.join("codex/c-codex/config.toml"), "c");

        let sessions = vec![
            ("c-live".to_string(), t.path().join("elsewhere")),
            // Spawned as `c-renamed`: only its checkout still says it lives.
            ("c-new-name".to_string(), t.path().join("wt/c-renamed")),
        ];
        let resumable = vec![SessionRecord {
            name: "c-dorm".into(),
            cwd: t.path().join("wt/c-dorm"),
            agent: "claude".into(),
            agent_session_id: None,
            cdamux_id: None,
            parent: None,
            role: "worker".into(),
            layout: Default::default(),
            created_ts: 1,
            updated_ts: 1,
        }];
        let facts = Facts { agents: &[], resumable: &resumable, sessions: Some(&sessions), spawn_root: None };
        let same = || Snapshot { agents: Vec::new(), resumable: resumable.clone(), sessions: Some(sessions.clone()) };
        let unreadable = Facts { sessions: None, ..facts };
        assert!(sweep_temp(&home, &unreadable, false, &same).is_empty());
        // Sessions that took the name, or a tmux gone unreadable, after the first look.
        let reused = || {
            let mut now = same();
            now.sessions.as_mut().unwrap().extend(
                ["c-gone", "c-codex"].map(|n| (n.to_string(), t.path().join("elsewhere"))),
            );
            now
        };
        assert!(sweep_temp(&home, &facts, false, &reused).is_empty());
        assert!(sweep_temp(&home, &facts, false, &|| Snapshot { sessions: None, ..same() }).is_empty());
        assert!(home.join("sandbox/c-gone/tmp/deep/big").is_file() && home.join("codex/c-codex.tmp/big").is_file());

        let dirs = |items: &[TempItem]| items.iter().map(|i| i.dir.clone()).collect::<Vec<_>>();
        let gone = vec![home.join("sandbox/c-gone/tmp"), home.join("codex/c-codex.tmp")];
        let dry = sweep_temp(&home, &facts, true, &same);
        assert_eq!(dirs(&dry), gone);
        assert!(dry[0].bytes >= 8192 && home.join("sandbox/c-gone/tmp/deep/big").is_file());

        let done = sweep_temp(&home, &facts, false, &same);
        assert!(dirs(&done) == gone && done.iter().all(|i| i.error.is_none()), "{done:?}");
        // Emptied, not removed; the client home and the link target stay.
        assert!(names(&gone[0]).is_empty() && gone[0].is_dir() && gone[1].is_dir());
        assert!(home.join("sandbox/c-gone/home/transcript").is_file());
        assert!(outside.join("keep").is_file() && outside.join("as-host/tmp/keep").is_file());
        for host in ["c-live", "c-dorm", "c-renamed", "c-unknown"] {
            assert!(home.join("sandbox").join(host).join("tmp/deep/big").is_file(), "{host}");
        }
    }

    #[test]
    fn the_first_week_is_a_dry_run() {
        let t = tempfile::tempdir().unwrap();
        let logs = t.path().join("logs");
        assert_eq!(dry_run_until(&logs, 1000), Some(1000 + DRY_RUN_SECS));
        assert_eq!(dry_run_until(&logs, 999 + DRY_RUN_SECS), Some(1000 + DRY_RUN_SECS));
        assert_eq!(dry_run_until(&logs, 1000 + DRY_RUN_SECS), None);
        // Unwritable: the week never ends.
        let file = t.path().join("file");
        fs::write(&file, "").unwrap();
        assert_eq!(dry_run_until(&file, 5), Some(5 + DRY_RUN_SECS));
    }

    #[test]
    fn only_the_host_collects() {
        let _g = crate::paths::env_lock();
        let worker = [AgentFact { doc: json!({ "id": "a-w", "role": "worker" }), quiet_secs: 0 }];
        assert_eq!(off_host_reason(&worker), None);
        std::env::set_var("CDAMUX_AGENT_ID", "a-orch");
        assert_eq!(off_host_reason(&worker), None);
        std::env::set_var("CDAMUX_AGENT_ID", "a-w");
        assert_eq!(off_host_reason(&worker), Some("run by a worker"));
        std::env::set_var("CDAMUX_BROKER", "/run/b.sock");
        assert_eq!(off_host_reason(&[]), Some("inside a worker sandbox"));
    }
}

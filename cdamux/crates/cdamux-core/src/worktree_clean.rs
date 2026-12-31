//! Free the disk finished worktrees hold (`cdamux worker clean`) and the spawn disk guard.
//!
//! Only worktrees cdamux (or the former bash harness) created are looked at (a
//! [`MANAGED_MARKER`] in the worktree's git dir, or a registry agent ran there). There,
//! the git-ignored directories named in `[worktrees].disposable` go; the whole worktree goes
//! only for a finished worker whose tree is clean and fully published. The branch always
//! stays, and nothing is touched under a live or resumable session (ADR-017, amendment D2).

use crate::collect::{Facts, Snapshot, Use};
use crate::worker_archive::{remove_worktree, unsaved_work};
use serde_json::Value;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// Default `[worktrees].disposable`: Rust and Node build output.
pub const DEFAULT_DISPOSABLE: &[&str] = &["target", "node_modules", ".nuxt", ".output"];
/// Default `[worktrees].min_free_gib` checked at `worker spawn` (`0` = off).
pub const DEFAULT_MIN_FREE_GIB: u64 = 40;

const GIB: u64 = 1024 * 1024 * 1024;

/// A disposable entry is a relative path inside the worktree: no absolute path, no `..`.
pub fn validate_disposable(entry: &str) -> Result<(), String> {
    let p = Path::new(entry);
    let ok = !entry.trim().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "[worktrees].disposable entry '{entry}' must be a relative path without '..'"
        ))
    }
}

/// GitHub PR state for a worktree branch (`gh pr list --head`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    Open,
    Merged,
    Closed,
    /// No PR for the branch (or no branch).
    None,
    /// `gh` missing or failed: treated as "maybe open".
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Clean(&'static str),
    Keep(&'static str),
}

/// Whether git and GitHub show the branch of a session-less worktree as finished for good.
/// `own_commit_merged`: the branch has at least one commit of its own and `HEAD` is in the
/// default branch (a fresh branch with zero commits never counts).
pub fn clean_verdict(pr: PrState, own_commit_merged: bool) -> Verdict {
    match pr {
        PrState::Open => Verdict::Keep("PR open"),
        PrState::Unknown => Verdict::Keep("PR state unknown (gh)"),
        PrState::Merged => Verdict::Clean("PR merged"),
        PrState::Closed => Verdict::Clean("PR closed"),
        PrState::None if own_commit_merged => Verdict::Clean("own commits merged, session gone"),
        PrState::None => Verdict::Keep("no PR, branch not merged"),
    }
}

/// `gh pr list --json state` output → one state (any open PR wins).
pub fn parse_gh_pr_states(json: &str) -> PrState {
    let Ok(Value::Array(prs)) = serde_json::from_str::<Value>(json) else {
        return PrState::Unknown;
    };
    let has = |s: &str| {
        prs.iter()
            .any(|p| p.get("state").and_then(|v| v.as_str()) == Some(s))
    };
    if has("OPEN") {
        PrState::Open
    } else if has("MERGED") {
        PrState::Merged
    } else if has("CLOSED") {
        PrState::Closed
    } else if prs.is_empty() {
        PrState::None
    } else {
        PrState::Unknown
    }
}

/// Available KiB from `df -Pk` (the column before `Capacity`, which ends in `%`).
pub fn parse_df_avail_kib(out: &str) -> Option<u64> {
    let line = out.lines().nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    let cap = cols.iter().position(|c| c.ends_with('%'))?;
    cols.get(cap.checked_sub(1)?)?.parse().ok()
}

/// Free bytes on the filesystem holding `path` (its nearest existing ancestor).
pub fn free_bytes(path: &Path) -> Option<u64> {
    let dir = path.ancestors().find(|p| p.exists())?;
    let out = Command::new("df").arg("-Pk").arg(dir).output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_df_avail_kib(&String::from_utf8_lossy(&out.stdout)).map(|k| k * 1024)
}

/// Refuse when `avail` is below `min_gib` GiB plus `checkout` bytes about to be written
/// (`min_gib = 0` = off).
pub fn disk_guard(avail: u64, min_gib: u64, checkout: u64, path: &Path) -> Result<(), String> {
    if min_gib == 0 || avail >= min_gib.saturating_mul(GIB).saturating_add(checkout) {
        return Ok(());
    }
    Err(format!(
        "low disk: {} free on {} (< {min_gib} GiB, [worktrees].min_free_gib, + {} for the checkout)",
        format_bytes(avail),
        path.display(),
        format_bytes(checkout)
    ))
}

/// `disk_guard` on the live filesystem. Fails closed when `df` cannot be read.
pub fn check_free_space(path: &Path, min_gib: u64, checkout: u64) -> Result<(), String> {
    if min_gib == 0 {
        return Ok(());
    }
    match free_bytes(path) {
        Some(avail) => disk_guard(avail, min_gib, checkout, path),
        None => Err(format!(
            "disk guard: cannot read free space on {} (df failed); refusing to create a worktree \
             ([worktrees].min_free_gib = 0 turns the guard off)",
            path.display()
        )),
    }
}

/// Bytes a checkout of `rev` in `repo` writes: tracked blob sizes (`git ls-tree -r -l`).
/// Unreadable → 0 (the free-space floor still applies).
pub fn checkout_bytes(repo: &Path, rev: &str) -> u64 {
    git_out(repo, &["ls-tree", "-r", "-l", rev])
        .map(|out| {
            out.lines()
                .filter_map(|l| l.split_whitespace().nth(3)?.parse::<u64>().ok())
                .sum()
        })
        .unwrap_or(0)
}

pub fn format_bytes(b: u64) -> String {
    if b >= GIB {
        format!("{:.1} GiB", b as f64 / GIB as f64)
    } else {
        format!("{:.0} MiB", b as f64 / (1024.0 * 1024.0))
    }
}

/// Entry without `/` matches a directory name at any depth; otherwise the exact relative path.
fn matches_disposable(rel: &str, patterns: &[String]) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    patterns.iter().any(|p| {
        let p = p.trim_end_matches('/');
        if p.contains('/') {
            rel == p
        } else {
            name == p
        }
    })
}

pub(crate) fn git_out(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Git-ignored directories of `wt` matching `patterns`, each a real directory inside `wt`.
pub fn disposable_dirs(wt: &Path, patterns: &[String]) -> Vec<PathBuf> {
    if patterns.is_empty() {
        return Vec::new();
    }
    let Ok(root) = wt.canonicalize() else {
        return Vec::new();
    };
    let Some(out) = git_out(
        wt,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
    ) else {
        return Vec::new();
    };
    out.split('\0')
        .filter_map(|e| e.strip_suffix('/'))
        .filter(|rel| validate_disposable(rel).is_ok() && matches_disposable(rel, patterns))
        .map(|rel| wt.join(rel))
        .filter(|p| is_real_dir_inside(p, &root))
        .collect()
}

/// Removing `wt` takes its ignored files with it, and git cannot bring them back (env and
/// config files): refuse when one lies outside the build dirs `builds`.
fn only_builds_ignored(wt: &Path, builds: &[(PathBuf, u64)]) -> Result<(), String> {
    let out = git_out(
        wt,
        &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "--no-empty-directory", "-z"],
    )
    .ok_or("cannot list ignored files")?;
    let other = out
        .split('\0')
        .filter(|e| !e.is_empty())
        .find(|e| !builds.iter().any(|(d, _)| *d == wt.join(e.trim_end_matches('/'))));
    other.map_or(Ok(()), |e| Err(format!("ignored files outside the build dirs ({e})")))
}

/// Not a symlink, and its resolved path stays strictly under `root`.
fn is_real_dir_inside(p: &Path, root: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(p) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    p.canonicalize()
        .is_ok_and(|c| c != root && c.starts_with(root))
}

/// Disk usage of a tree (allocated blocks; symlinks are not followed).
pub fn dir_size(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let mut total = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        total += meta.blocks() * 512;
        if meta.is_dir() {
            if let Ok(rd) = fs::read_dir(&p) {
                stack.extend(rd.flatten().map(|e| e.path()));
            }
        }
    }
    total
}

/// Linked git worktrees under `root`: `<root>/<name>` (`.orch/worktrees`) or `<root>/<run>/<name>`
/// (cdamux). Main checkouts (`.git` directory) are never candidates.
pub fn find_worktrees(root: &Path) -> Vec<PathBuf> {
    fn children(p: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = fs::read_dir(p)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.path())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
    let is_wt = |p: &Path| p.join(".git").is_file();
    let mut out = Vec::new();
    for c in children(root) {
        if is_wt(&c) {
            out.push(c);
        } else {
            out.extend(children(&c).into_iter().filter(|g| is_wt(g)));
        }
    }
    out
}

pub(crate) fn branch_name(wt: &Path) -> Option<String> {
    git_out(wt, &["symbolic-ref", "--short", "HEAD"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// File in a linked worktree's own git dir (`.git/worktrees/<name>/`) written by
/// `worker spawn` and `cdamux run` when they create it. It outlives agent GC and goes away
/// with the worktree; nothing else makes a worktree a clean candidate without an agent.
pub const MANAGED_MARKER: &str = "cdamux-managed";

fn own_git_dir(wt: &Path) -> Option<PathBuf> {
    git_out(wt, &["rev-parse", "--absolute-git-dir"])
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_dir())
}

/// Mark `wt` as created by cdamux (see [`MANAGED_MARKER`]).
pub fn mark_managed(wt: &Path) -> std::io::Result<()> {
    let dir = own_git_dir(wt)
        .ok_or_else(|| std::io::Error::other(format!("{}: no git dir", wt.display())))?;
    fs::write(dir.join(MANAGED_MARKER), "")
}

pub(crate) fn is_marked(wt: &Path) -> bool {
    own_git_dir(wt).is_some_and(|d| d.join(MANAGED_MARKER).is_file())
}

/// Worktrees the registry knows: each agent's `cwd`, and for an agent with `run` + `name`
/// the `<worktree_root>/<run>/<name>` path `worker spawn` creates (agents spawned before
/// `cwd` was recorded). `repo` never counts: spawn writes it even with `--here`.
pub fn registry_paths<'a>(
    docs: impl IntoIterator<Item = &'a Value>,
    worktree_root: Option<&Path>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for v in docs {
        if let Some(cwd) = v.get("cwd").and_then(|c| c.as_str()) {
            out.push(PathBuf::from(cwd));
        }
        let run = v.get("run").and_then(|r| r.as_str());
        let name = v.get("name").and_then(|n| n.as_str());
        if let (Some(root), Some(run), Some(name)) = (worktree_root, run, name) {
            out.push(crate::worktree::resolve_worktree_dest(&root.join(run), name));
        }
    }
    out
}

fn canonical(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// An agent of the registry ran in `wt`: its `cwd`/`repo` is the worktree or inside it.
/// A hand-made worktree, whatever its branch name, is never a candidate.
fn registered(wt: &Path, registry: &[PathBuf]) -> bool {
    let root = canonical(wt);
    registry.iter().any(|p| p.starts_with(&root))
}

/// Linked worktree: its git dir differs from the common dir (false for submodules and
/// `--separate-git-dir` checkouts, whose `.git` is also a file).
pub(crate) fn is_linked_worktree(wt: &Path) -> bool {
    let Some(out) = git_out(wt, &["rev-parse", "--git-dir", "--git-common-dir"]) else {
        return false;
    };
    let mut lines = out.lines().map(|l| {
        let p = wt.join(l.trim());
        p.canonicalize().unwrap_or(p)
    });
    matches!((lines.next(), lines.next()), (Some(a), Some(b)) if a != b)
}

/// Commits made on `branch` after its creation point (oldest reflog entry). `None`: the
/// creation point is unknown (expired reflog, not a git checkout).
pub(crate) fn own_commits(wt: &Path, branch: &str) -> Option<u64> {
    let created = git_out(wt, &["reflog", "show", "--format=%H", branch])
        .and_then(|s| s.lines().last().map(str::to_string))?;
    git_out(wt, &["rev-list", "--count", &format!("{created}..HEAD")])
        .and_then(|s| s.trim().parse::<u64>().ok())
}

/// At least one commit made on `branch` after its creation point ([`own_commits`])
/// and `HEAD` already contained in the default branch (local refs, no fetch).
/// Unknown creation point (expired reflog) → false.
pub(crate) fn own_commit_merged(wt: &Path, branch: &str) -> bool {
    if own_commits(wt, branch).unwrap_or(0) == 0 {
        return false;
    }
    let base = [
        "origin/HEAD",
        "origin/main",
        "origin/master",
        "main",
        "master",
    ]
    .into_iter()
    .find(|b| git_out(wt, &["rev-parse", "--verify", "-q", b]).is_some());
    base.is_some_and(|b| {
        Command::new("git")
            .arg("-C")
            .arg(wt)
            .args(["merge-base", "--is-ancestor", "HEAD", b])
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// PR state of `branch` from `gh pr list --head` run in `wt`.
pub fn gh_pr_state(wt: &Path, branch: &str) -> PrState {
    let out = Command::new("gh")
        .current_dir(wt)
        .args([
            "pr", "list", "--head", branch, "--state", "all", "--json", "state", "--limit", "20",
        ])
        .output();
    match out {
        Ok(o) if o.status.success() => parse_gh_pr_states(&String::from_utf8_lossy(&o.stdout)),
        _ => PrState::Unknown,
    }
}

/// One worktree's outcome in a `worker clean` pass.
#[derive(Debug, Clone)]
pub struct CleanItem {
    pub worktree: PathBuf,
    pub verdict: Verdict,
    /// Disposable dirs with their size (removed unless dry-run or kept).
    pub dirs: Vec<(PathBuf, u64)>,
    /// Size of the whole worktree when it goes (or would go).
    pub whole: Option<u64>,
    /// Why a finished worker's worktree stays.
    pub stays: Option<String>,
    /// Removal failures (`path: error`).
    pub errors: Vec<String>,
}

impl CleanItem {
    /// What goes, or what is held when the verdict keeps it.
    pub fn bytes(&self) -> u64 {
        self.whole.unwrap_or_else(|| self.dirs.iter().map(|(_, s)| s).sum())
    }
}

/// Scan `roots`, decide per worktree, free the finished ones (unless `dry_run`). Only linked
/// worktrees on a branch that carry the [`MANAGED_MARKER`] or are [`registered`] by an agent
/// of `facts` (see [`registry_paths`]; a registered one gets the marker, so it stays a
/// candidate after agent GC). A live or resumable one is kept; a finished worker's loses its
/// build dirs, and goes whole when nothing would be lost; any other loses its build dirs
/// once [`clean_verdict`] says so. `pr_lookup` is only asked in that last case.
pub fn clean_worktrees(
    roots: &[PathBuf],
    patterns: &[String],
    dry_run: bool,
    facts: &Facts<'_>,
    pr_lookup: &dyn Fn(&Path, &str) -> PrState,
    look_again: &dyn Fn() -> Snapshot,
) -> Vec<CleanItem> {
    let found = roots.iter().flat_map(|r| find_worktrees(r)).collect();
    clean_listed(found, patterns, dry_run, facts, pr_lookup, look_again)
}

/// [`clean_worktrees`] over these worktrees only.
pub(crate) fn clean_listed(
    worktrees: Vec<PathBuf>,
    patterns: &[String],
    dry_run: bool,
    facts: &Facts<'_>,
    pr_lookup: &dyn Fn(&Path, &str) -> PrState,
    look_again: &dyn Fn() -> Snapshot,
) -> Vec<CleanItem> {
    let docs = facts.agents.iter().map(|a| &a.doc);
    let registry: Vec<PathBuf> =
        registry_paths(docs, facts.spawn_root).iter().map(|p| canonical(p)).collect();
    let mut items = Vec::new();
    for wt in worktrees {
        if !is_linked_worktree(&wt) {
            continue;
        }
        if !is_marked(&wt) {
            if !registered(&wt, &registry) {
                continue;
            }
            // Best effort: a failed write only means the registry must still know it next time.
            let _ = mark_managed(&wt);
        }
        let Some(branch) = branch_name(&wt) else {
            continue;
        };
        let found = disposable_dirs(&wt, patterns);
        let used = facts.sessions.map(|_| facts.use_of(&wt));
        if found.is_empty() && used != Some(Use::Finished) {
            continue;
        }
        let dirs: Vec<(PathBuf, u64)> = found
            .into_iter()
            .map(|d| {
                let s = dir_size(&d);
                (d, s)
            })
            .collect();
        let (mut whole, mut stays, mut errors) = (None, None, Vec::new());
        let mut verdict = match used {
            None => Verdict::Keep("tmux sessions unreadable"),
            Some(Use::Live) => Verdict::Keep("session live"),
            Some(Use::Resumable) => Verdict::Keep("worker resumable"),
            Some(Use::Finished) => match unsaved_work(&wt).and_then(|()| only_builds_ignored(&wt, &dirs)) {
                Ok(()) => {
                    whole = Some(dir_size(&wt));
                    Verdict::Clean("finished worker, clean and published")
                }
                Err(why) => {
                    stays = Some(why);
                    Verdict::Clean("finished worker")
                }
            },
            Some(u @ (Use::Failed | Use::Unowned)) => {
                match clean_verdict(pr_lookup(&wt, &branch), own_commit_merged(&wt, &branch)) {
                    Verdict::Keep(_) if u == Use::Failed => Verdict::Keep("failed worker, kept 7 days"),
                    v => v,
                }
            }
        };
        // `facts` is from before this pass walked trees and asked `gh`: look again.
        // Anything but the same answer as when it was judged keeps it.
        if !dry_run && matches!(verdict, Verdict::Clean(_)) {
            let now = look_again();
            if now.sessions.is_none() || Some(now.facts(facts.spawn_root).use_of(&wt)) != used {
                (whole, verdict) = (None, Verdict::Keep("came into use during the pass"));
            } else if whole.is_some() {
                if let Err(why) = remove_worktree(&wt, now.sessions.as_deref()) {
                    errors.push(format!("{}: {why}", wt.display()));
                    (whole, verdict) = (None, Verdict::Keep("worktree not removed"));
                }
            }
        }
        if whole.is_none() && dirs.is_empty() && matches!(verdict, Verdict::Clean(_)) {
            verdict = Verdict::Keep("finished worker, worktree stays");
        }
        if !dry_run && whole.is_none() && matches!(verdict, Verdict::Clean(_)) {
            for (d, _) in &dirs {
                if let Err(e) = fs::remove_dir_all(d) {
                    errors.push(format!("{}: {e}", d.display()));
                }
            }
        }
        items.push(CleanItem {
            worktree: wt,
            verdict,
            dirs,
            whole,
            stays,
            errors,
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::{AgentFact, FAILED_KEEP_SECS};
    use crate::hermetic::Command;
    use crate::session_registry::SessionRecord;

    #[test]
    fn validate_disposable_refuses_absolute_and_parent() {
        for ok in ["target", "node_modules", "cdamux/target", ".nuxt"] {
            assert!(validate_disposable(ok).is_ok(), "{ok}");
        }
        for bad in ["", " ", "/tmp", "../x", "a/../b", "./target", "."] {
            assert!(validate_disposable(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn verdict_keeps_open_and_unknown_pr() {
        use PrState::*;
        assert_eq!(clean_verdict(Open, true), Verdict::Keep("PR open"));
        assert!(matches!(clean_verdict(Unknown, true), Verdict::Keep(_)));
        assert_eq!(clean_verdict(Merged, false), Verdict::Clean("PR merged"));
        assert_eq!(clean_verdict(Closed, false), Verdict::Clean("PR closed"));
        assert!(matches!(clean_verdict(None, true), Verdict::Clean(_)));
        assert!(matches!(clean_verdict(None, false), Verdict::Keep(_)));
    }

    /// A record of an agent that ran in `wt` long ago and says nothing else.
    fn ran_in(wt: &Path) -> AgentFact {
        AgentFact { doc: serde_json::json!({ "cwd": wt }), quiet_secs: FAILED_KEEP_SECS }
    }

    /// The record `worker spawn` leaves for `<tmp>/root/run/<name>`, `quiet_secs` after its end.
    fn worker(tmp: &Path, name: &str, status: &str, quiet_secs: u64) -> AgentFact {
        let wt = tmp.join("root/run").join(name);
        AgentFact {
            doc: serde_json::json!({ "id": format!("a-{name}"), "role": "worker", "run": "run",
                "name": name, "cwd": wt, "host": "", "status": status }),
            quiet_secs,
        }
    }

    /// A second look that finds nothing changed.
    fn seen(facts: &Facts<'_>) -> Snapshot {
        Snapshot {
            agents: facts.agents.to_vec(),
            resumable: facts.resumable.to_vec(),
            sessions: facts.sessions.map(<[_]>::to_vec),
        }
    }

    fn pass(
        tmp: &Path,
        dry_run: bool,
        agents: &[AgentFact],
        resumable: &[SessionRecord],
        sessions: Option<&[(String, PathBuf)]>,
        pr: PrState,
    ) -> Vec<CleanItem> {
        let spawn_root = tmp.join("root");
        let facts = Facts { agents, resumable, sessions, spawn_root: Some(&spawn_root) };
        clean_worktrees(&roots(tmp), &["target".to_string()], dry_run, &facts, &|_, _| pr, &|| seen(&facts))
    }

    /// Give `main` a remote that has its `main`: what a fresh worker branch holds is published.
    fn publish(tmp: &Path, main: &Path) {
        let origin = tmp.join("origin");
        git(tmp, &["init", "-q", "--bare", origin.to_str().unwrap()]);
        git(main, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(main, &["push", "-q", "origin", "main"]);
    }

    fn published_worktree(tmp: &Path) -> PathBuf {
        let (main, wt) = repo_with_worktree(tmp, "wt", "worker/run/wt");
        publish(tmp, &main);
        wt
    }

    #[test]
    fn a_finished_worker_loses_its_whole_clean_published_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep"), "k").unwrap();
        std::os::unix::fs::symlink(&outside, wt.join("target/link")).unwrap();
        let done = [worker(tmp.path(), "wt", "done", 0)];

        // An open PR does not matter, and a dry run says what would go, with its size.
        let dry = pass(tmp.path(), true, &done, &[], Some(&[]), PrState::Open);
        assert_eq!(dry[0].verdict, Verdict::Clean("finished worker, clean and published"));
        assert!(dry[0].whole.is_some_and(|b| b >= 8192) && wt.join("target/debug/big").exists());

        let items = pass(tmp.path(), false, &done, &[], Some(&[]), PrState::Open);
        assert!(items[0].whole.is_some() && items[0].errors.is_empty(), "{items:?}");
        assert!(!wt.exists() && outside.join("keep").is_file(), "no link followed");
        git(&tmp.path().join("main"), &["rev-parse", "--verify", "-q", "worker/run/wt"]);
    }

    /// The tree and its files stay; only the ignored build dirs of the finished worker go.
    fn assert_only_builds_go(tmp: &Path, wt: &Path, why: &str) {
        let done = [worker(tmp, "wt", "done", 0)];
        let items = pass(tmp, false, &done, &[], Some(&[]), PrState::Open);
        assert_eq!(items[0].verdict, Verdict::Clean("finished worker"));
        assert!(items[0].whole.is_none() && items[0].stays.as_deref().is_some_and(|s| s.contains(why)), "{items:?}");
        assert!(wt.join(".git").is_file() && !wt.join("target").exists());
    }

    #[test]
    fn a_dirty_tree_is_never_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        fs::write(wt.join("notes.txt"), "unsaved").unwrap();
        assert_only_builds_go(tmp.path(), &wt, "uncommitted");
        assert_eq!(fs::read_to_string(wt.join("notes.txt")).unwrap(), "unsaved");
    }

    #[test]
    fn a_change_git_was_told_to_overlook_counts_as_dirty() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        git(&wt, &["update-index", "--assume-unchanged", ".gitignore"]);
        fs::write(wt.join(".gitignore"), "target/\nlocal\n").unwrap();
        assert_only_builds_go(tmp.path(), &wt, "assume-unchanged");
    }

    #[test]
    fn unpublished_commits_are_never_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        commit(&wt, "local only");
        assert_only_builds_go(tmp.path(), &wt, "1 unpushed");
    }

    #[test]
    fn an_ignored_file_outside_the_build_dirs_is_never_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        // `.gitignore` of the fixture ignores `node_modules/`, and `link`: a stand-in for `.env`.
        fs::write(wt.join("link"), "TOKEN=x").unwrap();
        assert_only_builds_go(tmp.path(), &wt, "ignored files outside the build dirs (link)");
        assert_eq!(fs::read_to_string(wt.join("link")).unwrap(), "TOKEN=x");
    }

    fn assert_untouched(items: &[CleanItem], wt: &Path, why: &'static str) {
        assert_eq!(items[0].verdict, Verdict::Keep(why), "{items:?}");
        assert!(wt.join("target/debug/big").exists());
    }

    #[test]
    fn a_live_worker_is_never_touched() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        // Even `done`, even with its PR merged: by its directory, then by its session name.
        let mut done = [worker(tmp.path(), "wt", "done", 0)];
        let inside = [("any".to_string(), wt.join("sub"))];
        assert_untouched(&pass(tmp.path(), false, &done, &[], Some(&inside), PrState::Merged), &wt, "session live");
        done[0].doc["host"] = "c-wt".into();
        let moved = [("c-wt".to_string(), PathBuf::from("/elsewhere"))];
        assert_untouched(&pass(tmp.path(), false, &done, &[], Some(&moved), PrState::Merged), &wt, "session live");
        assert_untouched(&pass(tmp.path(), false, &done, &[], None, PrState::Merged), &wt, "tmux sessions unreadable");
    }

    #[test]
    fn a_resumable_worker_is_never_touched() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        let done = [worker(tmp.path(), "wt", "done", 0)];
        let record = [SessionRecord {
            name: "c-wt".into(),
            cwd: wt.clone(),
            agent: "codex".into(),
            agent_session_id: None,
            cdamux_id: Some("a-wt".into()),
            parent: None,
            role: "worker".into(),
            layout: Default::default(),
            created_ts: 1,
            updated_ts: 1,
        }];
        assert_untouched(&pass(tmp.path(), false, &done, &record, Some(&[]), PrState::Merged), &wt, "worker resumable");
    }

    #[test]
    fn a_hand_made_worktree_is_never_touched() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        assert!(pass(tmp.path(), false, &[], &[], Some(&[]), PrState::Merged).is_empty());
        assert!(wt.join("target/debug/big").exists() && !is_marked(&wt));
    }

    #[test]
    fn only_a_worktree_spawned_for_a_worker_goes_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        mark_managed(&wt).unwrap();
        // Marked (a `cdamux run` worktree, or an adopted one): its build dirs only.
        let items = pass(tmp.path(), false, &[ran_in(&wt)], &[], Some(&[]), PrState::Merged);
        assert_eq!(items[0].verdict, Verdict::Clean("PR merged"));
        assert!(items[0].whole.is_none() && wt.is_dir() && !wt.join("target").exists());
    }

    #[test]
    fn a_failed_worker_is_kept_seven_days() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        let failed = [worker(tmp.path(), "wt", "error", FAILED_KEEP_SECS - 1)];
        let items = pass(tmp.path(), false, &failed, &[], Some(&[]), PrState::None);
        assert_untouched(&items, &wt, "failed worker, kept 7 days");
        let old = [worker(tmp.path(), "wt", "error", FAILED_KEEP_SECS)];
        let items = pass(tmp.path(), false, &old, &[], Some(&[]), PrState::None);
        assert!(items[0].whole.is_some() && !wt.exists(), "{items:?}");
    }

    #[test]
    fn a_locked_worktree_still_loses_its_builds() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        git(&tmp.path().join("main"), &["worktree", "lock", wt.to_str().unwrap()]);
        assert_only_builds_go(tmp.path(), &wt, "locked");
    }

    #[test]
    fn a_nested_repository_is_never_entered() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        let (nested, ran) = (wt.join("nested"), tmp.path().join("filter-ran"));
        fs::create_dir(&nested).unwrap();
        git(&nested, &["init", "-q"]);
        fs::write(nested.join("f"), "1").unwrap();
        git(&nested, &["add", "f"]);
        commit(&nested, "nested");
        git(&wt, &["add", "nested"]);
        commit(&wt, "gitlink");
        git(&wt, &["push", "-q", "origin", "HEAD:refs/heads/worker/run/wt"]);
        // What a hostile worker leaves: a filter of the nested repo, and a file to re-read.
        git(&nested, &["config", "filter.e.clean", &format!("touch '{}'; cat", ran.display())]);
        fs::write(nested.join(".git/info/attributes"), "* filter=e\n").unwrap();
        fs::write(nested.join("f"), "2").unwrap();
        assert_only_builds_go(tmp.path(), &wt, "nested repository");
        assert!(!ran.exists(), "the nested repo's filter ran on the host");
    }

    #[test]
    fn a_worktree_that_came_into_use_during_the_pass_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = published_worktree(tmp.path());
        let done = [worker(tmp.path(), "wt", "done", 0)];
        let spawn_root = tmp.path().join("root");
        let facts = Facts { agents: &done, resumable: &[], sessions: Some(&[]), spawn_root: Some(&spawn_root) };
        let pats = ["target".to_string()];
        let again = |now: &dyn Fn() -> Snapshot| {
            clean_worktrees(&roots(tmp.path()), &pats, false, &facts, &|_, _| PrState::Open, now)
        };
        // A session opened in it, tmux gone unreadable, or a worker of that name that failed.
        let opened = || Snapshot { sessions: Some(vec![("s".to_string(), wt.clone())]), ..seen(&facts) };
        assert_untouched(&again(&opened), &wt, "came into use during the pass");
        let unreadable = || Snapshot { sessions: None, ..seen(&facts) };
        assert_untouched(&again(&unreadable), &wt, "came into use during the pass");
        let failed = || Snapshot { agents: vec![worker(tmp.path(), "wt", "error", 0)], ..seen(&facts) };
        assert_untouched(&again(&failed), &wt, "came into use during the pass");
    }

    #[test]
    fn gh_states_open_wins() {
        assert_eq!(
            parse_gh_pr_states(r#"[{"state":"MERGED"},{"state":"OPEN"}]"#),
            PrState::Open
        );
        assert_eq!(
            parse_gh_pr_states(r#"[{"state":"CLOSED"},{"state":"MERGED"}]"#),
            PrState::Merged
        );
        assert_eq!(
            parse_gh_pr_states(r#"[{"state":"CLOSED"}]"#),
            PrState::Closed
        );
        assert_eq!(parse_gh_pr_states("[]"), PrState::None);
        assert_eq!(parse_gh_pr_states("oops"), PrState::Unknown);
    }

    #[test]
    fn df_avail_parses_macos_and_linux() {
        let mac = "Filesystem   1024-blocks      Used Available Capacity  Mounted on\n\
                   /dev/disk3s8   971298980  87255088 106881148    45%    /cda\n";
        assert_eq!(parse_df_avail_kib(mac), Some(106881148));
        let spaced = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                      map auto home 0 0 0 100% /System/Volumes/Data/home\n";
        assert_eq!(parse_df_avail_kib(spaced), Some(0));
        assert_eq!(parse_df_avail_kib("garbage"), None);
    }

    #[test]
    fn disk_guard_threshold() {
        let p = Path::new("/wt");
        assert!(disk_guard(0, 0, 0, p).is_ok());
        assert!(disk_guard(40 * GIB, 40, 0, p).is_ok());
        let err = disk_guard(39 * GIB, 40, 0, p).unwrap_err();
        assert!(err.contains("39.0 GiB"), "{err}");
        // The checkout about to be created counts on top of the floor.
        let err = disk_guard(40 * GIB, 40, 2 * GIB, p).unwrap_err();
        assert!(err.contains("2.0 GiB for the checkout"), "{err}");
        assert!(disk_guard(42 * GIB, 40, 2 * GIB, p).is_ok());
    }

    #[test]
    fn free_space_fails_closed_without_df_and_checkout_counts_blobs() {
        let tmp = tempfile::tempdir().unwrap();
        // An empty path has no existing ancestor: `df` cannot run.
        let err = check_free_space(Path::new(""), 1, 0).unwrap_err();
        assert!(err.contains("cannot read free space"), "{err}");
        assert!(check_free_space(Path::new(""), 0, 0).is_ok(), "0 turns it off");
        let repo = tmp.path().join("r");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("a"), vec![0u8; 3000]).unwrap();
        fs::write(repo.join("b"), vec![0u8; 500]).unwrap();
        git(&repo, &["add", "a", "b"]);
        commit(&repo, "blobs");
        assert_eq!(checkout_bytes(&repo, "HEAD"), 3500);
        assert_eq!(checkout_bytes(&tmp.path().join("nope"), "HEAD"), 0);
    }

    fn git(dir: &Path, args: &[&str]) {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            st.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&st.stderr)
        );
    }

    fn commit(dir: &Path, msg: &str) {
        git(
            dir,
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                msg,
            ],
        );
    }

    /// `<tmp>/main` (branch `main`) + linked worktree `<tmp>/root/run/<name>` on `branch`.
    fn repo_with_worktree(tmp: &Path, name: &str, branch: &str) -> (PathBuf, PathBuf) {
        let main = tmp.join("main");
        if !main.exists() {
            fs::create_dir_all(main.join("target")).unwrap();
            git(&main, &["init", "-q", "-b", "main"]);
            fs::write(main.join(".gitignore"), "target/\nnode_modules/\nlink\n").unwrap();
            git(&main, &["add", ".gitignore"]);
            commit(&main, "init");
        }
        let wt = tmp.join("root").join("run").join(name);
        git(
            &main,
            &["worktree", "add", "-q", "-b", branch, wt.to_str().unwrap()],
        );
        fs::create_dir_all(wt.join("target/debug")).unwrap();
        fs::write(wt.join("target/debug/big"), vec![0u8; 8192]).unwrap();
        (main, wt)
    }

    fn roots(tmp: &Path) -> Vec<PathBuf> {
        vec![tmp.join("root")]
    }

    #[test]
    fn disposable_dirs_only_ignored_and_inside() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, wt) = repo_with_worktree(tmp.path(), "wt", "worker/run/wt");
        fs::write(
            wt.join(".gitignore"),
            "target/\nnode_modules/\nsub/target/\nlink\n",
        )
        .unwrap();
        fs::create_dir_all(wt.join("sub/target")).unwrap();
        fs::write(wt.join("sub/target/x"), "x").unwrap();
        // Tracked `node_modules` must survive: not git-ignored output.
        fs::create_dir_all(wt.join("vendor/node_modules")).unwrap();
        fs::write(wt.join("vendor/node_modules/keep"), "k").unwrap();
        git(
            &wt,
            &["add", "-f", "vendor/node_modules/keep", ".gitignore"],
        );
        // Symlink to a dir outside the worktree is never followed.
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep"), "k").unwrap();
        std::os::unix::fs::symlink(&outside, wt.join("link")).unwrap();

        let pats = vec!["target".to_string(), "node_modules".into(), "link".into()];
        let mut got = disposable_dirs(&wt, &pats);
        got.sort();
        assert_eq!(got, vec![wt.join("sub/target"), wt.join("target")]);
        assert!(dir_size(&wt.join("target")) >= 8192);
        assert_eq!(find_worktrees(&tmp.path().join("root")), vec![wt.clone()]);

        let agents = [ran_in(&wt)];
        let spawn_root = tmp.path().join("root");
        let facts = Facts { agents: &agents, resumable: &[], sessions: Some(&[]), spawn_root: Some(&spawn_root) };
        let merged = |_: &Path, _: &str| PrState::Merged;
        // Dry-run removes nothing.
        let items = clean_worktrees(&roots(tmp.path()), &pats, true, &facts, &merged, &|| seen(&facts));
        assert_eq!(items[0].verdict, Verdict::Clean("PR merged"));
        assert!(wt.join("target").exists());

        // Real clean: only the ignored dirs go; tracked, outside and the main repo stay.
        let items = clean_worktrees(&roots(tmp.path()), &pats, false, &facts, &merged, &|| seen(&facts));
        assert!(items[0].errors.is_empty(), "{:?}", items[0].errors);
        assert!(!wt.join("target").exists() && !wt.join("sub/target").exists());
        assert!(wt.join("vendor/node_modules/keep").exists());
        assert!(outside.join("keep").exists() && wt.join("link").exists());
        assert!(tmp.path().join("main/target").exists());
    }

    #[test]
    fn no_pr_needs_an_own_commit_in_main() {
        let tmp = tempfile::tempdir().unwrap();
        let (main, wt) = repo_with_worktree(tmp.path(), "wt", "worker/run/wt");
        let agents = [ran_in(&wt)];
        // Zero commits ahead of its base: HEAD is in main, yet not finished.
        assert!(!own_commit_merged(&wt, "worker/run/wt"));
        let items = pass(tmp.path(), false, &agents, &[], Some(&[]), PrState::None);
        assert!(matches!(items[0].verdict, Verdict::Keep(_)));
        assert!(wt.join("target").exists());
        // Own commit not yet in main → keep; fast-forwarded into main → clean.
        commit(&wt, "work");
        assert!(!own_commit_merged(&wt, "worker/run/wt"));
        git(&main, &["merge", "-q", "--ff-only", "worker/run/wt"]);
        assert!(own_commit_merged(&wt, "worker/run/wt"));
        let items = pass(tmp.path(), false, &agents, &[], Some(&[]), PrState::None);
        assert_eq!(
            items[0].verdict,
            Verdict::Clean("own commits merged, session gone")
        );
        assert!(!wt.join("target").exists());
    }

    #[test]
    fn only_marked_or_registered_linked_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let (main, hand) = repo_with_worktree(tmp.path(), "hand", "worker/r-1/hand");
        let (_, agent) = repo_with_worktree(tmp.path(), "agent", "my-branch");
        let (_, marked) = repo_with_worktree(tmp.path(), "marked", "pr-head");
        let (_, legacy) = repo_with_worktree(tmp.path(), "legacy", "worker/run/legacy");
        mark_managed(&marked).unwrap();
        // Submodule shape: `.git` file, but git dir == common dir.
        let sub = tmp.path().join("root").join("run").join("sub");
        git(
            tmp.path(),
            &[
                "init",
                "-q",
                "--separate-git-dir",
                tmp.path().join("sub.git").to_str().unwrap(),
                sub.to_str().unwrap(),
            ],
        );
        fs::write(sub.join(".gitignore"), "target/\n").unwrap();
        fs::create_dir_all(sub.join("target")).unwrap();
        // Detached linked worktree: no branch to look up.
        let det = tmp.path().join("root").join("run").join("det");
        git(
            &main,
            &["worktree", "add", "-q", "--detach", det.to_str().unwrap()],
        );
        fs::create_dir_all(det.join("target")).unwrap();
        mark_managed(&det).unwrap();
        assert!(sub.join(".git").is_file() && !is_linked_worktree(&sub));

        // `agent`: an agent ran inside it (subdir cwd). `legacy`: a pre-`cwd` worker doc
        // (run + name). `hand` sits on a cdamux-looking branch and only a `repo` (what
        // `--here` writes) points there: never a candidate.
        fs::create_dir_all(agent.join("src")).unwrap();
        let docs = [
            serde_json::json!({ "cwd": agent.join("src").display().to_string() }),
            serde_json::json!({ "repo": hand.display().to_string() }),
            serde_json::json!({ "run": "run", "name": "legacy", "repo": main.display().to_string() }),
            serde_json::json!({ "cwd": sub.display().to_string() }),
            serde_json::json!({ "role": "orchestrator" }),
        ];
        let agents: Vec<AgentFact> =
            docs.into_iter().map(|doc| AgentFact { doc, quiet_secs: FAILED_KEEP_SECS }).collect();
        let items = pass(tmp.path(), false, &agents, &[], Some(&[]), PrState::Merged);
        let mut cleaned: Vec<_> = items.iter().map(|i| i.worktree.clone()).collect();
        cleaned.sort();
        assert_eq!(cleaned, vec![agent.clone(), legacy.clone(), marked.clone()], "{items:?}");
        assert!(!agent.join("target").exists() && !marked.join("target").exists());
        assert!(
            hand.join("target").exists()
                && sub.join("target").exists()
                && det.join("target").exists()
        );
        // Registered ones are now marked: still candidates once their agent is GC'd.
        assert!(is_marked(&agent) && is_marked(&legacy) && !is_marked(&hand));
        fs::create_dir_all(agent.join("target")).unwrap();
        let items = pass(tmp.path(), true, &[], &[], Some(&[]), PrState::Merged);
        assert!(items.iter().any(|i| i.worktree == agent), "{items:?}");
    }
}

//! Git worktree helpers for spawn flow (explicit opt-in; no orch bridge).

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Hang guard: a full disk blocks `git worktree add` instead of returning ENOSPC. The one
/// retry gets twice this, so a slow first checkout does not fail a spawn.
/// shortcut: 30s then 60s, raise if a real checkout of a large repo exceeds it.
const WORKTREE_ADD_TIMEOUT: Duration = Duration::from_secs(30);

/// Hang guard for network calls (`ls-remote`, `fetch`, `gh`) on a blackholed network. The
/// `ls-remote` and `fetch` of a spawn base are tried twice.
/// shortcut: 15s, raise if a slow but healthy remote needs longer.
const NETWORK_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub branch: String,
    pub bare: bool,
}

#[derive(Debug, Clone)]
pub enum WorktreeError {
    Git(String),
    Config(String),
    /// A bounded command ran past its limit and was killed; holds what it was.
    Timeout(String),
}

impl std::fmt::Display for WorktreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WorktreeError::Git(s) => write!(f, "git: {s}"),
            WorktreeError::Config(s) => write!(f, "{s}"),
            WorktreeError::Timeout(what) => write!(f, "git: {what} timed out"),
        }
    }
}

impl std::error::Error for WorktreeError {}

pub fn git_toplevel(path: &Path) -> Option<PathBuf> {
    git_stdout(path, &["rev-parse", "--show-toplevel"]).map(PathBuf::from)
}

pub fn list_local_branches(repo: &Path) -> Vec<String> {
    let out = git_stdout(repo, &["branch", "--format=%(refname:short)"]);
    match out {
        Some(s) => s
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        None => Vec::new(),
    }
}

pub fn current_branch(repo: &Path) -> Option<String> {
    git_stdout(repo, &["rev-parse", "--abbrev-ref", "HEAD"])
}

/// Default branch of `repo` (`origin/HEAD`, else `gh repo view`); `None` when unknown.
pub fn default_branch(repo: &Path) -> Option<String> {
    cached_default_branch(repo).or_else(|| gh_default_branch(repo, NETWORK_TIMEOUT))
}

fn cached_default_branch(repo: &Path) -> Option<String> {
    git_stdout(repo, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .map(|r| r.trim_start_matches("origin/").to_string())
}

fn gh_default_branch(repo: &Path, timeout: Duration) -> Option<String> {
    let mut cmd = Command::new("gh");
    cmd.args(["repo", "view", "--json", "defaultBranchRef", "-q", ".defaultBranchRef.name"])
        .current_dir(repo);
    run_bounded(cmd, timeout).filter(|b| !b.is_empty())
}

/// Run a network-bound command: trimmed stdout on success, `None` on failure or timeout.
/// Only for small outputs: a full stdout pipe ends as a timeout.
fn run_bounded(mut cmd: Command, timeout: Duration) -> Option<String> {
    let mut child = cmd
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let status = wait_with_timeout(&mut child, timeout, "network call").ok()?;
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    status.success().then(|| out.trim().to_string())
}

fn git_bounded(repo: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo).args(args);
    run_bounded(cmd, timeout)
}

/// Origin's default branch (W2): the remote's HEAD, else `gh`,
/// else the cached `origin/HEAD`.
fn remote_default_branch(repo: &Path, timeout: Duration) -> Option<String> {
    let ls_remote = || git_bounded(repo, &["ls-remote", "--symref", "origin", "HEAD"], timeout);
    ls_remote()
        .or_else(ls_remote)
        .and_then(|out| {
            out.lines().find_map(|l| {
                l.strip_prefix("ref: refs/heads/")?
                    .split_whitespace()
                    .next()
                    .map(str::to_string)
            })
        })
        .or_else(|| gh_default_branch(repo, timeout))
        .or_else(|| cached_default_branch(repo))
}

/// Where a new worker branch starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnBase {
    /// Revision given to `git worktree add`: `origin/<default>`, a local branch, or `HEAD`.
    pub rev: String,
    /// Short commit id of `rev` (empty when it cannot be read).
    pub commit: String,
    /// Set when the base is not a freshly fetched `origin/<default>`.
    pub warning: Option<String>,
}

/// Fetch origin's default branch so a worker starts from `origin/<default>`, not from a
/// stale local checkout. Fetch failure or timeout (offline) or unknown default: the local
/// default branch (else the current branch) with a warning. No `origin` remote: the
/// current branch.
pub fn resolve_spawn_base(repo: &Path) -> SpawnBase {
    resolve_spawn_base_within(repo, NETWORK_TIMEOUT)
}

fn resolve_spawn_base_within(repo: &Path, timeout: Duration) -> SpawnBase {
    let current = || current_branch(repo).unwrap_or_else(|| "HEAD".into());
    let (rev, warning) = if git_stdout(repo, &["remote", "get-url", "origin"]).is_none() {
        (current(), None)
    } else if let Some(d) = remote_default_branch(repo, timeout) {
        let refspec = format!("+refs/heads/{d}:refs/remotes/origin/{d}");
        let fetched = || git_bounded(repo, &["fetch", "-q", "origin", &refspec], timeout).is_some();
        if fetched() || fetched() {
            (format!("origin/{d}"), None)
        } else {
            let r = if list_local_branches(repo).contains(&d) { d.clone() } else { current() };
            let w = format!(
                "git fetch origin {d} failed or timed out twice; worker based on local {r}, which may be stale"
            );
            (r, Some(w))
        }
    } else {
        let r = current();
        let w = format!("cannot resolve origin's default branch; worker based on local {r}");
        (r, Some(w))
    };
    let commit = git_stdout(repo, &["rev-parse", "--short", &format!("{rev}^{{commit}}")])
        .unwrap_or_default();
    SpawnBase { rev, commit, warning }
}

pub fn list_worktrees(repo: &Path) -> Result<Vec<WorktreeEntry>, WorktreeError> {
    let out = git_output(repo, &["worktree", "list", "--porcelain"])?;
    let mut entries = Vec::new();
    let mut path = None;
    let mut branch = String::new();
    let mut bare = false;
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(prev) = path.take() {
                entries.push(WorktreeEntry {
                    path: prev,
                    branch: branch.clone(),
                    bare,
                });
            }
            path = Some(PathBuf::from(p));
            branch.clear();
            bare = false;
        } else if let Some(b) = line.strip_prefix("branch ") {
            branch = b.trim_start_matches("refs/heads/").to_string();
        } else if line == "bare" {
            bare = true;
        } else if line.is_empty() {
            if let Some(prev) = path.take() {
                entries.push(WorktreeEntry {
                    path: prev,
                    branch: branch.clone(),
                    bare,
                });
                branch.clear();
                bare = false;
            }
        }
    }
    if let Some(prev) = path {
        entries.push(WorktreeEntry {
            path: prev,
            branch,
            bare,
        });
    }
    Ok(entries)
}

/// Create a linked worktree with a new branch based on `base_branch`. Bounded, and retried
/// once after removing what the first attempt left.
pub fn worktree_add_new_branch(
    repo: &Path,
    dest: &Path,
    new_branch: &str,
    base_branch: &str,
) -> Result<(), WorktreeError> {
    let timeouts = [WORKTREE_ADD_TIMEOUT, WORKTREE_ADD_TIMEOUT * 2];
    worktree_add_within(repo, dest, new_branch, base_branch, timeouts)
}

fn worktree_add_within(
    repo: &Path,
    dest: &Path,
    new_branch: &str,
    base_branch: &str,
    timeouts: [Duration; 2],
) -> Result<(), WorktreeError> {
    if new_branch.trim().is_empty() {
        return Err(WorktreeError::Config("new branch name is empty".into()));
    }
    if dest.exists() {
        return Err(WorktreeError::Git(format!(
            "path already exists: {}",
            dest.display()
        )));
    }
    // The retry deletes the branch: only ever one this call created.
    if list_local_branches(repo).iter().any(|b| b == new_branch) {
        return Err(WorktreeError::Git(format!("a branch named '{new_branch}' already exists")));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            if e.kind() == ErrorKind::StorageFull {
                WorktreeError::Git("ENOSPC: no space left on device".into())
            } else {
                WorktreeError::Git(format!("create parent dir: {e}"))
            }
        })?;
    }
    let add = |timeout| worktree_add_once(repo, dest, new_branch, base_branch, timeout);
    // Only a hang is retried: any other failure would repeat, and may name what a concurrent
    // spawn owns.
    let timed_out = |e: &WorktreeError| matches!(e, WorktreeError::Timeout(_));
    match add(timeouts[0]) {
        Err(e) if timed_out(&e) => {}
        done => return done,
    }
    remove_new_worktree(repo, dest, new_branch);
    add(timeouts[1]).map_err(|second| {
        if !timed_out(&second) {
            return second;
        }
        remove_new_worktree(repo, dest, new_branch);
        WorktreeError::Config(format!(
            "git worktree add timed out twice; check the disk with `df -h {}` and the repo's checkout hooks and filters, then run the same command again",
            dest.parent().unwrap_or(dest).display()
        ))
    })
}

fn worktree_add_once(
    repo: &Path,
    dest: &Path,
    new_branch: &str,
    base_branch: &str,
    timeout: Duration,
) -> Result<(), WorktreeError> {
    // stdout is discarded so a chatty checkout cannot fill the pipe and deadlock the wait.
    // Same process group as cdamux, so an interrupt still reaches git and its hooks.
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("worktree")
        .arg("add")
        // A worker branch based on `origin/<default>` must not push back to it.
        .arg("--no-track")
        .arg("-b")
        .arg(new_branch)
        .arg(dest)
        .arg(base_branch)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == ErrorKind::StorageFull {
                WorktreeError::Git("ENOSPC: no space left on device".into())
            } else {
                WorktreeError::Git(e.to_string())
            }
        })?;
    let status = wait_with_timeout(&mut child, timeout, "git worktree add")?;
    let mut stderr = String::new();
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut stderr);
    }
    if status.success() {
        Ok(())
    } else {
        Err(WorktreeError::Git(git_err_line(&stderr)))
    }
}

/// Best-effort undo of [`worktree_add_new_branch`] after a later spawn step failed
/// (M10): remove the worktree (or what a timed-out add left), prune, delete the branch.
/// Only for a `dest` this process just created; errors are ignored.
pub fn remove_new_worktree(repo: &Path, dest: &Path, branch: &str) {
    let git = |args: &[&str]| {
        let _ = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    };
    // Twice: a killed `worktree add` leaves the entry locked ("initializing").
    git(&["worktree", "remove", "--force", "--force", &dest.to_string_lossy()]);
    if dest.exists() {
        let _ = std::fs::remove_dir_all(dest);
    }
    let _ = crate::prune_worktrees(repo, false);
    git(&["branch", "-D", branch]);
}

fn git_err_line(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let find = |wanted: &dyn Fn(&str) -> bool| lines.iter().copied().find(|l| wanted(l));
    // git prints its progress line before the cause; a hook prints no `fatal:`.
    find(&|l| l.contains("No space left on device") || l.contains("ENOSPC"))
        .or_else(|| find(&|l| l.starts_with("fatal:") || l.starts_with("error:")))
        .or_else(|| find(&|l| !l.starts_with("Preparing worktree")))
        .unwrap_or("git worktree add failed")
        .to_string()
}

/// SIGKILL what `pid` started, so a timed-out command leaves no hook or filter writing.
/// Best effort: without `ps`, only the command itself is killed.
fn kill_descendants(pid: u32) {
    let Ok(out) = Command::new("ps").args(["-A", "-o", "pid=", "-o", "ppid="]).output() else {
        return;
    };
    let table: Vec<(u32, u32)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut columns = l.split_whitespace().map(|c| c.parse().ok());
            Some((columns.next()??, columns.next()??))
        })
        .collect();
    let mut found = vec![pid];
    let mut i = 0;
    while i < found.len() {
        let parent = found[i];
        found.extend(table.iter().filter(|(_, p)| *p == parent).map(|(c, _)| *c));
        i += 1;
    }
    for child in &found[1..] {
        // SAFETY: plain signal to a process listed under our own child just now.
        unsafe { libc::kill(*child as libc::pid_t, libc::SIGKILL) };
    }
}

pub(crate) fn wait_with_timeout(
    child: &mut std::process::Child,
    timeout: Duration,
    what: &str,
) -> Result<std::process::ExitStatus, WorktreeError> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if start.elapsed() >= timeout => {
                kill_descendants(child.id());
                let _ = child.kill();
                let kill_wait = Instant::now();
                while kill_wait.elapsed() < Duration::from_millis(200) {
                    if child.try_wait().ok().flatten().is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                return Err(WorktreeError::Timeout(what.to_string()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(WorktreeError::Git(e.to_string())),
        }
    }
}

pub fn resolve_worktree_dest(root: &Path, slug: &str) -> PathBuf {
    let safe = slug
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    let name = if safe.is_empty() { "worktree" } else { safe.as_str() };
    root.join(name)
}

pub(crate) fn git_stdout(path: &Path, args: &[&str]) -> Option<String> {
    git_output(path, args).ok().filter(|s| !s.is_empty())
}

fn git_output(path: &Path, args: &[&str]) -> Result<String, WorktreeError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        // A credential prompt would hang a spawn driven from an agent pane.
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| WorktreeError::Git(e.to_string()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = stderr.trim();
        return Err(WorktreeError::Git(
            if msg.is_empty() {
                "git command failed".into()
            } else {
                msg.to_string()
            },
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;

    #[test]
    fn worktree_add_enospc_is_one_line() {
        let err = git_err_line("hint: something\nfatal: No space left on device\n");
        assert_eq!(err, "fatal: No space left on device");
        assert!(!err.contains('\n'));
        assert_eq!(
            git_err_line("Preparing worktree (new branch 'x')\nfatal: branch already exists\n"),
            "fatal: branch already exists"
        );
    }

    #[test]
    fn worktree_add_timeout_returns_one_line() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let err = wait_with_timeout(&mut child, Duration::from_millis(200), "git worktree add").unwrap_err();
        assert_eq!(err.to_string(), "git: git worktree add timed out");
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn remove_new_worktree_drops_checkout_and_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            assert!(Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap().status.success());
        };
        git(&["init", "-b", "main"]);
        git(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "--allow-empty", "-m", "i"]);
        let dest = tmp.path().join("wt/w1");
        worktree_add_new_branch(&repo, &dest, "worker/r/w1", "main").unwrap();
        assert!(list_local_branches(&repo).contains(&"worker/r/w1".to_string()));
        remove_new_worktree(&repo, &dest, "worker/r/w1");
        assert!(!dest.exists());
        assert!(!list_local_branches(&repo).contains(&"worker/r/w1".to_string()));
        // Retry with the same name works again (M10).
        worktree_add_new_branch(&repo, &dest, "worker/r/w1", "main").unwrap();
    }

    #[test]
    fn spawn_base_is_fetched_origin_default_with_offline_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let git = |dir: &Path, args: &[&str]| -> String {
            let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let commit = |dir: &Path, msg: &str| {
            git(dir, &["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false",
                "commit", "--allow-empty", "-m", msg]);
        };
        let (seed, origin, repo) =
            (tmp.path().join("seed"), tmp.path().join("origin.git"), tmp.path().join("repo"));
        std::fs::create_dir(&seed).unwrap();
        git(&seed, &["init", "-b", "main"]);
        commit(&seed, "one");
        git(tmp.path(), &["clone", "-q", "--bare", &seed.to_string_lossy(), &origin.to_string_lossy()]);
        git(tmp.path(), &["clone", "-q", &origin.to_string_lossy(), &repo.to_string_lossy()]);
        // Origin moves ahead; the local main stays stale.
        commit(&seed, "two");
        git(&seed, &["push", "-q", &origin.to_string_lossy(), "main"]);
        let ahead = git(&seed, &["rev-parse", "--short", "HEAD"]);
        let stale = git(&repo, &["rev-parse", "--short", "main"]);

        let base = resolve_spawn_base(&repo);
        assert_eq!(base, SpawnBase { rev: "origin/main".into(), commit: ahead.clone(), warning: None });
        let dest = tmp.path().join("wt/w1");
        worktree_add_new_branch(&repo, &dest, "worker/r/w1", &base.rev).unwrap();
        assert_eq!(git(&dest, &["rev-parse", "--short", "HEAD"]), ahead);
        let upstream = Command::new("git").arg("-C").arg(&repo)
            .args(["config", "branch.worker/r/w1.merge"]).output().unwrap();
        assert!(!upstream.status.success(), "worker branch must not track origin/main");

        // Offline: fetch fails, fall back to the local default branch with a warning.
        git(&repo, &["remote", "set-url", "origin", &tmp.path().join("gone.git").to_string_lossy()]);
        let base = resolve_spawn_base(&repo);
        assert_eq!((base.rev.as_str(), base.commit.as_str()), ("main", stale.as_str()));
        assert!(base.warning.unwrap().contains("git fetch origin main failed"));

        // Blackholed remote: an ssh that never answers times out into the same fallback.
        git(&repo, &["remote", "set-url", "origin", "ssh://example.invalid/r.git"]);
        git(&repo, &["config", "ssh.variant", "simple"]);
        git(&repo, &["config", "core.sshCommand", "sleep 30 #"]);
        let started = Instant::now();
        let base = resolve_spawn_base_within(&repo, Duration::from_millis(500));
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(500), "stub remote did not block: {took:?}");
        assert!(took < Duration::from_secs(10), "hung: {took:?}");
        assert_eq!(base.rev, "main");
        assert!(base.warning.unwrap().contains("timed out"));

        // No origin remote: the current branch, silently.
        git(&repo, &["remote", "remove", "origin"]);
        assert_eq!(resolve_spawn_base(&repo), SpawnBase { rev: "main".into(), commit: stale, warning: None });
    }

    fn run_git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// A checkout that hangs once succeeds on the retry; one that always hangs fails twice,
    /// says what to check and leaves no worktree or branch.
    #[test]
    fn a_hung_worktree_add_is_retried_once() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        run_git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join(".gitattributes"), "f filter=slow\n").unwrap();
        std::fs::write(repo.join("f"), "x\n").unwrap();
        run_git(&repo, &["add", "."]);
        run_git(&repo, &["commit", "-q", "-m", "i"]);
        let marker = tmp.path().join("hung-once");
        let smudge = format!("[ -e {m} ] || {{ echo $$ > {m}; exec sleep 30; }}; cat", m = marker.display());
        run_git(&repo, &["config", "filter.slow.smudge", &smudge]);
        let dest = tmp.path().join("wt/w1");
        let timeouts = [Duration::from_secs(2), Duration::from_secs(20)];
        let started = Instant::now();
        worktree_add_within(&repo, &dest, "worker/r/w1", "main", timeouts).unwrap();
        assert!(marker.exists() && started.elapsed() >= timeouts[0], "the first attempt did not hang");
        assert_eq!(std::fs::read_to_string(dest.join("f")).unwrap(), "x\n");
        // The hung filter was killed with git (a zombie counts as dead).
        let pid = std::fs::read_to_string(&marker).unwrap();
        let state = || {
            let out = Command::new("ps").args(["-o", "stat=", "-p", pid.trim()]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let state = state();
        assert!(state.is_empty() || state.starts_with('Z'), "filter still runs: {state}");

        // A failing hook is not retried, and its words are the error.
        let hook = repo.join(".git/hooks/post-checkout");
        let calls = tmp.path().join("hook-calls");
        crate::hermetic::write_exe(&hook, &format!("#!/bin/sh\necho x >> {}\necho 'hook-broke: fetch timed out' >&2\nexit 1\n", calls.display()));
        run_git(&repo, &["config", "filter.slow.smudge", "cat"]);
        let broken = tmp.path().join("wt/w3");
        let err = worktree_add_new_branch(&repo, &broken, "worker/r/w3", "main").unwrap_err().to_string();
        // Its own words end in "timed out": still not a timeout of ours.
        assert!(err.contains("hook-broke"), "{err}");
        assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 1);
        remove_new_worktree(&repo, &broken, "worker/r/w3");
        std::fs::remove_file(&hook).unwrap();

        run_git(&repo, &["config", "filter.slow.smudge", "sleep 30; cat"]);
        let dest = tmp.path().join("wt/w2");
        let short = [Duration::from_millis(300); 2];
        let err = worktree_add_within(&repo, &dest, "worker/r/w2", "main", short).unwrap_err().to_string();
        assert!(err.contains("timed out twice") && err.contains("df -h"), "{err}");
        assert!(!dest.exists());
        assert!(!list_local_branches(&repo).contains(&"worker/r/w2".to_string()));
        assert_eq!(list_worktrees(&repo).unwrap().len(), 2, "main and w1 only");

        // An existing branch is neither retried nor deleted.
        run_git(&repo, &["branch", "keep"]);
        let err = worktree_add_new_branch(&repo, &dest, "keep", "main").unwrap_err().to_string();
        assert!(err.contains("already exists"), "{err}");
        assert!(list_local_branches(&repo).contains(&"keep".to_string()));
    }

    /// `ls-remote` and `fetch` each get a second try.
    #[test]
    fn spawn_base_fetch_is_retried_once() {
        let tmp = tempfile::tempdir().unwrap();
        let (origin, repo) = (tmp.path().join("origin"), tmp.path().join("repo"));
        std::fs::create_dir(&origin).unwrap();
        run_git(&origin, &["init", "-q", "-b", "main"]);
        run_git(&origin, &["commit", "-q", "--allow-empty", "-m", "i"]);
        run_git(tmp.path(), &["clone", "-q", &origin.to_string_lossy(), &repo.to_string_lossy()]);
        // Calls 1 and 3 fail: the first `ls-remote`, then the first `fetch`.
        let count = tmp.path().join("calls");
        let pack = tmp.path().join("upload-pack");
        crate::hermetic::write_exe(
            &pack,
            &format!(
                "#!/bin/sh\necho x >> {c}\ncase $(wc -l < {c}) in *1|*3) exit 1;; esac\nexec git-upload-pack \"$@\"\n",
                c = count.display()
            ),
        );
        run_git(&repo, &["config", "remote.origin.uploadpack", &pack.to_string_lossy()]);
        // v0 transport: one upload-pack run per command.
        run_git(&repo, &["config", "protocol.version", "0"]);
        let base = resolve_spawn_base(&repo);
        assert_eq!((base.rev.as_str(), base.warning), ("origin/main", None));
        assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 4);
    }

    #[test]
    fn slug_sanitizes_path_segment() {
        let dest = resolve_worktree_dest(Path::new("/tmp/wt"), "feat/foo bar");
        assert_eq!(dest, PathBuf::from("/tmp/wt/feat-foo-bar"));
    }
}

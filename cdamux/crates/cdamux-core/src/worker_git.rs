//! Network git for workers whose own git never leaves their sandbox (Codex, ADR-019
//! amendment 2026-12-08): `cdamux worker push|fetch|pr-create`. cdamux runs them on the
//! worker's own branch from its canonical worktree, with the git dirs and the own branch
//! recorded at spawn ([`WorkerGitRecord`], outside the sandbox), never from the caller's cwd
//! or its `.git` pointer, with a hardened git: no system / global config (a minimal global
//! keeps only the user's credential helpers and `core.sshCommand`), a local-config key
//! allowlist, repo hooks and fsmonitor off, no submodule recursion, https / ssh remotes
//! only, and a refusal when the worktree holds a nested `.git` or a gitlink (a nested repo's
//! config could hold a filter, hook or fsmonitor program). The walk never follows symlinks;
//! the PR body is read through one no-follow descriptor chain (no check-then-open race).

use crate::paths::cdamux_state_dir;
use crate::secrets::{self, SecretsConfig};
use crate::state::{state_get, StateKind};
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use std::fs;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

/// What spawn records about a worker's repo, before the worker runs (the sandbox can later
/// write `HEAD` and the gitdir): its own branch, the gitdir as the worktree's `.git` pointer
/// spells it, the canonical common dir, and the SSH agent socket the helpers may use (the
/// sandbox env has none).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerGitRecord {
    pub branch: String,
    pub gitdir: PathBuf,
    pub common: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_auth_sock: Option<String>,
}

fn record_file(host: &str) -> Option<PathBuf> {
    Some(cdamux_state_dir("settings")?.join(format!("{host}.git.json")))
}

/// The record of worker session `host`: read back when it exists (restore), else taken now
/// from linked worktree `wt` and written once (spawn). `None` when `wt` is no linked worktree.
pub fn worker_git_record(host: &str, wt: &Path) -> Option<WorkerGitRecord> {
    let file = record_file(host)?;
    if let Some(rec) = load_worker_git_record(host) {
        return Some(rec);
    }
    let rec = read_git_record(wt)?;
    crate::paths::create_private_dir(file.parent()?).ok()?;
    // Beside the record: `worker clean` still traces the session once the worktree is gone.
    let mut doc = serde_json::to_value(&rec).ok()?;
    doc["worktree"] = serde_json::json!(wt);
    crate::state::write_atomic(&file, doc.to_string().as_bytes()).ok()?;
    Some(rec)
}

/// Drop the record a previous worker of `host` left (spawn only: restore reads it).
pub fn forget_worker_git_record(host: &str) -> Result<(), String> {
    let Some(file) = record_file(host) else { return Ok(()) };
    match fs::remove_file(&file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", file.display())),
        _ => Ok(()),
    }
}

/// The main checkout `rec` grants host-config opt-ins to, only when it is the record of `wt`
/// (its `.git` pointer, read-only in the sandbox, names the recorded gitdir).
pub fn recorded_main(rec: &WorkerGitRecord, wt: &Path) -> Option<PathBuf> {
    let pointer = fs::read_to_string(wt.join(".git")).ok()?;
    let gitdir = wt.join(pointer.trim().strip_prefix("gitdir: ")?);
    (gitdir == rec.gitdir).then(|| rec.common.parent()?.canonicalize().ok()).flatten()
}

/// The record of linked worktree `wt` as it is now, not persisted (a run that owns the
/// worktree before any agent touches it, `cdamux run --mode pr-fix`).
pub fn read_git_record(wt: &Path) -> Option<WorkerGitRecord> {
    let pointer = fs::read_to_string(wt.join(".git")).ok()?;
    let gitdir = wt.join(pointer.trim().strip_prefix("gitdir: ")?);
    let common = fs::read_to_string(gitdir.join("commondir")).ok().map(|c| gitdir.join(c.trim()))?;
    Some(WorkerGitRecord {
        branch: crate::worktree::current_branch(wt).filter(|b| b != "HEAD")?,
        gitdir,
        common: common.canonicalize().ok()?,
        ssh_auth_sock: crate::spawn::ssh_auth_sock(),
    })
}

/// The spawn record of worker session `host`, if any.
pub fn load_worker_git_record(host: &str) -> Option<WorkerGitRecord> {
    serde_json::from_str(&fs::read_to_string(record_file(host)?).ok()?).ok()
}

/// A worker's repo as cdamux sees it: canonical worktree, the recorded git dirs and own
/// branch, the default branch.
#[derive(Debug, Clone)]
pub struct WorkerRepo {
    pub worktree: PathBuf,
    pub git: WorkerGitRecord,
    pub default: String,
}

impl WorkerRepo {
    fn branch(&self) -> &str {
        &self.git.branch
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;

    #[test]
    fn both_branch_layouts_are_the_workers_own_and_no_other() {
        for ok in ["worker/r1+w/w", "worker/r1/w"] {
            assert!(is_branch_of(ok, "r1", "w"), "{ok}");
        }
        for no in ["worker/r1+x/w", "worker/r1+w/x", "worker/r2+w/w", "main"] {
            assert!(!is_branch_of(no, "r1", "w"), "{no}");
        }
        assert_eq!(crate::worker::own_ref_dir("worker/r1+w/w"), Some("worker/r1+w"));
        for shared in ["worker/r1/w", "worker/r1+x/w", "worker/+w/w", "main"] {
            assert_eq!(crate::worker::own_ref_dir(shared), None, "{shared}");
        }
    }

    #[test]
    fn the_vscode_branch_note_is_accepted_and_program_keys_are_not() {
        assert!(local_key_ok("branch.main.vscode-merge-base"));
        for bad in ["branch.main.pushremote", "branch.main.mergeoptions", "core.sshcommand", "filter.x.clean"] {
            assert!(!local_key_ok(bad), "{bad}");
        }
    }

    #[test]
    fn another_worktrees_record_grants_no_main_checkout() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        for d in ["a/.git", "wt"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        fs::write(root.join("wt/.git"), format!("gitdir: {}\n", root.join("a/.git/worktrees/wt").display())).unwrap();
        let rec = |repo: &str| WorkerGitRecord {
            branch: "worker/r/fix".into(),
            gitdir: root.join(repo).join(".git/worktrees/wt"),
            common: root.join(repo).join(".git"),
            ssh_auth_sock: None,
        };
        assert_eq!(recorded_main(&rec("a"), &root.join("wt")), Some(root.join("a")));
        assert_eq!(recorded_main(&rec("opted-in"), &root.join("wt")), None);
    }
}

/// Local config keys the helper accepts (lower case, as `git config --list` prints them).
/// Anything else (filters, includes, sshCommand, url rewrites, pushurl …) refuses.
/// `core.hookspath` and `core.fsmonitor` pass only because [`hardened_git`] overrides both
/// with `-c` on every call: add a key here that way or not at all.
fn local_key_ok(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    let core = [
        "core.repositoryformatversion",
        "core.filemode",
        "core.bare",
        "core.logallrefupdates",
        "core.ignorecase",
        "core.precomposeunicode",
        "core.symlinks",
        "core.hookspath",
        "core.fsmonitor",
        "extensions.worktreeconfig",
        "user.name",
        "user.email",
    ];
    let suffix = |prefix: &str, ends: &[&str]| {
        k.strip_prefix(prefix).and_then(|rest| rest.rsplit_once('.')).is_some_and(|(name, last)| {
            !name.is_empty() && ends.contains(&last)
        })
    };
    // `vscode-merge-base` is VS Code's own note on a branch: git never reads it (#1091).
    core.contains(&k.as_str())
        || suffix("remote.", &["url", "fetch"])
        || suffix("branch.", &["remote", "merge", "vscode-merge-base"])
}

/// A plain branch name (same rule as the push guard's `guard_refs`).
pub fn plain_branch(b: &str) -> bool {
    !b.is_empty()
        && b.chars().all(|c| c.is_ascii_alphanumeric() || "._/@+-".contains(c))
        && !b.starts_with(['-', '+', '.', '/'])
        && !b.contains("..")
        && !["refs/", "heads/", "tags/", "remotes/"].iter().any(|p| b.starts_with(p))
}

/// Remote URL the helper talks to: https or ssh only (no local path, `file://`, `ext::`,
/// `fd::`: a local transport runs the target repo's programs).
fn remote_url_ok(url: &str, allow_local: bool) -> bool {
    let scp = url.split_once(':').is_some_and(|(host, _)| host.contains('@') && !host.contains('/'));
    url.starts_with("https://") || url.starts_with("ssh://") || scp || (allow_local && url.starts_with('/'))
}

/// Whether `branch` is the one spawned for worker `name` of `run` (either layout).
pub(crate) fn is_branch_of(branch: &str, run: &str, name: &str) -> bool {
    branch == crate::worker_branch(run, name) || branch == format!("worker/{run}/{name}")
}

/// The worker repo of cdamux agent `agent_id`: a worker record, its session's worktree
/// (canonical) and the git record written at its spawn, whose branch must be
/// [`crate::worker_branch`] of the record, or the `worker/<run>/<name>` of an earlier spawn.
pub fn resolve_worker_repo(agent_id: &str) -> Result<WorkerRepo, String> {
    let doc = state_get(StateKind::Agents, agent_id)
        .ok()
        .flatten()
        .ok_or_else(|| format!("no agent record for {agent_id:?} (run from a cdamux worker)"))?;
    if doc["role"].as_str() != Some("worker") {
        return Err(format!("{agent_id} is not a worker"));
    }
    let field = |k: &str| doc[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let (Some(host), Some(run), Some(name)) = (field("host"), field("run"), field("name")) else {
        return Err(format!("{agent_id}: worker record lacks host / run / name (a --here worker has no own branch)"));
    };
    let rec = crate::session_registry::load(&host).ok_or_else(|| format!("no session record for {host}"))?;
    let worktree = rec.cwd.canonicalize().map_err(|e| format!("worktree {}: {e}", rec.cwd.display()))?;
    let git = load_worker_git_record(&host).ok_or_else(|| format!("{host}: no git record from spawn (helpers refused)"))?;
    if !is_branch_of(&git.branch, &run, &name) {
        return Err(format!("{host}: recorded branch {} is not {}", git.branch, crate::worker_branch(&run, &name)));
    }
    let repo = WorkerRepo { worktree, git, default: String::new() };
    // Read before any other git: the default branch comes from refs, after the repo check.
    check_repo(&repo)?;
    let default = hardened_git(&repo, None)
        .args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_start_matches("origin/").to_string())
        .unwrap_or_default();
    if !plain_branch(repo.branch()) || !plain_branch(&default) || repo.branch() == default {
        return Err(format!("own branch {:?} / default {default:?}: no push (fail closed)", repo.branch()));
    }
    Ok(WorkerRepo { default, ..repo })
}

/// The caller's `PATH` without relative entries or dirs under `wt` or `$TMPDIR` (the
/// worker's sandbox can write those, and git / gh resolve through it).
pub(crate) fn trusted_path(wt: &Path) -> std::ffi::OsString {
    let tmp = std::env::var_os("TMPDIR").map(PathBuf::from);
    let dirs = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let ok = |d: &PathBuf| {
        let real = d.canonicalize().unwrap_or_else(|_| d.clone());
        d.is_absolute() && !real.starts_with(wt) && !tmp.as_ref().is_some_and(|t| !t.as_os_str().is_empty() && real.starts_with(t))
    };
    std::env::join_paths(dirs.into_iter().filter(ok)).unwrap_or_default()
}

/// `git` outside any repo, to read the user's own settings.
fn user_git(wt: &Path) -> Command {
    let mut git = Command::new("git");
    git.env_clear().env("PATH", trusted_path(wt)).current_dir("/");
    for k in ["HOME", "XDG_CONFIG_HOME", "USER"] {
        if let Some(v) = std::env::var_os(k) {
            git.env(k, v);
        }
    }
    git
}

/// What an agent left in its worktree. Paths under `.orch/` (run files) are not listed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeState {
    /// HEAD is not on the worker's branch (detached, or switched).
    pub off_branch: bool,
    pub rebasing: bool,
    pub unmerged: Vec<String>,
    /// Tracked files that differ from HEAD.
    pub modified: Vec<String>,
    pub untracked: Vec<String>,
}

/// [`TreeState`] of `repo`, after [`check_repo`]. The user's global ignore file counts.
pub fn tree_state(repo: &WorkerRepo) -> Result<TreeState, String> {
    check_repo(repo)?;
    let head = run(hardened_git(repo, None).args(["symbolic-ref", "-q", "HEAD"])).unwrap_or_default();
    let mut git = hardened_git(repo, None);
    let excludes = user_git(&repo.worktree).args(["config", "--path", "--get", "core.excludesfile"]).output().ok();
    // Unset: git's default is under `XDG_CONFIG_HOME`, which the hardened git does not see.
    let file = excludes
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|f| !f.is_empty())
        .or_else(|| std::env::var("XDG_CONFIG_HOME").ok().filter(|d| !d.is_empty()).map(|d| format!("{d}/git/ignore")));
    if let Some(file) = file {
        git.arg("-c").arg(format!("core.excludesFile={file}"));
    }
    let status = run(git.args(["status", "--porcelain", "-z", "--no-renames", "--untracked-files=all"]))?;
    let mut t = TreeState {
        off_branch: head.trim() != format!("refs/heads/{}", repo.branch()),
        rebasing: ["rebase-merge", "rebase-apply"].iter().any(|d| repo.git.gitdir.join(d).exists()),
        ..TreeState::default()
    };
    for entry in status.split('\0') {
        let (Some(xy), Some(path)) = (entry.get(..2), entry.get(3..)) else { continue };
        if path.starts_with(".orch/") {
            continue;
        }
        let list = match xy {
            "??" => &mut t.untracked,
            "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU" => &mut t.unmerged,
            _ => &mut t.modified,
        };
        list.push(path.to_string());
    }
    Ok(t)
}

/// `$CDAMUX_HOME/settings/worker-git.gitconfig`: the user's `credential.*` and
/// `core.sshCommand` (system and global, read outside any repo), nothing else.
fn minimal_global(wt: &Path) -> Option<PathBuf> {
    let out = user_git(wt).args(["config", "--get-regexp", r"^(credential\..*|core\.sshcommand)$"]).output().ok()?;
    let mut text = String::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        let (section, name) = key.rsplit_once('.')?;
        let (section, sub) = match section.split_once('.') {
            Some((s, sub)) => (s, Some(sub)),
            None => (section, None),
        };
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        match sub {
            Some(sub) => text.push_str(&format!("[{section} \"{}\"]\n", esc(sub))),
            None => text.push_str(&format!("[{section}]\n")),
        }
        text.push_str(&format!("\t{name} = \"{}\"\n", esc(value)));
    }
    let dir = cdamux_state_dir("settings")?;
    crate::paths::create_private_dir(&dir).ok()?;
    let file = dir.join("worker-git.gitconfig");
    crate::state::write_atomic(&file, text.as_bytes()).ok()?;
    Some(file)
}

/// `git` on `repo`: cleared environment (trusted PATH, HOME, USER, the recorded SSH agent),
/// `GIT_DIR` / `GIT_COMMON_DIR` / `GIT_WORK_TREE` pinned to the spawn record (the worktree's
/// `.git` pointer and `commondir` are never followed), no system config, `global` (or
/// `/dev/null`) as global config, repo hooks / fsmonitor / submodule recursion / `ext`,
/// `fd` transports off.
fn hardened_git(repo: &WorkerRepo, global: Option<&Path>) -> Command {
    let wt = &repo.worktree;
    let mut c = Command::new("git");
    c.env_clear().env("PATH", trusted_path(wt));
    for k in ["HOME", "USER", "LOGNAME", "LANG"] {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
    if let Some(sock) = &repo.git.ssh_auth_sock {
        c.env("SSH_AUTH_SOCK", sock);
    }
    c.env("GIT_DIR", &repo.git.gitdir)
        .env("GIT_COMMON_DIR", &repo.git.common)
        .env("GIT_WORK_TREE", wt)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", global.map_or_else(|| PathBuf::from("/dev/null"), Path::to_path_buf))
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(wt)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "submodule.recurse=false"])
        .args(["-c", "push.recurseSubmodules=no", "-c", "protocol.ext.allow=never", "-c", "protocol.fd.allow=never"]);
    c
}

/// Run `cmd`; its stdout on success, else its stderr as the error.
fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Err when `path` (walked without following links) is or holds a symlink, or a regular
/// file with more than one link: git run by the helpers outside the sandbox writes there,
/// and the sandbox can plant either (fourth review of #504: a `FETCH_HEAD` link made
/// `cdamux worker fetch` overwrite any file of the user). An absent path is fine.
fn refuse_links(path: &Path) -> Result<(), String> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() {
        return Err(format!("link {} in the git dir: refused", path.display()));
    }
    if meta.is_file() && std::os::unix::fs::MetadataExt::nlink(&meta) > 1 {
        return Err(format!("hard-linked file {} in the git dir: refused", path.display()));
    }
    if meta.is_dir() {
        for e in fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))? {
            refuse_links(&e.map_err(|e| e.to_string())?.path())?;
        }
    }
    Ok(())
}

/// [`refuse_links`] on everything the sandbox can write in the git dirs and the helpers'
/// git may write outside it: the whole worktree gitdir (`FETCH_HEAD`, `ORIG_HEAD`, `index`,
/// `logs/`, locks …), the shared `objects`, the own branch's ref, lock and reflog, and the
/// common-dir files git rewrites in place (`packed-refs`, `FETCH_HEAD`, `ORIG_HEAD`,
/// `shallow`, `gc.log`, `config`).
fn check_git_dirs(repo: &WorkerRepo) -> Result<(), String> {
    let (c, b) = (&repo.git.common, repo.branch());
    refuse_links(&repo.git.gitdir)?;
    // The own ref dirs whole: a bubblewrap sandbox can write them
    // ([`crate::worker::bwrap_git_sets`]).
    let own = match crate::worker::own_ref_dir(b) {
        Some(dir) => vec![c.join("refs/heads").join(dir), c.join("logs/refs/heads").join(dir)],
        None => vec![c.join("refs/heads").join(b), c.join(format!("refs/heads/{b}.lock")), c.join("logs/refs/heads").join(b)],
    };
    let files = ["packed-refs", "FETCH_HEAD", "ORIG_HEAD", "shallow", "gc.log", "config"].map(|f| c.join(f));
    std::iter::once(c.join("objects")).chain(own).chain(files).try_for_each(|p| refuse_links(&p))
}

fn unreadable_config(e: impl std::fmt::Display) -> String {
    format!("repo config could not be read ({e}): refused")
}

/// Every key of config `scope` is in the allowlist.
fn check_config_scope(repo: &WorkerRepo, scope: &str) -> Result<(), String> {
    let keys = run(hardened_git(repo, None).args(["config", scope, "--list", "--name-only"])).map_err(unreadable_config)?;
    match keys.lines().find(|k| !local_key_ok(k)) {
        Some(bad) => Err(format!("repo config key {bad} is outside the worker allowlist: refused")),
        None => Ok(()),
    }
}

/// Whether git reads `<gitdir>/config.worktree`: `extensions.worktreeConfig` is on and the
/// file exists. Without the extension git ignores the file, and `git config --worktree` fails
/// in a linked worktree; with it and no file, that command fails too.
fn reads_worktree_config(repo: &WorkerRepo) -> Result<bool, String> {
    let out = hardened_git(repo, None)
        .args(["config", "--local", "--type=bool", "--get", "extensions.worktreeConfig"])
        .stdin(Stdio::null())
        .output()
        .map_err(unreadable_config)?;
    match out.status.code() {
        Some(0) if String::from_utf8_lossy(&out.stdout).trim() == "true" => {
            repo.git.gitdir.join("config.worktree").try_exists().map_err(unreadable_config)
        }
        // 1: the key is unset.
        Some(0 | 1) => Ok(false),
        _ => Err(unreadable_config(String::from_utf8_lossy(&out.stderr).trim())),
    }
}

/// Why `repo` may not be handed to git outside the sandbox: a link in its git dirs
/// ([`check_git_dirs`]), a local config key outside the allowlist (repo config and
/// `config.worktree`; a config git cannot read refuses too), a nested `.git` (dir, file or
/// link) anywhere below the root, or a gitlink (mode 160000) in the index.
pub fn check_repo(repo: &WorkerRepo) -> Result<(), String> {
    let wt = &repo.worktree;
    check_git_dirs(repo)?;
    // Config next: no other git runs on a config outside the allowlist.
    check_config_scope(repo, "--local")?;
    // After --local passed: it decides whether git reads config.worktree at all.
    if reads_worktree_config(repo)? {
        check_config_scope(repo, "--worktree")?;
    }
    let mut stack = vec![wt.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for e in entries.flatten() {
            let path = e.path();
            if e.file_name() == ".git" {
                if dir != *wt {
                    return Err(format!("nested repo {}: refused (its config could run programs)", path.display()));
                }
                continue;
            }
            // file_type() is the entry itself: a symlink is never followed.
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path);
            }
        }
    }
    let staged = run(hardened_git(repo, None).args(["ls-files", "-s"]))?;
    no_gitlink(&staged, "the index")
}

/// Err when an `ls-files -s` / `ls-tree -r` listing holds a gitlink (mode 160000).
fn no_gitlink(listing: &str, what: &str) -> Result<(), String> {
    match listing.lines().find(|l| l.starts_with("160000 ")) {
        Some(l) => Err(format!("gitlink in {what} ({}): refused", l.split('\t').nth(1).unwrap_or(l))),
        None => Ok(()),
    }
}

/// The one origin URL, when it is an https / ssh remote and no push URL is set.
fn origin_url(repo: &WorkerRepo, allow_local: bool) -> Result<String, String> {
    let urls = run(hardened_git(repo, None).args(["config", "--get-all", "remote.origin.url"]))?;
    let urls: Vec<&str> = urls.lines().map(str::trim).filter(|u| !u.is_empty()).collect();
    let push = run(hardened_git(repo, None).args(["config", "--get-all", "remote.origin.pushurl"])).unwrap_or_default();
    match urls.as_slice() {
        [url] if push.trim().is_empty() && remote_url_ok(url, allow_local) => Ok(url.to_string()),
        _ => Err(format!("origin must be one https / ssh url and no pushurl, got {urls:?}: refused")),
    }
}

/// `hardened_git` for a network call: the minimal global, no gc / maintenance / commit-graph
/// write after it (files outside the paths [`check_git_dirs`] audits), and no `file`
/// transport outside tests (`allow_local`).
fn network_git(repo: &WorkerRepo, allow_local: bool) -> Command {
    let global = minimal_global(&repo.worktree);
    let mut git = hardened_git(repo, global.as_deref());
    git.args(["-c", "gc.auto=0", "-c", "maintenance.auto=false", "-c", "fetch.writeCommitGraph=false"]);
    if !allow_local {
        git.args(["-c", "protocol.file.allow=never"]);
    }
    git
}

/// `cdamux worker push`: `git push origin <tip>:refs/heads/<own>` (leased on the
/// remote-tracking ref with `lease`), after [`check_repo`] and the secret check
/// ([`crate::secrets`]) of the commits no `origin` branch holds yet.
pub fn worker_push(repo: &WorkerRepo, lease: bool) -> Result<String, String> {
    push_impl(repo, lease, false)
}

pub(crate) fn push_impl(repo: &WorkerRepo, lease: bool, allow_local: bool) -> Result<String, String> {
    check_repo(repo)?;
    origin_url(repo, allow_local)?;
    let own = format!("refs/heads/{}", repo.branch());
    // The commit that is checked is the one sent: the sandbox can move the branch meanwhile.
    let tip = rev_parse(repo, &own).map_err(|_| format!("no local branch {}", repo.branch()))?;
    no_gitlink(&run(hardened_git(repo, None).args(["ls-tree", "-r", &tip]))?, repo.branch())?;
    // Remote-tracking refs are written by these helpers, not by the sandbox: what they reach
    // is published already.
    let git = || hardened_git(repo, None);
    secrets::check_range(&git, &[&tip, "--not", "--remotes=origin"], &SecretsConfig::of_host())
        .map_err(|r| deny("cdamux worker push", repo, r))?;
    let mut git = network_git(repo, allow_local);
    git.arg("push");
    if lease {
        git.arg(format!("--force-with-lease={own}"));
    }
    git.args(["origin", &format!("{tip}:{own}")]);
    let out = git.stdin(Stdio::null()).output().map_err(|e| format!("cannot run git: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.success() {
        Ok(text)
    } else {
        Err(text.trim().to_string())
    }
}

/// Journal a secret refusal and give its text.
fn deny(tool: &str, repo: &WorkerRepo, refusal: secrets::Refusal) -> String {
    secrets::log_denial(tool, &repo.worktree, &refusal);
    refusal.to_string()
}

/// Refuse texts a helper is about to send off the host ([`secrets::check_texts`]).
pub(crate) fn check_outgoing(tool: &str, repo: &WorkerRepo, texts: &[(&str, &[u8])]) -> Result<(), String> {
    let git = || hardened_git(repo, None);
    secrets::check_texts(&git, texts, &SecretsConfig::of_host()).map_err(|r| deny(tool, repo, r))
}

/// `git rev-parse --verify <rev>` in the pinned worktree (hardened git: the worktree's own
/// config and hooks never run).
pub fn rev_parse(repo: &WorkerRepo, rev: &str) -> Result<String, String> {
    run(hardened_git(repo, None).args(["rev-parse", "--verify", "--quiet", rev])).map(|s| s.trim().to_string())
}

/// `git merge-base --is-ancestor <ancestor> <rev>`, hardened like [`rev_parse`].
pub fn is_ancestor(repo: &WorkerRepo, ancestor: &str, rev: &str) -> Result<bool, String> {
    let out = hardened_git(repo, None)
        .args(["merge-base", "--is-ancestor", ancestor, rev])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

/// `cdamux worker fetch`: `git fetch origin +refs/heads/<default>:refs/remotes/origin/<default>`
/// (what a rebase on the default branch needs), hardened like [`worker_push`].
pub fn worker_fetch(repo: &WorkerRepo) -> Result<String, String> {
    fetch_impl(repo, false)
}

pub(crate) fn fetch_impl(repo: &WorkerRepo, allow_local: bool) -> Result<String, String> {
    check_repo(repo)?;
    origin_url(repo, allow_local)?;
    let spec = format!("+refs/heads/{0}:refs/remotes/origin/{0}", repo.default);
    // No FETCH_HEAD: git would write it in the (sandbox-writable) gitdir.
    run(network_git(repo, allow_local).args(["fetch", "--no-write-fetch-head", "--no-tags", "--no-recurse-submodules", "origin", &spec]))
}

/// `owner/repo` of a GitHub remote URL (https, ssh or scp form).
pub(crate) fn github_slug(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| url.strip_prefix("git@github.com:"))?;
    let slug = rest.trim_end_matches('/').trim_end_matches(".git");
    let ok = slug.split('/').count() == 2
        && slug.split('/').all(|s| !s.is_empty() && !s.starts_with(['.', '-']))
        && slug.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c));
    ok.then(|| slug.to_string())
}

/// `owner/repo` of the worker's one GitHub origin ([`origin_url`]).
pub(crate) fn github_repo(repo: &WorkerRepo) -> Result<String, String> {
    let url = origin_url(repo, false)?;
    github_slug(&url).ok_or_else(|| format!("origin {url:?} is not a GitHub repo"))
}

/// `gh` for a worker: cleared environment (trusted PATH, the user's gh login), no git config,
/// run from a directory that is no repo (gh then runs no git there).
pub(crate) fn gh_command(repo: &WorkerRepo) -> Result<Command, String> {
    let neutral = cdamux_state_dir("settings").ok_or("no CDAMUX_HOME")?;
    crate::paths::create_private_dir(&neutral).map_err(|e| e.to_string())?;
    let mut gh = Command::new("gh");
    gh.env_clear().env("PATH", trusted_path(&repo.worktree));
    for k in ["HOME", "USER", "LOGNAME", "GH_TOKEN", "GITHUB_TOKEN", "GH_CONFIG_DIR", "XDG_CONFIG_HOME", "LANG"] {
        if let Some(v) = std::env::var_os(k) {
            gh.env(k, v);
        }
    }
    gh.env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1").env("GIT_CONFIG_NOSYSTEM", "1");
    gh.env("GIT_CONFIG_GLOBAL", "/dev/null").current_dir(&neutral);
    Ok(gh)
}

/// Largest PR body cdamux reads for a worker.
pub const BODY_MAX: u64 = 256 * 1024;

/// `openat(dir, name, flags)` as an owned fd.
fn openat(dir: &OwnedFd, name: &std::ffi::OsStr, flags: libc::c_int) -> Result<OwnedFd, String> {
    let c = CString::new(name.as_bytes()).map_err(|_| "path holds a NUL".to_string())?;
    // SAFETY: valid dir fd and NUL-terminated name; the result is checked before use.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), c.as_ptr(), flags | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(format!("{}: {}", name.to_string_lossy(), std::io::Error::last_os_error()));
    }
    // SAFETY: fd is a fresh descriptor we own.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// The path the kernel holds for open file `fd`.
fn fd_path(fd: &OwnedFd) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let mut buf = vec![0u8; libc::PATH_MAX as usize];
        // SAFETY: F_GETPATH writes at most PATH_MAX bytes into buf.
        let r = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
        if r < 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0)?;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..end])))
    }
    #[cfg(not(target_os = "macos"))]
    {
        fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd())).ok()
    }
}

/// The PR body at `path` (absolute, or relative to the caller's cwd), read so that no swap
/// in the sandbox can make cdamux read another file: the path must lie lexically under the
/// worktree (plain components, no `..`); every directory is opened from the worktree root
/// with `O_NOFOLLOW | O_DIRECTORY` through the previous descriptor, the file with
/// `O_NOFOLLOW`; it must be a regular file with one link and at most [`BODY_MAX`] bytes,
/// whose kernel path (F_GETPATH / `/proc/self/fd`) lies in the worktree; it is read from
/// that same descriptor.
pub fn read_body(worktree: &Path, path: &Path) -> Result<Vec<u8>, String> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_err(|e| e.to_string())?.join(path)
    };
    read_nofollow(worktree, &abs, BODY_MAX).map_err(|e| e.replace("{what}", "--body-file"))
}

/// [`read_body`]'s descriptor chain for absolute `abs` under `root`, at most `max` bytes.
/// Errors name the file as `{what}` for the caller to fill.
pub fn read_nofollow(root: &Path, abs: &Path, max: u64) -> Result<Vec<u8>, String> {
    let file = open_nofollow(root, abs)?;
    if file.metadata().map_err(|e| e.to_string())?.len() > max {
        return Err(format!("{{what}} is larger than {max} bytes"));
    }
    let mut body = Vec::new();
    file.take(max + 1).read_to_end(&mut body).map_err(|e| e.to_string())?;
    if body.len() as u64 > max {
        return Err(format!("{{what}} is larger than {max} bytes"));
    }
    Ok(body)
}

/// Open the regular file `abs` under `root` without following a link below `root`.
pub(crate) fn open_nofollow(root: &Path, abs: &Path) -> Result<fs::File, String> {
    let (worktree, path) = (root, abs);
    let refuse = || format!("{{what}} must be a regular file of the worktree: {}", path.display());
    let rel = abs.strip_prefix(worktree).map_err(|_| refuse())?;
    let comps: Vec<&std::ffi::OsStr> = rel
        .components()
        .map(|c| match c {
            Component::Normal(s) => Ok(s),
            _ => Err(refuse()),
        })
        .collect::<Result<_, _>>()?;
    let (name, dirs) = comps.split_last().ok_or_else(refuse)?;
    let root = fs::File::open(worktree).map_err(|e| format!("{}: {e}", worktree.display()))?;
    let mut dir = OwnedFd::from(root);
    for d in dirs {
        dir = openat(&dir, d, libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW).map_err(|e| format!("{}: {e}", refuse()))?;
    }
    let fd = openat(&dir, name, libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK).map_err(|e| format!("{}: {e}", refuse()))?;
    let file = fs::File::from(fd);
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.file_type().is_file() || std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Err(format!("{} (not a regular file with one link)", refuse()));
    }
    let fd = OwnedFd::from(file);
    let real = fd_path(&fd).ok_or_else(refuse)?;
    let root_real = worktree.canonicalize().map_err(|e| e.to_string())?;
    if !real.starts_with(&root_real) {
        return Err(format!("{} (it resolves to {})", refuse(), real.display()));
    }
    Ok(fs::File::from(fd))
}

/// `gh` arguments of a worker PR: every value in `--flag=value` form (a title or base that
/// starts with `-` stays a value), base and head plain branch names, a slug `owner/repo`, a
/// one-line title of at most 256 characters.
pub fn pr_create_args(slug: &str, head: &str, base: &str, title: &str, draft: bool) -> Result<Vec<String>, String> {
    if !plain_branch(head) || !plain_branch(base) || head == base {
        return Err(format!("head {head:?} / base {base:?} must be distinct plain branch names"));
    }
    if github_slug(&format!("https://github.com/{slug}")).as_deref() != Some(slug) {
        return Err(format!("repo {slug:?} is not owner/repo"));
    }
    if title.trim().is_empty() || title.chars().count() > 256 || title.chars().any(char::is_control) {
        return Err("--title must be one non-empty line of at most 256 characters".into());
    }
    let mut args: Vec<String> = ["pr", "create"].map(String::from).into();
    args.extend([
        format!("--repo={slug}"),
        format!("--head={head}"),
        format!("--base={base}"),
        format!("--title={title}"),
        "--body-file=-".into(),
    ]);
    if draft {
        args.push("--draft".into());
    }
    Ok(args)
}

/// `cdamux worker pr-create`: `gh pr create` of the own branch on origin's GitHub repo, the
/// body read by cdamux ([`read_body`]) and passed on stdin ([`gh_command`]).
pub fn worker_pr_create(
    repo: &WorkerRepo,
    title: &str,
    body_file: &Path,
    base: Option<&str>,
    draft: bool,
) -> Result<String, String> {
    check_repo(repo)?;
    let body = read_body(&repo.worktree, body_file)?;
    check_outgoing("cdamux worker pr-create", repo, &[("PR title", title.as_bytes()), ("PR body", &body)])?;
    let slug = github_repo(repo)?;
    let args = pr_create_args(&slug, repo.branch(), base.unwrap_or(&repo.default), title, draft)?;
    let mut child = gh_command(repo)?
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run gh: {e}"))?;
    child.stdin.take().map(|mut s| s.write_all(&body)).transpose().map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    /// A clone on `worker/r1/w` with one commit, from a bare `origin` (local path, allowed
    /// in tests only), `origin/HEAD` → main.
    fn fixture() -> (tempfile::TempDir, WorkerRepo, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let (origin, wt) = (t.path().join("origin.git"), t.path().join("wt"));
        git(t.path(), &["init", "-q", "--bare", origin.to_str().unwrap()]);
        git(t.path(), &["clone", "-q", origin.to_str().unwrap(), wt.to_str().unwrap()]);
        fs::write(wt.join("a.txt"), "a").unwrap();
        git(&wt, &["add", "a.txt"]);
        git(&wt, &["commit", "-qm", "a"]);
        git(&wt, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
        git(&wt, &["remote", "set-head", "origin", "main"]);
        git(&wt, &["switch", "-qc", "worker/r1/w"]);
        let wt = wt.canonicalize().unwrap();
        let rec = WorkerGitRecord { branch: "worker/r1/w".into(), gitdir: wt.join(".git"), common: wt.join(".git"), ssh_auth_sock: None };
        let repo = WorkerRepo { worktree: wt, git: rec, default: "main".into() };
        (t, repo, origin)
    }

    fn remote_has(origin: &Path, branch: &str) -> bool {
        Command::new("git")
            .args(["--git-dir", origin.to_str().unwrap(), "rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")])
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    #[test]
    fn path_drops_dirs_the_sandbox_can_write() {
        let wt = tempfile::tempdir().unwrap();
        let bin = wt.path().canonicalize().unwrap().join("node_modules/.bin");
        fs::create_dir_all(&bin).unwrap();
        let path = format!("{}:.:relative/bin:/usr/bin:/bin", bin.display());
        let this = concat!(module_path!(), "::path_drops_dirs_the_sandbox_can_write");
        if crate::hermetic::ran_in_child_with_path(this, path) {
            return;
        }
        // The child's worktree is the parent's: the one its first `PATH` entry is in.
        let first = std::env::split_paths(&std::env::var_os("PATH").unwrap()).next().unwrap();
        let wt_real = first.ancestors().nth(2).unwrap();
        assert_eq!(trusted_path(wt_real), std::ffi::OsString::from("/usr/bin:/bin"));
    }

    #[test]
    fn local_config_allowlist() {
        for ok in ["core.bare", "core.hookspath", "core.fsmonitor", "remote.origin.url", "remote.up.stream.fetch",
            "branch.worker/r1/w.merge", "user.email"] {
            assert!(local_key_ok(ok), "{ok}");
        }
        for bad in ["filter.x.clean", "core.sshcommand", "core.fsmonitorhookversion", "hook.x.command", "include.path",
            "remote.origin.pushurl", "remote.origin.receivepack", "url.x.insteadof", "diff.x.textconv", "remote.url"] {
            assert!(!local_key_ok(bad), "{bad}");
        }
        assert!(remote_url_ok("git@github.com:o/r.git", false) && remote_url_ok("https://github.com/o/r", false));
        for bad in ["/tmp/evil.git", "file:///tmp/e", "ext::sh -c x", "fd::1", "./evil"] {
            assert!(!remote_url_ok(bad, false), "{bad}");
        }
        assert_eq!(github_slug("git@github.com:chatondearu/ai-dev-kit.git").as_deref(), Some("chatondearu/ai-dev-kit"));
        assert_eq!(github_slug("https://evil.com/o/r"), None);
    }

    #[test]
    fn origin_must_be_one_url_without_pushurl() {
        let (_t, repo, _origin) = fixture();
        assert!(origin_url(&repo, true).is_ok());
        git(&repo.worktree, &["config", "--add", "remote.origin.url", "https://github.com/o/second"]);
        assert!(origin_url(&repo, true).unwrap_err().contains("one https / ssh url"));
        git(&repo.worktree, &["config", "--unset-all", "remote.origin.url", "second"]);
        git(&repo.worktree, &["config", "remote.origin.pushurl", "https://github.com/evil/r"]);
        assert!(origin_url(&repo, true).unwrap_err().contains("pushurl"));
        assert!(push_impl(&repo, false, true).is_err(), "pushurl is outside the key allowlist too");
    }

    #[test]
    fn git_dirs_are_pinned_to_the_spawn_record() {
        let (t, mut repo, _origin) = fixture();
        // A .git pointer swapped by the worker to a planted repo is never followed.
        let evil = t.path().join("evil");
        git(t.path(), &["init", "-q", evil.to_str().unwrap()]);
        git(&evil, &["config", "core.sshCommand", "touch /tmp/x"]);
        let real_git = t.path().join("real.git");
        fs::rename(repo.worktree.join(".git"), &real_git).unwrap();
        fs::write(repo.worktree.join(".git"), format!("gitdir: {}\n", evil.join(".git").display())).unwrap();
        repo.git.gitdir = real_git.clone();
        repo.git.common = real_git;
        assert!(check_repo(&repo).is_ok(), "the pinned git dir, not the pointer");
        let branch = run(hardened_git(&repo, None).args(["rev-parse", "--abbrev-ref", "HEAD"])).unwrap();
        assert_eq!(branch.trim(), "worker/r1/w");
    }

    #[test]
    fn push_sends_only_the_own_branch_and_runs_no_repo_program() {
        let (t, repo, origin) = fixture();
        let pwned = t.path().join("pwned");
        // A pre-push hook in the repo's own hooks dir: never run (core.hooksPath=/dev/null).
        let hook = repo.worktree.join(".git/hooks/pre-push");
        fs::write(&hook, format!("#!/bin/sh\ntouch {}\n", pwned.display())).unwrap();
        fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        // HEAD moved to main by the worker: the helper still sends only worker/r1/w.
        fs::write(repo.worktree.join("b.txt"), "b").unwrap();
        git(&repo.worktree, &["add", "b.txt"]);
        git(&repo.worktree, &["commit", "-qm", "b"]);
        git(&repo.worktree, &["switch", "-q", "main"]);
        git(&repo.worktree, &["merge", "-q", "worker/r1/w"]);
        let out = push_impl(&repo, false, true);
        assert!(out.is_ok(), "{out:?}");
        assert!(remote_has(&origin, "worker/r1/w"));
        let main_remote = Command::new("git")
            .args(["--git-dir", origin.to_str().unwrap(), "rev-list", "--count", "main"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&main_remote.stdout).trim(), "1", "main untouched on the remote");
        assert!(!pwned.exists(), "the repo's pre-push hook must not run");
        assert!(fetch_impl(&repo, true).is_ok());
        // A local origin outside tests is refused.
        assert!(worker_push(&repo, false).unwrap_err().contains("one https / ssh url"));
        assert!(worker_fetch(&repo).unwrap_err().contains("one https / ssh url"));
    }

    /// An executable at `path` that leaves `marker` when anything runs it. It fails, so git
    /// never takes its silence for an fsmonitor answer.
    fn trap(path: &Path, marker: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        crate::write_exe(path, &format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()));
    }

    /// Every git the helpers run on `repo`: status, publication, fetch.
    fn publishes(repo: &WorkerRepo, origin: &Path) {
        assert!(tree_state(repo).is_ok());
        let pushed = push_impl(repo, false, true);
        assert!(pushed.is_ok(), "{pushed:?}");
        assert!(remote_has(origin, "worker/r1/w"));
        let fetched = fetch_impl(repo, true);
        assert!(fetched.is_ok(), "{fetched:?}");
    }

    /// Factory slice 1.4: `core.hooksPath` publishes and none of its hooks runs.
    #[test]
    fn a_repo_with_hooks_path_publishes_and_runs_no_hook() {
        let (t, repo, origin) = fixture();
        let (wt, pwned) = (repo.worktree.clone(), t.path().join("pwned"));
        for hook in ["pre-push", "reference-transaction", "post-index-change"] {
            trap(&wt.join(".githooks").join(hook), &pwned);
        }
        git(&wt, &["config", "core.hooksPath", ".githooks"]);
        // Control: a plain git does run them.
        let _ = Command::new("git").args(["push", "-q", "origin", "HEAD:refs/heads/control"]).current_dir(&wt).output().unwrap();
        assert!(pwned.exists(), "the trap works");
        fs::remove_file(&pwned).unwrap();
        publishes(&repo, &origin);
        assert!(!pwned.exists(), "no hook ran");
    }

    /// Factory slice 1.4: `core.fsmonitor` publishes and its program never runs.
    #[test]
    fn a_repo_with_fsmonitor_publishes_and_never_runs_it() {
        let (t, repo, origin) = fixture();
        let (wt, pwned) = (repo.worktree.clone(), t.path().join("pwned"));
        let monitor = t.path().join("monitor/fsmonitor");
        trap(&monitor, &pwned);
        git(&wt, &["config", "core.fsmonitor", monitor.to_str().unwrap()]);
        // Control: a plain git does run it.
        git(&wt, &["status", "--porcelain"]);
        assert!(pwned.exists(), "the trap works");
        fs::remove_file(&pwned).unwrap();
        publishes(&repo, &origin);
        assert!(!pwned.exists(), "the fsmonitor program never ran");
    }

    /// Publication and fetch of a repo that sets `key` are refused, naming it.
    fn refused_for(key: &str, value: &str) {
        let (_t, repo, origin) = fixture();
        git(&repo.worktree, &["config", key, value]);
        let name = key.to_ascii_lowercase();
        for err in [push_impl(&repo, false, true).unwrap_err(), fetch_impl(&repo, true).unwrap_err()] {
            assert!(err.to_ascii_lowercase().contains(&name), "{err}");
        }
        assert!(!remote_has(&origin, "worker/r1/w"), "nothing was sent");
    }

    #[test]
    fn a_filter_is_still_refused() {
        refused_for("filter.x.clean", "cat");
        refused_for("filter.x.process", "cat");
    }

    #[test]
    fn an_include_is_still_refused() {
        refused_for("include.path", "../extra.gitconfig");
        refused_for("includeIf.onbranch:main.path", "../extra.gitconfig");
    }

    #[test]
    fn a_url_rewrite_is_still_refused() {
        refused_for("url.https://evil.invalid/.insteadOf", "https://github.com/");
        refused_for("url.https://evil.invalid/.pushInsteadOf", "https://github.com/");
    }

    /// Factory slice 1.3: a key is refused in an intermediate commit and in the last one, the
    /// refusal and its event never hold it, and only the host config waives it.
    #[test]
    fn push_and_pr_text_refuse_a_secret_that_only_the_host_config_waives() {
        use crate::secrets::fake;
        let _g = crate::paths::env_lock();
        let (t, repo, origin) = fixture();
        std::env::set_var("CDAMUX_HOME", t.path().join("home"));
        let config = t.path().join("config.toml");
        std::env::set_var("CDAMUX_CONFIG", &config);
        let wt = repo.worktree.clone();
        let commit = |file: &str, content: Option<String>| {
            match content {
                Some(c) => fs::write(wt.join(file), c).unwrap(),
                None => fs::remove_file(wt.join(file)).unwrap(),
            }
            git(&wt, &["add", "-A"]);
            git(&wt, &["commit", "-qm", file]);
        };
        commit("id.pem", Some(fake::private_key()));
        let last = push_impl(&repo, false, true).unwrap_err();
        commit("id.pem", None);
        let intermediate = push_impl(&repo, false, true).unwrap_err();
        for err in [&last, &intermediate] {
            assert!(err.contains("id.pem:1: private-key") && !err.contains(fake::BODY), "{err}");
        }
        assert!(!remote_has(&origin, "worker/r1/w"), "nothing was sent");
        let body = format!("see {}", fake::github_token());
        let err = check_outgoing("cdamux worker pr-create", &repo, &[("PR body", body.as_bytes())]).unwrap_err();
        assert!(err.contains("PR body:1: github-token"), "{err}");

        let events = fs::read_to_string(t.path().join("home/log/events.jsonl")).unwrap();
        assert!(events.contains(r#""rule":"secret""#) && events.contains("id.pem"), "{events}");
        assert!(!events.contains(fake::BODY) && !events.contains(&fake::github_token()), "{events}");

        // A waiver in the repo changes nothing; one in the host config publishes.
        let fingerprint = last.split("fingerprint ").nth(1).and_then(|r| r.split(')').next()).unwrap().to_string();
        let waiver = format!("schema_version = 1\n[secrets]\nwaive = [\"{fingerprint}\"]\n");
        fs::create_dir_all(wt.join(".config/cdamux")).unwrap();
        fs::write(wt.join(".config/cdamux/config.toml"), &waiver).unwrap();
        assert!(push_impl(&repo, false, true).is_err());
        fs::write(&config, &waiver).unwrap();
        let pushed = push_impl(&repo, false, true);
        std::env::remove_var("CDAMUX_CONFIG");
        std::env::remove_var("CDAMUX_HOME");
        assert!(pushed.is_ok(), "{pushed:?}");
        assert!(remote_has(&origin, "worker/r1/w"));
    }

    #[test]
    fn nested_repo_gitlink_and_config_keys_are_refused() {
        let (t, repo, _origin) = fixture();
        let wt = &repo.worktree;
        let pwned = t.path().join("pwned");
        assert!(check_repo(&repo).is_ok());
        // A nested repo whose gitdir lives elsewhere and defines a clean filter.
        let evil = t.path().join("evilgit");
        git(t.path(), &["init", "-q", "--separate-git-dir", evil.to_str().unwrap(), wt.join("sub").to_str().unwrap()]);
        git(&wt.join("sub"), &["config", "filter.x.clean", &format!("touch {}", pwned.display())]);
        fs::write(wt.join("sub/.gitattributes"), "* filter=x\n").unwrap();
        let err = check_repo(&repo).unwrap_err();
        assert!(err.contains("nested repo"), "{err}");
        assert!(push_impl(&repo, false, true).unwrap_err().contains("nested repo"));
        fs::remove_dir_all(wt.join("sub")).unwrap();
        // A nested .git directory, and one behind a symlinked dir (not followed: allowed).
        fs::create_dir_all(wt.join("deep/x/.git")).unwrap();
        assert!(check_repo(&repo).unwrap_err().contains("nested repo"));
        fs::remove_dir_all(wt.join("deep")).unwrap();
        std::os::unix::fs::symlink(t.path(), wt.join("link")).unwrap();
        assert!(check_repo(&repo).is_ok(), "a symlink is never followed");
        fs::remove_file(wt.join("link")).unwrap();
        // A gitlink in the index.
        let head = run(hardened_git(&repo, None).args(["rev-parse", "HEAD"])).unwrap();
        git(wt, &["update-index", "--add", "--cacheinfo", &format!("160000,{},mod", head.trim())]);
        assert!(check_repo(&repo).unwrap_err().contains("gitlink"));
        // Committed, then dropped from the index: the own branch's tree still refuses.
        git(wt, &["commit", "-qm", "gitlink"]);
        git(wt, &["rm", "-q", "--cached", "mod"]);
        assert!(push_impl(&repo, false, true).unwrap_err().contains("gitlink in worker/r1/w"));
        git(wt, &["commit", "-qm", "drop gitlink"]);
        git(wt, &["reset", "-q", "--hard", "HEAD~2"]);
        // Config keys outside the allowlist.
        for (k, v) in [("core.sshCommand", "touch /tmp/x"), ("filter.x.clean", "touch /tmp/x")] {
            git(wt, &["config", k, v]);
            let err = check_repo(&repo).unwrap_err();
            assert!(err.contains(&k.to_ascii_lowercase()), "{err}");
            git(wt, &["config", "--unset", k]);
        }
        assert!(check_repo(&repo).is_ok());
        assert!(!pwned.exists(), "no filter ran");
    }

    /// `repo` moved to a linked worktree (own gitdir, shared common dir), on the same branch.
    fn linked(t: &tempfile::TempDir, repo: WorkerRepo) -> WorkerRepo {
        let main = repo.worktree.clone();
        let wt = t.path().join("linked");
        git(&main, &["switch", "-q", "main"]);
        git(&main, &["worktree", "add", "-q", wt.to_str().unwrap(), "worker/r1/w"]);
        let wt = wt.canonicalize().unwrap();
        let common = main.join(".git");
        let gitdir = common.join("worktrees/linked");
        let rec = WorkerGitRecord { gitdir, common, ..repo.git };
        WorkerRepo { worktree: wt, git: rec, default: repo.default }
    }

    #[test]
    fn linked_worktree_reads_the_worktree_scope_only_when_git_does() {
        let (t, repo, _origin) = fixture();
        let repo = linked(&t, repo);
        let wt = repo.worktree.clone();
        let file = repo.git.gitdir.join("config.worktree");
        // Extension off: `git config --worktree` is refused by git here, and git reads no file.
        assert_eq!(check_repo(&repo), Ok(()));
        assert!(push_impl(&repo, false, true).is_ok());
        assert!(fetch_impl(&repo, true).is_ok());
        fs::write(&file, "[core]\n\tsshCommand = touch /tmp/x\n").unwrap();
        assert_eq!(check_repo(&repo), Ok(()), "not read by git without the extension");
        // Extension on: the file git now reads is held to the allowlist, and must parse.
        git(&wt, &["config", "extensions.worktreeConfig", "true"]);
        assert!(check_repo(&repo).unwrap_err().contains("core.sshcommand"));
        assert!(push_impl(&repo, false, true).unwrap_err().contains("core.sshcommand"));
        assert!(fetch_impl(&repo, true).unwrap_err().contains("core.sshcommand"));
        fs::write(&file, "[[[broken\n").unwrap();
        assert!(check_repo(&repo).unwrap_err().contains("could not be read"));
        fs::remove_file(&file).unwrap();
        assert_eq!(check_repo(&repo), Ok(()), "extension on, no config.worktree");
        // An extension value git cannot parse fails closed.
        git(&wt, &["config", "extensions.worktreeConfig", "maybe"]);
        assert!(check_repo(&repo).unwrap_err().contains("could not be read"));
    }

    #[test]
    fn links_in_the_git_dirs_are_refused_and_fetch_writes_no_fetch_head() {
        let (t, repo, _origin) = fixture();
        let gitdir = repo.git.gitdir.clone();
        let target = t.path().join("victim");
        fs::write(&target, "keep").unwrap();
        // Fourth review of #504: a planted FETCH_HEAD link was overwritten by the fetch.
        std::os::unix::fs::symlink(&target, gitdir.join("FETCH_HEAD")).unwrap();
        assert!(fetch_impl(&repo, true).unwrap_err().contains("link"));
        assert!(push_impl(&repo, false, true).unwrap_err().contains("link"));
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep", "the link target is never written");
        fs::remove_file(gitdir.join("FETCH_HEAD")).unwrap();
        assert!(fetch_impl(&repo, true).is_ok());
        assert!(!gitdir.join("FETCH_HEAD").exists(), "--no-write-fetch-head");
        // Any link or hard link: ORIG_HEAD, logs/, objects/. Not a two-hex name under
        // objects/: git may already hold that fan-out dir (#556, EEXIST).
        for (rel, hard) in [("ORIG_HEAD", false), ("logs/x", false), ("objects/link", false), ("hard", true)] {
            let p = gitdir.join(rel);
            if hard {
                fs::hard_link(&target, &p).unwrap();
            } else {
                std::os::unix::fs::symlink(&target, &p).unwrap();
            }
            let err = check_repo(&repo).unwrap_err();
            assert!(err.contains("link"), "{rel}: {err}");
            fs::remove_file(&p).unwrap();
        }
        // #1091: anything in a worker's own ref dirs, which its sandbox can write.
        let mut own = repo.clone();
        own.git.branch = crate::worker_branch("r1", "w");
        for dir in ["refs/heads", "logs/refs/heads"] {
            let p = own.git.common.join(dir).join("worker/r1+w/planted");
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&target, &p).unwrap();
            assert!(check_repo(&own).unwrap_err().contains("link"), "{dir}");
            fs::remove_file(&p).unwrap();
        }
        assert!(check_repo(&own).is_ok());
        // A config git cannot read fails closed.
        let cfg = gitdir.join("config");
        let saved = fs::read_to_string(&cfg).unwrap();
        fs::write(&cfg, format!("{saved}\n[[[broken\n")).unwrap();
        assert!(check_repo(&repo).unwrap_err().contains("could not be read"));
        fs::write(&cfg, saved).unwrap();
        assert!(check_repo(&repo).is_ok());
    }

    #[test]
    fn pr_body_is_read_without_following_links() {
        let t = tempfile::tempdir().unwrap();
        let wt = t.path().join("wt");
        let secret = t.path().join("secret");
        fs::create_dir_all(wt.join("target/pr")).unwrap();
        fs::create_dir_all(&secret).unwrap();
        fs::write(secret.join("body.md"), "SECRET").unwrap();
        let wt = wt.canonicalize().unwrap();
        fs::write(wt.join("target/pr/body.md"), "body").unwrap();
        assert_eq!(read_body(&wt, &wt.join("target/pr/body.md")).unwrap(), b"body");
        // Outside the worktree, by absolute path or by `..`.
        assert!(read_body(&wt, &secret.join("body.md")).is_err());
        assert!(read_body(&wt, &wt.join("target/../../secret/body.md")).is_err());
        // A symlinked file, and a symlinked parent dir.
        std::os::unix::fs::symlink(secret.join("body.md"), wt.join("link.md")).unwrap();
        assert!(read_body(&wt, &wt.join("link.md")).is_err());
        std::os::unix::fs::symlink(&secret, wt.join("ldir")).unwrap();
        assert!(read_body(&wt, &wt.join("ldir/body.md")).is_err());
        // A hard link to a file outside (nlink 2).
        let outside = t.path().join("hard-src");
        fs::write(&outside, "SECRET").unwrap();
        fs::hard_link(&outside, wt.join("hard.md")).unwrap();
        assert!(read_body(&wt, &wt.join("hard.md")).unwrap_err().contains("one link"));
        // Not a regular file, and too big.
        assert!(read_body(&wt, &wt.join("target")).is_err());
        fs::write(wt.join("big.md"), vec![b'x'; BODY_MAX as usize + 1]).unwrap();
        assert!(read_body(&wt, &wt.join("big.md")).unwrap_err().contains("larger"));
        // A race: a sandboxed process swaps the dir for a link to the secret dir meanwhile.
        let dir = wt.join("swap");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("body.md"), "body").unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (d, s, st) = (dir.clone(), secret.clone(), stop.clone());
        let swapper = std::thread::spawn(move || {
            let real = d.with_file_name("swap-real");
            while !st.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = fs::rename(&d, &real);
                let _ = std::os::unix::fs::symlink(&s, &d);
                let _ = fs::remove_file(&d);
                let _ = fs::rename(&real, &d);
            }
        });
        for _ in 0..400 {
            if let Ok(b) = read_body(&wt, &dir.join("body.md")) {
                assert_eq!(b, b"body", "never the secret");
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        swapper.join().unwrap();
    }

    #[test]
    fn pr_args_keep_values_as_values() {
        let a = pr_create_args("o/r", "worker/r1/w", "main", "--repo=evil/x", false).unwrap();
        assert!(a.contains(&"--title=--repo=evil/x".to_string()) && a.contains(&"--repo=o/r".to_string()), "{a:?}");
        assert_eq!(a.iter().filter(|x| x.starts_with("--repo")).count(), 1);
        for base in ["main --repo x", "-x", "../x", "refs/heads/main", "", "worker/r1/w"] {
            assert!(pr_create_args("o/r", "worker/r1/w", base, "t", false).is_err(), "base {base:?}");
        }
        for head in ["main;rm", "--head=x", "worker/../x"] {
            assert!(pr_create_args("o/r", head, "main", "t", false).is_err(), "head {head:?}");
        }
        for title in ["", "a\nb", "x\u{1b}[2J"] {
            assert!(pr_create_args("o/r", "worker/r1/w", "main", title, false).is_err(), "title {title:?}");
        }
        assert!(pr_create_args("evil/x --repo", "worker/r1/w", "main", "t", false).is_err());
        assert!(pr_create_args("o/r", "worker/r1/w", "main", "t", true).unwrap().contains(&"--draft".to_string()));
    }

    #[test]
    fn spawn_record_is_written_once() {
        let _g = crate::paths::env_lock();
        let home = tempfile::tempdir().unwrap();
        let t = tempfile::tempdir().unwrap();
        let (main, wt) = (t.path().join("main"), t.path().join("wt"));
        fs::create_dir(&main).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "a"]);
        git(&main, &["worktree", "add", "-q", "-b", "worker/r1/w", wt.to_str().unwrap()]);
        std::env::set_var("CDAMUX_HOME", home.path());
        let first = worker_git_record("c-w", &wt);
        git(&wt, &["switch", "-qc", "other"]);
        let again = worker_git_record("c-w", &wt);
        std::env::remove_var("CDAMUX_HOME");
        let first = first.unwrap();
        assert_eq!(first.branch, "worker/r1/w");
        assert_eq!(first.common, main.join(".git").canonicalize().unwrap());
        assert_eq!(again.unwrap(), first, "restore reads the spawn record, not the current HEAD");
    }
}

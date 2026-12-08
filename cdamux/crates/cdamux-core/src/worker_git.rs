//! Network git for workers whose own git never leaves their sandbox (Codex, ADR-019
//! amendment 2026-12-08): `cdamux worker push` and `cdamux worker pr-create`. cdamux runs
//! them on the worker's own branch (`worker/<run>/<name>`, fixed at spawn) from its canonical
//! worktree (the session registry, outside the sandbox), never from the caller's cwd, with a
//! hardened git: no system / global config (a minimal global keeps only the user's
//! credential helpers and `core.sshCommand`), a local-config key allowlist, repo hooks and
//! fsmonitor off, no submodule recursion, no local or `ext::` transports, and a refusal when
//! the worktree holds a nested `.git` or a gitlink (a nested repo's config could hold a
//! filter, hook or fsmonitor program). The walk never follows symlinks.

use crate::paths::cdamux_state_dir;
use crate::state::{state_get, StateKind};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A worker's repo as cdamux sees it: canonical worktree, own branch, default branch.
#[derive(Debug, Clone)]
pub struct WorkerRepo {
    pub worktree: PathBuf,
    pub branch: String,
    pub default: String,
}

/// Local config keys the helper accepts (lower case, as `git config --list` prints them).
/// Anything else (filters, includes, hooksPath, sshCommand, url rewrites, pushurl …) refuses.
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
        "extensions.worktreeconfig",
        "user.name",
        "user.email",
    ];
    let suffix = |prefix: &str, ends: &[&str]| {
        k.strip_prefix(prefix).and_then(|rest| rest.rsplit_once('.')).is_some_and(|(name, last)| {
            !name.is_empty() && ends.contains(&last)
        })
    };
    core.contains(&k.as_str()) || suffix("remote.", &["url", "fetch"]) || suffix("branch.", &["remote", "merge"])
}

/// A plain branch name (same rule as the push guard's `guard_refs`).
fn plain_branch(b: &str) -> bool {
    !b.is_empty()
        && b.chars().all(|c| c.is_ascii_alphanumeric() || "._/@+-".contains(c))
        && !b.starts_with(['-', '+'])
        && !["refs/", "heads/", "tags/", "remotes/"].iter().any(|p| b.starts_with(p))
}

/// Remote URL the helper talks to: https or ssh only (no local path, `file://`, `ext::`,
/// `fd::`: a local transport runs the target repo's programs).
fn remote_url_ok(url: &str, allow_local: bool) -> bool {
    let scp = url.split_once(':').is_some_and(|(host, _)| host.contains('@') && !host.contains('/'));
    url.starts_with("https://") || url.starts_with("ssh://") || scp || (allow_local && url.starts_with('/'))
}

/// The worker repo of cdamux agent `agent_id` (a worker record, its session's worktree).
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
    let branch = format!("worker/{run}/{name}");
    // Read before any other git: the default branch comes from refs, after the repo check.
    check_repo(&worktree)?;
    let default = hardened_git(&worktree, None)
        .args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_start_matches("origin/").to_string())
        .unwrap_or_default();
    if !plain_branch(&branch) || !plain_branch(&default) || branch == default {
        return Err(format!("own branch {branch:?} / default {default:?}: no push (fail closed)"));
    }
    Ok(WorkerRepo { worktree, branch, default })
}

/// The caller's `PATH` without relative entries or dirs under `wt` or `$TMPDIR` (the
/// worker's sandbox can write those, and git / gh resolve through it).
fn trusted_path(wt: &Path) -> std::ffi::OsString {
    let tmp = std::env::var_os("TMPDIR").map(PathBuf::from);
    let dirs = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let ok = |d: &PathBuf| {
        let real = d.canonicalize().unwrap_or_else(|_| d.clone());
        d.is_absolute() && !real.starts_with(wt) && !tmp.as_ref().is_some_and(|t| !t.as_os_str().is_empty() && real.starts_with(t))
    };
    std::env::join_paths(dirs.into_iter().filter(ok)).unwrap_or_default()
}

/// `$CDAMUX_HOME/settings/worker-git.gitconfig`: the user's `credential.*` and
/// `core.sshCommand` (system and global, read outside any repo), nothing else.
fn minimal_global(wt: &Path) -> Option<PathBuf> {
    let mut git = Command::new("git");
    git.env_clear().env("PATH", trusted_path(wt));
    for k in ["HOME", "XDG_CONFIG_HOME", "USER"] {
        if let Some(v) = std::env::var_os(k) {
            git.env(k, v);
        }
    }
    let out = git
        .args(["config", "--get-regexp", r"^(credential\..*|core\.sshcommand)$"])
        .current_dir("/")
        .output()
        .ok()?;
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

/// `git` in `wt` with a cleared environment (PATH, HOME, USER, SSH agent kept), no system
/// config, `global` (or `/dev/null`) as global config, repo hooks / fsmonitor / submodule
/// recursion / `ext` and `file` transports off.
fn hardened_git(wt: &Path, global: Option<&Path>) -> Command {
    let mut c = Command::new("git");
    c.env_clear().env("PATH", trusted_path(wt));
    for k in ["HOME", "USER", "LOGNAME", "SSH_AUTH_SOCK", "LANG"] {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
    c.env("GIT_CONFIG_NOSYSTEM", "1")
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

/// Why the worktree at `wt` may not be handed to git outside the sandbox: a nested `.git`
/// (dir, file or link) anywhere below the root, a gitlink (mode 160000) in the index, or a
/// local config key outside the allowlist (repo config and `config.worktree`).
pub fn check_repo(wt: &Path) -> Result<(), String> {
    let mut stack = vec![wt.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for e in entries.flatten() {
            let path = e.path();
            if e.file_name() == ".git" {
                if dir != wt {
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
    // Config first: no other git runs on a config outside the allowlist.
    for scope in ["--local", "--worktree"] {
        // `--worktree` without extensions.worktreeConfig reads the same file as --local.
        let keys = run(hardened_git(wt, None).args(["config", scope, "--list", "--name-only"])).unwrap_or_default();
        if let Some(bad) = keys.lines().find(|k| !local_key_ok(k)) {
            return Err(format!("repo config key {bad} is outside the worker allowlist: refused"));
        }
    }
    let staged = run(hardened_git(wt, None).args(["ls-files", "-s"]))?;
    no_gitlink(&staged, "the index")
}

/// Err when an `ls-files -s` / `ls-tree -r` listing holds a gitlink (mode 160000).
fn no_gitlink(listing: &str, what: &str) -> Result<(), String> {
    match listing.lines().find(|l| l.starts_with("160000 ")) {
        Some(l) => Err(format!("gitlink in {what} ({}): refused", l.split('\t').nth(1).unwrap_or(l))),
        None => Ok(()),
    }
}

/// `cdamux worker push`: `git push origin refs/heads/<own>:refs/heads/<own>` (leased on the
/// remote-tracking ref with `lease`), from the canonical worktree, after [`check_repo`].
pub fn worker_push(repo: &WorkerRepo, lease: bool) -> Result<String, String> {
    push_impl(repo, lease, false)
}

pub(crate) fn push_impl(repo: &WorkerRepo, lease: bool, allow_local: bool) -> Result<String, String> {
    check_repo(&repo.worktree)?;
    let wt = &repo.worktree;
    let url = run(hardened_git(wt, None).args(["config", "--get", "remote.origin.url"]))?;
    if !remote_url_ok(url.trim(), allow_local) {
        return Err(format!("origin {:?} is not an https / ssh remote: refused", url.trim()));
    }
    let own = format!("refs/heads/{}", repo.branch);
    run(hardened_git(wt, None).args(["rev-parse", "--verify", "--quiet", &own]))
        .map_err(|_| format!("no local branch {}", repo.branch))?;
    no_gitlink(&run(hardened_git(wt, None).args(["ls-tree", "-r", &own]))?, &repo.branch)?;
    let global = minimal_global(wt);
    let mut git = hardened_git(wt, global.as_deref());
    git.arg("push");
    if lease {
        git.arg(format!("--force-with-lease={own}"));
    }
    git.args(["origin", &format!("{own}:{own}")]);
    let out = git.stdin(Stdio::null()).output().map_err(|e| format!("cannot run git: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.success() {
        Ok(text)
    } else {
        Err(text.trim().to_string())
    }
}

/// `cdamux worker fetch`: `git fetch origin +refs/heads/<default>:refs/remotes/origin/<default>`
/// (what a rebase on the default branch needs), hardened like [`worker_push`].
pub fn worker_fetch(repo: &WorkerRepo) -> Result<String, String> {
    fetch_impl(repo, false)
}

pub(crate) fn fetch_impl(repo: &WorkerRepo, allow_local: bool) -> Result<String, String> {
    check_repo(&repo.worktree)?;
    let wt = &repo.worktree;
    let url = run(hardened_git(wt, None).args(["config", "--get", "remote.origin.url"]))?;
    if !remote_url_ok(url.trim(), allow_local) {
        return Err(format!("origin {:?} is not an https / ssh remote: refused", url.trim()));
    }
    let global = minimal_global(wt);
    let spec = format!("+refs/heads/{0}:refs/remotes/origin/{0}", repo.default);
    run(hardened_git(wt, global.as_deref()).args(["fetch", "--no-tags", "--no-recurse-submodules", "origin", &spec]))
}

/// `owner/repo` of a GitHub remote URL (https, ssh or scp form).
fn github_slug(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| url.strip_prefix("git@github.com:"))?;
    let slug = rest.trim_end_matches('/').trim_end_matches(".git");
    let ok = slug.split('/').count() == 2
        && slug.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c));
    ok.then(|| slug.to_string())
}

/// `cdamux worker pr-create`: `gh pr create --repo <origin> --head <own> --base <default|base>`
/// with the title and the body read by cdamux from `body_file` (a regular file of the
/// worktree, no symlink), run from a directory that is no repo (gh then runs no git there).
pub fn worker_pr_create(
    repo: &WorkerRepo,
    title: &str,
    body_file: &Path,
    base: Option<&str>,
    draft: bool,
) -> Result<String, String> {
    check_repo(&repo.worktree)?;
    let meta = fs::symlink_metadata(body_file).map_err(|e| format!("{}: {e}", body_file.display()))?;
    let real = body_file.canonicalize().map_err(|e| format!("{}: {e}", body_file.display()))?;
    if !meta.file_type().is_file() || !real.starts_with(&repo.worktree) {
        return Err(format!("--body-file must be a regular file of the worktree: {}", body_file.display()));
    }
    let body = fs::read(&real).map_err(|e| e.to_string())?;
    let base = base.unwrap_or(&repo.default);
    if !plain_branch(base) {
        return Err(format!("base {base:?} is not a plain branch name"));
    }
    let url = run(hardened_git(&repo.worktree, None).args(["config", "--get", "remote.origin.url"]))?;
    let slug = github_slug(url.trim()).ok_or_else(|| format!("origin {:?} is not a GitHub repo", url.trim()))?;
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
    gh.args(["pr", "create", "--repo", &slug, "--head", &repo.branch, "--base", base, "--title", title]);
    gh.args(["--body-file", "-"]);
    if draft {
        gh.arg("--draft");
    }
    let mut child = gh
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

    /// A worktree on `worker/r1/w` with one commit, cloned from a bare `origin` (local path,
    /// allowed in tests only), `origin/HEAD` → main.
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
        // The clone wrote init.defaultBranch etc. only through -c: config holds core/remote/branch.
        let wt = wt.canonicalize().unwrap();
        let repo = WorkerRepo { worktree: wt.clone(), branch: "worker/r1/w".into(), default: "main".into() };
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
        let _g = crate::paths::env_lock();
        let wt = tempfile::tempdir().unwrap();
        let wt_real = wt.path().canonicalize().unwrap();
        let bin = wt_real.join("node_modules/.bin");
        fs::create_dir_all(&bin).unwrap();
        let saved = std::env::var_os("PATH");
        std::env::set_var("PATH", format!("{}:.:relative/bin:/usr/bin:/bin", bin.display()));
        let p = trusted_path(&wt_real);
        match saved {
            Some(v) => std::env::set_var("PATH", v),
            None => std::env::remove_var("PATH"),
        }
        assert_eq!(p, std::ffi::OsString::from("/usr/bin:/bin"));
    }

    #[test]
    fn local_config_allowlist() {
        for ok in ["core.bare", "remote.origin.url", "remote.up.stream.fetch", "branch.worker/r1/w.merge", "user.email"] {
            assert!(local_key_ok(ok), "{ok}");
        }
        for bad in ["filter.x.clean", "core.sshcommand", "core.hookspath", "core.fsmonitor", "include.path",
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
        // fetch updates only origin/<default>.
        assert!(fetch_impl(&repo, true).is_ok());
        // A local origin outside tests is refused.
        assert!(worker_push(&repo, false).unwrap_err().contains("not an https / ssh remote"));
        assert!(worker_fetch(&repo).unwrap_err().contains("not an https / ssh remote"));
    }

    #[test]
    fn nested_repo_gitlink_and_config_keys_are_refused() {
        let (t, repo, _origin) = fixture();
        let wt = &repo.worktree;
        let pwned = t.path().join("pwned");
        assert!(check_repo(wt).is_ok());
        // A nested repo whose gitdir lives elsewhere and defines a clean filter.
        let evil = t.path().join("evilgit");
        git(t.path(), &["init", "-q", "--separate-git-dir", evil.to_str().unwrap(), wt.join("sub").to_str().unwrap()]);
        git(&wt.join("sub"), &["config", "filter.x.clean", &format!("touch {}", pwned.display())]);
        fs::write(wt.join("sub/.gitattributes"), "* filter=x\n").unwrap();
        let err = check_repo(wt).unwrap_err();
        assert!(err.contains("nested repo"), "{err}");
        assert!(push_impl(&repo, false, true).unwrap_err().contains("nested repo"));
        fs::remove_dir_all(wt.join("sub")).unwrap();
        // A nested .git directory, and one behind a symlinked dir (not followed: allowed).
        fs::create_dir_all(wt.join("deep/x/.git")).unwrap();
        assert!(check_repo(wt).unwrap_err().contains("nested repo"));
        fs::remove_dir_all(wt.join("deep")).unwrap();
        std::os::unix::fs::symlink(t.path(), wt.join("link")).unwrap();
        assert!(check_repo(wt).is_ok(), "a symlink is never followed");
        fs::remove_file(wt.join("link")).unwrap();
        // A gitlink in the index.
        let head = run(hardened_git(wt, None).args(["rev-parse", "HEAD"])).unwrap();
        git(wt, &["update-index", "--add", "--cacheinfo", &format!("160000,{},mod", head.trim())]);
        assert!(check_repo(wt).unwrap_err().contains("gitlink"));
        // Committed, then dropped from the index: the own branch's tree still refuses.
        git(wt, &["commit", "-qm", "gitlink"]);
        git(wt, &["rm", "-q", "--cached", "mod"]);
        assert!(push_impl(&repo, false, true).unwrap_err().contains("gitlink in worker/r1/w"));
        git(wt, &["commit", "-qm", "drop gitlink"]);
        git(wt, &["reset", "-q", "--hard", "HEAD~2"]);
        // Config keys outside the allowlist.
        for (k, v) in [("core.sshCommand", "touch /tmp/x"), ("filter.x.clean", "touch /tmp/x"), ("core.hooksPath", ".husky")] {
            git(wt, &["config", k, v]);
            let err = check_repo(wt).unwrap_err();
            assert!(err.contains(&k.to_ascii_lowercase()), "{err}");
            git(wt, &["config", "--unset", k]);
        }
        assert!(check_repo(wt).is_ok());
        assert!(!pwned.exists(), "no filter ran");
    }
}

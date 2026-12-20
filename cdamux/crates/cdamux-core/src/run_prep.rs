//! Worktree and run context of `cdamux run` (ADR-031, slice 5a of #679). Same rules as
//! `lib/worktree.sh` (`orch_worktree_add`, `orch_worktree_bootstrap`, `orch_disk_guard`) and
//! `lib/loop.sh` (`orch_resolve_context`, `orch_render_prompt`, `orch_layout_find`), which
//! orch.sh keeps until the shims of epic #682.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What [`worktree_add`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeOutcome {
    Created,
    /// The path already held the expected branch (AFK retry).
    Reused,
}

pub(crate) fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// `<repo>/.orch/worktrees/<id>-<slug>`.
pub fn worktree_path(repo: &Path, id: &str, slug: &str) -> PathBuf {
    repo.join(".orch/worktrees").join(format!("{id}-{slug}"))
}

/// Create the worktree of `branch` at `worktree_path`, or reuse it. A path holding other work
/// (detached HEAD, uncommitted files) is never replaced: that is work.
pub fn worktree_add(repo: &Path, id: &str, slug: &str, branch: &str, base: &str) -> Result<WorktreeOutcome, String> {
    let path = worktree_path(repo, id, slug);
    let p = path.to_string_lossy().into_owned();
    std::fs::create_dir_all(path.parent().unwrap_or(repo)).map_err(|e| e.to_string())?;
    // Drop registrations of worktree dirs deleted by hand.
    let _ = git(repo, &["worktree", "prune"]);
    if path.exists() {
        if path.join(".git").exists() {
            let cur = git(&path, &["branch", "--show-current"]).unwrap_or_default();
            if cur == branch {
                return Ok(WorktreeOutcome::Reused);
            }
            let dirty = !git(&path, &["status", "--porcelain"]).unwrap_or_default().is_empty();
            if cur.is_empty() || dirty {
                return Err(format!("worktree has a detached HEAD or uncommitted changes; not replacing: {p}"));
            }
            git(repo, &["worktree", "remove", &p])?;
        } else {
            std::fs::remove_dir_all(&path).map_err(|e| e.to_string())?;
        }
    }
    let exists = git(repo, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok();
    // --no-track: a base of origin/<default> must not become the feature branch's upstream.
    let args: Vec<&str> =
        if exists { vec!["worktree", "add", &p, branch] } else { vec!["worktree", "add", "--no-track", "-b", branch, &p, base] };
    git(repo, &args).map(|_| WorktreeOutcome::Created)
}

/// Mark `wt` as orch-created so `cdamux worker clean` frees its build dirs (ADR-017). The marker
/// lives in the worktree's own git dir; the main checkout is never marked.
pub fn worktree_mark(wt: &Path) {
    if !wt.join(".git").is_file() {
        return;
    }
    if let Ok(d) = git(wt, &["rev-parse", "--absolute-git-dir"]) {
        let _ = std::fs::write(Path::new(&d).join("cdamux-managed"), "");
    }
}

/// Mark the worktree; copy `.env` only when `copy_env` (`ORCH_COPY_ENV=1`).
pub fn worktree_bootstrap(repo: &Path, wt: &Path, copy_env: bool) {
    worktree_mark(wt);
    let (src, dst) = (repo.join(".env"), wt.join(".env"));
    if copy_env && src.is_file() && !dst.exists() {
        let _ = std::fs::copy(src, dst);
    }
}

/// Refuse a new worktree below `min_gib` free (plus the checkout), `0` = off. Fails closed when
/// the free space is unknown (ADR-017). `avail_kib` is what `df -Pk` reports.
pub fn disk_check(avail_kib: Option<u64>, min_gib: u64, checkout_kib: u64, dir: &Path) -> Result<(), String> {
    if min_gib == 0 {
        return Ok(());
    }
    let dir = &canonical_dir(dir);
    let Some(avail) = avail_kib else {
        return Err(format!(
            "disk guard: cannot read free space on {} (df failed); refusing to create a worktree (ORCH_MIN_FREE_GIB=0 turns the guard off)",
            dir.display()
        ));
    };
    if avail >= min_gib * 1_048_576 + checkout_kib {
        return Ok(());
    }
    Err(format!(
        "low disk: {} GiB free on {} (< {min_gib} GiB, ORCH_MIN_FREE_GIB, + {} MiB for the checkout); free build caches with `cdamux worker clean --dry-run`",
        avail / 1_048_576,
        dir.display(),
        checkout_kib / 1024
    ))
}

/// `dir` with its nearest existing ancestor made canonical (macOS `/tmp` and `/var` are
/// symlinks): the path `df` is asked about and the refusal names. Nothing exists: unchanged.
pub fn canonical_dir(dir: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut d = dir;
    loop {
        if let Ok(real) = d.canonicalize() {
            return tail.iter().rev().fold(real, |p, n| p.join(n));
        }
        match (d.file_name(), d.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                d = parent;
            }
            _ => return dir.to_path_buf(),
        }
    }
}

/// Free KiB on the filesystem of `dir` (nearest existing ancestor), from `df -Pk`.
pub fn free_kib(dir: &Path) -> Option<u64> {
    let mut d = canonical_dir(dir);
    while !d.is_dir() {
        d = d.parent()?.to_path_buf();
    }
    let out = Command::new("df").arg("-Pk").arg(&d).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    crate::worktree_clean::parse_df_avail_kib(&String::from_utf8_lossy(&out.stdout))
}

/// KiB a checkout of `repo`'s HEAD writes (tracked blob sizes).
pub fn checkout_kib(repo: &Path) -> u64 {
    let ls = git(repo, &["ls-tree", "-r", "-l", "HEAD"]).unwrap_or_default();
    let bytes: u64 = ls.lines().filter_map(|l| l.split_whitespace().nth(3)?.parse::<u64>().ok()).sum();
    bytes / 1024 + 1
}

/// First `foam/<kind>/<prefix>*.md` of a root, root order first (ADR-025: no root `<kind>/`).
pub fn layout_find(kind: &str, prefix: &str, roots: &[&Path]) -> Option<PathBuf> {
    roots.iter().find_map(|root| {
        let mut hits: Vec<PathBuf> = std::fs::read_dir(root.join("foam").join(kind))
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_file() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(prefix) && n.ends_with(".md"))
            })
            .collect();
        hits.sort();
        hits.into_iter().next()
    })
}

/// PRD, epic and ADR list of the worker prompt (literal `none` when missing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunContext {
    pub prd_path: String,
    pub epic: String,
    pub constraints: String,
}

/// The parent named under `## Parent` or on a `Part of #N` line.
fn parent_of(body: &str) -> Option<String> {
    let mut in_parent = false;
    for line in body.replace('\r', "").lines() {
        if line.starts_with("##") {
            in_parent = line.strip_prefix("##").is_some_and(|r| r.starts_with(char::is_whitespace) && r.trim() == "Parent");
            continue;
        }
        if in_parent || line.starts_with("Part of ") {
            if let Some(i) = line.find('#') {
                let n: String = line[i + 1..].chars().take_while(char::is_ascii_digit).collect();
                if !n.is_empty() {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// PRD = `foam/prd/PRD-<issue>-*.md`, else the PRD of the parent in `body`.
pub fn resolve_context(root: &Path, issue: &str, body: &str) -> RunContext {
    let parent = parent_of(body);
    let prd = [Some(issue), parent.as_deref()]
        .into_iter()
        .flatten()
        .find_map(|n| layout_find("prd", &format!("PRD-{n}-"), &[root]));
    let prd_path = prd
        .map(|p| p.strip_prefix(root).unwrap_or(&p).to_string_lossy().into_owned())
        .unwrap_or_else(|| "none".into());
    let mut adrs: Vec<String> = std::fs::read_dir(root.join("foam/decisions"))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("ADR-") && n.ends_with(".md") && n != "ADR-template.md")
        .map(|n| n.trim_end_matches(".md").to_string())
        .collect();
    adrs.sort();
    RunContext {
        prd_path,
        epic: parent.unwrap_or_else(|| "none".into()),
        constraints: if adrs.is_empty() { "none".into() } else { adrs.join(", ") },
    }
}

/// Fill `{{KEY}}` placeholders; any left becomes `N/A`.
pub fn render_prompt(template: &str, vars: &[(&str, &str)]) -> String {
    let mut s = template.to_string();
    for (k, v) in vars {
        s = s.replace(&format!("{{{{{k}}}}}"), v);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 2..];
        match tail.find("}}") {
            Some(j) if j > 0 && tail[..j].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                out.push_str("N/A");
                rest = &tail[j + 2..];
            }
            _ => {
                out.push_str("{{");
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cdamux-run-prep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "").unwrap();
    }

    fn repo(name: &str) -> PathBuf {
        let d = tmp(name);
        for a in [&["init", "-q"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"]] {
            git(&d, a).unwrap();
        }
        std::fs::write(d.join("f"), "x").unwrap();
        git(&d, &["add", "f"]).unwrap();
        git(&d, &["commit", "-qm", "init"]).unwrap();
        git(&d, &["branch", "-M", "main"]).unwrap();
        d
    }

    #[test]
    fn context_resolves_prd_parent_and_adrs() {
        let r = tmp("ctx");
        touch(&r.join("foam/prd/PRD-90-epic.md"));
        touch(&r.join("foam/decisions/ADR-002-second.md"));
        touch(&r.join("foam/decisions/ADR-001-first.md"));
        touch(&r.join("foam/decisions/ADR-template.md"));
        let own = resolve_context(&r, "90", "");
        assert_eq!(own.prd_path, "foam/prd/PRD-90-epic.md");
        assert_eq!(own.constraints, "ADR-001-first, ADR-002-second");
        let child = resolve_context(&r, "97", "## Parent\n\n#90\n\n## Plan");
        assert_eq!((child.prd_path.as_str(), child.epic.as_str()), ("foam/prd/PRD-90-epic.md", "90"));
        assert_eq!(resolve_context(&r, "98", "Part of #90").epic, "90");
        // ADR-025: a root prd/ is ignored; no ADRs and no PRD give `none`.
        std::fs::remove_dir_all(r.join("foam/prd")).unwrap();
        touch(&r.join("prd/PRD-90-epic.md"));
        std::fs::remove_dir_all(r.join("foam/decisions")).unwrap();
        let none = resolve_context(&r, "90", "");
        assert_eq!((none.prd_path.as_str(), none.constraints.as_str(), none.epic.as_str()), ("none", "none", "none"));
    }

    #[test]
    fn plan_lookup_prefers_the_worktree_and_ignores_root_plans() {
        let (r, wt) = (tmp("plan"), tmp("plan-wt"));
        touch(&r.join("plans/PLAN-90-x.md"));
        assert_eq!(layout_find("plans", "PLAN-90-", &[&wt, &r]), None);
        touch(&r.join("foam/plans/PLAN-90-x.md"));
        assert_eq!(layout_find("plans", "PLAN-90-", &[&wt, &r]), Some(r.join("foam/plans/PLAN-90-x.md")));
        touch(&wt.join("foam/plans/PLAN-90-x.md"));
        assert_eq!(layout_find("plans", "PLAN-90-", &[&wt, &r]), Some(wt.join("foam/plans/PLAN-90-x.md")));
    }

    #[test]
    fn render_fills_known_keys_and_defaults_the_rest() {
        let out = render_prompt("a {{X}} b {{Y}} c {{not a key}}", &[("X", "1")]);
        assert_eq!(out, "a 1 b N/A c {{not a key}}");
    }

    #[test]
    fn worktree_reuse_keep_work_and_replace_clean() {
        let r = repo("wt");
        let wt = worktree_path(&r, "42", "auth-fix");
        assert_eq!(worktree_add(&r, "42", "auth-fix", "feat/42-auth-fix", "main"), Ok(WorktreeOutcome::Created));
        assert!(wt.join("f").is_file());
        assert_eq!(worktree_add(&r, "42", "auth-fix", "feat/42-auth-fix", "main"), Ok(WorktreeOutcome::Reused));
        // .env is copied only on request; the marker never shows in git status.
        std::fs::write(r.join(".env"), "S=1").unwrap();
        worktree_bootstrap(&r, &wt, false);
        assert!(!wt.join(".env").exists());
        worktree_bootstrap(&r, &wt, true);
        assert!(wt.join(".env").is_file());
        let gd = git(&wt, &["rev-parse", "--absolute-git-dir"]).unwrap();
        assert!(Path::new(&gd).join("cdamux-managed").is_file());
        worktree_mark(&r);
        assert!(!r.join(".git/cdamux-managed").exists());
        // Detached HEAD with uncommitted work: not replaced.
        git(&wt, &["checkout", "-q", "--detach"]).unwrap();
        std::fs::write(wt.join("precious"), "p").unwrap();
        assert!(worktree_add(&r, "42", "auth-fix", "feat/42-auth-fix", "main").is_err());
        assert!(wt.join("precious").is_file());
        // Other branch, clean tree: replaced.
        std::fs::remove_file(wt.join("precious")).unwrap();
        std::fs::remove_file(wt.join(".env")).unwrap();
        git(&wt, &["checkout", "-q", "-b", "other"]).unwrap();
        assert_eq!(worktree_add(&r, "42", "auth-fix", "feat/42-auth-fix", "main"), Ok(WorktreeOutcome::Created));
        assert_eq!(git(&wt, &["branch", "--show-current"]).unwrap(), "feat/42-auth-fix");
        // Dir deleted by hand but still registered.
        std::fs::remove_dir_all(&wt).unwrap();
        assert!(worktree_add(&r, "42", "auth-fix", "feat/42-auth-fix", "main").is_ok());
        assert!(wt.join("f").is_file());
    }

    #[test]
    fn disk_guard_fails_closed_and_counts_the_checkout() {
        let d = Path::new("/x");
        assert!(disk_check(None, 0, 0, d).is_ok());
        assert!(disk_check(Some(1), 999_999_999, 0, d).unwrap_err().contains("cdamux worker clean"));
        assert!(disk_check(None, 1, 0, d).unwrap_err().contains("cannot read free space"));
        // 1 GiB + 512 KiB free: enough alone, not with a 2 MiB checkout.
        assert!(disk_check(Some(1_049_088), 1, 0, d).is_ok());
        assert!(disk_check(Some(1_049_088), 1, 2048, d).unwrap_err().contains("MiB for the checkout"));
    }

    /// `df -Pk` of macOS (a volume name with spaces) and of Linux, floor of 40 GiB.
    #[test]
    fn disk_guard_refuses_below_the_floor_on_macos_and_linux_df_output() {
        let mac = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                   /dev/disk3s5 971350180 800000000 41943040 96% /System/Volumes/Data\n";
        let mac_spaced = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                          map auto home 0 0 0 100% /System/Volumes/Data/home\n";
        let linux = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n\
                     /dev/nvme0n1p2   488245288 460000000  10485760      98% /\n";
        let d = Path::new("/x");
        let avail = |df| crate::worktree_clean::parse_df_avail_kib(df);
        assert!(disk_check(avail(mac), 40, 0, d).is_ok(), "exactly 40 GiB free passes");
        assert!(disk_check(avail(mac), 40, 1, d).is_err(), "the checkout counts on top of the floor");
        for df in [mac_spaced, linux] {
            let err = disk_check(avail(df), 40, 0, d).unwrap_err();
            assert!(err.contains("low disk"), "{err}");
        }
        assert!(disk_check(avail("garbage"), 40, 0, d).unwrap_err().contains("cannot read free space"));
    }

    #[test]
    fn disk_guard_names_the_canonical_path() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().canonicalize().unwrap();
        std::os::unix::fs::symlink(&real, tmp.path().join("link")).unwrap();
        let want = real.join("wt/new");
        assert_eq!(canonical_dir(&tmp.path().join("link/wt/new")), want, "symlink and missing tail");
        assert_eq!(canonical_dir(Path::new("")), Path::new(""), "nothing exists: unchanged");
        let err = disk_check(Some(1), 40, 0, &tmp.path().join("link/wt/new")).unwrap_err();
        assert!(err.contains(&want.display().to_string()), "{err}");
        assert!(free_kib(&tmp.path().join("link/wt/new")).is_some(), "df runs on the existing ancestor");
    }
}

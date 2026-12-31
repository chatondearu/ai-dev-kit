//! #1091: a sandboxed worker commits on its own branch under bubblewrap, and can write no
//! other ref, nor another worktree's record. Skipped where user namespaces are blocked.

#![cfg(target_os = "linux")]

use cdamux_core::boundary::BoundaryPlan;
use cdamux_core::hermetic::Command;
use cdamux_core::worker_git::read_git_record;
use cdamux_core::worker_sandbox::{sandbox_spec, SandboxRun};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git").current_dir(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn a_worker_commits_on_its_branch_and_writes_no_other_ref() {
    if let Some(why) = cdamux_core::sandbox_bwrap::probe() {
        eprintln!("skip: {why}");
        return;
    }
    // Outside /tmp: the sandbox mounts its own tmpfs there.
    let t = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let root = t.path().canonicalize().unwrap();
    let (repo, wt, sib, dir) = (root.join("repo"), root.join("wt"), root.join("sib"), root.join("sb"));
    std::fs::create_dir_all(&repo).unwrap();
    for d in ["home", "tmp", "guard", "run"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let (own, other) = (cdamux_core::worker_branch("r", "own"), cdamux_core::worker_branch("r", "sib"));
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&repo, &["worktree", "add", "-q", "-b", &own, wt.to_str().unwrap()]);
    git(&repo, &["worktree", "add", "-q", "-b", &other, sib.to_str().unwrap()]);
    // A sibling whose ref is only in packed-refs at launch.
    git(&repo, &["pack-refs", "--all", "--prune"]);

    let rec = read_git_record(&wt).unwrap();
    let (mut git_write, mut git_read_only) = (Vec::new(), Vec::new());
    for (p, mode) in cdamux_core::codex_git_entries(&rec) {
        if mode == "write" { &mut git_write } else { &mut git_read_only }.push(PathBuf::from(p));
    }
    cdamux_core::bwrap_git_sets(&rec.common, &rec.branch, &mut git_write);
    let run = SandboxRun {
        client: "claude".into(),
        worktree: wt.clone(),
        web: false,
        domains: Vec::new(),
        env: Vec::new(),
        key_file: None,
        key_env: None,
        read_only: vec![wt.join(".git")],
        git_write,
        git_read_only,
        cda_hook: "/bin/false".into(),
        cdamux: "/bin/false".into(),
        readable: vec![rec.common.clone()],
        writable: Vec::new(),
    };
    let plan = BoundaryPlan::new("claude", Vec::new(), false, dir.join("run/b.sock"), sandbox_spec(&run, &dir, 0, None));
    let path = std::env::var_os("PATH").unwrap();
    let sandboxed = |script: &str| {
        // The boundary's mounts, without the loopback forwarder behind `--`.
        let mut args = plan.bwrap(Path::new("/bin/false"), OsStr::new(""), &[]);
        args.truncate(args.iter().position(|a| a == "--").unwrap());
        args.extend(["--", "sh", "-c", script].map(String::from));
        let mut c = Command::new("bwrap");
        c.args(args).env("PATH", &path).env("GIT_CONFIG_GLOBAL", "/dev/null");
        c
    };
    let commit = "git -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -q --allow-empty -m w";
    // One long-lived sandbox: it commits, the host packs the refs and moves the sibling, then
    // it commits again and tries the other refs.
    let refs = rec.common.join("refs/heads");
    let writes: String = [refs.join(&other), refs.join("main"), refs.join("worker/planted")]
        .iter()
        .map(|p| format!(" && ! (mkdir -p '{}' && echo x > '{}') 2>/dev/null", p.parent().unwrap().display(), p.display()))
        .collect();
    // The sibling's record: not writable, so neither is it pruned by a sandboxed git, for which
    // the sibling (not bound) looks deleted.
    let records = rec.common.join("worktrees");
    let touches = format!(
        " && ! test -e '{sib}' && git worktree prune --dry-run -v 2>&1 | grep -q sib && ! (echo x > '{r}/sib/gitdir') 2>/dev/null \
         && ! (echo x > '{r}/sib/locked') 2>/dev/null && ! (mkdir '{r}/planted') 2>/dev/null && ! (rm -rf '{r}/sib') 2>/dev/null \
         && {{ git worktree prune >/dev/null 2>&1; test -f '{r}/sib/gitdir'; }}",
        sib = sib.display(),
        r = records.display(),
    );
    let script = format!(
        "{commit} && touch ready && i=0; while [ ! -e go ] && [ $i -lt 200 ]; do sleep 0.05; i=$((i+1)); done; {commit}{writes}{touches}"
    );
    let running = sandboxed(&script).stderr(std::process::Stdio::piped()).spawn().unwrap();
    for _ in 0..200 {
        if wt.join("ready").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    git(&sib, &["commit", "-q", "--allow-empty", "-m", "moved"]);
    git(&repo, &["pack-refs", "--all", "--prune"]);
    let read = |b: &str| Command::new("git").current_dir(&repo).args(["rev-parse", b]).output().unwrap().stdout;
    let before = (read(&other), read("main"));
    std::fs::write(wt.join("go"), "").unwrap();
    let out = running.wait_with_output().unwrap();
    assert!(out.status.success(), "commit after the host gc: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!((read(&other), read("main")), before);
    assert!(!refs.join("worker/planted").exists());
    let sib_record = std::fs::read_to_string(records.join("sib/gitdir")).unwrap();
    assert!(sib_record.trim_end().ends_with("sib/.git"), "{sib_record}");
    assert!(!records.join("planted").exists() && !records.join("sib/locked").exists());
}

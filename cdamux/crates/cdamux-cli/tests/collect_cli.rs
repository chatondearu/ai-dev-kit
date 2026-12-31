//! `cdamux worker clean` end to end on a fake home: temp folders, a finished worker's
//! worktree, the dry-run week, the off switch and the host-only rule. A fake `tmux` lists
//! one unrelated session.

use cdamux_core::hermetic::{write_exe, Command};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

struct Lab {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Lab {
    /// A `done` worker whose session ended: a published worktree with a build dir, and a temp
    /// folder.
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let lab = Lab { _tmp: tmp, root };
        let (main, origin, wt) = (lab.root.join("main"), lab.root.join("origin"), lab.worktree());
        fs::create_dir_all(&main).unwrap();
        git(&lab.root, &["init", "-q", "--bare", origin.to_str().unwrap()]);
        git(&main, &["init", "-q", "-b", "main"]);
        fs::write(main.join(".gitignore"), "target/\n").unwrap();
        git(&main, &["add", ".gitignore"]);
        git(&main, &["commit", "-q", "-m", "init"]);
        git(&main, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&main, &["push", "-q", "origin", "main"]);
        git(&main, &["worktree", "add", "-q", "-b", "worker/r-1/w", wt.to_str().unwrap()]);
        for (path, content) in [
            (wt.join("target/big"), "x".repeat(4096)),
            (lab.temp().join("scratch"), "x".into()),
            (lab.home().join("sandbox/c-w/spec.json"), serde_json::json!({ "worktree": wt }).to_string()),
            (
                lab.home().join("agents/a-w1.json"),
                serde_json::json!({ "id": "a-w1", "role": "worker", "run": "r-1", "name": "w",
                    "cwd": wt, "host": "", "status": "done" })
                .to_string(),
            ),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        fs::create_dir_all(lab.root.join("bin")).unwrap();
        write_exe(&lab.root.join("bin/tmux"), "#!/bin/sh\nprintf 'other\\t/\\n'\n");
        lab
    }

    fn home(&self) -> PathBuf {
        self.root.join("cdh")
    }

    fn worktree(&self) -> PathBuf {
        self.home().join("worktrees/r-1/w")
    }

    fn temp(&self) -> PathBuf {
        self.home().join("sandbox/c-w/tmp")
    }

    fn config(&self, worktrees: &str) {
        let dir = self.root.join("config/cdamux");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), format!("schema_version = 1\n[worktrees]\n{worktrees}\n")).unwrap();
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let path = format!("{}:{}", self.root.join("bin").display(), std::env::var("PATH").unwrap());
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cdamux"));
        cmd.args(args)
            .env("CDAMUX_HOME", self.home())
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("HOME", &self.root)
            .env("PATH", path);
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn clean(&self) -> String {
        let out = self.run(&["worker", "clean"], &[]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn end_the_first_week(&self) {
        fs::create_dir_all(self.home().join("logs")).unwrap();
        fs::write(self.home().join("logs/collect-first-pass"), "1").unwrap();
    }

    fn intact(&self) -> bool {
        self.worktree().join("target/big").is_file() && self.temp().join("scratch").is_file()
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn the_first_week_only_lists_with_sizes_then_it_removes() {
    let lab = Lab::new();
    let first = lab.clean();
    assert!(first.contains("first-week dry run, nothing is removed for 7 more day(s)"), "{first}");
    let worktree = format!("MiB\t{}\t(finished worker, clean and published: whole worktree, branch kept)", lab.worktree().display());
    let temp = format!("MiB\t{}\t(temp folder of an ended session)", lab.temp().display());
    assert!(first.contains("would free ") && first.contains(&worktree) && first.contains(&temp), "{first}");
    assert!(first.contains("in 1 worktree(s) and 1 temp folder(s) (dry-run)"), "{first}");
    assert!(lab.intact());

    lab.end_the_first_week();
    let real = lab.clean();
    assert!(real.contains("freed ") && !real.contains("dry"), "{real}");
    assert!(!lab.worktree().exists() && lab.temp().is_dir() && !lab.temp().join("scratch").exists(), "{real}");
}

#[test]
fn one_setting_turns_it_off_or_keeps_it_listing() {
    let lab = Lab::new();
    lab.end_the_first_week();
    lab.config("collect = \"off\"");
    assert_eq!(lab.clean(), "worker clean: off ([worktrees].collect); nothing removed\n");
    assert!(lab.intact());
    lab.config("collect = \"dry-run\"");
    assert!(lab.clean().contains("(dry-run)") && lab.intact());
}

#[test]
fn nothing_is_removed_from_a_sandbox_or_by_a_worker() {
    let lab = Lab::new();
    lab.end_the_first_week();
    for env in [
        ("CDAMUX_BROKER", "/run/b.sock"),
        ("CDAMUX_AGENT_ID", "a-w1"),
        // A `cdamux run` agent carries only its marker; an unknown id is no orchestrator.
        ("CDAMUX_AGENT_RUN", "1"),
        ("CDAMUX_AGENT_ID", "a-unknown"),
    ] {
        let out = lab.run(&["worker", "clean"], &[env]);
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("runs on the host only"), "{env:?}");
        assert!(lab.intact(), "{env:?}");
    }
    // The orchestrator's spawn starts the background pass: it collects.
    fs::write(lab.home().join("agents/a-orch.json"), r#"{"id":"a-orch","role":"orchestrator"}"#).unwrap();
    let out = lab.run(&["worker", "clean"], &[("CDAMUX_AGENT_ID", "a-orch")]);
    assert!(out.status.success() && !lab.intact(), "{}", String::from_utf8_lossy(&out.stderr));
}

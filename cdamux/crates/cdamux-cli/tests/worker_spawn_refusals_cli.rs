//! `worker spawn` refusals through the binary (factory slice 1.11): each one comes before a
//! worktree exists and says what to type. Nothing here reaches a tmux server.

use cdamux_core::hermetic::Command;
use std::path::Path;
use std::process::Output;

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_refused_spawn_creates_nothing_and_says_what_to_type() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "feature"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    let config = root.join("config/cdamux/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let base = "schema_version = 1\n[worktrees]\nmin_free_gib = 0\n[agents.claude]\ncommand = \"claude\"\n[agents.codex]\ncommand = \"codex\"\n";
    std::fs::write(&config, base).unwrap();
    let home = root.join("state");
    let run = |args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(args)
            .current_dir(&repo)
            .env("HOME", root.join("user"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("CDAMUX_HOME", &home)
            .env("TMUX_TMPDIR", &root)
            .env_remove("TMUX")
            .env("CDAMUX_AGENT_ID", "a-orch9")
            .output()
            .expect("cdamux")
    };
    let orch = r#"{"id":"a-orch9","client":"claude","host":"c-orch","role":"orchestrator"}"#;
    assert!(run(&["state", "set", "agents", "a-orch9", orch]).status.success());
    let refused = |args: &[&str]| -> String {
        let out = run(&[&["worker", "spawn", "w"], args].concat());
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {err}");
        assert_eq!(git(&repo, &["branch", "--format=%(refname:short)"]), "feature\n", "{args:?}");
        assert!(!home.join("worktrees").exists() && !home.join("prompts").exists(), "{args:?}");
        err
    };

    // A host without a working sandbox refuses the default guard before it reads the spec, so
    // the cases below name `text` wherever the guard is not what they test.
    // No spec, or a blank one.
    assert!(refused(&["--guard=text"]).contains("--prompt-file <spec.md>"));
    let spec = root.join("my spec.md");
    let spec_arg = spec.display().to_string();
    std::fs::write(&spec, "\n").unwrap();
    assert!(refused(&["--guard=text", "--prompt-file", &spec_arg]).contains("empty"));
    std::fs::write(&spec, "x").unwrap();

    // No space: the largest folders, why each stays, and one command.
    std::fs::write(&config, base.replace("min_free_gib = 0", "min_free_gib = 1000000000")).unwrap();
    let big = home.join("sandbox/c-old/tmp");
    std::fs::create_dir_all(&big).unwrap();
    std::fs::write(big.join("f"), vec![1u8; 4096]).unwrap();
    let out = run(&["worker", "spawn", "w", "--guard=text", "--prompt-file", &spec_arg]);
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("low disk:") && err.contains("Largest folders:"), "{err}");
    let listed = format!("{}  (", home.join("sandbox/c-old").display());
    assert!(err.contains(&listed) && err.contains("Free space with:\n  cdamux worker clean\n("), "{err}");
    assert!(err.contains("first week") && !home.join("logs/collect-first-pass").exists(), "{err}");
    assert!(!home.join("worktrees").exists());
    std::fs::write(&config, base).unwrap();

    // `[worker] guard` sets the default of `--guard`; `--from-wip` shows which one applied.
    let wip = ["--from-wip", "--prompt-file", &spec_arg];
    assert!(refused(&wip).contains("--from-wip needs --guard=text"), "unset: sandbox");
    std::fs::write(&config, format!("{base}[worker]\nguard = \"text\"\n")).unwrap();
    let err = refused(&wip);
    assert!(err.contains("no uncommitted change"), "configured: text: {err}");
    assert!(refused(&[&wip[..], &["--guard=sandbox"]].concat()).contains("needs --guard=text"), "the flag wins");

    // `--here` on a dirty tree: the paths, then the lines to type.
    std::fs::write(repo.join("left over"), "x").unwrap();
    let err = refused(&["--here", "--prompt-file", &spec_arg, "--guard", "text"]);
    assert!(err.contains("uncommitted: \"left over\""), "{err}");
    let typed = format!("cdamux worker spawn w --prompt-file '{spec_arg}'");
    assert!(err.contains(&format!("without the uncommitted changes: {typed} --guard text\n")), "{err}");
    let hand_over = format!("(--guard=text needs the maintainer's word; they must apply on origin's default branch): {typed} --from-wip --guard=text\n");
    assert!(err.contains(&hand_over), "{err}");
    // Claude only: another client is not offered it. It only runs sandboxed, so this case
    // needs a host where the sandbox works.
    let err = refused(&["--agent", "codex", "--here", "--prompt-file", &spec_arg]);
    if !err.contains("worker spawn: --guard=sandbox") {
        assert!(err.contains("without the uncommitted changes") && !err.contains("--from-wip"), "{err}");
    }
}

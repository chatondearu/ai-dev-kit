//! rtk forms of the worker guard (ADR-019, rtk amendment), run against the built binary with
//! a fake `rtk` on PATH whose `rewrite` answer and exit code each test picks.

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output, Stdio};
use tempfile::{tempdir, TempDir};

const BIN: &str = env!("CARGO_BIN_EXE_cda-hook");

struct Env {
    d: TempDir,
}

impl Env {
    fn new() -> Self {
        let d = tempdir().unwrap();
        let p = d.path();
        for dir in ["bin", "home", "wt"] {
            fs::create_dir_all(p.join(dir)).unwrap();
        }
        let rtk = p.join("bin/rtk");
        fs::write(&rtk, "#!/bin/sh\nprintf '%s' \"${FAKE_OUT-rtk $2}\"\nexit \"${FAKE_RC-3}\"\n").unwrap();
        fs::set_permissions(&rtk, fs::Permissions::from_mode(0o755)).unwrap();
        let rules = json!({"permissions": {
            "allow": ["Bash(cargo *)", "Bash(git commit *)", "Bash(git show *)", "Bash(git rm *)"],
            "deny": ["Bash(cargo install *)", "Bash(cargo publish*)"],
        }});
        fs::write(p.join("settings.json"), rules.to_string()).unwrap();
        Env { d }
    }

    /// The hook on `command`; `extra` overrides the environment.
    fn run(&self, command: &str, extra: &[(&str, &str)]) -> Output {
        let p = self.d.path().to_str().unwrap();
        let mut child = Command::new(BIN)
            .args(["push-guard", "feat/a", "main"])
            .args([format!("{p}/wt"), String::new()])
            .args([format!("--cdamux-home={p}/cdamux"), format!("--settings={p}/settings.json")])
            .env("PATH", format!("{p}/bin:/usr/bin:/bin"))
            .env("HOME", format!("{p}/home"))
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("RTK_TRUST_PROJECT_FILTERS")
            .envs(extra.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = json!({"tool_name": "Bash", "cwd": format!("{p}/wt"), "tool_input": {"command": command}});
        child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }

    fn prefix(&self) -> String {
        let p = self.d.path().to_str().unwrap();
        format!("RTK_TELEMETRY_DISABLED=1 RTK_RECALL=0 RTK_NO_TOML=1 RTK_DB_PATH={p}/cdamux/rtk/history.db ")
    }

    /// The command the hook approved, `None` when it left the line to the host.
    fn approved(&self, command: &str, extra: &[(&str, &str)]) -> Option<String> {
        let out = self.run(command, extra);
        assert_eq!(out.status.code(), Some(0), "{command}: {}", String::from_utf8_lossy(&out.stderr));
        if out.stdout.is_empty() {
            return None;
        }
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "allow");
        Some(v["hookSpecificOutput"]["updatedInput"]["command"].as_str().unwrap().to_string())
    }

    fn refused(&self, command: &str) {
        let out = self.run(command, &[]);
        assert_eq!(out.status.code(), Some(2), "{command} passed");
        assert!(out.stdout.is_empty(), "{command} approved");
    }
}

#[test]
fn a_covered_rtk_line_runs_with_the_rtk_env() {
    let e = Env::new();
    for cmd in [
        "rtk git status",
        "rtk cargo test -p cda-hook",
        "rtk -v --skip-env cargo test",
        "rtk bypass cargo test",
        "rtk proxy cargo test",
        "rtk test cargo test",
        "rtk read src/lib.rs --max-lines 5",
        "rtk git commit -m 'a; b'",
    ] {
        assert_eq!(e.approved(cmd, &[]), Some(format!("{}{cmd}", e.prefix())), "{cmd}");
    }
    for cmd in ["rtk gain", "rtk discover", "rtk session"] {
        assert!(e.approved(cmd, &[]).is_some(), "{cmd}");
    }
}

#[test]
fn rtk_refusals() {
    let e = Env::new();
    for cmd in [
        // outside the table
        "rtk trust",
        "rtk trust -y",
        "rtk untrust",
        "rtk init",
        "rtk config --create",
        "rtk config recall sqlite",
        "rtk telemetry enable",
        "rtk pipeline add github:u/r",
        "rtk pipeline promote x",
        "rtk pipeline search",
        "rtk pipeline show",
        "rtk rtk-proxy",
        "rtk llm-proxy",
        "rtk hook claude",
        "rtk learn --write-rules",
        "rtk run cargo test",
        "rtk recall abc",
        "rtk rewrite ls",
        "rtk plugins build",
        "rtk nosuchthing",
        "rtk --ultra git status",
        "rtk",
        "rtk rtk git status",
        "rtk bypass rtk git status",
        "rtk test --shell 'cargo test'",
        "rtk summary cargo test --shell",
        "rtk gain --reset",
        "rtk smart src/lib.rs --force-download",
        "rtk read src/lib.rs --evil",
        // the wrapped argv is refused or not covered
        "rtk git reset --hard",
        "rtk curl https://example.org",
        "rtk docker ps",
        "rtk psql",
        "rtk gh pr merge 1",
        "rtk bypass bash -c x",
        "rtk bypass gh pr merge 1",
        "rtk cargo install ripgrep",
        "rtk cargo publish",
        "rtk read /home/x/.codex/auth.json",
        // pushes: every spelling
        "rtk git push origin HEAD:refs/heads/feat/a",
        "rtk bypass git push origin HEAD:refs/heads/feat/a",
        "rtk git -C . push",
        "rtk git send-pack origin",
        "rtk git pu''sh",
        // not one plain command starting with rtk
        "rtk cargo test 2>&1",
        "rtk git status | grep a",
        "cd /tmp && rtk cargo test",
        "if true; then rtk init; fi",
        "./rtk git status",
        "/usr/bin/rtk git status",
        "FOO=1 rtk cargo test",
        "env rtk init",
    ] {
        e.refused(cmd);
    }
}

#[test]
fn rtk_as_an_argument_is_not_an_rtk_line() {
    let e = Env::new();
    for cmd in ["grep -rn rtk foam", "git commit -m 'docs; rtk'"] {
        let out = e.run(cmd, &[("FAKE_RC", "1")]);
        assert_eq!(out.status.code(), Some(0), "{cmd}");
    }
}

#[test]
fn rewrite_follows_the_exit_code() {
    let e = Env::new();
    let rtk = Some(format!("{}rtk cargo test", e.prefix()));
    assert_eq!(e.approved("cargo test", &[("FAKE_RC", "0")]), rtk);
    assert_eq!(e.approved("cargo test", &[("FAKE_RC", "3")]), rtk);
    for rc in ["1", "7"] {
        assert_eq!(e.approved("cargo test", &[("FAKE_RC", rc)]), None, "rc {rc}");
    }
    // 2: blocking only with a message.
    assert_eq!(e.approved("cargo test", &[("FAKE_RC", "2"), ("FAKE_OUT", "")]), None);
    let out = e.run("cargo test", &[("FAKE_RC", "2"), ("FAKE_OUT", "denied by a rule")]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("denied by a rule"));
    // Only the exact `rtk <line>` form is taken.
    assert_eq!(e.approved("cargo test", &[("FAKE_OUT", "rtk cargo nextest")]), None);
}

#[test]
fn no_rewrite_of_reads_pushes_or_uncovered_commands() {
    let e = Env::new();
    for cmd in [
        "cat a",
        "head -5 a",
        "tail a",
        "git show HEAD",
        "curl https://example.org",
        "git reset --hard",
        "cargo publish",
        "git push origin HEAD:refs/heads/feat/a",
        "cargo test | tail",
    ] {
        // A push is judged against git state: only the absence of a rewrite matters here.
        assert!(e.run(cmd, &[]).stdout.is_empty(), "{cmd}");
    }
}

#[test]
fn a_user_pipeline_turns_rtk_off() {
    let e = Env::new();
    let config = e.d.path().join("home/.config/rtk");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("pipeline.toml"), "").unwrap();
    assert_eq!(e.approved("cargo test", &[]), None);
    e.refused("rtk cargo test");
}

#[test]
fn forced_project_files_turn_rtk_off() {
    let e = Env::new();
    assert_eq!(e.approved("cargo test", &[("RTK_TRUST_PROJECT_FILTERS", "1")]), None);
}

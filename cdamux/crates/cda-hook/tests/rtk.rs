//! rtk forms of the worker guard (ADR-019, rtk amendment), run against the built binary with
//! a fake `rtk` on PATH whose `rewrite` answer and exit code each test picks.

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Output, Stdio};
use std::sync::Mutex;
use tempfile::{tempdir, TempDir};

#[path = "../../cdamux-core/src/hermetic.rs"]
mod hermetic;
use hermetic::Command;

const BIN: &str = env!("CARGO_BIN_EXE_cda-hook");

/// Held while a fake `rtk` is written and while a child is forked. A fork made between the
/// write and its close keeps the file open for writing until its exec, and the hook's own
/// exec of that script then fails with ETXTBSY: the rewrite comes back `None`.
static FORK: Mutex<()> = Mutex::new(());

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
        let fake = "#!/bin/sh\n[ -n \"$FAKE_SLEEP\" ] && exec sleep \"$FAKE_SLEEP\"\n\
                    printf '%s' \"${FAKE_OUT-rtk $2}\"\nexit \"${FAKE_RC-3}\"\n";
        {
            let _fork = FORK.lock().unwrap_or_else(|e| e.into_inner());
            fs::write(&rtk, fake).unwrap();
            fs::set_permissions(&rtk, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let rules = json!({"permissions": {
            "allow": ["Bash(cargo *)", "Bash(git commit *)", "Bash(git show *)", "Bash(git rm *)", "Bash(uv run pytest*)"],
            "deny": ["Bash(cargo install *)", "Bash(cargo publish*)"],
        }});
        fs::write(p.join("settings.json"), rules.to_string()).unwrap();
        Env { d }
    }

    /// The hook on `command`; `extra` overrides the environment.
    fn run(&self, command: &str, extra: &[(&str, &str)]) -> Output {
        let p = self.d.path().to_str().unwrap();
        let fork = FORK.lock().unwrap_or_else(|e| e.into_inner());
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
        drop(fork);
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
        "rtk gain -y",
        "rtk gain --yes",
        "rtk bypass",
        "rtk bypass -v cargo test",
        "rtk test --shell=sh cargo test",
        "rtk read",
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
    let forced = [("RTK_TRUST_PROJECT_FILTERS", "1")];
    assert_eq!(e.approved("cargo test", &forced), None);
    assert_eq!(e.run("rtk cargo test", &forced).status.code(), Some(2));
}

#[test]
fn every_pipeline_location_turns_rtk_off() {
    for dir in ["home/.config/rtk/pipelines", "home/Library/Application Support/rtk/pipelines"] {
        let e = Env::new();
        fs::create_dir_all(e.d.path().join(dir)).unwrap();
        e.refused("rtk cargo test");
    }
    let e = Env::new();
    let xdg = e.d.path().join("xdg");
    fs::create_dir_all(xdg.join("rtk")).unwrap();
    fs::write(xdg.join("rtk/pipeline.toml"), "").unwrap();
    let out = e.run("rtk cargo test", &[("XDG_CONFIG_HOME", xdg.to_str().unwrap())]);
    assert_eq!(out.status.code(), Some(2));
}

/// Flags that run a program, for both search tools: `rtk grep` may run either engine.
#[test]
fn search_flags_that_run_a_program_are_refused() {
    let e = Env::new();
    for tool in ["grep", "rg"] {
        for flag in ["--pre", "--pre-glob", "--hostname-bin"] {
            for arg in [format!("{flag} ./p.sh"), format!("{flag}=./p.sh")] {
                let cmd = format!("rtk {tool} x . {arg}");
                let out = e.run(&cmd, &[]);
                assert_eq!(out.status.code(), Some(2), "{cmd} passed");
                assert!(String::from_utf8_lossy(&out.stderr).contains("run a program"), "{cmd}");
            }
        }
    }
}

#[test]
fn no_rewrite_outside_the_table_or_past_the_timeout() {
    let e = Env::new();
    // Allowlisted, but `rtk uv …` is refused: never approved through a rewrite.
    assert_eq!(e.approved("uv run pytest -q", &[]), None);
    let start = std::time::Instant::now();
    assert_eq!(e.approved("cargo test", &[("FAKE_SLEEP", "30")]), None);
    assert!(start.elapsed().as_secs() < 15);
}

#[test]
fn rtk_fails_closed_without_usable_settings() {
    let e = Env::new();
    let settings = e.d.path().join("settings.json");
    for doc in ["not json", r#"{"permissions":{"allow":"Bash(cargo *)"}}"#, r#"{"permissions":{"allow":["Bash(cargo *)"],"deny":{}}}"#] {
        fs::write(&settings, doc).unwrap();
        e.refused("rtk cargo test");
        assert_eq!(e.approved("cargo test", &[]), None, "{doc}");
    }
    fs::remove_file(&settings).unwrap();
    e.refused("rtk cargo test");
}

#[test]
fn rtk_needs_both_guard_arguments() {
    let e = Env::new();
    let p = e.d.path().to_str().unwrap();
    for arg in [format!("--cdamux-home={p}/cdamux"), format!("--settings={p}/settings.json")] {
        let fork = FORK.lock().unwrap_or_else(|e| e.into_inner());
        let mut child = Command::new(BIN)
            .args(["push-guard", "feat/a", "main", &format!("{p}/wt"), "", &arg])
            .env("HOME", format!("{p}/home"))
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(fork);
        let input = json!({"tool_name": "Bash", "cwd": format!("{p}/wt"), "tool_input": {"command": "rtk cargo test"}});
        child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(2), "only {arg}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("not set up"), "only {arg}");
    }
}

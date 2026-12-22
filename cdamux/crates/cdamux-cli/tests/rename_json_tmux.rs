//! `cdamux rename <old> <new> --json` on a throwaway tmux server (cdamux/AGENTS.md
//! § Testing against tmux): one JSON line, the restore record and the agent `host`
//! follow; refusals exit 1 with one stderr line that names no path.

use cdamux_core::hermetic::{write_exe, Command};
use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "../../cdamux-core/tests/common/tmux_lab.rs"]
mod tmux_lab;

fn which(cmd: &str) -> Option<String> {
    std::env::var("PATH")
        .ok()?
        .split(':')
        .map(|d| Path::new(d).join(cmd))
        .find(|p| p.is_file())
        .map(|p| p.display().to_string())
}

struct Sandbox {
    tmp: tempfile::TempDir,
    path: String,
    project: PathBuf,
}

/// Temp dir with a `bin/tmux` wrapper (`body` after the shebang), a config whose only
/// project root is `<tmp>/root`, and a project `<tmp>/root/proj`.
fn sandbox(body: &str) -> Sandbox {
    let tmp = tmux_lab::short_tempdir();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    write_exe(&bin.join("tmux"), &format!("#!/bin/sh\n{body}\n"));
    let project = tmp.path().join("root/proj");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(tmp.path().join("home")).unwrap();
    std::fs::write(
        tmp.path().join("config.toml"),
        format!(
            "schema_version = 1\n[[projects.roots]]\npath = \"{}\"\nlabel = \"t\"\n[agents.cursor]\ncommand = \"true\"\n",
            tmp.path().join("root").display()
        ),
    )
    .unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    Sandbox { tmp, path, project }
}

impl Sandbox {
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(args)
            .env("PATH", &self.path)
            .env("TMUX_TMPDIR", self.tmp.path())
            .env("SHELL", "/bin/sh")
            .env("HOME", self.tmp.path())
            .env("XDG_CONFIG_HOME", self.tmp.path().join("config"))
            .env("CDAMUX_CONFIG", self.tmp.path().join("config.toml"))
            .env("CDAMUX_HOME", self.tmp.path().join("home"))
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("cdamux")
    }
}

fn assert_refused(sb: &Sandbox, args: &[&str], want: &str) {
    let out = sb.run(args);
    assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
    assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), format!("{want}\n"), "{args:?}");
}

#[test]
fn rename_tests_pass_inside_an_orch_session() {
    cdamux_core::hermetic::passes_inside_an_orch_session("rename_tests_pass_inside_an_orch_session");
}

#[test]
fn invalid_names_are_refused_before_tmux() {
    let sb = sandbox("touch \"$(dirname \"$0\")/called\"; exit 1");
    let refusal = "rename: invalid session name (no dot, colon, slash or control character)";
    assert_refused(&sb, &["rename", "a", " ", "--json"], "rename: empty session name");
    assert_refused(&sb, &["rename", "a", "b.c", "--json"], refusal);
    assert_refused(&sb, &["rename", "a", "b:c", "--json"], refusal);
    assert_refused(&sb, &["rename", "a", "/tmp/x", "--json"], refusal);
    assert!(!sb.tmp.path().join("bin/called").exists(), "tmux was called");
}

#[test]
fn tmux_stderr_never_reaches_the_caller() {
    // Both sessions "exist" until rename-session, which fails loudly.
    let sb = sandbox("[ \"$1\" = has-session ] && case \"$3\" in =old) exit 0;; *) exit 1;; esac; echo /x/y >&2; exit 1");
    assert_refused(&sb, &["rename", "old", "new", "--json"], "rename: tmux rename-session failed");
}

#[test]
fn renames_as_one_json_line_and_refuses_missing_or_taken() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let sb = sandbox("exit 1");
    let server = tmux_lab::TmuxLab::new(&real_tmux, "rename-json", sb.tmp.path());
    std::fs::create_dir_all(sb.tmp.path().join("config")).unwrap();
    write_exe(&sb.tmp.path().join("bin/tmux"), &server.script("/dev/null"));
    let tmux = |args: &[&str]| -> String {
        let out = Command::new("tmux")
            .args(args)
            .env("PATH", &sb.path)
            .env("TMUX_TMPDIR", sb.tmp.path())
            .env("SHELL", "/bin/sh")
            .env("HOME", sb.tmp.path())
            .env("XDG_CONFIG_HOME", sb.tmp.path().join("config"))
            .env_remove("TMUX")
            .output()
            .expect("tmux");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // A keeper session so the server (and its socket) exist before any kill-server.
    tmux(&["new-session", "-d", "-s", "keep", "--", "/bin/sh"]);
    let socket = PathBuf::from(tmux(&["display", "-p", "#{socket_path}"]).trim());
    let root = sb.tmp.path().canonicalize().unwrap();
    assert!(socket.canonicalize().unwrap().starts_with(&root), "not a throwaway server: {}", socket.display());

    let result = std::panic::catch_unwind(|| {
        let project = sb.project.display().to_string();
        let out = sb.run(&["spawn", "--json", "--path", &project, "--agent", "cursor"]);
        assert!(out.status.success(), "{out:?}");
        let spawned: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let old = spawned["session"].as_str().unwrap().to_string();

        assert_refused(&sb, &["rename", "nope", "x", "--json"], "rename: no session named 'nope'");
        assert_refused(&sb, &["rename", &old, "keep", "--json"], "rename: session name 'keep' is taken");

        let out = sb.run(&["rename", &old, "renamed", "--json"]);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(stdout.lines().count(), 1, "{stdout}");
        let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "v": 1, "old": old, "new": "renamed", "id": spawned["id"], "outcome": "renamed" })
        );
        assert_eq!(tmux(&["display", "-p", "-t", "=renamed:", "#{session_name}"]).trim(), "renamed");
        let sessions = sb.tmp.path().join("home/sessions");
        assert!(sessions.join("renamed.json").is_file(), "record not moved");
        assert!(!sessions.join(format!("{old}.json")).exists(), "old record left");
        if let Some(id) = v["id"].as_str() {
            let agent = sb.run(&["state", "get", "agents", id]);
            let agent: serde_json::Value = serde_json::from_slice(&agent.stdout).unwrap();
            assert_eq!(agent["host"], "renamed", "{agent}");
        }
    });
    tmux(&["kill-server"]);
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

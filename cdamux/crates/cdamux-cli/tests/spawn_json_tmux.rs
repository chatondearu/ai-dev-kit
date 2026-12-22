//! `cdamux spawn --json` (remote callers) on a throwaway tmux server (cdamux/AGENTS.md
//! § Testing against tmux): one JSON line for an agent and for `shell`; refusals exit 1
//! with a reason that names no path, without picking, prompting or calling tmux.

use cdamux_core::hermetic::Command;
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
    let wrapper = bin.join("tmux");
    std::fs::write(&wrapper, format!("#!/bin/sh\n{body}\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let project = tmp.path().join("root/proj");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(tmp.path().join("outside")).unwrap();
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

#[test]
fn refusals_exit_1_without_tmux_picker_or_paths() {
    let sb = sandbox("touch \"$(dirname \"$0\")/called\"; exit 1");
    let project = sb.project.display().to_string();
    let outside = sb.tmp.path().join("outside").display().to_string();
    let missing = sb.tmp.path().join("root/nope").display().to_string();
    let cases: [&[&str]; 5] = [
        &["spawn", "--json", "--path", &project, "--agent", "nope"],
        &["spawn", "--json", "--path", &outside, "--agent", "cursor"],
        &["spawn", "--json", "--path", &missing, "--agent", "cursor"],
        // Missing --path: fails instead of opening the project picker.
        &["spawn", "--json", "--agent", "cursor"],
        &["spawn", "--json", "--path", &project, "--agent", "shell", "--account", "perso"],
    ];
    for args in cases {
        let out = sb.run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(err.lines().count(), 1, "{args:?}: {err}");
        assert!(!err.contains('/'), "path leaked: {err}");
    }
    // An interactive pick cannot be combined with --json (clap usage error).
    assert_eq!(sb.run(&["spawn", "--json", "-i"]).status.code(), Some(2));
    assert!(!sb.tmp.path().join("bin/called").exists(), "tmux was called");
}

fn assert_refused(sb: &Sandbox, args: &[&str], want: &str) {
    let out = sb.run(args);
    assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
    assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), format!("{want}\n"), "{args:?}");
}

#[test]
fn tmux_stderr_never_reaches_the_caller() {
    for body in [
        "echo /x/y >&2; exit 1",
        // The session is created, every later tmux call fails loudly.
        "[ \"$1\" = new-session ] && exit 0; echo /x/y >&2; exit 1",
    ] {
        let sb = sandbox(body);
        let project = sb.project.display().to_string();
        let args = ["spawn", "--json", "--path", &project, "--agent", "cursor"];
        assert_refused(&sb, &args, "spawn: tmux new-session failed");
    }
}

#[test]
fn config_and_account_refusals_hide_paths() {
    let sb = sandbox("exit 1");
    let project = sb.project.display().to_string();
    let config = sb.tmp.path().join("config.toml");
    let args = ["spawn", "--json", "--path", &project, "--agent", "claude", "--account", "x"];

    let mut toml = std::fs::read_to_string(&config).unwrap();
    toml.push_str("[agents.claude]\ncommand = \"true\"\n[agents.claude.accounts]\nx = \"/home/alice/My Claude\"\n");
    std::fs::write(&config, &toml).unwrap();
    assert_refused(&sb, &args, "spawn: account 'x': config dir <path>");

    std::fs::write(&config, "path=\"/home/alice/dev\"\npath=\"/home/alice/dev\"\n").unwrap();
    assert_refused(&sb, &args, "spawn: invalid config, see the host");
}

#[test]
fn spawns_agent_and_shell_as_one_json_line() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let sb = sandbox("exit 1");
    let server = tmux_lab::TmuxLab::new(&real_tmux, "spawn-json", sb.tmp.path());
    std::fs::create_dir_all(sb.tmp.path().join("config")).unwrap();
    std::fs::write(sb.tmp.path().join("bin/tmux"), server.script("/dev/null")).unwrap();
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
        for (agent, want_agent) in [("cursor", "cursor"), ("shell", "shell")] {
            let out = sb.run(&["spawn", "--json", "--path", &project, "--agent", agent]);
            assert!(out.status.success(), "{agent}: {out:?}");
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert_eq!(stdout.lines().count(), 1, "{stdout}");
            let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
            assert_eq!(v["v"], 1);
            assert_eq!(v["agent"], want_agent);
            assert_eq!(v["outcome"], "spawned");
            let session = v["session"].as_str().unwrap();
            assert!(session.starts_with("c-proj"), "{v}");
            assert_eq!(
                tmux(&["display", "-p", "-t", session, "#{@cdamux_agent}"]).trim(),
                want_agent
            );
            let id = v["id"].as_str().unwrap_or_default();
            assert_eq!(tmux(&["display", "-p", "-t", session, "#{@cdamux_id}"]).trim(), id, "{v}");
        }
    });
    tmux(&["kill-server"]);
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

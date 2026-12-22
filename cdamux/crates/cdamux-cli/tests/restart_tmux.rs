//! `cdamux restart --all` typed inside the session it restarts, on a throwaway tmux
//! server (cdamux/AGENTS.md § Testing against tmux): the busy session is skipped, the
//! idle one restarted, and the current session restarted last by the detached child
//! after its own pane (and the CLI in it) is gone.

use cdamux_core::hermetic::Command;
use cdamux_core::{
    env_lock, session_registry, spawn_tmux_session_ex, spawn_tmux_session_with_layout, PaneLayout, SpawnExtra,
};
use std::path::Path;
use std::time::{Duration, Instant};

#[path = "../../cdamux-core/tests/common/tmux_lab.rs"]
mod tmux_lab;

fn tmux(args: &[&str]) -> String {
    let out = Command::new("tmux").args(args).output().expect("tmux");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn panes(session: &str) -> Vec<String> {
    tmux(&["list-panes", "-t", &format!("={session}:"), "-F", "#{pane_id}"])
        .lines()
        .map(str::to_string)
        .collect()
}

fn pane_text(session: &str) -> String {
    panes(session).iter().map(|p| tmux(&["capture-pane", "-p", "-J", "-t", p])).collect()
}

/// Poll `ok` for up to 10 s; on timeout panic with `what` and the `dump()` diagnostics.
fn wait_until(what: &str, mut ok: impl FnMut() -> bool, dump: impl Fn() -> String) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}\n{}", dump());
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn restart_all_skips_busy_and_restarts_current_session_last() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let _lock = env_lock();
    let tmp = tmux_lab::short_tempdir();
    // Wrapper so every tmux call (ours, the CLI's, the detached child's) hits a private `-L` server.
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let wrapper = bin.join("tmux");
    let server = tmux_lab::TmuxLab::new(&real_tmux, "restart", tmp.path());
    std::fs::write(&wrapper, server.script("/dev/null")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()));
    std::env::set_var("TMUX_TMPDIR", tmp.path());
    let _env = tmux_lab::hermetic(tmp.path());
    std::env::set_var("HOME", tmp.path());
    // No claude transcripts to read: restore cannot tell a never-started id, so it resumes.
    std::env::remove_var("CLAUDE_CONFIG_DIR");
    std::env::set_var("XDG_STATE_HOME", tmp.path().join("state"));
    std::env::remove_var("CDAMUX_HOME");
    std::env::set_var("XDG_CONFIG_HOME", tmp.path().join("config"));
    std::env::set_var("SHELL", "/bin/sh");
    std::env::remove_var("TMUX");
    std::env::remove_var("TMUX_PANE");
    // `sleep` stands in for claude; `#` turns the appended flags into a visible comment.
    let cfg = tmp.path().join("config/cdamux");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(
        cfg.join("config.toml"),
        "schema_version = 1\n[agents]\ndefault = \"claude\"\n[agents.claude]\ncommand = \"sleep 600 #\"\nresume = \"sleep 600 # resumed {id}\"\n",
    )
    .unwrap();

    let cwd = tmp.path();
    // Split panes inherit this process's cwd, not `cwd`: left inside the repo, their shell's
    // mise hook finds `mise.toml`, untrusted under the isolated HOME, and its prompt eats
    // the typed command. Moving out trusts nothing (only one test in this binary).
    std::env::set_current_dir(cwd).unwrap();
    for (name, layout) in [("a-cur", PaneLayout::Horizontal), ("b-busy", PaneLayout::Single), ("c-idle", PaneLayout::Single)] {
        spawn_tmux_session_with_layout(name, cwd, "sleep 600 #", layout, false, Some("claude"), None).expect("spawn");
    }
    // An orchestrator spawned with `--tier large`: its flags live on the agent record.
    let orch_extra = SpawnExtra {
        role: Some("orchestrator"),
        launch_flags: Some("--model opus --effort high"),
        ..Default::default()
    };
    spawn_tmux_session_ex("d-orch", cwd, "sleep 600 #", PaneLayout::Single, false, Some("claude"), None, orch_extra)
        .expect("spawn orchestrator");

    let result = std::panic::catch_unwind(|| {
        tmux(&["set-option", "-t", "b-busy", "@cdamux_state", "running"]);
        let before: Vec<String> = ["a-cur", "b-busy", "c-idle"].iter().map(|s| panes(s)[0].clone()).collect();
        let out = tmp.path().join("out.txt");
        // The second pane of a-cur is a shell: run the CLI there, so a-cur is the current session.
        let shell = panes("a-cur")[1].clone();
        let cmd = format!("{} restart --all > {} 2>&1", env!("CARGO_BIN_EXE_cdamux"), out.display());
        tmux(&["send-keys", "-t", &shell, &cmd, "Enter"]);

        let log_path = tmp.path().join("state/cdamux/restart.log");
        let dump = || {
            format!(
                "out: {:?}\nlog: {:?}\nsessions: {}\na-cur: {}",
                std::fs::read_to_string(&out),
                std::fs::read_to_string(&log_path),
                tmux(&["list-sessions", "-F", "#{session_name}"]),
                pane_text("a-cur")
            )
        };
        wait_until("a-cur restarted", || panes("a-cur").first().is_some_and(|p| *p != before[0]), dump);
        // The detached child logs its line; "restored" = the resume command ran. (The
        // typed command is not read back from a-cur: its 40-column split pane mangles it.)
        let read_log = || std::fs::read_to_string(&log_path).unwrap_or_default();
        wait_until("a-cur restore logged", || read_log().contains("a-cur: restarted, restored"), dump);
        let lines = std::fs::read_to_string(&out).unwrap();
        assert!(lines.contains("b-busy: skipped (busy"), "{lines}");
        assert!(lines.contains("c-idle: restarted, restored"), "{lines}");
        assert!(lines.contains("a-cur: restarting in the background (current session)"), "{lines}");
        let a = lines.find("a-cur:").unwrap();
        assert!(lines.find("c-idle:").unwrap() < a, "current session last: {lines}");

        assert_eq!(panes("b-busy")[0], before[1], "busy session untouched");
        assert_ne!(panes("c-idle")[0], before[2]);
        wait_until("c-idle resumed", || pane_text("c-idle").contains("resumed"), dump);

        // The launch flags survive a plain restart (ADR-010 amendment 2026-12-07).
        let resumed = || {
            let t = pane_text("d-orch");
            t.contains("resumed") && t.contains("--model opus --effort high")
        };
        wait_until("d-orch resumed with its flags", resumed, dump);

        // `restart --fresh` (ADR-009 amendment 2026-12-07): same agent id and session, a new
        // conversation, never the resume command; the first prompt carries the handoff.
        let cli = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_cdamux")).args(args).output().expect("cdamux");
        let before_rec = session_registry::load("d-orch").expect("d-orch record");
        let id = before_rec.cdamux_id.clone().expect("agent id");
        let handoff = cdamux_core::handoff_path(&id).expect("handoff path");
        std::fs::create_dir_all(handoff.parent().unwrap()).unwrap();
        std::fs::write(&handoff, "open PRs: #12 waits for the maintainer\n").unwrap();
        let old_pane = panes("d-orch")[0].clone();
        let out = cli(&["restart", "d-orch", "--fresh"]);
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success() && stdout.contains("d-orch: restarted, fresh (new conversation)"), "{out:?}");
        assert_ne!(panes("d-orch")[0], old_pane);
        let after = session_registry::load("d-orch").expect("d-orch record");
        assert_eq!(after.cdamux_id, before_rec.cdamux_id, "--fresh must keep the agent id");
        assert!(after.agent_session_id.is_some() && after.agent_session_id != before_rec.agent_session_id);
        wait_until("d-orch fresh command", || pane_text("d-orch").contains("--session-id"), dump);
        let text = pane_text("d-orch");
        assert!(!text.contains("resumed") && text.contains("--model opus --effort high"), "{text}");
        let prompt = std::fs::read_to_string(handoff.parent().unwrap().with_file_name("prompts").join("d-orch.md"))
            .expect("first prompt file");
        assert!(prompt.contains("cda-orchestrator") && prompt.contains("open PRs: #12"), "{prompt}");
        assert!(!handoff.exists() && handoff.with_extension("last.md").is_file(), "handoff not consumed");

        // Not an orchestrator: refused before anything is killed.
        let idle_pane = panes("c-idle")[0].clone();
        let out = cli(&["restart", "c-idle", "--fresh"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("orchestrator session only"), "{out:?}");
        assert_eq!(panes("c-idle")[0], idle_pane);
    });

    // Kill only our private server, after checking its socket lives under tmp.
    let socket = tmux(&["display", "-p", "-t", "=b-busy", "#{socket_path}"]);
    let tmp_real = tmp.path().canonicalize().unwrap();
    let socket = Path::new(socket.trim()).canonicalize().unwrap_or_default();
    if socket.starts_with(&tmp_real) && !socket.to_string_lossy().contains("/default") {
        tmux(&["kill-server"]);
    }
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

fn which(cmd: &str) -> Option<String> {
    std::env::var("PATH")
        .ok()?
        .split(':')
        .map(|d| Path::new(d).join(cmd))
        .find(|p| p.is_file())
        .map(|p| p.display().to_string())
}

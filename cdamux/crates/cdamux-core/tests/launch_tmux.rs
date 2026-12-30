//! `launch` in a throwaway tmux server (#723): a stub agent runs in its own session through the
//! replay runner, its rc and output come back, and neither a normal exit, a kept session nor a
//! kill leaves a stray pane. Same lab as `kill_detach_tmux.rs`: `TMUX_TMPDIR` plus `-L`.

use cdamux_core::boundary::Guard;
use cdamux_core::hermetic::Command;
use cdamux_core::launch::{launch, resolve_client, LaunchReq, Mode, Probe};
use cdamux_core::{env_lock, AgentsConfig};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[path = "common/tmux_lab.rs"]
mod tmux_lab;

/// Restores the process env vars a test mutates, even when it panics.
struct EnvRestore(Vec<(&'static str, Option<std::ffi::OsString>)>);

impl Drop for EnvRestore {
    fn drop(&mut self) {
        for (k, v) in &self.0 {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
}

fn tmux(args: &[&str]) -> String {
    let out = Command::new("tmux").args(args).output().expect("tmux");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn executable(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Lab {
    tmp: tempfile::TempDir,
    stub_dir: PathBuf,
    _lab: tmux_lab::TmuxLab,
    _env: Vec<Box<dyn std::any::Any>>,
}

/// A throwaway server holding a `keep` session, with `detach-on-destroy next` (the tmux 3.7
/// default that makes a bare `kill-session` end the server).
fn lab(slug: &str, real_tmux: &str) -> Lab {
    let tmp = tmux_lab::short_tempdir();
    let conf = tmp.path().join("tmux.conf");
    std::fs::write(&conf, "set -g destroy-unattached off\nset -g detach-on-destroy next\n").unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let server = tmux_lab::TmuxLab::new(real_tmux, slug, tmp.path());
    executable(&bin.join("tmux"), &server.script(&conf.to_string_lossy()));
    let restore = EnvRestore(
        ["PATH", "TMUX_TMPDIR", "TMUX", "TMPDIR", "SHELL", "HOME", "XDG_CONFIG_HOME", "CDAMUX_HOME"]
            .into_iter()
            .map(|k| (k, std::env::var_os(k)))
            .collect(),
    );
    std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()));
    std::env::set_var("TMUX_TMPDIR", tmp.path());
    let scratch = tmp.path().join("scratch");
    std::fs::create_dir(&scratch).unwrap();
    std::env::set_var("TMPDIR", &scratch);
    let hermetic = tmux_lab::hermetic(tmp.path());
    std::env::remove_var("TMUX");
    // Keeps the server alive while the run's own session comes and goes.
    assert!(Command::new("tmux").args(["new-session", "-d", "-s", "keep", "-c", "/tmp", "--", "sleep", "120"]).status().unwrap().success());
    Lab { tmp, stub_dir: scratch, _lab: server, _env: vec![Box::new(hermetic), Box::new(restore)] }
}

fn which(bin: &str) -> Option<String> {
    let out = Command::new("sh").args(["-c", &format!("command -v {bin}")]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn request<'a>(
    client: &'a cdamux_core::launch::Resolved,
    agents: &'a AgentsConfig,
    prompt: &'a Path,
    cwd: &'a Path,
    host: &'a str,
    log: &'a Path,
) -> LaunchReq<'a> {
    LaunchReq {
        role: "worker",
        client,
        tier: None,
        role_tier: None,
        retry: false,
        agents,
        prompt_file: prompt,
        cwd,
        repo: None,
        host,
        run: Some("r1"),
        agent_id: Some("a-w1"),
        env: &[],
        guard: Guard::Sandbox,
        unguarded: true,
        read_only: None,
        may_write: None,
        web: false,
        mode: Mode::Interactive,
        log: Some(log),
        keep: false,
    }
}

fn sessions() -> Vec<String> {
    tmux(&["list-sessions", "-F", "#{session_name}"]).lines().map(str::to_string).collect()
}

#[test]
fn stub_runs_in_a_session_returns_its_rc_and_leaves_no_pane() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let _guard = env_lock();
    let lab = lab("launch", &real_tmux);
    let stub = lab.stub_dir.join("stub");
    // Proves the env is replayed, the agent id is the worker's, and the options are set while it runs.
    executable(
        &stub,
        "#!/bin/sh\necho \"stub-out marker=$MARKER aid=$CDAMUX_AGENT_ID\"\n\
         tmux show-options -t '=orch-r1-w1:' | sed 's/^/opt /'\ncat\nexit ${STUB_RC:-7}\n",
    );
    let prompt = lab.tmp.path().join("prompt.md");
    std::fs::write(&prompt, "prompt-body\n").unwrap();
    let log = lab.tmp.path().join("run").join("w1.log");
    std::env::set_var("MARKER", "m1");
    std::env::set_var("CDAMUX_AGENT_ID", "a-parent");
    let agents = AgentsConfig::default();
    let client = resolve_client("worker", Some(&stub.to_string_lossy()), &agents, &Probe::real()).unwrap();
    let cwd = lab.tmp.path().to_path_buf();

    let h = launch(&request(&client, &agents, &prompt, &cwd, "w1", &log)).unwrap();
    assert_eq!(h.rc, 7, "agent exit code propagated");
    for want in ["stub-out marker=m1 aid=a-w1", "prompt-body", "opt @cdamux_role worker", "opt @cdamux_run r1", "opt @cdamux_state running"] {
        assert!(h.output.contains(want), "{want:?} missing from {:?}", h.output);
    }
    assert!(std::fs::read_to_string(&log).unwrap().contains("stub-out marker=m1"), "worker log written");
    assert_eq!(std::env::var("CDAMUX_AGENT_ID").unwrap(), "a-parent", "the caller keeps its own id");
    assert_eq!(sessions(), ["keep"], "session removed, server and the other session alive");
    assert_eq!(std::fs::read_dir(&lab.stub_dir).unwrap().count(), 1, "runner and rc files removed");

    // Keep: the session survives with its final state.
    std::env::set_var("STUB_RC", "0");
    let mut r = request(&client, &agents, &prompt, &cwd, "w2", &log);
    r.keep = true;
    assert_eq!(launch(&r).unwrap().rc, 0);
    assert_eq!(tmux(&["show-options", "-t", "=orch-r1-w2:", "-v", "@cdamux_state"]), "done");
    tmux(&["kill-session", "-t", "=orch-r1-w2:"]);
    assert_eq!(sessions(), ["keep"]);
    std::env::remove_var("MARKER");
    std::env::remove_var("STUB_RC");
    std::env::remove_var("CDAMUX_AGENT_ID");
}

#[test]
fn a_killed_session_ends_the_launch_with_rc_1_and_no_stray_pane() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let _guard = env_lock();
    let lab = lab("launch-kill", &real_tmux);
    let stub = lab.stub_dir.join("sleeper");
    executable(&stub, "#!/bin/sh\nsleep 60\n");
    let prompt = lab.tmp.path().join("prompt.md");
    std::fs::write(&prompt, "x").unwrap();
    let log = lab.tmp.path().join("w1.log");
    let agents = AgentsConfig::default();
    let client = resolve_client("worker", Some(&stub.to_string_lossy()), &agents, &Probe::real()).unwrap();
    let cwd = lab.tmp.path().to_path_buf();
    let killer = std::thread::spawn(|| {
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            if sessions().iter().any(|s| s == "orch-r1-w1") {
                std::thread::sleep(Duration::from_millis(700));
                tmux(&["kill-session", "-t", "=orch-r1-w1:"]);
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    let started = Instant::now();
    let h = launch(&request(&client, &agents, &prompt, &cwd, "w1", &log)).unwrap();
    killer.join().unwrap();
    assert_eq!(h.rc, 1, "no rc written: the launch reports 1");
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(sessions(), ["keep"], "the server survived the kill (detach-on-destroy neutralised)");
    assert_eq!(tmux(&["list-panes", "-a", "-F", "#{session_name}"]), "keep", "no stray pane");
}

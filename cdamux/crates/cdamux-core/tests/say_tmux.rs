//! `say` paste / queue / drain on a throwaway tmux server (cdamux/AGENTS.md): the pane
//! runs `cat`, so whatever is pasted shows up in `capture-pane`.

use cdamux_core::hermetic::Command;
use cdamux_core::{env_lock, say_drain, state_append, state_set, SayOutcome, SayResult, StateKind};
use std::time::{Duration, Instant};

/// A human outside any agent.
fn say(to: &str, from: &str, text: &str, quiet: u32, idle: Option<Option<u32>>) -> Result<SayResult, cdamux_core::MsgError> {
    cdamux_core::say(to, from, text, None, quiet, idle)
}

#[path = "common/tmux_lab.rs"]
mod tmux_lab;
/// Presence window (ADR-023 rule 1), shortened from 30 s.
const PRESENCE: u64 = 3;

fn which(bin: &str) -> Option<String> {
    Command::new("sh")
        .args(["-c", &format!("command -v {bin}")])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn pane(session: &str) -> String {
    let out = Command::new("tmux")
        .args(["capture-pane", "-p", "-J", "-t", &format!("={session}:")])
        .output()
        .expect("tmux");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn wait_for_pane(session: &str, needle: &str) -> String {
    let start = Instant::now();
    loop {
        let text = pane(session);
        if text.contains(needle) || start.elapsed() > Duration::from_secs(5) {
            return text;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn set_status(id: &str, status: &str) {
    state_append(StateKind::Agents, id, &serde_json::json!({ "status": status })).unwrap();
}

#[test]
fn say_pastes_when_idle_queues_when_busy_and_drains_in_order() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let tmp = tmux_lab::short_tempdir();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let server = tmux_lab::TmuxLab::new(&real_tmux, "say", tmp.path());
    let wrapper = bin.join("tmux");
    std::fs::write(&wrapper, server.script("/dev/null")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _env = env_lock();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    std::env::set_var("PATH", &path);
    std::env::set_var("TMUX_TMPDIR", tmp.path());
    let _env = tmux_lab::hermetic(tmp.path());
    std::env::set_var("CDAMUX_HOME", tmp.path().join("cdamux"));
    std::env::remove_var("TMUX");
    std::env::set_var("CDAMUX_WAKE_PRESENCE_SECS", PRESENCE.to_string());

    assert!(Command::new("tmux")
        .args(["new-session", "-d", "-s", "c-say", "cat"])
        .status()
        .unwrap()
        .success());
    state_set(
        StateKind::Agents,
        "a-osay1",
        &serde_json::json!({
            "id": "a-osay1", "client": "claude", "host": "c-say",
            "role": "orchestrator", "status": "idle"
        }),
    )
    .unwrap();

    // Idle + quiet pane (injected): pasted at once, prefixed with the label.
    let t0 = Instant::now();
    let r = say("a-osay1", "alice", "hello-idle", 10, Some(Some(15))).unwrap();
    assert_eq!(r.outcome, SayOutcome::Delivered);
    let text = wait_for_pane("c-say", "[alice] hello-idle");
    assert!(text.contains("[alice] hello-idle"), "no paste: {text}");
    assert!(t0.elapsed() < Duration::from_secs(2), "delivery took {:?}", t0.elapsed());

    // Mid-turn: queued, nothing pasted, and the drain refuses to run a working turn.
    set_status("a-osay1", "working");
    let a = say("a-osay1", "bob", "first-queued", 10, Some(Some(15))).unwrap();
    let b = say("a-osay1", "carol", "second-queued", 10, Some(Some(15))).unwrap();
    assert_eq!((a.outcome, b.outcome), (SayOutcome::Queued, SayOutcome::Queued));
    assert_eq!(say_drain("a-osay1").unwrap(), None);
    std::thread::sleep(Duration::from_millis(300));
    let text = pane("c-say");
    assert!(!text.contains("queued"), "busy orchestrator got a paste: {text}");

    // Turn end 1: exactly one prompt, the oldest. Turn end 2: the next one.
    set_status("a-osay1", "idle");
    assert_eq!(say_drain("a-osay1").unwrap(), Some(a.id));
    let text = wait_for_pane("c-say", "[bob] first-queued");
    assert!(text.contains("[bob] first-queued") && !text.contains("second-queued"), "{text}");
    set_status("a-osay1", "working");
    set_status("a-osay1", "idle");
    assert_eq!(say_drain("a-osay1").unwrap(), Some(b.id));
    let text = wait_for_pane("c-say", "[carol] second-queued");
    assert!(text.contains("[carol] second-queued"), "{text}");
    assert_eq!(say_drain("a-osay1").unwrap(), None);

    // Two concurrent says to an idle orchestrator (pane activity pinned quiet): the first
    // paste marks it working under the queue lock, so the other waits for the turn end.
    set_status("a-osay1", "idle");
    let racers: Vec<_> = ["race-one", "race-two"]
        .into_iter()
        .map(|t| std::thread::spawn(move || say("a-osay1", "dan", t, 10, Some(Some(15))).unwrap()))
        .collect();
    let mut rs: Vec<_> = racers.into_iter().map(|h| h.join().unwrap()).collect();
    rs.sort_by_key(|r| r.outcome != SayOutcome::Delivered);
    assert_eq!((rs[0].outcome, rs[1].outcome), (SayOutcome::Delivered, SayOutcome::Queued));
    std::thread::sleep(Duration::from_millis(300));
    // The tty echo and `cat` both print a paste: look for which prompts landed, not counts.
    let text = pane("c-say");
    assert!(text.contains("race-one") != text.contains("race-two"), "{text}");
    assert_eq!(say_drain("a-osay1").unwrap(), None, "turn still running");
    set_status("a-osay1", "idle");
    assert_eq!(say_drain("a-osay1").unwrap().as_deref(), Some(rs[1].id.as_str()));
    let text = wait_for_pane("c-say", "race-one");
    let text = if text.contains("race-two") { text } else { wait_for_pane("c-say", "race-two") };
    assert!(text.contains("[dan] race-one") && text.contains("[dan] race-two"), "{text}");

    // Sticky `done` is at rest too (Stop does not lift it to idle): pasted, then working.
    set_status("a-osay1", "done");
    let r = say("a-osay1", "erin", "after-done", 10, Some(Some(15))).unwrap();
    assert_eq!(r.outcome, SayOutcome::Delivered);
    assert!(wait_for_pane("c-say", "[erin] after-done").contains("[erin] after-done"));
    assert_eq!(cdamux_core::load_reported_status("a-osay1"), Some(cdamux_core::SessionState::Working));

    // ADR-023 rule 1: a human typing through a client attached to the orchestrator's
    // session holds both the immediate paste and the turn-end drain.
    assert!(Command::new("tmux")
        .args(["new-session", "-d", "-s", "viewer", "sh", "-c", "unset TMUX; exec tmux attach -t =c-say"])
        .status()
        .unwrap()
        .success());
    let clients = || {
        let out = Command::new("tmux").args(["list-clients", "-t", "=c-say"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let start = Instant::now();
    while clients().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(10), "no client attached");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(Command::new("tmux")
        .args(["send-keys", "-t", "=viewer:", "-l", "x"])
        .status()
        .unwrap()
        .success());
    set_status("a-osay1", "idle");
    let r = say("a-osay1", "fay", "while-typing", 10, Some(Some(15))).unwrap();
    assert_eq!(r.outcome, SayOutcome::Queued, "pasted while the human types");
    assert_eq!(say_drain("a-osay1").unwrap(), None, "drained while the human types");
    std::thread::sleep(Duration::from_secs(PRESENCE + 1));
    assert_eq!(say_drain("a-osay1").unwrap().as_deref(), Some(r.id.as_str()));
    assert!(wait_for_pane("c-say", "[fay] while-typing").contains("[fay] while-typing"));

    // Workers and plain agents: queued mid-turn, drained at their turn end.
    for (id, role, host) in [("a-wsay1", "worker", "c-wsay"), ("a-asay1", "agent", "c-asay")] {
        assert!(Command::new("tmux").args(["new-session", "-d", "-s", host, "cat"]).status().unwrap().success());
        let rec = serde_json::json!({
            "id": id, "client": "claude", "host": host, "role": role,
            "status": "working", "turn": "running"
        });
        state_set(StateKind::Agents, id, &rec).unwrap();
        let q = say(id, "gus", "to-them", 10, Some(Some(15))).unwrap();
        assert_eq!(q.outcome, SayOutcome::Queued, "{role}");
        assert_eq!(say_drain(id).unwrap(), None);
        // `done` reported mid-turn: the turn still runs, nothing is typed.
        set_status(id, "done");
        let late = say(id, "gus", "second", 10, Some(Some(15))).unwrap();
        assert_eq!(late.outcome, SayOutcome::Queued, "{role}: pasted mid-turn");
        assert_eq!(say_drain(id).unwrap(), None);
        // Turn end: the sticky `done` stays, and the drain still delivers.
        state_append(StateKind::Agents, id, &serde_json::json!({ "turn": "ended" })).unwrap();
        assert_eq!(say_drain(id).unwrap(), Some(q.id), "{role}");
        assert!(wait_for_pane(host, "[gus] to-them").contains("[gus] to-them"));
        assert_eq!(cdamux_core::load_reported_status(id), Some(cdamux_core::SessionState::Working));
        // The CLI left: its pane is never typed into.
        state_append(StateKind::Agents, id, &serde_json::json!({ "status": "idle", "turn": "exited" })).unwrap();
        assert_eq!(say_drain(id).unwrap(), None, "{role}: typed into an exited pane");
    }

    // A Claude worker before its first prompt (startup dialog) takes no paste.
    state_append(StateKind::Agents, "a-wsay1", &serde_json::json!({ "status": "idle", "turn": null })).unwrap();
    let r = say("a-wsay1", "gus", "too-early", 10, Some(Some(15))).unwrap();
    assert_eq!(r.outcome, SayOutcome::Queued);

    // A worker pane back at a shell takes no paste, whatever its record says.
    assert!(Command::new("tmux").args(["new-session", "-d", "-s", "c-shell", "sh"]).status().unwrap().success());
    state_set(
        StateKind::Agents,
        "a-wsay2",
        &serde_json::json!({ "id": "a-wsay2", "host": "c-shell", "role": "worker", "status": "error" }),
    )
    .unwrap();
    let r = say("a-wsay2", "gus", "never-run", 10, Some(Some(15))).unwrap();
    assert_eq!(r.outcome, SayOutcome::Queued);
    assert!(!pane("c-shell").contains("never-run"));

    let sock = Command::new("tmux")
        .args(["display-message", "-p", "#{socket_path}"])
        .output()
        .unwrap();
    let sock = String::from_utf8_lossy(&sock.stdout).into_owned();
    assert!(
        sock.contains(tmp.path().to_str().unwrap_or("___")),
        "refusing kill-server: socket {sock} not under temp"
    );
    let _ = Command::new("tmux").args(["kill-server"]).status();
}

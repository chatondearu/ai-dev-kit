//! Message delivery (ADR-018, Q21) end to end on a throwaway tmux server: the real
//! `cdamux` binary (its detached `msg wake` waker included), the real `cda-hook status`
//! status hook, and tmux's own pane idle time — nothing injected. Only the wake window is
//! shortened (`CDAMUX_WAKE_QUIET_SECS=2` instead of 60 s) so the suite stays fast.
//!
//! Each fake agent pane runs a shell loop that appends every submitted line to a log file:
//! the log is what the agent would have received as a prompt.

use cdamux_core::hermetic::Command;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

#[path = "../../cdamux-core/tests/common/tmux_lab.rs"]
mod tmux_lab;
const QUIET: u64 = 2;
/// Presence window (ADR-023 rule 1), shortened from 30 s; longer than `QUIET` so the test
/// tells the two holds apart.
const PRESENCE: u64 = 5;
const ORCH: &str = "a-dorch";

fn which(cmd: &str) -> Option<String> {
    std::env::var("PATH")
        .ok()?
        .split(':')
        .map(|d| Path::new(d).join(cmd))
        .find(|p| p.is_file())
        .map(|p| p.display().to_string())
}

/// The `cda-hook` binary: `CDA_HOOK` (verify.sh builds it), else the workspace build next to
/// this test's `deps/` dir.
fn cda_hook() -> Option<PathBuf> {
    let env = std::env::var_os("CDA_HOOK").map(PathBuf::from).filter(|p| p.is_absolute() && p.is_file());
    env.or_else(|| {
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        Some(exe.parent()?.parent()?.join("cda-hook")).filter(|p| p.is_file())
    })
}

struct Lab {
    /// Kills the throwaway server on drop, including panics (#641).
    #[allow(dead_code)]
    server: tmux_lab::TmuxLab,
    tmp: tempfile::TempDir,
    path: String,
    cda_hook: PathBuf,
}

impl Lab {
    fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }

    fn cmd(&self, program: &str) -> std::process::Command {
        let mut c = Command::new(program);
        c.env("PATH", &self.path)
            .env("TMUX_TMPDIR", self.tmp.path())
            .env("SHELL", "/bin/sh")
            .env("HOME", self.tmp.path())
            .env("XDG_CONFIG_HOME", self.tmp.path().join("config"))
            .env("CDAMUX_HOME", self.home())
            .env("CDAMUX_WAKE_QUIET_SECS", QUIET.to_string())
            // Wake policy per kind, shortened too (and independent of the host config).
            .env("CDAMUX_WAKE_DONE_SECS", "5")
            .env("CDAMUX_WAKE_REPORT_SECS", "600")
            .env("CDAMUX_WAKE_PRESENCE_SECS", PRESENCE.to_string())
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env_remove("CDAMUX_AGENT_ID");
        c
    }

    fn tmux(&self, args: &[&str]) -> String {
        let out = self.cmd("tmux").args(args).output().expect("tmux");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn cdamux(&self, args: &[&str]) -> Output {
        self.cmd(env!("CARGO_BIN_EXE_cdamux")).args(args).output().expect("cdamux")
    }

    /// `msg send` from `from`; returns the delivery word.
    fn send(&self, from: &str, to: &str, kind: &str, text: &str) -> String {
        let out = self.cdamux(&["msg", "send", "--from", from, "--to", to, "--kind", kind, text]);
        assert!(out.status.success(), "msg send {kind}: {out:?}");
        let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
        line.split_whitespace().nth(1).unwrap_or_default().to_string()
    }

    /// Run the status hook as agent `id` with one hook payload; returns its stdout.
    fn hook(&self, id: &str, payload: &str) -> String {
        use std::io::Write;
        let mut child = self
            .cmd(&self.cda_hook.to_string_lossy())
            .arg("status")
            .env("CDAMUX_AGENT_ID", id)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("cda-hook");
        child.stdin.take().unwrap().write_all(payload.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "hook {payload}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn record(&self, id: &str) -> Value {
        let text = std::fs::read_to_string(self.home().join(format!("agents/{id}.json")))
            .unwrap_or_else(|_| "{}".into());
        serde_json::from_str(&text).unwrap()
    }

    fn unread(&self, id: &str) -> usize {
        let out = self.cdamux(&["msg", "read", "--agent", id]);
        String::from_utf8_lossy(&out.stdout).lines().count()
    }

    fn log(&self, id: &str) -> String {
        std::fs::read_to_string(self.tmp.path().join(format!("{id}.log"))).unwrap_or_default()
    }

    /// Worker `id` hosted in tmux session `id` (see [`Lab::pane`]).
    fn worker(&self, id: &str, banner: &str) {
        self.pane(id, banner);
        self.record_worker(id);
    }

    /// Session `id`: a fake agent that logs submitted lines, after printing `banner`
    /// (e.g. a permission dialog).
    fn pane(&self, id: &str, banner: &str) {
        let log = self.tmp.path().join(format!("{id}.log"));
        let script = format!(
            "printf '%s\\n' '{banner}'; while IFS= read -r l; do printf '%s\\n' \"$l\" >> '{}'; done",
            log.display()
        );
        self.tmux(&["new-session", "-d", "-s", id, "-x", "160", "-y", "30", "sh", "-c", &script]);
    }

    /// A real tmux client attached to session `id`, run inside session `viewer` (its pane
    /// is the client's terminal): `send-keys -t viewer` are keystrokes of that client.
    fn attach_client(&self, viewer: &str, id: &str) {
        let script = format!("unset TMUX; exec tmux attach -t ={id}");
        self.tmux(&["new-session", "-d", "-s", viewer, "-x", "160", "-y", "30", "sh", "-c", &script]);
        wait_until("attached client", 10, || !self.tmux(&["list-clients", "-t", &format!("={id}")]).trim().is_empty());
    }

    /// `cdamux say`; returns its output line (`<id> delivered|queued`).
    fn say(&self, to: &str, from: &str, text: &str) -> String {
        let out = self.cdamux(&["say", to, "--from", from, text]);
        assert!(out.status.success(), "say: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn hooks_log(&self) -> String {
        std::fs::read_to_string(self.home().join("logs/hooks.log")).unwrap_or_default()
    }

    fn presence_held_logs(&self) -> usize {
        self.hooks_log().matches("\"presence_held\"").count()
    }

    fn keystroke(&self, viewer: &str) {
        self.tmux(&["send-keys", "-t", &format!("={viewer}:"), "-l", "x"]);
    }

    fn record_worker(&self, id: &str) {
        let rec = format!(
            r#"{{"id":"{id}","client":"claude","host":"{id}","role":"worker","parent":"{ORCH}","status":"idle"}}"#
        );
        let out = self.cdamux(&["state", "append", "agents", id, &rec]);
        assert!(out.status.success(), "{out:?}");
    }
}

fn wait_until(what: &str, timeout_secs: u64, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < Duration::from_secs(timeout_secs), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn quiet_windows(n: u64) {
    std::thread::sleep(Duration::from_secs(n * QUIET + 1));
}

/// A throwaway server under its own temp dir (tests run in parallel, each on its own
/// socket path) with the orchestrator record; `None` when tmux or the cda-hook build is missing.
fn lab() -> Option<Lab> {
    let (Some(real_tmux), Some(cda_hook)) = (which("tmux"), cda_hook()) else {
        eprintln!("tmux not on PATH or cda-hook not built: skipped");
        return None;
    };
    let tmp = tmux_lab::short_tempdir();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let server = tmux_lab::TmuxLab::new(&real_tmux, "delivery", tmp.path());
    let wrapper = bin.join("tmux");
    std::fs::create_dir_all(tmp.path().join("config")).unwrap();
    std::fs::write(&wrapper, server.script("/dev/null")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    // The hooks call `cdamux` from PATH: the binary under test.
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_cdamux"), bin.join("cdamux")).unwrap();
    let lab = Lab {
        server,
        path: format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()),
        cda_hook,
        tmp,
    };
    let out = lab.cdamux(&["state", "append", "agents", ORCH, r#"{"id":"a-dorch","role":"orchestrator"}"#]);
    assert!(out.status.success(), "{out:?}");
    Some(lab)
}

#[test]
fn wake_line_only_never_mid_turn_draft_kept_and_submitted() {
    let Some(lab) = lab() else { return };

    // Relay to a blocked worker whose turn ended: lifted to idle, woken with the line only.
    let w = "a-drelay";
    lab.worker(w, "ready");
    lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit"}"#);
    lab.send(w, ORCH, "ask", "which db?");
    assert!(lab.hook(w, r#"{"hook_event_name":"Stop"}"#).is_empty());
    assert_eq!(lab.record(w)["status"], "blocked");
    assert_eq!(lab.record(w)["turn"], "ended");
    let word = lab.send(ORCH, w, "relay", "use postgres");
    assert!(word == "woken" || word == "scheduled", "relay: {word}");
    assert_eq!(lab.record(w)["status"], "idle", "relay must lift blocked");
    wait_until("relay wake line", 15, || lab.log(w).contains("📨 1 message"));
    assert_eq!(lab.log(w).trim(), "📨 1 message", "only the wake line is typed");
    // The submitted wake line fires UserPromptSubmit: the body is injected and acked.
    let ctx = lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit","prompt":"📨 1 message"}"#);
    assert!(ctx.contains("use postgres"), "body not injected: {ctx}");
    assert_eq!(lab.unread(w), 0);

    // Answer inside the wake window (scenario B: the pane was just active): not lost, the
    // background waker types the line once the pane has been quiet.
    let w = "a-dfast";
    lab.record_worker(w);
    lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit"}"#);
    lab.send(w, ORCH, "ask", "branch?");
    lab.hook(w, r#"{"hook_event_name":"Stop"}"#);
    lab.pane(w, "ready"); // fresh output: the pane is not quiet yet
    assert_eq!(lab.send(ORCH, w, "answer", "use main"), "scheduled");
    wait_until("waker wake line", 15, || lab.log(w).contains("📨 1 message"));
    assert!(!lab.log(w).contains("use main"), "body typed: {}", lab.log(w));

    // Answer mid-turn: no wake line while the turn runs; the Stop hook hands it over.
    let w = "a-dmid";
    lab.worker(w, "ready");
    lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit"}"#);
    lab.send(w, ORCH, "ask", "schema?");
    assert_eq!(lab.send(ORCH, w, "answer", "use v2"), "turn-end");
    quiet_windows(2);
    assert_eq!(lab.log(w), "", "typed into a running turn");
    let stop = lab.hook(w, r#"{"hook_event_name":"Stop"}"#);
    let stop: Value = serde_json::from_str(&stop).unwrap_or_else(|e| panic!("{e}: {stop}"));
    assert_eq!(stop["decision"], "block");
    assert!(stop["reason"].as_str().unwrap().contains("use v2"), "{stop}");
    assert_eq!(lab.unread(w), 0);
    assert_eq!(lab.record(w)["turn"], "running", "a blocked stop continues the turn");
    assert!(lab.hook(w, r#"{"hook_event_name":"Stop","stop_hook_active":true}"#).is_empty());
    assert_eq!(lab.record(w)["turn"], "ended");
    quiet_windows(2);
    assert_eq!(lab.log(w), "", "a handed-over message must not wake the pane");

    // A worker that asked and finished anyway: its own done replaces blocked.
    let w = "a-ddone";
    lab.worker(w, "ready");
    lab.send(w, ORCH, "ask", "deploy?");
    lab.send(w, ORCH, "done", "PR opened");
    assert_eq!(lab.record(w)["status"], "done");

    // Permission dialog after an ask: blocked, then the parent's relay lifts it to idle,
    // but the turn runs: the dialog never receives a keystroke.
    let w = "a-dperm";
    lab.worker(w, "Do you want to proceed? ❯ 1. Yes  2. No");
    lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit"}"#);
    lab.send(w, ORCH, "ask", "may I push?");
    lab.hook(w, r#"{"hook_event_name":"PermissionRequest"}"#);
    assert_eq!(lab.record(w)["status"], "blocked");
    assert_eq!(lab.send(ORCH, w, "relay", "yes go"), "turn-end");
    assert_eq!(lab.send(ORCH, w, "report", "fyi"), "turn-end");
    quiet_windows(3);
    assert_eq!(lab.log(w), "", "a permission dialog was answered");

    // A human draft left in an idle pane: never cleared; the wake line is appended to it and
    // Enter submits both (no `C-u`, Q21).
    let w = "a-ddraft";
    lab.worker(w, "ready");
    lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit"}"#);
    lab.hook(w, r#"{"hook_event_name":"Stop"}"#);
    lab.tmux(&["send-keys", "-t", &format!("={w}:"), "-l", "my-draft"]);
    lab.send(ORCH, w, "relay", "rebase please");
    wait_until("wake line after the draft", 15, || lab.log(w).contains("📨 1 message"));
    assert_eq!(lab.log(w).trim(), "my-draft📨 1 message", "draft wiped or body typed");

    // Cursor after kind=done: live pane, turn ended → relay is scheduled/woken, not inbox (#444).
    let w = "a-dcursor";
    lab.pane(w, "ready");
    let rec = format!(
        r#"{{"id":"{w}","client":"cursor","host":"{w}","role":"worker","parent":"{ORCH}","status":"done","turn":"ended"}}"#
    );
    let out = lab.cdamux(&["state", "append", "agents", w, &rec]);
    assert!(out.status.success(), "{out:?}");
    let word = lab.send(ORCH, w, "relay", "rebase onto default");
    assert!(word == "woken" || word == "scheduled", "cursor done relay: {word}");
    assert_eq!(lab.record(w)["status"], "idle", "relay must lift done");
    wait_until("cursor done wake line", 15, || lab.log(w).contains("📨"));
    assert!(
        !lab.log(w).contains("rebase onto default"),
        "body typed: {}",
        lab.log(w)
    );

    // needs_input still holds the wake (After / scheduled, never Now).
    let w = "a-dneed";
    lab.pane(w, "Do you want to proceed?");
    let rec = format!(
        r#"{{"id":"{w}","client":"cursor","host":"{w}","role":"worker","parent":"{ORCH}","status":"needs_input","turn":"ended"}}"#
    );
    let out = lab.cdamux(&["state", "append", "agents", w, &rec]);
    assert!(out.status.success(), "{out:?}");
    quiet_windows(2);
    let word = lab.send(ORCH, w, "relay", "do not approve");
    assert!(
        word == "scheduled" || word == "inbox" || word == "turn-end",
        "needs_input: {word}"
    );
    assert_ne!(word, "woken", "needs_input must not wake now");
    quiet_windows(2);
    assert_eq!(lab.log(w), "", "needs_input pane was woken");

    // Wake policy per kind (ADR-018 amendment 2026-12-07): a report alone never wakes a pane
    // at rest; a done wakes it after its coalescing window, and the report rides that wake.
    let w = "a-dpolicy";
    lab.worker(w, "ready");
    lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit"}"#);
    lab.hook(w, r#"{"hook_event_name":"Stop"}"#);
    quiet_windows(1);
    assert_eq!(lab.send("a-dpeer", w, "report", "fyi"), "scheduled");
    quiet_windows(2);
    assert_eq!(lab.log(w), "", "a report alone woke the pane");
    assert_eq!(lab.send("a-dpeer", w, "done", "batch finished"), "scheduled");
    assert_eq!(lab.log(w), "", "a done woke the pane inside its window");
    wait_until("coalesced wake line", 20, || lab.log(w).contains("📨 2 messages"));
    let ctx = lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit","prompt":"📨 2 messages"}"#);
    assert!(ctx.contains("fyi") && ctx.contains("batch finished"), "{ctx}");
    // Mid-turn: the turn end holds a report that is not due (no Stop block, the turn ends);
    // an ask-class message then wakes the pane at once and the report rides it.
    assert_eq!(lab.send("a-dpeer", w, "report", "phase 2"), "turn-end");
    assert!(lab.hook(w, r#"{"hook_event_name":"Stop"}"#).is_empty(), "a held report blocked the stop");
    assert_eq!(lab.record(w)["turn"], "ended");
    assert_eq!(lab.unread(w), 1);
    let due = lab.cdamux(&["msg", "due", "--agent", w]);
    assert!(String::from_utf8_lossy(&due.stdout).trim().parse::<u32>().is_ok_and(|s| s > 0), "{due:?}");
    let word = lab.send(ORCH, w, "relay", "rebase");
    assert!(word == "woken" || word == "scheduled", "relay after a held report: {word}");
    wait_until("relay wake with the report", 15, || lab.log(w).matches("📨 2 messages").count() == 2);

    let sock = lab.tmux(&["display-message", "-p", "#{socket_path}"]);
    assert!(
        sock.contains(lab.tmp.path().to_str().unwrap_or("___")),
        "socket {sock} not under temp"
    );
    // `Lab`'s Drop kills the server; wakers still polling (a-dperm) then exit.
}

/// Slice 1.6: a pane that reads nothing gets the wake line once more, then its parent gets
/// one `error`. Times are back-dated on disk instead of waited for.
#[test]
fn a_deaf_pane_is_woken_once_more_then_reported_to_the_parent() {
    let Some(lab) = lab() else { return };
    let w = "a-ddeaf";
    lab.tmux(&["new-session", "-d", "-s", w, "-x", "160", "-y", "30", "sh", "-c", "sleep 600"]);
    lab.record_worker(w);
    assert!(lab.cdamux(&["state", "append", "agents", w, r#"{"turn":"ended"}"#]).status.success());
    let typed =|| lab.tmux(&["capture-pane", "-p", "-t", &format!("={w}:")]).matches("1 message").count();
    let tick = || {
        let _ = std::fs::remove_file(lab.home().join("logs/blocked-alert.stamp"));
        let out = lab
            .cmd(env!("CARGO_BIN_EXE_cdamux"))
            .env("CDAMUX_UNREAD_DELAY_MINS", "1")
            .args(["state", "tick"])
            .output()
            .expect("state tick");
        assert!(out.status.success(), "{out:?}");
    };
    let edit = |file: String, key: &str| {
        let path = lab.home().join(file);
        let mut v: Value = serde_json::from_str(std::fs::read_to_string(&path).unwrap().trim()).unwrap();
        v[key] = Value::from(v[key].as_u64().unwrap() - 120);
        std::fs::write(&path, format!("{v}\n")).unwrap();
    };
    let alerts = || {
        std::fs::read_to_string(lab.home().join(format!("inbox/{ORCH}.jsonl")))
            .unwrap_or_default()
            .matches("cdamux-unread")
            .count()
    };

    lab.send(ORCH, w, "relay", "rebase");
    wait_until("first wake line", 15, || typed() == 1);
    tick();
    assert_eq!((typed(), alerts()), (1, 0), "not overdue yet");

    edit(format!("inbox/{w}.jsonl"), "ts");
    quiet_windows(1);
    tick();
    wait_until("second wake line", 15, || typed() == 2);
    assert_eq!(alerts(), 0);

    edit(format!("inbox/{w}.watch"), "rewake");
    tick();
    assert_eq!(alerts(), 1);
    quiet_windows(1);
    tick();
    assert_eq!((typed(), alerts(), lab.unread(w)), (2, 1, 1), "one repeat, one alert, one message");

    // Both rules off: the watcher has nothing to do and returns.
    let out = lab
        .cmd(env!("CARGO_BIN_EXE_cdamux"))
        .env("CDAMUX_UNREAD_DELAY_MINS", "0")
        .env("CDAMUX_IDLE_DELAY_MINS", "0")
        .args(["state", "watch"])
        .output()
        .expect("state watch");
    assert!(out.status.success(), "{out:?}");
}

/// ADR-023 rule 1, guards F5 and F2: a human typing through an attached tmux client holds
/// the wake line; once the keys stop it fires after the presence window, never later than
/// presence + quiet; with the client gone the pane-quiet rule alone decides again.
#[test]
fn presence_holds_the_wake_while_a_client_types() {
    let Some(lab) = lab() else { return };
    let w = "a-dpresent";
    lab.worker(w, "ready");
    lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit"}"#);
    lab.hook(w, r#"{"hook_event_name":"Stop"}"#);
    lab.attach_client("viewer", w);
    lab.keystroke("viewer");

    // F2: a due answer under continuous keystrokes, for longer than presence + quiet. Keys
    // come further apart than the pane-quiet window, so only presence holds the wake.
    assert_eq!(lab.send("a-dasker", w, "ask", "which db?"), "scheduled");
    let typing = Instant::now();
    let mut last_key = typing;
    while typing.elapsed() < Duration::from_secs(PRESENCE + QUIET + 3) {
        lab.keystroke("viewer");
        last_key = Instant::now();
        std::thread::sleep(Duration::from_millis(QUIET * 1000 + 500));
        assert_eq!(lab.log(w), "", "pasted while the human types");
    }
    // F5: no paste until the presence window after the last key, then within presence + quiet.
    wait_until("wake after the keys stop", PRESENCE + QUIET + 10, || lab.log(w).contains("📨 1 message"));
    let waited = last_key.elapsed();
    // client_activity has one-second resolution.
    assert!(waited >= Duration::from_secs(PRESENCE - 1), "woke {waited:?} after the last key");
    assert!(waited <= Duration::from_secs(PRESENCE + QUIET + 2), "woke {waited:?} after the last key");
    assert!(lab.log(w).trim().ends_with("📨 1 message"), "body typed: {}", lab.log(w));
    lab.hook(w, r#"{"hook_event_name":"UserPromptSubmit","prompt":"📨 1 message"}"#);
    lab.hook(w, r#"{"hook_event_name":"Stop"}"#);
    assert_eq!(lab.unread(w), 0);

    // One `presence_held` per process for the whole hold (the `msg send`, then its waker),
    // not one per waker poll.
    assert_eq!(lab.presence_held_logs(), 2, "{}", lab.hooks_log());

    // No attached client: today's rule (pane quiet only), even right after typing.
    lab.keystroke("viewer");
    lab.tmux(&["kill-session", "-t", "=viewer"]);
    wait_until("client detached", 10, || lab.tmux(&["list-clients", "-t", &format!("={w}")]).trim().is_empty());
    lab.send(ORCH, w, "relay", "rebase");
    wait_until("wake without a client", QUIET + 10, || lab.log(w).matches("📨 1 message").count() == 2);
    assert_eq!(lab.presence_held_logs(), 2, "held without a client: {}", lab.hooks_log());
}

/// ADR-023 rule 1 on `say`: a prompt held by presence is never left queued until some
/// later turn end. A background drain retry pastes it once the keys stop, both when `say`
/// queued it and when the turn-end drain (the real `Stop` hook) was held. Nothing here
/// calls `msg drain` by hand.
#[test]
fn presence_held_say_is_pasted_after_the_hold() {
    let Some(lab) = lab() else { return };
    let o = "a-dosay";
    lab.pane(o, "ready");
    let rec = format!(
        r#"{{"id":"{o}","client":"claude","host":"{o}","role":"orchestrator","status":"idle","turn":"ended"}}"#
    );
    assert!(lab.cdamux(&["state", "append", "agents", o, &rec]).status.success());
    lab.attach_client("viewer", o);

    // `say` while the human types: queued at once, pasted after the hold.
    lab.keystroke("viewer");
    let last_key = Instant::now();
    assert!(lab.say(o, "alice", "held-say").ends_with("queued"));
    wait_until("say pasted after the hold", PRESENCE + 10, || lab.log(o).contains("[alice] held-say"));
    assert!(last_key.elapsed() >= Duration::from_secs(PRESENCE - 1), "pasted {:?} after the key", last_key.elapsed());

    // Queued mid-turn; the turn ends while the human types (a turn shorter than the hold):
    // the Stop hook's drain is held, its retry pastes the prompt once the keys stop.
    // The paste is logged before the drain process marks the record: wait for the write.
    wait_until("a paste marks the orchestrator working", 10, || lab.record(o)["status"] == "working");
    assert!(lab.say(o, "bob", "after-turn").ends_with("queued"));
    lab.keystroke("viewer");
    lab.hook(o, r#"{"hook_event_name":"Stop"}"#);
    assert_eq!(lab.record(o)["status"], "idle");
    assert!(!lab.log(o).contains("after-turn"), "drained while the human types");
    wait_until("drain retry pasted", PRESENCE + 10, || lab.log(o).contains("[bob] after-turn"));
}

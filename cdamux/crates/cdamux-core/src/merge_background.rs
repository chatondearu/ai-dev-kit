//! `cdamux merge --background` (PLAN-factory-throughput slice 1.2): a merge that does not
//! depend on how long an agent client lets one command run.
//!
//! [`start`] detaches a supervisor in its own session and returns. The supervisor
//! ([`supervise`]) runs the ordinary blocking `cdamux merge` as its child, so lock, gates and
//! verify are the same, and sends the caller (`$CDAMUX_AGENT_ID`) one result message. Being
//! the parent, it also reports a merge that was signalled or killed.

use crate::merge::{run_in, SignalFlag};
use crate::msg;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Message text bound, well under [`msg::MAX_MSG_BYTES`] with the envelope and the log path.
const TEXT_MAX: usize = 1200;

fn caller() -> Option<String> {
    std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty())
}

/// Start the supervisor of `merge <repo> <pr> <flags>` and print where the result goes.
/// `repo` is the main checkout. Exit code of the `--background` call.
pub fn start(repo: &Path, pr: u64, flags: &[String]) -> u8 {
    match spawn_supervisor(repo, pr, flags) {
        Ok((pid, log)) => {
            let to = match caller() {
                Some(id) if msg::resolve_agent_id(&id).is_ok() => format!("result message to {id}"),
                Some(id) => format!("no agent record for {id}, so no message: read the log"),
                None => "no CDAMUX_AGENT_ID, so no message: read the log".to_string(),
            };
            println!("merge-lock: PR #{pr} merging in the background (pid {pid}, log {}); {to}", log.display());
            0
        }
        Err(e) => {
            eprintln!("merge-lock: PR #{pr} not merged: cannot start the background merge: {e}");
            crate::merge::EXIT_REFUSED
        }
    }
}

fn spawn_supervisor(repo: &Path, pr: u64, flags: &[String]) -> io::Result<(u32, PathBuf)> {
    let orch = repo.join(".orch");
    crate::orch_dir::create(&orch)?;
    let log = orch.join(format!("merge-pr{pr}-{}.log", std::process::id()));
    let out = OpenOptions::new().create(true).write(true).truncate(true).open(&log)?;
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.args(["merge", "--supervise"])
        .arg(&log)
        .arg("--repo")
        .arg(repo)
        .arg(pr.to_string())
        .args(flags)
        .current_dir(repo)
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out);
    let max_fd = msg::open_fd_limit();
    // A new session: a client that kills its command's process group, or closes its terminal,
    // does not reach the merge. No fd of the caller stays open, so it sees end of output.
    // SAFETY: the closure only calls setsid and close_range/fcntl, all async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            msg::mark_fds_cloexec_from_3(max_fd);
            Ok(())
        });
    }
    Ok((cmd.spawn()?.id(), log))
}

/// Body of the detached process: run the blocking merge, forward signals to it, report once.
/// Its stdout and stderr are `log`.
pub fn supervise(repo: &Path, pr: u64, flags: &[String], log: &Path) -> u8 {
    let _signals = SignalFlag::install();
    let ran = run_child(repo, pr, flags);
    let (kind, text) = match ran {
        Ok(status) => {
            let signal = status.signal().or_else(|| status.code().filter(|c| *c > 128).map(|c| c - 128));
            let state = signal.map(|_| {
                let view = run_in(repo, "gh", &["pr", "view", &pr.to_string(), "--json", "state", "-q", ".state"]);
                if view.ok && !view.line().is_empty() { view.line().to_string() } else { "unknown".to_string() }
            });
            let output = fs::read(log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            result(pr, status.code(), signal, state.as_deref(), &output)
        }
        Err(e) => ("error", format!("PR #{pr} not merged: cannot run the merge: {e}")),
    };
    let name = repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = bounded(&format!("{name}: {text}"));
    println!("merge-lock: result ({kind}): {text}");
    if let Some(to) = caller() {
        // The sender is not an agent: a `done` / `error` must not set the caller's own status.
        let sent = msg::msg_send(&format!("merge-pr{pr}"), &to, kind, &text, Some(&log.display().to_string()), None);
        if let Err(e) = sent {
            println!("merge-lock: result message to {to} not sent: {e}");
            return crate::merge::EXIT_REFUSED;
        }
    }
    0
}

fn run_child(repo: &Path, pr: u64, flags: &[String]) -> io::Result<std::process::ExitStatus> {
    let mut child = Command::new(std::env::current_exe()?)
        .args(["merge", "--repo"])
        .arg(repo)
        .arg(pr.to_string())
        .args(flags)
        .stdin(Stdio::null())
        .spawn()?;
    let mut forwarded = false;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if let Some(sig) = SignalFlag::caught().filter(|_| !forwarded) {
            forwarded = true;
            // SAFETY: the child is not reaped yet, so its pid is still its own.
            unsafe { libc::kill(child.id() as libc::pid_t, sig) };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Message kind and text for a merge that ended with `code` (or was stopped by `signal`,
/// `state` then being the PR state GitHub reports). `log` is the merge output.
fn result(pr: u64, code: Option<i32>, signal: Option<i32>, state: Option<&str>, log: &str) -> (&'static str, String) {
    let last = log.lines().rev().find_map(|l| l.strip_prefix("merge-lock: "));
    if let Some(sig) = signal {
        let state = state.unwrap_or("unknown");
        let kind = if state == "MERGED" { "done" } else { "error" };
        return (kind, format!("PR #{pr} merge interrupted by signal {sig}; PR state: {state}"));
    }
    if code == Some(0) {
        // By number: the board reconcile that follows may merge its own PR into the same log.
        let mine = format!("merge-lock: merged PR #{pr} ");
        let line = log.lines().find(|l| l.starts_with(&mine)).and_then(|l| l.strip_prefix("merge-lock: "));
        return ("done", line.map_or_else(|| format!("merged PR #{pr}"), str::to_string));
    }
    let text = match last {
        Some(l) if l.starts_with(&format!("PR #{pr} not merged")) => l.to_string(),
        Some(l) => format!("PR #{pr} not merged: {l}"),
        None => format!("PR #{pr} not merged: exit {}, see the log", code.unwrap_or(-1)),
    };
    ("error", text)
}

/// `text` without control characters, at most [`TEXT_MAX`] bytes once JSON-escaped, which is
/// how the message line is measured.
fn bounded(text: &str) -> String {
    let mut out = String::new();
    let mut escaped = 0;
    for c in text.chars().map(|c| if c.is_control() { ' ' } else { c }) {
        escaped += if matches!(c, '"' | '\\') { 2 } else { c.len_utf8() };
        if escaped > TEXT_MAX {
            break;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_names_the_outcome_and_its_cause() {
        let log = "merge-lock: verify (x): true\nmerge-lock: merged PR #7 (a at abc, --rebase)\norch: reconcile\n";
        assert_eq!(result(7, Some(0), None, None, log), ("done", "merged PR #7 (a at abc, --rebase)".into()));
        let reconciled = format!("{log}merge-lock: merged PR #8 (board/reconcile-x at def, --rebase)\n");
        assert_eq!(result(7, Some(0), None, None, &reconciled).1, "merged PR #7 (a at abc, --rebase)");
        let other = "merge-lock: merged PR #70 (b at def, --rebase)\n";
        assert_eq!(result(7, Some(0), None, None, other).1, "merged PR #7");
        let red = "merge-lock: PR #7 not merged: checks red on the head abc\n";
        assert_eq!(result(7, Some(1), None, None, red), ("error", red.trim().strip_prefix("merge-lock: ").unwrap().into()));
        let held = "merge-lock: /r/.orch/merge.lock still held (ORCH_MERGE_LOCK_WAIT)\n";
        assert_eq!(result(7, Some(75), None, None, held).1, "PR #7 not merged: /r/.orch/merge.lock still held (ORCH_MERGE_LOCK_WAIT)");
        assert_eq!(result(7, Some(101), None, None, "boom").1, "PR #7 not merged: exit 101, see the log");
        assert_eq!(result(7, None, Some(9), Some("OPEN"), "").0, "error");
        assert_eq!(result(7, Some(143), Some(15), Some("MERGED"), "").0, "done");
    }

    #[test]
    fn message_text_is_bounded_and_printable() {
        let out = bounded(&format!("a\u{1b}[31m{}", "é".repeat(2000)));
        assert!(out.len() <= TEXT_MAX && out.starts_with("a [31mé"), "{out}");
        let quoted = serde_json::to_string(&bounded(&"\"\\".repeat(2000))).unwrap();
        assert!(quoted.len() <= TEXT_MAX + 2, "{}", quoted.len());
    }
}

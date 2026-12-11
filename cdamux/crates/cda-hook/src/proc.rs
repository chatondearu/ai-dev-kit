//! Child processes with a deadline, the way the node hooks ran them (`execFileSync` with a
//! `timeout`): stdin written and stdout read on threads so a child that never reads or
//! floods a pipe cannot block the deadline.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub enum Ran {
    /// Exited; `None` when killed by a signal. `stdout` is empty unless captured.
    Exit(Option<i32>, String),
    TimedOut,
    /// The program is not there (node's `ENOENT`).
    Missing,
    /// Could not be spawned or waited on for another reason.
    Failed,
}

impl Ran {
    /// Exited 0.
    pub fn ok(&self) -> bool {
        matches!(self, Ran::Exit(Some(0), _))
    }
}

/// Run `prog args` with `stdin` (else /dev/null), stderr discarded, stdout captured when
/// `capture`; killed past `timeout_ms`.
pub fn run(prog: &str, args: &[&str], stdin: Option<&str>, capture: bool, timeout_ms: u64) -> Ran {
    let spawned = Command::new(prog)
        .args(args)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(if capture { Stdio::piped() } else { Stdio::null() })
        .stderr(Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ran::Missing,
        Err(_) => return Ran::Failed,
    };
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let input = input.to_string();
        std::thread::spawn(move || pipe.write_all(input.as_bytes()));
    }
    let out = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });
    let start = Instant::now();
    let deadline = Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = out.and_then(|t| t.join().ok()).unwrap_or_default();
                return Ran::Exit(status.code(), stdout);
            }
            Ok(None) if start.elapsed() < deadline => std::thread::sleep(Duration::from_millis(2)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran::TimedOut;
            }
            Err(_) => return Ran::Failed,
        }
    }
}

/// Trimmed stdout of a run that exited 0 (node's `execFileSync(…).trim()`, which throws
/// otherwise).
pub fn output(prog: &str, args: &[&str], timeout_ms: u64) -> Option<String> {
    match run(prog, args, None, true, timeout_ms) {
        Ran::Exit(Some(0), out) => Some(crate::js::trim(&out).to_string()),
        _ => None,
    }
}

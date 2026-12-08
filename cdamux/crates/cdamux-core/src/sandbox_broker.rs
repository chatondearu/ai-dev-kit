//! Broker of a sandboxed worker (ADR-019 amendment 2026-12-08 (c)): the cdamux supervisor
//! listens on a unix socket in the worker's own run dir, outside the sandbox. The Seatbelt
//! profile lets the worker reach only that socket, and `$CDAMUX_HOME` stays read-only in the
//! sandbox, so every cdamux write of the worker goes through here, run by cdamux as that
//! worker (its agent id is fixed by the supervisor, never taken from the request):
//! - `msg …`: `cdamux msg` (inbox, ask / done / report lines);
//! - `worker push|fetch|pr-create …`: the hardened git helpers (`worker_git.rs`), from the
//!   caller's cwd when it lies in the worktree;
//! - `hook <status.js|session-start.js>`: the cdamux status hook with the client's payload
//!   on stdin, minus its transcript paths.
//! Anything else is refused. One JSON request per connection, one JSON response.

use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

/// Largest request the broker reads (a hook payload, a message).
const MAX_REQUEST: u64 = 1 << 20;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrokerRequest {
    pub op: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub stdin: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct BrokerResponse {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Who the broker acts for and with what.
#[derive(Debug, Clone)]
pub struct BrokerConfig {
    pub agent_id: String,
    /// cdamux's own binary (absolute).
    pub cdamux: PathBuf,
    /// The worker's canonical worktree.
    pub worktree: PathBuf,
    /// Directory of the cdamux hooks (`status.js`, `session-start.js`) and the node to run them.
    pub hooks_dir: PathBuf,
    pub node: PathBuf,
}

fn refuse(why: &str) -> BrokerResponse {
    BrokerResponse { code: 2, stdout: String::new(), stderr: format!("cdamux broker: {why}\n") }
}

/// Hook payload without the fields that name a file for cdamux to read (a transcript):
/// the worker controls the payload it sends.
fn sanitize_payload(raw: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(serde_json::Value::Object(mut m)) => {
            m.retain(|k, _| !k.to_ascii_lowercase().contains("transcript"));
            serde_json::Value::Object(m).to_string()
        }
        _ => "{}".into(),
    }
}

/// The caller's cwd when it is a directory inside the worktree (canonical), else the root.
fn safe_cwd(cfg: &BrokerConfig, cwd: Option<&str>) -> PathBuf {
    cwd.and_then(|c| Path::new(c).canonicalize().ok())
        .filter(|c| c.starts_with(&cfg.worktree) && c.is_dir())
        .unwrap_or_else(|| cfg.worktree.clone())
}

/// Why `msg` args are refused: only the worker's own `send` / `read` / `due`, never another
/// identity (`--from` forges the sender, `--agent` reads another inbox; `answer`, `wake`,
/// `say-drain` act for others). clap takes no abbreviated long options here.
fn msg_reason(args: &[String]) -> Option<String> {
    if !matches!(args.first().map(String::as_str), Some("send" | "read" | "due")) {
        return Some("only msg send|read|due".into());
    }
    args.iter()
        .find(|a| ["--from", "--agent"].iter().any(|f| *a == f || a.starts_with(&format!("{f}="))))
        .map(|a| format!("msg {a} is not allowed: a worker speaks and reads as itself"))
}

/// What `req` runs: program, args, cwd, stdin; `Err` when refused.
fn plan(cfg: &BrokerConfig, req: &BrokerRequest) -> Result<(PathBuf, Vec<String>, PathBuf, Option<String>), String> {
    match req.op.as_str() {
        "msg" => match msg_reason(&req.args) {
            Some(why) => Err(why),
            None => Ok((cfg.cdamux.clone(), [vec!["msg".to_string()], req.args.clone()].concat(), cfg.worktree.clone(), None)),
        },
        "worker" => match req.args.first().map(String::as_str) {
            Some("push" | "fetch" | "pr-create") => Ok((
                cfg.cdamux.clone(),
                [vec!["worker".to_string()], req.args.clone()].concat(),
                safe_cwd(cfg, req.cwd.as_deref()),
                None,
            )),
            _ => Err("only worker push|fetch|pr-create".into()),
        },
        "hook" => match req.args.as_slice() {
            [s] if s == "status.js" || s == "session-start.js" => Ok((
                cfg.node.clone(),
                vec![cfg.hooks_dir.join(s).to_string_lossy().into_owned()],
                cfg.worktree.clone(),
                Some(sanitize_payload(req.stdin.as_deref().unwrap_or(""))),
            )),
            _ => Err("only hook status.js|session-start.js".into()),
        },
        other => Err(format!("unknown op {other:?}")),
    }
}

/// Run one request as the worker.
pub fn handle(cfg: &BrokerConfig, req: &BrokerRequest) -> BrokerResponse {
    let (prog, args, cwd, stdin) = match plan(cfg, req) {
        Ok(p) => p,
        Err(why) => return refuse(&why),
    };
    let mut cmd = Command::new(&prog);
    cmd.args(&args)
        .current_dir(&cwd)
        .env("CDAMUX_AGENT_ID", &cfg.agent_id)
        .env_remove("CDAMUX_BROKER")
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return refuse(&format!("cannot run {}: {e}", prog.display())),
    };
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(input.as_bytes());
    }
    match child.wait_with_output() {
        Ok(out) => BrokerResponse {
            code: out.status.code().unwrap_or(1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        },
        Err(e) => refuse(&e.to_string()),
    }
}

fn serve(cfg: &BrokerConfig, stream: UnixStream) -> io::Result<()> {
    let mut line = String::new();
    BufReader::new(stream.try_clone()?).take(MAX_REQUEST).read_line(&mut line)?;
    let resp = match serde_json::from_str::<BrokerRequest>(&line) {
        Ok(req) => handle(cfg, &req),
        Err(e) => refuse(&format!("bad request: {e}")),
    };
    let mut w = stream;
    w.write_all(serde_json::to_string(&resp).unwrap_or_default().as_bytes())?;
    w.write_all(b"\n")
}

/// Listen on `sock` (replacing a stale socket file, 0600) and serve on a background thread.
pub fn start_broker(sock: &Path, cfg: BrokerConfig) -> io::Result<()> {
    let _ = std::fs::remove_file(sock);
    let listener = UnixListener::bind(sock)?;
    std::fs::set_permissions(sock, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let c = cfg.clone();
            thread::spawn(move || {
                let _ = serve(&c, conn);
            });
        }
    });
    Ok(())
}

/// Client side (inside the sandbox): send `req` to the broker at `sock`.
pub fn broker_call(sock: &Path, req: &BrokerRequest) -> io::Result<BrokerResponse> {
    let mut s = UnixStream::connect(sock)?;
    s.write_all(serde_json::to_string(req)?.as_bytes())?;
    s.write_all(b"\n")?;
    let mut line = String::new();
    BufReader::new(s).take(64 << 20).read_line(&mut line)?;
    serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake cdamux / node that prints its args, cwd, agent id and stdin.
    fn fake(dir: &Path) -> PathBuf {
        let p = dir.join("fake");
        std::fs::write(&p, "#!/bin/sh\necho \"args=$* cwd=$(pwd -P) id=$CDAMUX_AGENT_ID broker=${CDAMUX_BROKER:-none}\"\ncat\n").unwrap();
        std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn broker_runs_only_its_ops_as_its_worker() {
        let t = tempfile::tempdir().unwrap();
        let wt = t.path().join("wt");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        let wt = wt.canonicalize().unwrap();
        let f = fake(t.path());
        let cfg = BrokerConfig { agent_id: "a-w1".into(), cdamux: f.clone(), worktree: wt.clone(), hooks_dir: t.path().into(), node: f };
        let sock = t.path().join("b.sock");
        start_broker(&sock, cfg).unwrap();
        let call = |op: &str, args: &[&str], cwd: Option<&Path>, stdin: Option<&str>| {
            let req = BrokerRequest {
                op: op.into(),
                args: args.iter().map(|s| s.to_string()).collect(),
                cwd: cwd.map(|c| c.to_string_lossy().into_owned()),
                stdin: stdin.map(str::to_string),
            };
            broker_call(&sock, &req).unwrap()
        };
        let r = call("msg", &["send", "--to", "a-p", "--kind", "done", "ok"], None, None);
        assert_eq!(r.code, 0, "{r:?}");
        assert!(r.stdout.contains("args=msg send --to a-p") && r.stdout.contains("id=a-w1") && r.stdout.contains("broker=none"), "{}", r.stdout);
        let r = call("worker", &["push"], Some(&wt.join("src")), None);
        assert!(r.stdout.contains(&format!("cwd={}", wt.join("src").display())), "helper runs from the caller's worktree cwd: {}", r.stdout);
        let r = call("worker", &["fetch"], Some(t.path()), None);
        assert!(r.stdout.contains(&format!("cwd={} ", wt.display())), "a cwd outside the worktree falls back to its root: {}", r.stdout);
        let r = call("hook", &["status.js"], None, Some(r#"{"hook_event_name":"Stop","transcript_path":"/Users/x/.ssh/id_rsa","sessionId":"s1"}"#));
        assert!(r.stdout.contains("sessionId") && !r.stdout.contains("transcript"), "payload sanitized: {}", r.stdout);
        for (op, args) in [
            ("worker", vec!["kill", "x"]),
            ("hook", vec!["../evil.js"]),
            ("state", vec!["set"]),
            ("sh", vec![]),
            ("worker", vec![]),
            ("msg", vec!["send", "--to", "a-p", "--from", "a-orch", "x"]),
            ("msg", vec!["send", "--to", "a-p", "--from=a-orch", "x"]),
            ("msg", vec!["read", "--agent", "a-orch", "--ack"]),
            ("msg", vec!["answer", "m-1", "--from", "human", "ok"]),
            ("msg", vec!["wake", "a-orch"]),
            ("msg", vec!["say-drain", "a-orch"]),
        ] {
            let r = call(op, &args, None, None);
            assert_eq!(r.code, 2, "{op} {args:?}: {r:?}");
        }
        // Not JSON: refused, the broker keeps serving.
        let mut s = UnixStream::connect(&sock).unwrap();
        s.write_all(b"rm -rf /\n").unwrap();
        let mut out = String::new();
        BufReader::new(s).read_line(&mut out).unwrap();
        assert!(out.contains("bad request"), "{out}");
        assert_eq!(call("msg", &["due"], None, None).code, 0);
    }
}

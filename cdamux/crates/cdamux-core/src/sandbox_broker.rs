//! Broker of a sandboxed worker (ADR-019 amendment 2026-12-08 (c)): the cdamux supervisor
//! listens on a unix socket in the worker's own run dir, outside the sandbox. The Seatbelt
//! profile lets the worker reach only that socket, and `$CDAMUX_HOME` stays read-only in the
//! sandbox, so every cdamux write of the worker goes through here, run by cdamux as that
//! worker (its agent id is fixed by the supervisor, never taken from the request):
//! - `msg …`: `cdamux msg` (inbox, ask / done / report lines);
//! - `worker push|fetch|pr-create …`: the hardened git helpers (`worker_git.rs`), from the
//!   caller's cwd when it lies in the worktree;
//! - `worker gh-read …`: allowlisted GitHub reads of the worker's own repo, when its project
//!   is granted them (`worker_gh.rs`);
//! - `worker note …`: allowlisted `fluffmind note` calls on the project's vault folder, when
//!   granted (`worker_note.rs`);
//! - `hook <status|session-start>`: `cda-hook status|session-start` with the client's payload
//!   on stdin, minus its transcript paths (the `.js` names of workers rendered before PRD-533
//!   are read as the same hooks). A `Stop` also records the turn's `usage`: the broker reads
//!   the transcript itself, only under the worker's client home;
//! Anything else is refused. One JSON request per connection, one JSON response.
//! `worker push|pr-create|note` refuse a secret of a known form ([`crate::secrets`]).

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
    /// The `cda-hook` binary the session hooks run as (absolute).
    pub cda_hook: PathBuf,
    /// Dirs a `msg send --ref` may name (the worktree, the worker's temp dir).
    pub ref_dirs: Vec<PathBuf>,
    /// Where the broker keeps its copy of each `--ref` (outside the sandbox's writes): the
    /// recipient reads the copy, so swapping the worker's file for a link later reads nothing.
    pub refs_dir: PathBuf,
    /// The worker's own client state dir: the only place a transcript is read from.
    pub client_home: PathBuf,
}

/// Turn end of a sandboxed worker: count the transcript its `Stop` payload names, read here
/// without following links and only under the worker's own client home (the hook the broker
/// runs gets no path at all). Fail-open.
fn record_usage(cfg: &BrokerConfig, raw: &str) {
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(raw) else { return };
    if payload["hook_event_name"] != "Stop" {
        return;
    }
    let Some(path) = payload["transcript_path"].as_str() else { return };
    let Ok(file) = crate::worker_git::open_nofollow(&cfg.client_home, Path::new(path)) else { return };
    let _ = crate::usage::record_transcript_file(&cfg.agent_id, path, file);
}

/// Largest `--ref` file the broker copies.
const REF_MAX: u64 = 4 << 20;

/// `args` with each `--ref` value replaced by the broker's copy of it, read through the
/// no-follow descriptor chain of [`crate::worker_git::read_nofollow`] from the ref dir that
/// holds it.
fn copy_refs(args: &[String], cwd: &Path, cfg: &BrokerConfig) -> Result<Vec<String>, String> {
    let roots: Vec<PathBuf> = cfg.ref_dirs.iter().filter_map(|d| d.canonicalize().ok()).collect();
    let copy = |value: &str| -> Result<String, String> {
        let abs = cwd.join(value);
        let root = roots.iter().find(|r| abs.starts_with(r)).ok_or_else(|| format!("--ref {value} is outside the worker's dirs"))?;
        let data = crate::worker_git::read_nofollow(root, &abs, REF_MAX).map_err(|e| e.replace("{what}", "--ref"))?;
        crate::paths::create_private_dir(&cfg.refs_dir).map_err(|e| e.to_string())?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let name = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dest = cfg.refs_dir.join(format!("{stamp}-{name}"));
        crate::state::write_atomic(&dest, &data).map_err(|e| e.to_string())?;
        Ok(dest.to_string_lossy().into_owned())
    };
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--ref" && i + 1 < args.len() {
            out.extend(["--ref".to_string(), copy(&args[i + 1])?]);
            i += 2;
            continue;
        }
        match args[i].strip_prefix("--ref=") {
            Some(v) => out.push(format!("--ref={}", copy(v)?)),
            None => out.push(args[i].clone()),
        }
        i += 1;
    }
    Ok(out)
}

/// Kinds a worker sends; `answer` / `relay` belong to orchestrators and humans (an `answer`
/// marks its target idle and hands it a reply as if from them).
const WORKER_KINDS: [&str; 5] = ["ask", "elevate", "done", "error", "report"];

/// Values of `--name v` / `--name=v` in `args`.
fn flag_values(args: &[String], name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            out.extend(args.get(i + 1).cloned());
            i += 2;
            continue;
        }
        if let Some(v) = args[i].strip_prefix(&format!("{name}=")) {
            out.push(v.to_string());
        }
        i += 1;
    }
    out
}

/// The worker's parent (orchestrator) from its agent record, read per request (spawn writes
/// the record after the pane starts).
fn parent_of(agent_id: &str) -> Option<String> {
    let doc = crate::state::state_get(crate::state::StateKind::Agents, agent_id).ok().flatten()?;
    doc["parent"].as_str().filter(|s| !s.is_empty()).map(String::from)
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
/// `say-drain` act for others). A send goes to the worker's `parent` only, with a worker
/// kind, and a `--ref` inside `ref_dirs`. clap takes no abbreviated long options here.
fn msg_reason(args: &[String], parent: Option<&str>, ref_dirs: &[PathBuf], cwd: &Path) -> Option<String> {
    let sub = args.first().map(String::as_str);
    if !matches!(sub, Some("send" | "read" | "due")) {
        return Some("only msg send|read|due".into());
    }
    if let Some(a) = args.iter().find(|a| ["--from", "--agent"].iter().any(|f| *a == f || a.starts_with(&format!("{f}=")))) {
        return Some(format!("msg {a} is not allowed: a worker speaks and reads as itself"));
    }
    if sub != Some("send") {
        return None;
    }
    let to = flag_values(args, "--to");
    if parent.is_none() || to.len() != 1 || Some(to[0].as_str()) != parent {
        return Some(format!("a worker sends only to its parent ({})", parent.unwrap_or("unknown")));
    }
    let kinds = flag_values(args, "--kind");
    if kinds.len() > 1 || kinds.iter().any(|k| !WORKER_KINDS.contains(&k.as_str())) {
        return Some(format!("a worker sends only --kind {}", WORKER_KINDS.join("|")));
    }
    let roots: Vec<PathBuf> = ref_dirs.iter().filter_map(|d| d.canonicalize().ok()).collect();
    let bad_ref = flag_values(args, "--ref").into_iter().find(|r| {
        !cwd.join(r).canonicalize().is_ok_and(|p| roots.iter().any(|d| p.starts_with(d)))
    });
    bad_ref.map(|r| format!("--ref {r} is not a file of the worktree or the worker's temp dir"))
}

/// What `req` runs: program, args, cwd, stdin; `Err` when refused.
fn plan(cfg: &BrokerConfig, req: &BrokerRequest) -> Result<(PathBuf, Vec<String>, PathBuf, Option<String>), String> {
    match req.op.as_str() {
        "msg" => {
            let cwd = safe_cwd(cfg, req.cwd.as_deref());
            match msg_reason(&req.args, parent_of(&cfg.agent_id).as_deref(), &cfg.ref_dirs, &cwd) {
                Some(why) => Err(why),
                None => {
                    let args = copy_refs(&req.args, &cwd, cfg)?;
                    Ok((cfg.cdamux.clone(), [vec!["msg".to_string()], args].concat(), cwd, None))
                }
            }
        }
        "worker" => {
            match req.args.first().map(String::as_str) {
                Some("push" | "fetch" | "pr-create") => {}
                // Refused here already; the grant and the repo are checked by the command.
                Some("gh-read") => drop(crate::worker_gh::parse(&req.args[1..])?),
                Some("note") => drop(crate::worker_note::parse(&req.args[1..])?),
                _ => return Err("only worker push|fetch|pr-create|gh-read|note".into()),
            }
            Ok((
                cfg.cdamux.clone(),
                [vec!["worker".to_string()], req.args.clone()].concat(),
                safe_cwd(cfg, req.cwd.as_deref()),
                None,
            ))
        }
        "hook" => match req.args.as_slice() {
            [s] if matches!(s.strip_suffix(".js").unwrap_or(s), "status" | "session-start") => Ok((
                cfg.cda_hook.clone(),
                vec![s.strip_suffix(".js").unwrap_or(s).to_string()],
                cfg.worktree.clone(),
                Some(sanitize_payload(req.stdin.as_deref().unwrap_or(""))),
            )),
            _ => Err("only hook status|session-start".into()),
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
    if req.op == "hook" {
        record_usage(cfg, req.stdin.as_deref().unwrap_or(""));
    }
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

    /// A fake cdamux / cda-hook that prints its args, cwd, agent id and stdin.
    fn fake(dir: &Path) -> PathBuf {
        let p = dir.join("fake");
        crate::write_exe(&p, "#!/bin/sh\necho \"args=$* cwd=$(pwd -P) id=$CDAMUX_AGENT_ID broker=${CDAMUX_BROKER:-none}\"\ncat\n");
        p
    }

    #[test]
    fn broker_runs_only_its_ops_as_its_worker() {
        let _g = crate::paths::env_lock();
        let t = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", t.path().join("cdh"));
        crate::state::state_set(crate::state::StateKind::Agents, "a-w1", &serde_json::json!({"id": "a-w1", "role": "worker", "parent": "a-p"})).unwrap();
        let wt = t.path().join("wt");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::write(wt.join("report.md"), "r").unwrap();
        std::fs::write(t.path().join("outside.md"), "o").unwrap();
        let wt = wt.canonicalize().unwrap();
        let f = fake(t.path());
        let cfg = BrokerConfig {
            agent_id: "a-w1".into(),
            cdamux: f.clone(),
            worktree: wt.clone(),
            cda_hook: f,
            ref_dirs: vec![wt.clone()],
            refs_dir: t.path().join("refs"),
            client_home: t.path().join("home"),
        };
        // A Stop counts the transcript of the client home, not a file or a link elsewhere.
        std::fs::create_dir_all(t.path().join("home/projects")).unwrap();
        let line = |id: &str| format!("{}\n", serde_json::json!({"message": {"id": id, "model": "m", "usage": {"input_tokens": 3, "output_tokens": 4}}}));
        std::fs::write(t.path().join("home/projects/t.jsonl"), line("in")).unwrap();
        std::fs::write(t.path().join("other.jsonl"), line("out")).unwrap();
        std::os::unix::fs::symlink(t.path().join("other.jsonl"), t.path().join("home/projects/link.jsonl")).unwrap();
        let stop = |name: &str| serde_json::json!({"hook_event_name": "Stop", "transcript_path": t.path().join(name)}).to_string();
        let used = || -> Vec<serde_json::Value> {
            crate::log::read_since(&crate::log::log_dir().unwrap(), 0).into_iter().filter(|e| e["type"] == "usage").collect()
        };
        for name in ["other.jsonl", "home/projects/link.jsonl", "home/../other.jsonl"] {
            record_usage(&cfg, &stop(name));
        }
        assert!(used().is_empty(), "{:?}", used());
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
        // A sandboxed worker's `Stop` reaches the count through the broker.
        call("hook", &["status"], None, Some(&stop("home/projects/t.jsonl")));
        let got = used();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0]["data"]["turn_id"].as_str(), got[0]["data"]["role"].as_str()), (Some("in"), Some("worker")));
        let r = call("msg", &["send", "--to", "a-p", "--kind", "done", "ok"], None, None);
        assert_eq!(r.code, 0, "{r:?}");
        let in_wt = format!("--ref={}", wt.join("report.md").display());
        let r = call("msg", &["send", "--to=a-p", "--kind=ask", &in_wt, "q"], None, None);
        assert_eq!(r.code, 0, "a ref in the worktree: {r:?}");
        // The recipient gets the broker's copy (no later link swap reaches it).
        let refs = t.path().join("refs");
        assert!(r.stdout.contains(&format!("--ref={}", refs.display())), "{}", r.stdout);
        let copied = std::fs::read_dir(&refs).unwrap().flatten().next().unwrap().path();
        assert_eq!(std::fs::read_to_string(copied).unwrap(), "r");
        std::os::unix::fs::symlink(t.path().join("outside.md"), wt.join("link.md")).unwrap();
        let link = format!("--ref={}", wt.join("link.md").display());
        assert_eq!(call("msg", &["send", "--to=a-p", &link, "q"], None, None).code, 2, "a ref that is a link");
        let r = call("msg", &["send", "--to", "a-p", "--kind", "done", "ok"], None, None);
        assert!(r.stdout.contains("args=msg send --to a-p") && r.stdout.contains("id=a-w1") && r.stdout.contains("broker=none"), "{}", r.stdout);
        let r = call("worker", &["push"], Some(&wt.join("src")), None);
        assert!(r.stdout.contains(&format!("cwd={}", wt.join("src").display())), "helper runs from the caller's worktree cwd: {}", r.stdout);
        let r = call("worker", &["fetch"], Some(t.path()), None);
        assert!(r.stdout.contains(&format!("cwd={} ", wt.display())), "a cwd outside the worktree falls back to its root: {}", r.stdout);
        let r = call("worker", &["gh-read", "pr", "view", "1"], None, None);
        assert!(r.stdout.contains("args=worker gh-read pr view 1 ") && r.stdout.contains("id=a-w1"), "{}", r.stdout);
        let r = call("worker", &["note", "read", "foam/index"], None, None);
        assert!(r.stdout.contains("args=worker note read foam/index ") && r.stdout.contains("id=a-w1"), "{}", r.stdout);
        let r = call("hook", &["status"], None, Some(r#"{"hook_event_name":"Stop","transcript_path":"/Users/x/.ssh/id_rsa","sessionId":"s1"}"#));
        assert!(r.stdout.contains("args=status ") && r.stdout.contains("sessionId") && !r.stdout.contains("transcript"), "payload sanitized: {}", r.stdout);
        // A worker rendered before PRD-533 still names the script.
        let r = call("hook", &["session-start.js"], None, Some("{}"));
        assert!(r.stdout.contains("args=session-start "), "{}", r.stdout);
        for (op, args) in [
            ("worker", vec!["kill", "x"]),
            ("hook", vec!["../evil.js"]),
            ("hook", vec!["push-guard"]),
            ("hook", vec!["status", "x"]),
            ("state", vec!["set"]),
            ("sh", vec![]),
            ("worker", vec![]),
            ("worker", vec!["gh-read"]),
            ("worker", vec!["gh-read", "api", "user"]),
            ("worker", vec!["gh-read", "pr", "merge", "1"]),
            ("worker", vec!["gh-read", "pr", "view", "1", "--repo", "o/other"]),
            ("worker", vec!["note"]),
            ("worker", vec!["note", "restore", "foam/a", "1", "--expect", "h"]),
            ("worker", vec!["note", "read", "foam/a", "--vault", "other"]),
            ("msg", vec!["send", "--to", "a-p", "--from", "a-orch", "x"]),
            ("msg", vec!["send", "--to", "a-p", "--from=a-orch", "x"]),
            ("msg", vec!["read", "--agent", "a-orch", "--ack"]),
            ("msg", vec!["answer", "m-1", "--from", "human", "ok"]),
            ("msg", vec!["wake", "a-orch"]),
            ("msg", vec!["say-drain", "a-orch"]),
            // Only to its parent, only worker kinds, refs only in its own dirs (review of #506).
            ("msg", vec!["send", "--to", "a-other", "x"]),
            ("msg", vec!["send", "--to", "a-p", "--to", "a-other", "x"]),
            ("msg", vec!["send", "--to", "a-p", "--kind", "answer", "x"]),
            ("msg", vec!["send", "--to", "a-p", "--kind=relay", "x"]),
            ("msg", vec!["send", "--to", "a-p", "--ref", "/etc/passwd", "x"]),
            ("msg", vec!["send", "--to", "a-p", "--ref", "../outside.md", "x"]),
            ("msg", vec!["send", "x"]),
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
        std::env::remove_var("CDAMUX_HOME");
    }
}

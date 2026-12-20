//! `cdamux acp run`: the pane bridge of an `acp` worker (ADR-030). It runs the ACP CLI as a
//! child (its command is already wrapped in the cdamux sandbox, the bridge itself stays
//! outside so it can write the log), drives the session with [`crate::acp`] and prints a
//! minimal transcript. Every line typed into the pane (the first prompt file, then ADR-018
//! wake lines) becomes one `session/prompt` turn; the agent's end gives `agent.exit`.

use crate::acp::{self, AcpConfig, Conn, Failure, Session};
use crate::log::NewEvent;
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// What the pane decides before the agent starts.
#[derive(Debug, Clone, Default)]
pub struct RunOpts {
    /// Agent command and arguments (the sandbox wrapper, then the CLI).
    pub argv: Vec<String>,
    /// File holding the first prompt (the worker preamble and task).
    pub prompt_file: Option<PathBuf>,
    /// Resume this agent session (`session/load`) instead of opening a new one.
    pub session: Option<String>,
    pub cfg: AcpConfig,
}

/// Serve one open agent: the first prompt, then every line of `input`, until `input` ends or
/// a turn fails. Returns the class of the final `agent.exit`.
pub fn serve<R: BufRead, W: Write>(
    reader: R,
    writer: W,
    opts: &RunOpts,
    input: impl BufRead,
    emit: &mut dyn FnMut(NewEvent),
    show: &mut dyn FnMut(&str),
) -> &'static str {
    let cfg = &opts.cfg;
    let session = opts.session.clone().map_or(Session::New, Session::Load);
    let mut conn = match Conn::open(reader, writer, cfg, &session, emit, show) {
        Ok(c) => c,
        Err(f) => return acp::exit(cfg, opts.session.as_deref(), &Err(f), emit),
    };
    show(&format!("[acp] session {} ready\n", conn.session_id.as_deref().unwrap_or("?")));
    // What the agent can do, for whoever reads the agent record (resume, fork).
    if let (Some(id), Ok(caps)) = (&cfg.agent, serde_json::to_value(conn.caps)) {
        let _ = crate::state_append(crate::StateKind::Agents, id, &json!({ "acp": caps }));
    }

    let first = opts.prompt_file.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
    let prompts = first.into_iter().chain(input.lines().map_while(Result::ok));
    let mut last: Result<String, Failure> = Ok("end_turn".into());
    for prompt in prompts {
        if prompt.trim().is_empty() {
            continue;
        }
        show(&format!("\n> {}\n", prompt.lines().next().unwrap_or_default()));
        last = conn.prompt(cfg, &prompt, emit, show);
        show("\n");
        if last.is_err() {
            break;
        }
    }
    acp::exit(cfg, conn.session_id.as_deref(), &last, emit)
}

/// Start the agent child and [`serve`] it with the pane's stdin and stdout. Returns the
/// process exit code: 0 when the last turn ended by itself, else 1.
pub fn run(opts: &RunOpts) -> i32 {
    let Some((exe, args)) = opts.argv.split_first() else {
        eprintln!("acp run: no agent command after `--`");
        return 2;
    };
    let mut child = match Command::new(exe).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("acp run: cannot start {exe}: {e}");
            return 1;
        }
    };
    let (Some(out), Some(inp)) = (child.stdout.take(), child.stdin.take()) else { return 1 };
    // Fail-open like every writer of the journal: a full disk must not kill the worker.
    let mut emit = |ev: NewEvent| {
        let _ = crate::log::emit(ev);
    };
    let mut show = |text: &str| {
        let mut o = std::io::stdout().lock();
        let _ = o.write_all(text.as_bytes()).and_then(|()| o.flush());
    };
    let class = serve(BufReader::new(out), inp, opts, std::io::stdin().lock(), &mut emit, &mut show);
    // `serve` dropped the child's stdin: a well-behaved agent exits; this one is not waited on.
    let _ = child.kill();
    let _ = child.wait();
    i32::from(class != "done")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::os::unix::net::UnixStream;

    /// Fake ACP agent answering every `session/prompt` with one text chunk, a usage update
    /// and `end_turn`; yields the prompts it received.
    fn fake_agent() -> (BufReader<UnixStream>, UnixStream, std::thread::JoinHandle<Vec<String>>) {
        let (client, agent) = UnixStream::pair().unwrap();
        let (mut out, inp) = (agent.try_clone().unwrap(), BufReader::new(agent));
        let handle = std::thread::spawn(move || {
            let mut prompts = Vec::new();
            for line in inp.lines().map_while(Result::ok) {
                let req: Value = serde_json::from_str(&line).unwrap();
                let id = &req["id"];
                let note = |u: Value| json!({ "jsonrpc": "2.0", "method": "session/update",
                    "params": { "sessionId": "s1", "update": u } });
                let result = match req["method"].as_str() {
                    Some("initialize") => json!({ "protocolVersion": 1,
                        "agentCapabilities": { "loadSession": true, "sessionCapabilities": { "fork": {} } } }),
                    Some("session/new") => json!({ "sessionId": "s1" }),
                    Some("session/prompt") => {
                        prompts.push(req["params"]["prompt"][0]["text"].as_str().unwrap().to_string());
                        let chunk = json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "ok" } });
                        let usage = json!({ "sessionUpdate": "usage_update", "used": 7, "size": 9 });
                        writeln!(out, "{}\n{}", note(chunk), note(usage)).unwrap();
                        json!({ "stopReason": "end_turn" })
                    }
                    _ => continue,
                };
                writeln!(out, "{}", json!({ "jsonrpc": "2.0", "id": id, "result": result })).unwrap();
            }
            prompts
        });
        (BufReader::new(client.try_clone().unwrap()), client, handle)
    }

    #[test]
    fn first_prompt_then_each_line_is_one_turn_and_exit_comes_last() {
        let dir = std::env::temp_dir().join(format!("acp-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("first.md");
        std::fs::write(&file, "do the task\nwith two lines").unwrap();
        let opts = RunOpts { prompt_file: Some(file), cfg: AcpConfig { agent: None, ..Default::default() }, ..Default::default() };

        let (r, w, agent) = fake_agent();
        let (mut events, mut shown) = (Vec::new(), String::new());
        let class = serve(r, w, &opts, "wake: you have a message\n\nsecond wake\n".as_bytes(), &mut |e| events.push(e), &mut |t| {
            shown.push_str(t)
        });
        let prompts = agent.join().unwrap();

        assert_eq!(prompts, ["do the task\nwith two lines", "wake: you have a message", "second wake"]);
        assert_eq!(class, "done");
        let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["usage", "agent.turn", "usage", "agent.turn", "usage", "agent.turn", "agent.exit"]);
        assert!(shown.contains("[acp] session s1 ready") && shown.contains("> wake: you have a message") && shown.contains("ok"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_dead_agent_ends_in_an_infra_exit() {
        let (client, agent) = UnixStream::pair().unwrap();
        drop(agent);
        let opts = RunOpts::default();
        let mut events = Vec::new();
        let class = serve(BufReader::new(client.try_clone().unwrap()), client, &opts, "x\n".as_bytes(), &mut |e| events.push(e), &mut |_| {});
        assert_eq!(class, "infra");
        assert_eq!(events.last().unwrap().kind, "agent.exit");
    }
}

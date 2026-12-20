//! ACP client core (ADR-030): drive an Agent Client Protocol agent over stdio through one
//! prompt turn and map what it reports to v2 log events. JSON-RPC 2.0, one JSON object per
//! line. No process spawning here (the bridge in `acp_run` does that): the caller hands over
//! the agent's stdout and stdin.
//!
//! Mapping: `session/update` `tool_call` / `tool_call_update` → `tool.call`; `usage_update` →
//! one `usage` per turn (`source: result`, the last update of the turn, emitted just before
//! `agent.turn`); the prompt `stopReason` → `agent.turn` (`phase: end`) then
//! `agent.exit`. `plan`, `subagent_update`, `compaction_update` and any unknown update kind are
//! ignored. A pipe closed before the turn ends gives `agent.exit` with `class: infra`.

use crate::log::NewEvent;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};

/// ACP protocol version sent in `initialize`; a bump is a deliberate change here.
pub const PROTOCOL_VERSION: u64 = 1;

/// What the caller decides before a turn.
#[derive(Debug, Clone, Default)]
pub struct AcpConfig {
    /// Working directory of the session (`session/new|load`).
    pub cwd: PathBuf,
    /// Roots a tool call may write under; a permission request elsewhere is denied.
    pub write_set: Vec<PathBuf>,
    /// `actor.agent` of the emitted events.
    pub agent: Option<String>,
    /// `task` of the emitted events.
    pub task: Option<String>,
}

/// Which session the turn runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Session {
    New,
    Load(String),
}

/// How the turn ended, as in the final `agent.exit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub session_id: Option<String>,
    /// `done`, `failed`, `killed` or `infra`.
    pub class: &'static str,
}

/// Lexical normalisation: `None` for a relative path or one that climbs above its root.
fn normalize(p: &Path) -> Option<PathBuf> {
    if !p.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() || out.as_os_str().is_empty() {
                    return None;
                }
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    Some(out)
}

/// Every path inside one root of `write_set`; no path at all is not allowed (fail closed).
fn inside_write_set(paths: &[PathBuf], write_set: &[PathBuf]) -> bool {
    let roots: Vec<PathBuf> = write_set.iter().filter_map(|r| normalize(r)).collect();
    !paths.is_empty()
        && paths.iter().all(|p| {
            normalize(p).is_some_and(|p| roots.iter().any(|r| p.starts_with(r)))
        })
}

/// Paths a permission request's tool call touches: `locations[].path` and the usual
/// `rawInput` path keys.
fn request_paths(tool_call: &Value) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = tool_call["locations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["path"].as_str())
        .map(PathBuf::from)
        .collect();
    for key in ["path", "file_path", "filePath"] {
        if let Some(p) = tool_call["rawInput"][key].as_str() {
            paths.push(PathBuf::from(p));
        }
    }
    paths
}

/// `optionId` of the first option of one of `kinds`.
fn option_of(options: &Value, kinds: &[&str]) -> Option<String> {
    options
        .as_array()?
        .iter()
        .find(|o| o["kind"].as_str().is_some_and(|k| kinds.contains(&k)))
        .and_then(|o| o["optionId"].as_str())
        .map(str::to_string)
}

fn new_event(cfg: &AcpConfig, kind: &str, data: Value) -> NewEvent {
    let mut ev = NewEvent::new(kind, data).client("acp");
    if let Some(a) = &cfg.agent {
        ev = ev.actor_agent(a);
    }
    ev.task = cfg.task.clone();
    ev
}

struct Turn<'a> {
    cfg: &'a AcpConfig,
    emit: &'a mut dyn FnMut(NewEvent),
    /// Minimal transcript for a human: agent text and the title of each new tool call.
    show: &'a mut dyn FnMut(&str),
    /// `toolCallId` → decision, stamped on the later `tool.call` events of that call.
    decisions: Vec<(String, &'static str)>,
    /// Last `usage_update` of the turn: the values are cumulative, so only the last counts.
    usage: Option<Value>,
    /// `session/load` is replaying history: its updates are past turns, not events.
    replaying: bool,
}

impl Turn<'_> {
    fn event(&mut self, kind: &str, data: Value) {
        (self.emit)(new_event(self.cfg, kind, data));
    }

    fn tool_call(&mut self, update: &Value) {
        let Some(id) = update["toolCallId"].as_str() else { return };
        if update["sessionUpdate"] == "tool_call" {
            let title = update["title"].as_str().unwrap_or(id);
            (self.show)(&format!("\n[tool] {title}\n"));
        }
        let mut d = json!({ "id": id });
        for (key, field) in [("title", "title"), ("kind", "kind"), ("status", "status")] {
            if let Some(v) = update.get(key).filter(|v| !v.is_null()) {
                d[field] = v.clone();
            }
        }
        if let Some((_, decision)) = self.decisions.iter().find(|(i, _)| i == id) {
            d["decision"] = json!(decision);
        }
        self.event("tool.call", d);
    }

    /// Emit the turn's one `usage` event, if the agent reported any.
    fn flush_usage(&mut self) {
        if let Some(update) = self.usage.take() {
            self.usage_event(&update);
        }
    }

    /// `usage_update`: the cost when the agent reports one, else the context tokens used
    /// (or per-kind token counts when it adds them).
    fn usage_event(&mut self, update: &Value) {
        let n = |k: &str| update[k].as_u64().unwrap_or(0);
        let (input, output) = match update.get("inputTokens") {
            Some(_) => (n("inputTokens"), n("outputTokens")),
            None => (n("used"), 0),
        };
        let mut d = json!({ "input": input, "cached": n("cachedReadTokens"), "output": output,
            "unit": "tokens", "source": "result" });
        if let Some(amount) = update["cost"]["amount"].as_f64() {
            d["unit"] = json!("usd");
            d["amount"] = json!(amount);
        }
        self.event("usage", d);
    }

    fn session_update(&mut self, params: &Value) {
        if self.replaying {
            return;
        }
        let update = &params["update"];
        match update["sessionUpdate"].as_str() {
            Some("tool_call" | "tool_call_update") => self.tool_call(update),
            Some("usage_update") => self.usage = Some(update.clone()),
            Some("agent_message_chunk") => {
                if let Some(text) = update["content"]["text"].as_str() {
                    (self.show)(text);
                }
            }
            // plan, subagent_update, compaction_update, thought chunks, unknown kinds.
            _ => {}
        }
    }

    /// Answer `session/request_permission`: allow inside the write set, deny outside; the
    /// decision is recorded on a `tool.call` and on the later ones of the same call.
    fn permission(&mut self, params: &Value) -> Value {
        let call = &params["toolCall"];
        let allow = inside_write_set(&request_paths(call), &self.cfg.write_set);
        let decision = if allow { "allow" } else { "deny" };
        let chosen = if allow {
            option_of(&params["options"], &["allow_once", "allow_always"])
        } else {
            option_of(&params["options"], &["reject_once", "reject_always"])
        };
        if let Some(id) = call["toolCallId"].as_str() {
            self.decisions.push((id.to_string(), decision));
            let mut d = json!({ "id": id, "status": "permission", "decision": decision });
            if let Some(t) = call["title"].as_str() {
                d["title"] = json!(t);
            }
            self.event("tool.call", d);
        }
        match chosen {
            Some(option_id) => json!({ "outcome": { "outcome": "selected", "optionId": option_id } }),
            None => json!({ "outcome": { "outcome": "cancelled" } }),
        }
    }
}

/// Pipe state of one agent: the next request id and its two ends.
struct Rpc<R, W> {
    reader: R,
    writer: W,
    next_id: u64,
}

/// The turn cannot go on: the pipe closed (`Eof`), or a write failed.
struct Gone;

impl<R: BufRead, W: Write> Rpc<R, W> {
    fn send(&mut self, v: &Value) -> Result<(), Gone> {
        writeln!(self.writer, "{v}").and_then(|()| self.writer.flush()).map_err(|_| Gone)
    }

    fn request(&mut self, method: &str, params: Value) -> Result<u64, Gone> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        Ok(id)
    }

    /// Read until the response to `id`; serve the agent's notifications and requests meanwhile.
    /// `Ok(Err(e))` is a JSON-RPC error response.
    fn wait(&mut self, id: u64, turn: &mut Turn<'_>) -> Result<Result<Value, Value>, Gone> {
        let mut line = String::new();
        loop {
            line.clear();
            match self.reader.read_line(&mut line) {
                Ok(0) | Err(_) => return Err(Gone),
                Ok(_) => {}
            }
            // A line that is not JSON (agent logging on stdout) is skipped.
            let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else { continue };
            match (msg["method"].as_str(), msg.get("id")) {
                (Some("session/update"), None) => turn.session_update(&msg["params"]),
                (Some(method), Some(req_id)) => {
                    let reply = match method {
                        "session/request_permission" => {
                            json!({ "jsonrpc": "2.0", "id": req_id, "result": turn.permission(&msg["params"]) })
                        }
                        // fs/*, terminal/*: not offered in `initialize`, so refused, never left hanging.
                        _ => json!({ "jsonrpc": "2.0", "id": req_id,
                            "error": { "code": -32601, "message": "method not found" } }),
                    };
                    self.send(&reply)?;
                }
                (None, Some(resp_id)) if resp_id.as_u64() == Some(id) => {
                    return Ok(match msg.get("error") {
                        Some(e) => Err(e.clone()),
                        None => Ok(msg["result"].clone()),
                    });
                }
                _ => {}
            }
        }
    }
}

/// Class of the final `agent.exit` for a prompt `stopReason`.
fn class_of(stop_reason: &str) -> &'static str {
    match stop_reason {
        "end_turn" => "done",
        "cancelled" => "killed",
        // max_tokens, max_turn_requests, refusal, anything new.
        _ => "failed",
    }
}

/// What the agent says it can do, from its `initialize` response.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct AgentCaps {
    /// `session/load`: a session can be resumed by id.
    pub load_session: bool,
    /// `session/fork` (unstable ACP session capability).
    pub fork: bool,
    /// `session/resume` (unstable ACP session capability).
    pub resume: bool,
    /// Prompts may carry images.
    pub image: bool,
}

impl AgentCaps {
    /// Read `agentCapabilities` of an `initialize` result; absent means no capability.
    pub fn from_initialize(result: &Value) -> Self {
        let c = &result["agentCapabilities"];
        let has = |v: &Value| !v.is_null() && *v != json!(false);
        Self {
            load_session: c["loadSession"] == true,
            fork: has(&c["sessionCapabilities"]["fork"]),
            resume: has(&c["sessionCapabilities"]["resume"]),
            image: c["promptCapabilities"]["image"] == true,
        }
    }
}

/// Why a turn cannot go on.
pub enum Failure {
    /// The agent answered a request with a JSON-RPC error.
    Rpc(Value),
    /// The pipe closed or a write failed.
    Gone,
}

impl From<Gone> for Failure {
    fn from(_: Gone) -> Self {
        Failure::Gone
    }
}

/// An initialized ACP session: one agent process, any number of prompt turns.
pub struct Conn<R, W> {
    rpc: Rpc<R, W>,
    pub session_id: Option<String>,
    pub caps: AgentCaps,
}

impl<R: BufRead, W: Write> Conn<R, W> {
    /// `initialize`, then `session/new` or `session/load`.
    pub fn open(
        reader: R,
        writer: W,
        cfg: &AcpConfig,
        session: &Session,
        emit: &mut dyn FnMut(NewEvent),
        show: &mut dyn FnMut(&str),
    ) -> Result<Self, Failure> {
        let mut rpc = Rpc { reader, writer, next_id: 1 };
        let mut turn = Turn { cfg, emit, show, decisions: Vec::new(), usage: None, replaying: false };
        let cwd = cfg.cwd.to_string_lossy().into_owned();
        let id = rpc.request("initialize", json!({ "protocolVersion": PROTOCOL_VERSION, "clientCapabilities": {} }))?;
        let caps = AgentCaps::from_initialize(&rpc.wait(id, &mut turn)?.map_err(Failure::Rpc)?);

        let (method, params, mut session_id) = match session {
            Session::New => ("session/new", json!({ "cwd": cwd, "mcpServers": [] }), None),
            Session::Load(sid) => {
                ("session/load", json!({ "sessionId": sid, "cwd": cwd, "mcpServers": [] }), Some(sid.clone()))
            }
        };
        let id = rpc.request(method, params)?;
        turn.replaying = matches!(session, Session::Load(_));
        let res = rpc.wait(id, &mut turn);
        turn.replaying = false;
        let res = res?.map_err(Failure::Rpc)?;
        if let Some(sid) = res["sessionId"].as_str() {
            session_id = Some(sid.to_string());
        }
        Ok(Self { rpc, session_id, caps })
    }

    /// One `session/prompt` turn; returns its `stopReason`. Emits the turn's `tool.call`s, its
    /// one `usage` and, when the agent answered, `agent.turn` (`phase: end`). The final
    /// `agent.exit` is [`exit`]'s: it belongs to the agent's end, not to a turn.
    pub fn prompt(
        &mut self,
        cfg: &AcpConfig,
        prompt: &str,
        emit: &mut dyn FnMut(NewEvent),
        show: &mut dyn FnMut(&str),
    ) -> Result<String, Failure> {
        let mut turn = Turn { cfg, emit, show, decisions: Vec::new(), usage: None, replaying: false };
        let sid = self.session_id.clone().unwrap_or_default();
        let params = json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": prompt }] });
        let result = match self.rpc.request("session/prompt", params) {
            Ok(id) => self.rpc.wait(id, &mut turn).map_err(Failure::from).and_then(|r| r.map_err(Failure::Rpc)),
            Err(g) => Err(g.into()),
        };
        turn.flush_usage();
        let stop = result?["stopReason"].as_str().unwrap_or("end_turn").to_string();
        turn.event("agent.turn", json!({ "phase": "end", "stop_reason": stop }));
        Ok(stop)
    }
}

/// Emit the final `agent.exit` for how the last turn (or the opening) ended; returns its class.
pub fn exit(
    cfg: &AcpConfig,
    session_id: Option<&str>,
    result: &Result<String, Failure>,
    emit: &mut dyn FnMut(NewEvent),
) -> &'static str {
    let (class, mut data) = match result {
        Ok(stop) => (class_of(stop), json!({ "stop_reason": stop })),
        Err(Failure::Rpc(e)) => ("failed", json!({ "error": e })),
        Err(Failure::Gone) => ("infra", json!({ "reason": "pipe closed before the turn ended" })),
    };
    data["class"] = json!(class);
    if let Some(id) = session_id {
        data["session_id"] = json!(id);
    }
    emit(new_event(cfg, "agent.exit", data));
    class
}

/// Run one prompt turn: `initialize`, `session/new|load`, `session/prompt`, then the end of
/// the agent (`agent.exit`). Every event goes through `emit`, in the order the agent reported
/// it. Never hangs on a closed pipe: that ends the turn with `agent.exit` `class: infra`.
pub fn run_turn<R: BufRead, W: Write>(
    reader: R,
    writer: W,
    cfg: &AcpConfig,
    session: &Session,
    prompt: &str,
    emit: &mut dyn FnMut(NewEvent),
) -> Outcome {
    let mut quiet = |_: &str| {};
    let (session_id, result) = match Conn::open(reader, writer, cfg, session, emit, &mut quiet) {
        Ok(mut conn) => {
            let result = conn.prompt(cfg, prompt, emit, &mut quiet);
            (conn.session_id, result)
        }
        Err(f) => (
            match session {
                Session::Load(id) => Some(id.clone()),
                Session::New => None,
            },
            Err(f),
        ),
    };
    let class = exit(cfg, session_id.as_deref(), &result, emit);
    Outcome { session_id, class }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;
    use std::os::unix::net::UnixStream;

    /// One step of the fake agent's script for the `session/prompt` turn.
    enum Step {
        /// A notification line.
        Notify(Value),
        /// A request to the client; its response is read and kept in `answers`.
        Ask(Value),
        /// Close the pipe now.
        Hang,
    }

    fn update(u: Value) -> Step {
        Step::Notify(json!({ "jsonrpc": "2.0", "method": "session/update",
            "params": { "sessionId": "s1", "update": u } }))
    }

    fn permission(call_id: &str, path: &str) -> Step {
        Step::Ask(json!({ "jsonrpc": "2.0", "id": 100, "method": "session/request_permission",
            "params": { "sessionId": "s1",
                "toolCall": { "toolCallId": call_id, "title": "Edit", "locations": [{ "path": path }] },
                "options": [
                    { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                    { "optionId": "no", "name": "Reject", "kind": "reject_once" } ] } }))
    }

    /// Fake ACP agent on a socket pair: answers `initialize` and `session/new`, replays
    /// `script` on `session/prompt`, then ends the turn with `stop`. Returns the client's
    /// ends plus the thread yielding the requests it saw and the permission answers.
    fn fake_agent(
        script: Vec<Step>,
        replay: Vec<Value>,
        stop: &'static str,
    ) -> (BufReader<UnixStream>, UnixStream, std::thread::JoinHandle<(Vec<Value>, Vec<Value>)>) {
        let (client, agent) = UnixStream::pair().unwrap();
        let (to_client, from_client) = (agent.try_clone().unwrap(), BufReader::new(agent));
        let handle = std::thread::spawn(move || {
            let (mut out, mut inp) = (to_client, from_client);
            let (mut seen, mut answers) = (Vec::new(), Vec::new());
            let read = |inp: &mut BufReader<UnixStream>| -> Option<Value> {
                let mut l = String::new();
                (inp.read_line(&mut l).ok()? > 0).then(|| serde_json::from_str(&l).unwrap())
            };
            let reply = |out: &mut UnixStream, id: &Value, result: Value| {
                let _ = writeln!(out, "{}", json!({ "jsonrpc": "2.0", "id": id, "result": result }));
            };
            while let Some(req) = read(&mut inp) {
                seen.push(req.clone());
                let id = &req["id"];
                match req["method"].as_str() {
                    Some("initialize") => reply(&mut out, id, json!({ "protocolVersion": 1 })),
                    Some("session/new") => reply(&mut out, id, json!({ "sessionId": "s1" })),
                    Some("session/load") => {
                        for n in &replay {
                            writeln!(out, "{n}").unwrap();
                        }
                        reply(&mut out, id, json!({}));
                    }
                    Some("session/prompt") => {
                        for step in &script {
                            match step {
                                Step::Notify(n) => writeln!(out, "{n}").unwrap(),
                                Step::Ask(r) => {
                                    writeln!(out, "{r}").unwrap();
                                    answers.push(read(&mut inp).unwrap());
                                }
                                Step::Hang => return (seen, answers),
                            }
                        }
                        reply(&mut out, id, json!({ "stopReason": stop }));
                        return (seen, answers);
                    }
                    _ => {}
                }
            }
            (seen, answers)
        });
        (BufReader::new(client.try_clone().unwrap()), client, handle)
    }

    fn cfg() -> AcpConfig {
        AcpConfig {
            cwd: "/w".into(),
            write_set: vec!["/w/repo".into()],
            agent: Some("a-w1".into()),
            task: Some("700".into()),
        }
    }

    fn run(script: Vec<Step>, stop: &'static str) -> (Vec<NewEvent>, Outcome, (Vec<Value>, Vec<Value>)) {
        run_in(&Session::New, vec![], script, stop)
    }

    fn run_in(
        session: &Session,
        replay: Vec<Value>,
        script: Vec<Step>,
        stop: &'static str,
    ) -> (Vec<NewEvent>, Outcome, (Vec<Value>, Vec<Value>)) {
        let (r, w, agent) = fake_agent(script, replay, stop);
        let mut events = Vec::new();
        let out = run_turn(r, w, &cfg(), session, "go", &mut |e| events.push(e));
        (events, out, agent.join().unwrap())
    }

    fn kinds(events: &[NewEvent]) -> Vec<&str> {
        events.iter().map(|e| e.kind.as_str()).collect()
    }

    #[test]
    fn scripted_turn_yields_the_events_in_order() {
        let tool = |status: &str| {
            update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": status }))
        };
        let script = vec![
            update(json!({ "sessionUpdate": "plan", "entries": [] })),
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "hi" } })),
            update(json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Edit a.rs",
                "kind": "edit", "status": "pending" })),
            permission("t1", "/w/repo/src/a.rs"),
            tool("in_progress"),
            tool("completed"),
            update(json!({ "sessionUpdate": "from_the_future", "x": 1 })),
            update(json!({ "sessionUpdate": "usage_update", "used": 1200, "size": 200000 })),
        ];
        let (events, out, (seen, answers)) = run(script, "end_turn");

        assert_eq!(
            kinds(&events),
            ["tool.call", "tool.call", "tool.call", "tool.call", "usage", "agent.turn", "agent.exit"]
        );
        let statuses: Vec<&str> = events[..4].iter().map(|e| e.data["status"].as_str().unwrap()).collect();
        assert_eq!(statuses, ["pending", "permission", "in_progress", "completed"]);
        assert_eq!(events[1].data["decision"], "allow");
        assert_eq!(events[3].data["decision"], "allow", "decision carried on later events of the call");
        assert_eq!(events[4].data["input"], 1200);
        assert_eq!(events[4].data["source"], "result");
        assert_eq!(events[5].data["phase"], "end");
        assert_eq!(events[6].data["class"], "done");
        assert_eq!(out, Outcome { session_id: Some("s1".into()), class: "done" });
        assert!(events.iter().all(|e| e.actor["agent"] == "a-w1" && e.actor["client"] == "acp"));
        assert_eq!(events[0].task.as_deref(), Some("700"));

        assert_eq!(answers[0]["result"]["outcome"]["optionId"], "yes");
        let methods: Vec<&str> = seen.iter().map(|r| r["method"].as_str().unwrap()).collect();
        assert_eq!(methods, ["initialize", "session/new", "session/prompt"]);
        assert_eq!(seen[0]["params"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(seen[2]["params"]["sessionId"], "s1");
    }

    #[test]
    fn one_usage_per_turn_the_last_update() {
        let script = vec![
            update(json!({ "sessionUpdate": "usage_update", "used": 10, "size": 9, "cost": { "amount": 0.1 } })),
            update(json!({ "sessionUpdate": "usage_update", "used": 30, "size": 9, "cost": { "amount": 0.3 } })),
        ];
        let (events, _, _) = run(script, "end_turn");
        assert_eq!(kinds(&events), ["usage", "agent.turn", "agent.exit"]);
        assert_eq!(events[0].data["amount"], 0.3);
    }

    #[test]
    fn session_load_replay_is_not_emitted() {
        let note = |u: Value| json!({ "jsonrpc": "2.0", "method": "session/update",
            "params": { "sessionId": "s1", "update": u } });
        let replay = vec![
            note(json!({ "sessionUpdate": "tool_call", "toolCallId": "old", "status": "completed" })),
            note(json!({ "sessionUpdate": "usage_update", "used": 99, "size": 9, "cost": { "amount": 9.0 } })),
        ];
        let script = vec![update(json!({ "sessionUpdate": "tool_call", "toolCallId": "new", "status": "pending" }))];
        let (events, out, (seen, _)) = run_in(&Session::Load("s1".into()), replay, script, "end_turn");
        assert_eq!(kinds(&events), ["tool.call", "agent.turn", "agent.exit"]);
        assert_eq!(events[0].data["id"], "new");
        assert_eq!(out.class, "done");
        assert_eq!(seen[1]["method"], "session/load");
    }

    #[test]
    fn permission_outside_the_write_set_is_denied_and_recorded() {
        let script = vec![
            permission("t9", "/w/repo/../elsewhere/x"),
            permission("t9", "/etc/passwd"),
        ];
        let (events, out, (_, answers)) = run(script, "end_turn");
        assert_eq!(kinds(&events)[..2], ["tool.call", "tool.call"]);
        assert!(events[..2].iter().all(|e| e.data["decision"] == "deny"), "{events:?}");
        assert!(answers.iter().all(|a| a["result"]["outcome"]["optionId"] == "no"));
        assert_eq!(out.class, "done");
    }

    #[test]
    fn closed_pipe_mid_turn_is_an_infra_exit_not_a_hang() {
        let script = vec![
            update(json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "status": "pending" })),
            Step::Hang,
        ];
        let (events, out, _) = run(script, "end_turn");
        assert_eq!(kinds(&events), ["tool.call", "agent.exit"]);
        assert_eq!(events[1].data["class"], "infra");
        assert_eq!(out.class, "infra");
    }

    #[test]
    fn stop_reasons_map_to_exit_classes_and_cost_to_usd() {
        let cost = update(json!({ "sessionUpdate": "usage_update", "used": 5, "size": 9,
            "cost": { "amount": 0.25, "currency": "USD" } }));
        let (events, out, _) = run(vec![cost], "cancelled");
        assert_eq!(events[0].data["unit"], "usd");
        assert_eq!(events[0].data["amount"], 0.25);
        assert_eq!(out.class, "killed");
        assert_eq!(run(vec![], "refusal").1.class, "failed");
    }

    #[test]
    fn capabilities_come_from_the_initialize_response() {
        let caps = |v: Value| AgentCaps::from_initialize(&v);
        assert_eq!(caps(json!({ "protocolVersion": 1 })), AgentCaps::default());
        let full = caps(json!({ "agentCapabilities": { "loadSession": true,
            "promptCapabilities": { "image": true }, "sessionCapabilities": { "fork": {}, "resume": {} } } }));
        assert_eq!(full, AgentCaps { load_session: true, fork: true, resume: true, image: true });
        assert!(!caps(json!({ "agentCapabilities": { "loadSession": false } })).load_session);
    }

    #[test]
    fn write_set_check_is_lexical_and_fails_closed() {
        let roots = [PathBuf::from("/w/repo")];
        let ok = |p: &str| inside_write_set(&[PathBuf::from(p)], &roots);
        assert!(ok("/w/repo/a") && ok("/w/repo/./a/../b") && ok("/w/repo"));
        assert!(!ok("/w/repo2/a") && !ok("/w/repo/../x") && !ok("rel/a") && !ok("/../w/repo/a"));
        assert!(!inside_write_set(&[], &roots), "no path: denied");
    }
}

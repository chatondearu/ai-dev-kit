//! Human → agent: `cdamux say` pastes a labelled prompt into an idle orchestrator, worker
//! or plain agent (the last two only when called outside any agent) or queues it (`$CDAMUX_HOME/say/<id>.jsonl`, FIFO) until a turn ends; `msg answer`
//! answers a worker's ask on the human's behalf. Spec: `docs/say.md`.

use crate::agent_status::load_reported_status;
use crate::events::{add_agent_scope, emit};
use crate::hooklog::hook_log;
use crate::elevate::{ElevateReply, ELEVATE_ANSWER_MAX_BYTES};
use crate::msg::{
    agent_role, agent_role_and_host, ask_answered, check_text, find_message, generate_msg_id,
    host_presence_hold, inbox_path, is_ask_kind, msg_send_inner, read_inbox_all,
    resolve_agent_id, should_paste, Message, MsgError, Sender, MAX_MSG_BYTES,
};
use crate::paths::cdamux_state_dir;
use crate::send::send_to_session;
use crate::session::SessionState;
use crate::state::{state_append, state_get, state_update, try_entity_lock, with_entity_lock, write_atomic, StateKind};
use crate::tmux::list_panes_all;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SayOutcome {
    Delivered,
    Queued,
}

impl SayOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            SayOutcome::Delivered => "delivered",
            SayOutcome::Queued => "queued",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SayResult {
    pub id: String,
    /// Resolved target agent id.
    pub target: String,
    pub outcome: SayOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerResult {
    /// Id of the `answer` message the worker received.
    pub id: String,
    pub ask: String,
    pub worker: String,
    /// A `relay` copy reached the asked agent's inbox. The answer went through either way.
    pub relayed: bool,
    /// The asked agent answered itself, so no copy was due.
    pub echo: bool,
}

#[derive(Serialize, Deserialize)]
struct Queued {
    id: String,
    ts: u64,
    from: String,
    text: String,
}

fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn queue_path(orch: &str) -> Result<PathBuf, MsgError> {
    cdamux_state_dir("say")
        .map(|d| d.join(format!("{orch}.jsonl")))
        .ok_or_else(|| MsgError::Io("CDAMUX_HOME / XDG_STATE_HOME / HOME unset".into()))
}

fn queue_push(orch: &str, q: &Queued) -> Result<(), MsgError> {
    let path = queue_path(orch)?;
    let line = format!("{}\n", serde_json::to_string(q).map_err(|e| MsgError::Io(e.to_string()))?);
    with_entity_lock(&path, || {
        let mut f = crate::paths::private_file_options().append(true).open(&path)?;
        f.write_all(line.as_bytes())
    })?;
    Ok(())
}

/// Paste (`paste`: pastes into the orchestrator pane, `true` on success) the oldest queued
/// prompt when `ready()` (checked under the queue lock) and drop it from the queue; returns
/// its id. The lock spans the check, the paste and the drop, and the drop only follows a
/// successful paste: a hook killed mid-way repeats a prompt rather than losing it, and two
/// callers never paste twice. A paste emits one `delivered` item (the `say` id). A pasted
/// prompt marks a hooked orchestrator at rest (`idle`, sticky `done` / `error`) `working`
/// under the same lock, so a concurrent `say` or drain queues until the turn's `Stop` hook
/// reports `idle`.
fn deliver_next(
    orch: &str,
    paste: impl FnOnce(&str) -> bool,
    ready: impl FnOnce() -> bool,
) -> Result<Option<String>, MsgError> {
    let path = queue_path(orch)?;
    Ok(with_entity_lock(&path, || {
        let text = match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            r => r?,
        };
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        let Some(q) = lines.find_map(|l| serde_json::from_str::<Queued>(l).ok()) else {
            return Ok(None);
        };
        let log = |decision| hook_log("say", orch, decision, json!({ "id": q.id }));
        if !ready() {
            log("not_ready");
            return Ok(None);
        }
        if !paste(&format!("[{}] {}", q.from, q.text)) {
            log("paste_failed");
            return Ok(None);
        }
        let rest: String = lines.map(|l| format!("{l}\n")).collect();
        write_atomic(&path, rest.as_bytes())?;
        let mut item = json!({ "type": "delivered", "ts": now_ts(), "id": q.id, "agent": orch });
        add_agent_scope(&mut item, orch);
        emit(item);
        log("pasted");
        if matches!(
            load_reported_status(orch),
            Some(SessionState::Idle | SessionState::Done | SessionState::Error)
        ) {
            // Best effort: the prompt is already delivered; an error must not invite a retry.
            let _ = state_append(StateKind::Agents, orch, &json!({ "status": "working" }));
        }
        Ok(Some(q.id))
    })?)
}

/// Longest `--from` label, in bytes.
pub const MAX_LABEL_BYTES: usize = 64;

/// One-line `--from` label of at most [`MAX_LABEL_BYTES`], without control characters or
/// brackets: a `]` would let the label forge another `[label]` prefix.
fn check_label(s: &str) -> Result<(), MsgError> {
    if s.trim().is_empty()
        || s.len() > MAX_LABEL_BYTES
        || s.chars().any(|c| c.is_control() || c == '[' || c == ']')
    {
        return Err(MsgError::Invalid(format!(
            "--from must be a non-empty one-line label of at most {MAX_LABEL_BYTES} bytes, \
             without control characters or brackets"
        )));
    }
    Ok(())
}

/// Roles `say` and its turn-end drain accept.
fn takes_say(role: &str) -> bool {
    matches!(role, "orchestrator" | "worker" | "agent")
}

/// Whether the pane of `agent` can take a paste now. An orchestrator's always can (status
/// and quiet window decide). A worker or plain agent also needs a turn that is not running
/// (a `done` it reported mid-turn hides a dialog) and a CLI that is still there.
fn pane_takes_prompt(agent: &str, role: &str, host: &str) -> bool {
    if role == "orchestrator" {
        return true;
    }
    let rec = state_get(StateKind::Agents, agent).ok().flatten().unwrap_or_default();
    let field = |k: &str| rec.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let turn_allows = match field("turn") {
        Some("running" | "exited") => false,
        Some(_) => true,
        // A Claude agent with a status and no turn yet has not submitted its first prompt:
        // a startup dialog may be up (as `wake_plan`).
        None => field("client") != Some("claude") || field("status").is_none(),
    };
    turn_allows && !list_panes_all().get(host).is_some_and(|p| p.cli_exited())
}

/// Deliver `text` to an agent as a human prompt `[from] text`: pasted when it is
/// at rest (reported `idle`, sticky `done` / `error`, or no status, and a quiet pane), else queued for its next turn
/// end ([`say_drain`]). A `needs_input` agent waits on a permission prompt, where
/// the paste's Enter would answer it, so that is queued too.
///
/// `caller` names the agent running the command (`None` outside one). `say` speaks as the
/// human, so a worker or plain agent refuses every agent caller; an orchestrator target
/// keeps its earlier rule (no caller check). One `human` event per call,
/// written before the prompt is queued (a failed queue write leaves it without a
/// `delivered`).
///
/// `quiet_secs` / `idle_override` are injectable for tests like in [`msg_send`].
pub fn say(
    target: &str,
    from: &str,
    text: &str,
    caller: Option<&str>,
    quiet_secs: u32,
    idle_override: Option<Option<u32>>,
) -> Result<SayResult, MsgError> {
    check_label(from)?;
    check_text(text)?;
    let from = from.trim();
    let to = resolve_agent_id(target)?;
    let (role, host) = agent_role_and_host(&to)?;
    if !takes_say(&role) {
        return Err(MsgError::Invalid(format!(
            "'{target}' is a {role}: say takes an orchestrator, a worker or an agent"
        )));
    }
    if let Some(c) = caller.filter(|_| role != "orchestrator") {
        return Err(MsgError::Invalid(format!(
            "'{target}' is a {role}: say is the human's prompt and is refused inside an agent \
             ({c}); use `cdamux msg send --to {target}`"
        )));
    }
    let id = generate_msg_id().ok_or_else(|| MsgError::Io("urandom unavailable".into()))?;
    // A human typing at the target's session (ADR-023 rule 1): queue at once, a
    // drain retry pastes it once the hold ends. Read before the push: a tmux call between
    // the push and the paste widens the window where a concurrent `say` pastes this one.
    let present = || host.as_deref().is_some_and(|h| host_presence_hold(h) > 0);
    let typing = present();
    // Before the push: a concurrent drain may paste it at once, and its `delivered` item
    // must follow this one in the journal.
    let mut item = json!({
        "type": "human", "ts": now_ts(), "id": id, "agent": to, "from": from, "text": text,
    });
    add_agent_scope(&mut item, &to);
    // An agent saying to an orchestrator is no human action (`cdamux measures`).
    if let Some(c) = caller {
        item["by_agent"] = json!(c);
    }
    emit(item);
    queue_push(
        &to,
        &Queued { id: id.clone(), ts: now_ts(), from: from.into(), text: text.into() },
    )?;

    let snapshot = || {
        let idle = idle_override.unwrap_or_else(|| {
            host.as_ref().and_then(|h| list_panes_all().get(h).and_then(|p| p.idle_seconds))
        });
        (load_reported_status(&to), idle)
    };
    let (mut status, mut idle) = snapshot();
    // Just after a turn end the pane still counts as active, and no later Stop would flush
    // the queue: wait out the quiet window once instead of queueing for good.
    let at_rest = should_paste(status, Some(u32::MAX), quiet_secs) && !typing;
    if let (true, Some(s)) = (at_rest, idle) {
        if s < quiet_secs {
            std::thread::sleep(Duration::from_secs(u64::from(quiet_secs - s)));
            (status, idle) = snapshot();
        }
    }
    // Fresh snapshot under the queue lock: a concurrent `say` may have just pasted.
    let ready = || {
        let (status, idle) = snapshot();
        should_paste(status, idle, quiet_secs)
            && !present()
            && host.as_deref().is_some_and(|h| pane_takes_prompt(&to, &role, h))
    };
    let delivered = match host.as_deref().filter(|_| at_rest && should_paste(status, idle, quiet_secs)) {
        Some(h) => deliver_next(&to, |t| paste_into(h, t), ready)?.as_deref() == Some(id.as_str()),
        None => false,
    };
    let outcome = if delivered { SayOutcome::Delivered } else { SayOutcome::Queued };
    // Held only by presence at rest: no turn end may follow, retry once the hold ends.
    if !delivered && should_paste(status, Some(u32::MAX), quiet_secs) && (typing || present()) {
        spawn_drain_retry(&to);
    }
    hook_log(
        "say",
        &to,
        outcome.as_str(),
        json!({ "id": id, "status": status, "idle": idle, "host": host.is_some() }),
    );
    Ok(SayResult { id, target: to, outcome })
}

fn paste_into(host: &str, text: &str) -> bool {
    send_to_session(host, text, true).is_ok()
}

/// A drain retry gives up after this long, like a waker (`msg.rs` `WAKER_MAX`).
const DRAIN_RETRY_MAX: Duration = Duration::from_secs(6 * 3600);

/// One drain attempt: paste the oldest queued prompt when `at_rest(status)` and no human
/// types at the session. Returns the pasted id, and the presence hold that stopped it (0
/// when nothing is queued, the status is not at rest, or the paste failed).
fn drain_once(
    agent: &str,
    at_rest: impl Fn(Option<SessionState>) -> bool,
) -> Result<(Option<String>, u32), MsgError> {
    let (role, host) = agent_role_and_host(agent)?;
    let Some(h) = host.filter(|_| takes_say(&role)) else {
        return Ok((None, 0));
    };
    let held = std::cell::Cell::new(0);
    let ready = || {
        at_rest(load_reported_status(agent)) && pane_takes_prompt(agent, &role, &h) && {
            held.set(host_presence_hold(&h));
            held.get() == 0
        }
    };
    let id = deliver_next(agent, |t| paste_into(&h, t), ready)?;
    Ok((id, held.get()))
}

/// Retry the drain of `agent` in the background once a presence hold ends (ADR-023 rule
/// 1): no later turn end is guaranteed (a turn shorter than the hold, a draft never sent).
fn spawn_drain_retry(agent: &str) {
    crate::msg::spawn_background(&["msg", "drain", "--retry", agent]);
}

/// Turn-end hook (`cdamux msg drain`): paste the oldest queued prompt of an orchestrator
/// that reports `idle`, or of a worker / agent that reports `idle`, `done` or `error` (a
/// worker reports `done` before its turn ends). One prompt per turn end: the paste starts the next turn. A human
/// typing at its session holds the paste (ADR-023 rule 1); a background retry
/// ([`run_drain_retry`]) pastes it once the hold ends. Returns the delivered prompt id.
pub fn say_drain(agent: &str) -> Result<Option<String>, MsgError> {
    let orchestrator = agent_role_and_host(agent)?.0 == "orchestrator";
    let (id, held) = drain_once(agent, |s| {
        s == Some(SessionState::Idle)
            || (!orchestrator && matches!(s, Some(SessionState::Done | SessionState::Error)))
    })?;
    if held > 0 {
        hook_log("say", agent, "presence_held", json!({ "secs": held }));
        spawn_drain_retry(agent);
    }
    Ok(id)
}

/// `cdamux msg drain --retry`: sleep out each presence hold, then drain once at rest
/// (`idle`, sticky `done` / `error`, or no status, as for [`say`]). Stops after one paste,
/// an empty queue, a turn that runs (its `Stop` drains), or [`DRAIN_RETRY_MAX`]. One retry
/// per orchestrator (a held lock); a second one exits.
pub fn run_drain_retry(agent: &str) -> Result<(), MsgError> {
    let Some(_lock) = try_entity_lock(&queue_path(agent)?.with_extension("retry"))? else {
        return Ok(());
    };
    let start = std::time::Instant::now();
    while start.elapsed() < DRAIN_RETRY_MAX {
        match drain_once(agent, |s| should_paste(s, Some(u32::MAX), 1))? {
            (None, held) if held > 0 => std::thread::sleep(Duration::from_secs(held.into())),
            _ => break,
        }
    }
    Ok(())
}

/// Answer one `ask` message on the human's behalf: the worker gets an `answer` from the
/// asked agent with `ref` = the ask id (so only that ask counts as answered), and the asked
/// agent's inbox gets a `relay` copy. Unknown id, a message that is not an ask, or an ask
/// already answered: `NotFound` / `Invalid`. `caller` is the calling agent (`None` outside
/// one): the feed's `answered_by` names it, else the human `from`.
pub fn answer_ask(
    ask_id: &str,
    from: &str,
    caller: Option<&str>,
    text: &str,
) -> Result<AnswerResult, MsgError> {
    check_label(from)?;
    check_text(text)?;
    let from = from.trim();
    let ask = find_message(ask_id)?.ok_or_else(|| MsgError::NotFound(format!("ask {ask_id}")))?;
    if ask.kind != "ask" {
        return Err(MsgError::Invalid(format!("message {ask_id} is a '{}', not an ask", ask.kind)));
    }
    let role = caller.map_or_else(|| "human".into(), agent_role);
    let by = (caller.unwrap_or(from), role.as_str());
    deliver_answer(&ask, by, &format!("[{from}] {text}"), &format!("[{from}] answered {}'s ask {ask_id}: {text}", ask.from), MAX_MSG_BYTES)
}

/// Answer one `elevate` ask (#663) with the human side's decision. Only a human outside
/// any agent may: `caller` is the calling agent (`None` outside one), so an orchestrator
/// agent is refused here as `msg_send` refuses its `answer` / `relay`. The worker gets the
/// reply JSON as the whole `text` of the `answer` (with `ref` = the ask id); the asked
/// agent's inbox gets a `relay` that names the outcome only, never the output.
pub fn answer_elevate(
    ask_id: &str,
    from: &str,
    caller: Option<&str>,
    reply: &ElevateReply,
) -> Result<AnswerResult, MsgError> {
    check_label(from)?;
    if let Some(c) = caller {
        return Err(MsgError::Invalid(format!(
            "agent {c} cannot answer elevate ask {ask_id}: a human answers, outside any agent"
        )));
    }
    let ask = find_message(ask_id)?.ok_or_else(|| MsgError::NotFound(format!("ask {ask_id}")))?;
    if ask.kind != "elevate" {        return Err(MsgError::Invalid(format!("message {ask_id} is a '{}', not an elevate ask", ask.kind)));
    }
    let exit = reply.exit_code.map_or(String::new(), |c| format!(" (exit {c})"));
    let relay = format!("[{}] answered {}'s elevate ask {ask_id}: {}{exit}", from.trim(), ask.from, reply.outcome.as_str());
    deliver_answer(&ask, (from.trim(), "human"), &reply.to_text(), &relay, ELEVATE_ANSWER_MAX_BYTES)
}

/// Send `body` as the `answer` to `ask`'s sender and `relay` to the asked agent. Checks and
/// answers under one lock: two concurrent answers to one ask cannot both pass. `by`: id and
/// role of who answers.
fn deliver_answer(ask: &Message, by: (&str, &str), body: &str, relay: &str, max: usize) -> Result<AnswerResult, MsgError> {
    let ask_id = ask.id.as_str();
    let out = with_entity_lock(&inbox_path(&ask.from)?, || {
        let answered = read_inbox_all(&ask.from).map(|msgs| ask_answered(ask, &msgs));
        Ok(match answered {
            Ok(true) => Err(MsgError::Invalid(format!("ask {ask_id} is already answered"))),
            Ok(false) => {
                let sender = Sender { id: &ask.to, human_max: Some(max), answered_by: Some(by) };
                msg_send_inner(sender, &ask.from, "answer", body, Some(ask_id), None)
            }
            Err(e) => Err(e),
        })
    })??;
    // The asked agent answering needs no copy of its own words: it would only wake itself.
    let echo = by.0 == ask.to;
    let human = Sender { id: "human", human_max: Some(MAX_MSG_BYTES), answered_by: None };
    let relayed = !echo && msg_send_inner(human, &ask.to, "relay", relay, Some(ask_id), None).is_ok();
    hook_log(
        "answer",
        &ask.to,
        if relayed || echo { "answered" } else { "relay_failed" },
        json!({ "id": out.message.id, "ask": ask_id, "worker": ask.from }),
    );
    Ok(AnswerResult { id: out.message.id, ask: ask_id.into(), worker: ask.from.clone(), relayed, echo })
}

/// `msg escalated`: the asked agent passed this ask on to the maintainer, so the 15 min
/// blocked alert is not sent for it. `caller` is the calling agent (`None`: a human
/// outside any agent); only the ask's recipient may mark it, so a worker cannot silence
/// its own alert. Sets the alert's once-per-episode marker; the worker's next ask clears
/// it. Returns the worker id.
pub fn escalate_ask(ask_id: &str, caller: Option<&str>) -> Result<String, MsgError> {
    let ask = find_message(ask_id)?.ok_or_else(|| MsgError::NotFound(format!("ask {ask_id}")))?;
    if !is_ask_kind(&ask.kind) {
        return Err(MsgError::Invalid(format!("message {ask_id} is a '{}', not an ask", ask.kind)));
    }
    if caller.is_some_and(|c| c != ask.to) {
        return Err(MsgError::Invalid(format!(
            "only {}, who was asked, or a human may mark ask {ask_id} escalated",
            ask.to
        )));
    }
    let answers = read_inbox_all(&ask.from)?;
    if ask_answered(&ask, &answers) {
        return Err(MsgError::Invalid(format!("ask {ask_id} is already answered")));
    }
    // The marker covers the whole episode: it must not hide a later ask nobody passed on.
    // Looked up under the record lock: an ask appended after it re-arms the alert.
    let mut newer = Ok(None);
    let marked = state_update(StateKind::Agents, &ask.from, |cur| {
        let mut cur = cur?;
        newer = read_inbox_all(&ask.to).map(|mut msgs| {
            let after = msgs.iter().position(|m| m.id == ask.id).map_or(msgs.len(), |i| i + 1);
            msgs.split_off(after)
                .into_iter()
                .filter(|m| is_ask_kind(&m.kind) && m.from == ask.from && !ask_answered(m, &answers))
                .last()
        });
        if !matches!(newer, Ok(None)) {
            return None;
        }
        let m = cur.as_object_mut()?;
        m.insert("blocked_alert_ts".into(), crate::session_registry::now_secs().into());
        m.insert("escalated_ask".into(), ask.id.clone().into());
        Some(cur)
    })
    .map_err(|e| MsgError::Io(e.to_string()))?;
    if let Some(n) = newer? {
        return Err(MsgError::Invalid(format!("{} asked again since: escalate {}", ask.from, n.id)));
    }
    if !marked {
        return Err(MsgError::NotFound(ask.from));
    }
    Ok(ask.from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg::{has_pending_ask, msg_send};
    use crate::paths::env_lock;
    use crate::state::{state_append, state_set, StateKind};
    use serde_json::Value;

    /// A human outside any agent.
    fn say(target: &str, from: &str, text: &str, quiet: u32, idle: Option<Option<u32>>) -> Result<SayResult, MsgError> {
        super::say(target, from, text, None, quiet, idle)
    }

    /// A human outside any agent.
    fn answer_ask(ask_id: &str, from: &str, text: &str) -> Result<AnswerResult, MsgError> {
        super::answer_ask(ask_id, from, None, text)
    }

    fn agent(id: &str, role: &str, parent: Option<&str>, status: &str) {
        let v = json!({"id": id, "role": role, "parent": parent, "status": status});
        state_set(StateKind::Agents, id, &v).unwrap();
    }

    #[test]
    fn escalated_ask_is_not_alerted_but_the_next_one_is() {
        use crate::restore::{alert_long_blocked, BLOCKED_ALERT_SECS};
        use crate::state::state_get;
        with_home(|| {
            agent("a-orch", "orchestrator", None, "working");
            agent("a-w", "worker", Some("a-orch"), "working");
            let ask = |text: &str| msg_send("a-w", "a-orch", "ask", text, None, Some(None)).unwrap().message.id;
            let since = || state_get(StateKind::Agents, "a-w").unwrap().unwrap()["status_ts"].as_u64().unwrap();
            let first = ask("may I?");

            assert!(matches!(escalate_ask("m-nope", None), Err(MsgError::NotFound(_))));
            let own = escalate_ask(&first, Some("a-w")).unwrap_err().to_string();
            assert!(own.contains("only a-orch"), "a worker cannot silence its own alert: {own}");
            assert_eq!(escalate_ask(&first, Some("a-orch")).unwrap(), "a-w");
            assert!(alert_long_blocked(since() + BLOCKED_ALERT_SECS).is_empty(), "escalated: no alert");

            // Still blocked, a second ask: alerted again, and the old id no longer covers it.
            let second = ask("and this?");
            let stale = escalate_ask(&first, None).unwrap_err().to_string();
            assert!(stale.contains(&second), "{stale}");
            assert_eq!(alert_long_blocked(since() + BLOCKED_ALERT_SECS), ["a-w"]);

            assert_eq!(escalate_ask(&second, None).unwrap(), "a-w", "a human may mark it");
            answer_ask(&second, "me", "yes").unwrap();
            let done = escalate_ask(&second, None).unwrap_err().to_string();
            assert!(done.contains("already answered"), "{done}");
        });
    }

    fn with_home(f: impl FnOnce()) {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", dir.path());
        f();
        std::env::remove_var("CDAMUX_HOME");
    }

    fn queue_len(orch: &str) -> usize {
        std::fs::read_to_string(queue_path(orch).unwrap()).map_or(0, |t| t.lines().count())
    }

    fn human_events() -> Vec<Value> {
        crate::events::read_events(0)
            .unwrap()
            .into_iter()
            .filter(|v| v["type"] == "human")
            .collect()
    }

    #[test]
    fn say_takes_workers_and_agents_from_outside_an_agent_only() {
        with_home(|| {
            agent("a-so6", "orchestrator", None, "working");
            agent("a-sw6", "worker", Some("a-so6"), "working");
            agent("a-sa6", "agent", None, "working");
            agent("a-sh6", "shell", None, "idle");
            for caller in ["a-so6", "a-sw6", "a-sa6", "a sandboxed worker"] {
                for target in ["a-sw6", "a-sa6"] {
                    let e = super::say(target, "alice", "hi", Some(caller), 10, Some(Some(99))).unwrap_err();
                    assert!(matches!(&e, MsgError::Invalid(m) if m.contains("msg send")), "{e}");
                }
            }
            assert!(human_events().is_empty());
            assert_eq!(queue_len("a-sw6") + queue_len("a-sa6"), 0);
            assert!(matches!(say("a-sh6", "alice", "hi", 10, None), Err(MsgError::Invalid(_))));

            for target in ["a-sw6", "a-sa6"] {
                assert_eq!(say(target, "alice", "hi", 10, Some(Some(99))).unwrap().outcome, SayOutcome::Queued);
            }
            // An orchestrator target keeps its earlier rule.
            let r = super::say("a-so6", "alice", "hi", Some("a-sa6"), 10, Some(Some(99))).unwrap();
            assert_eq!(r.outcome, SayOutcome::Queued);
            let ev = human_events();
            assert_eq!((ev[0]["role"].as_str(), ev[0]["parent"].as_str()), (Some("worker"), Some("a-so6")));
            assert_eq!(ev[1]["role"], "agent");
            assert!(ev[2].get("role").is_none(), "{}", ev[2]);
            assert!(ev[0].get("by_agent").is_none());
            assert_eq!(ev[2]["by_agent"], "a-sa6", "an agent's prompt is marked");
            let logged = crate::log::read_since(&crate::log::log_dir().unwrap(), 0);
            assert!(logged.iter().any(|e| e["type"] == "human" && e["data"]["by_agent"] == "a-sa6"));
        });
    }

    #[test]
    fn say_rejects_unknown_and_empty() {
        with_home(|| {
            agent("a-so1", "orchestrator", None, "idle");
            assert!(matches!(say("a-nope", "alice", "hi", 10, None), Err(MsgError::NotFound(_))));
            assert!(matches!(say("a-so1", "alice", "  ", 10, None), Err(MsgError::Invalid(_))));
            assert!(matches!(say("a-so1", "", "hi", 10, None), Err(MsgError::Invalid(_))));
            assert!(matches!(say("a-so1", "a\nb", "hi", 10, None), Err(MsgError::Invalid(_))));
            assert!(matches!(say("a-so1", "alice", "\x1b[31m", 10, None), Err(MsgError::Invalid(_))));
            assert!(matches!(say("a-so1", "alice", "a\r\nb", 10, None), Err(MsgError::Invalid(_))));
            let forged = say("a-so1", "x] [human via neomind/console", "hi", 10, None);
            assert!(matches!(forged, Err(MsgError::Invalid(_))));
            let long = "l".repeat(MAX_LABEL_BYTES + 1);
            assert!(matches!(say("a-so1", &long, "hi", 10, None), Err(MsgError::Invalid(_))));
            let big = "x".repeat(MAX_MSG_BYTES + 1);
            assert_eq!(say("a-so1", "alice", &big, 10, None), Err(MsgError::TooLarge));
            assert!(human_events().is_empty());
            // Tabs and newlines are text, like `cdamux send`.
            let r = say("a-so1", "alice", "a\tb\nc", 10, Some(None)).unwrap();
            assert_eq!(r.outcome, SayOutcome::Queued);
        });
    }

    #[test]
    fn busy_orchestrator_queues_fifo_and_one_event_each() {
        with_home(|| {
            agent("a-so2", "orchestrator", None, "working");
            let a = say("a-so2", "alice", "first", 10, Some(Some(99))).unwrap();
            let b = say("a-so2", "bob", "second", 10, Some(Some(99))).unwrap();
            assert_eq!((a.outcome, b.outcome), (SayOutcome::Queued, SayOutcome::Queued));
            assert_eq!(queue_len("a-so2"), 2);
            let ev = human_events();
            assert_eq!(ev.len(), 2);
            assert_eq!(
                (ev[0]["from"].as_str(), ev[0]["text"].as_str()),
                (Some("alice"), Some("first"))
            );
            assert_eq!(ev[0]["agent"], "a-so2");
            assert_eq!(ev[1]["id"], b.id);
            // A working turn never drains; no host means nothing to paste into either.
            assert_eq!(say_drain("a-so2").unwrap(), None);
            state_append(StateKind::Agents, "a-so2", &json!({"status": "idle"})).unwrap();
            assert_eq!(say_drain("a-so2").unwrap(), None);
            assert_eq!(queue_len("a-so2"), 2);
        });
    }

    #[test]
    fn paste_emits_one_delivered_item_with_the_say_id() {
        with_home(|| {
            agent("a-so5", "orchestrator", None, "working");
            let a = say("a-so5", "alice", "first", 10, Some(Some(99))).unwrap();
            let b = say("a-so5", "bob", "second", 10, Some(Some(99))).unwrap();
            let delivered = || -> Vec<Value> {
                crate::events::read_events(0)
                    .unwrap()
                    .into_iter()
                    .filter(|v| v["type"] == "delivered")
                    .collect()
            };
            assert!(delivered().is_empty(), "queued is not delivered");

            // Not ready, or a failed paste: nothing popped, no item.
            assert_eq!(deliver_next("a-so5", |_| true, || false).unwrap(), None);
            assert_eq!(deliver_next("a-so5", |_| false, || true).unwrap(), None);
            assert!(delivered().is_empty());
            assert_eq!(queue_len("a-so5"), 2);

            let mut pasted = Vec::new();
            let got = deliver_next("a-so5", |t| { pasted.push(t.to_string()); true }, || true);
            assert_eq!(got.unwrap().as_deref(), Some(a.id.as_str()));
            assert_eq!(pasted, ["[alice] first"]);
            assert_eq!(queue_len("a-so5"), 1);
            let d = delivered();
            assert_eq!(d.len(), 1);
            assert_eq!((d[0]["id"].as_str(), d[0]["agent"].as_str()), (Some(a.id.as_str()), Some("a-so5")));
            assert!(d[0].get("text").is_none(), "the human item already carries the text");

            deliver_next("a-so5", |_| true, || true).unwrap();
            let ids: Vec<Value> = delivered().into_iter().map(|v| v["id"].clone()).collect();
            assert_eq!(ids, [json!(a.id), json!(b.id)]);

            // The hook log traces each decision by id, never the text.
            let log = std::fs::read_to_string(
                crate::paths::cdamux_state_dir("logs").unwrap().join("hooks.log"),
            )
            .unwrap();
            let decisions: Vec<String> = log
                .lines()
                .map(|l| serde_json::from_str::<Value>(l).unwrap())
                .map(|v| format!("{}:{}", v["decision"].as_str().unwrap(), v["id"].as_str().unwrap()))
                .collect();
            let (a, b) = (&a.id, &b.id);
            let want = [
                format!("queued:{a}"),
                format!("queued:{b}"),
                format!("not_ready:{a}"),
                format!("paste_failed:{a}"),
                format!("pasted:{a}"),
                format!("pasted:{b}"),
            ];
            assert_eq!(decisions, want);
            assert!(!log.contains("first") && !log.contains("second"));
        });
    }

    #[test]
    fn needs_input_queues() {
        with_home(|| {
            agent("a-so3", "orchestrator", None, "needs_input");
            state_append(StateKind::Agents, "a-so3", &json!({"host": "c-none"})).unwrap();
            let r = say("a-so3", "alice", "yes", 10, Some(Some(99))).unwrap();
            assert_eq!(r.outcome, SayOutcome::Queued);
        });
    }

    /// Slice 1.6: the asked orchestrator answering gets no copy back in its own inbox.
    #[test]
    fn an_answer_by_the_asked_agent_does_not_come_back_to_it() {
        with_home(|| {
            agent("a-ao9", "orchestrator", None, "idle");
            agent("a-aw9", "worker", Some("a-ao9"), "working");
            let id = msg_send("a-aw9", "a-ao9", "ask", "which schema?", None, Some(None)).unwrap().message.id;
            let r = super::answer_ask(&id, "maintainer", Some("a-ao9"), "v2").unwrap();
            assert!(!r.relayed && r.echo);
            assert_eq!(read_inbox_all("a-aw9").unwrap().len(), 1, "the worker got it");
            let own = read_inbox_all("a-ao9").unwrap();
            assert_eq!(own.iter().map(|m| m.kind.as_str()).collect::<Vec<_>>(), ["ask"]);
        });
    }

    #[test]
    fn answer_ask_unblocks_worker_relays_and_rejects_repeat() {
        with_home(|| {
            agent("a-ao1", "orchestrator", None, "idle");
            agent("a-aw1", "worker", Some("a-ao1"), "working");
            let ask =
                msg_send("a-aw1", "a-ao1", "ask", "which schema?", None, Some(None)).unwrap();
            let id = ask.message.id;
            assert!(matches!(answer_ask("m-zzzzz", "alice", "v2"), Err(MsgError::NotFound(_))));
            // Not `done`: the worker's own done would replace `blocked` (msg.rs).
            let report = msg_send("a-aw1", "a-ao1", "report", "x", None, Some(None)).unwrap();
            assert!(matches!(
                answer_ask(&report.message.id, "alice", "v2"),
                Err(MsgError::Invalid(_))
            ));

            let r = answer_ask(&id, "alice", "use v2").unwrap();
            assert!(r.relayed);
            assert_eq!(r.worker, "a-aw1");
            let to_worker = read_inbox_all("a-aw1").unwrap();
            assert_eq!(to_worker[0].kind, "answer");
            assert_eq!(to_worker[0].text, "[alice] use v2");
            assert_eq!(load_reported_status("a-aw1"), Some(SessionState::Idle));
            let relay =
                read_inbox_all("a-ao1").unwrap().into_iter().find(|m| m.kind == "relay").unwrap();
            assert_eq!(relay.r#ref.as_deref(), Some(id.as_str()));
            assert!(relay.text.contains("use v2"));

            assert_eq!(to_worker[0].r#ref.as_deref(), Some(id.as_str()));

            let again = answer_ask(&id, "alice", "use v3").unwrap_err();
            assert!(
                matches!(&again, MsgError::Invalid(m) if m.contains("already answered")),
                "{again}"
            );
        });
    }

    #[test]
    fn answer_targets_one_ask() {
        with_home(|| {
            agent("a-ao2", "orchestrator", None, "idle");
            agent("a-ao3", "orchestrator", None, "idle");
            agent("a-aw2", "worker", Some("a-ao2"), "working");
            let ask = |to: &str, t: &str| {
                msg_send("a-aw2", to, "ask", t, None, Some(None)).unwrap().message.id
            };
            // Same second: a timestamp match would mark both answered.
            let (a, b) = (ask("a-ao2", "schema?"), ask("a-ao2", "branch?"));
            answer_ask(&a, "alice", "v2").unwrap();
            assert!(has_pending_ask("a-aw2", "a-ao2"), "b is still open");
            answer_ask(&b, "alice", "main").unwrap();
            assert!(!has_pending_ask("a-aw2", "a-ao2"));
            assert!(matches!(answer_ask(&b, "bob", "dev"), Err(MsgError::Invalid(_))));

            // An ask sent past the parent is answered by the asked agent; repeats still fail.
            let c = ask("a-ao3", "deploy?");
            let r = answer_ask(&c, "alice", "no").unwrap();
            let ans = read_inbox_all("a-aw2").unwrap().into_iter().find(|m| m.id == r.id).unwrap();
            assert_eq!(ans.from, "a-ao3");
            assert!(matches!(answer_ask(&c, "alice", "yes"), Err(MsgError::Invalid(_))));
        });
    }

    #[test]
    fn answer_with_path_ref_stays_worker_level() {
        with_home(|| {
            agent("a-ao4", "orchestrator", None, "idle");
            agent("a-aw4", "worker", Some("a-ao4"), "working");
            let ask = |t: &str| {
                msg_send("a-aw4", "a-ao4", "ask", t, None, Some(None)).unwrap().message.id
            };
            let (a, b) = (ask("schema?"), ask("branch?"));
            // `msg send --kind answer --ref <path>`: not an ask id, answers both asks.
            msg_send("a-ao4", "a-aw4", "answer", "see doc", Some("notes/a.md"), Some(None))
                .unwrap();
            assert!(!has_pending_ask("a-aw4", "a-ao4"));
            for id in [&a, &b] {
                assert!(matches!(answer_ask(id, "alice", "x"), Err(MsgError::Invalid(_))));
            }
            // An id ref answers that ask only (own worker: the path-ref answer above has the
            // same second, so it would count for any ask sent now).
            agent("a-aw5", "worker", Some("a-ao4"), "working");
            msg_send("a-aw5", "a-ao4", "ask", "deploy?", None, Some(None)).unwrap();
            msg_send("a-ao4", "a-aw5", "answer", "no", Some("m-zzzzz"), Some(None)).unwrap();
            assert!(has_pending_ask("a-aw5", "a-ao4"));
        });
    }
}

//! Print-mode streams (ADR-030): a client's line-delimited JSON becomes log events.
//!
//! [`AgentAdapter::parse`](super::AgentAdapter::parse) turns one line into [`Parsed`] events;
//! [`ingest`] appends a whole stream. Unknown fields and event types are ignored, so a
//! vendor schema drift costs events, never an error.

use super::AgentAdapter;
use crate::log::{self, NewEvent};
use serde_json::Value;
use std::io::{self, BufRead};

/// One event of a line: the log `type`, its `data` and a key unique within the line.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub kind: &'static str,
    pub data: Value,
    pub key: String,
    /// The whole assistant text when `data.text` was cut to fit the log; never logged.
    pub full: Option<String>,
}

impl Parsed {
    pub fn new(kind: &'static str, key: impl Into<String>, data: Value) -> Self {
        Self { kind, data, key: key.into(), full: None }
    }

    /// Keep `text` uncut for [`plain_text`] when `data.text` is shorter.
    pub fn with_full(mut self, text: &str) -> Self {
        self.full = (self.data["text"].as_str() != Some(text)).then(|| text.to_string());
        self
    }
}

/// All events of `stream`, in order (lines that are not JSON are skipped).
pub fn parse_stream(adapter: &dyn AgentAdapter, stream: &str) -> Vec<Parsed> {
    stream.lines().flat_map(|l| adapter.parse(l)).collect()
}

/// What [`ingest`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ingested {
    pub appended: usize,
    pub duplicate: usize,
    /// Events the log refused (lock busy, I/O error): fail-open, counted not raised.
    pub failed: usize,
}

/// Append the events of `input` to the log. The `idem` key is
/// `ingest:<agent>:<stream session>:<line>:<event key>`, so a second ingest of the same
/// stream appends nothing. The stream session is the `session_id` (Codex: `thread_id`) of
/// the first line that carries one, so two runs of one agent never collide.
pub fn ingest(adapter: &dyn AgentAdapter, agent: &str, task: Option<&str>, input: impl BufRead) -> io::Result<Ingested> {
    ingest_kinds(adapter, agent, task, input, &[], &[])
}

/// The assistant text of a print-mode `output`, for a log that is read as text: lines that
/// are not JSON (stderr) stay, and so does the line of a failed exit (its error text).
/// Returns `output` as is when the stream holds no text.
pub fn plain_text(adapter: &dyn AgentAdapter, output: &str) -> String {
    let mut out = String::new();
    let mut found = false;
    for line in output.lines() {
        if serde_json::from_str::<Value>(line).is_err() {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        for p in adapter.parse(line) {
            if p.kind == "agent.exit" && p.data["class"] != "ok" {
                out.push_str(line);
                out.push('\n');
            } else if let Some(text) = p.full.as_deref().or(p.data["text"].as_str()) {
                found = true;
                out.push_str(text);
                out.push('\n');
            }
        }
    }
    if found {
        out
    } else {
        output.to_string()
    }
}

/// [`ingest`] restricted to the event types in `kinds` (empty: all). A run host that already
/// writes its own `agent.exit` keeps only the `usage` of the stream. `stamp` adds fields to
/// every event's `data` (the run's role and tier).
pub fn ingest_kinds(
    adapter: &dyn AgentAdapter,
    agent: &str,
    task: Option<&str>,
    input: impl BufRead,
    kinds: &[&str],
    stamp: &[(&str, &str)],
) -> io::Result<Ingested> {
    let mut out = Ingested::default();
    let mut session = String::from("-");
    for (n, line) in input.lines().enumerate() {
        let line = line?;
        if session == "-" {
            let id = |v: Value| v.get("session_id").or(v.get("thread_id"))?.as_str().map(String::from);
            if let Some(s) = serde_json::from_str::<Value>(&line).ok().and_then(id) {
                session = s;
            }
        }
        for p in adapter.parse(&line).into_iter().filter(|p| kinds.is_empty() || kinds.contains(&p.kind)) {
            let mut data = p.data;
            for (k, v) in stamp {
                data[*k] = (*v).into();
            }
            let mut ev = NewEvent::new(p.kind, data).client(adapter.name()).actor_agent(agent);
            ev.task = task.map(String::from);
            ev.idem = Some(format!("ingest:{agent}:{session}:{n}:{}", p.key));
            match log::append(ev) {
                Ok(a) if a.duplicate => out.duplicate += 1,
                Ok(_) => out.appended += 1,
                Err(_) => out.failed += 1,
            }
        }
    }
    Ok(out)
}

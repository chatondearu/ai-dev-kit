//! `elevate` ask kind (#663): an agent asks for one admin action; a human-side consumer
//! (neomind, ADR-030) decides, runs it through its own privileged helper and answers.
//!
//! cdamux only carries two JSON documents, the request (the `text` of the `elevate` line)
//! and the reply (the `text` of the `answer` line). It never runs the action, never reads
//! a password or an approval proof, and never executes `command`: that field is the agent's
//! suggestion, handed back to a human when the outcome is `manual`.

use serde::{Deserialize, Serialize};

use crate::msg::MsgError;

/// Wire version of both documents.
pub const ELEVATE_V: u32 = 1;

/// Most output bytes an answer carries: the tail of what the action printed.
pub const ELEVATE_OUTPUT_MAX: usize = 2048;

/// Line cap of an elevate answer. The reply JSON is a string inside the stored line, so it
/// is escaped twice: a quote or backslash costs 4 bytes, a newline 3. 2048 bytes of the
/// worst output is 8192, plus ~300 of envelope. Every other line stays under
/// [`crate::msg::MAX_MSG_BYTES`].
pub const ELEVATE_ANSWER_MAX_BYTES: usize = 9216;

const ACTION_MAX: usize = 64;
const ARGS_MAX: usize = 16;
const ARG_MAX_BYTES: usize = 256;
const COMMAND_MAX_BYTES: usize = 512;

/// The `elevate` line's `text`: `{"v":1,"action":"…","args":["…"],"command":"…"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElevateRequest {
    pub v: u32,
    /// Action name the consumer maps to one of its allowed admin actions.
    pub action: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// The agent's suggested shell command, carried as data and never executed here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

fn plain(s: &str) -> bool {
    !s.chars().any(char::is_control)
}

impl ElevateRequest {
    pub fn new(action: &str, args: Vec<String>, command: Option<String>) -> Result<Self, MsgError> {
        let req = Self { v: ELEVATE_V, action: action.to_string(), args, command };
        req.check()?;
        Ok(req)
    }

    /// Parse and validate the `text` of an `elevate` line.
    pub fn parse(text: &str) -> Result<Self, MsgError> {
        let req: Self = serde_json::from_str(text)
            .map_err(|e| MsgError::Invalid(format!("elevate text is not a valid request: {e}")))?;
        req.check()?;
        Ok(req)
    }

    fn check(&self) -> Result<(), MsgError> {
        let bad = |why: String| Err(MsgError::Invalid(format!("elevate: {why}")));
        if self.v != ELEVATE_V {
            return bad(format!("unsupported version {}", self.v));
        }
        let a = &self.action;
        let name_ok = a.len() <= ACTION_MAX
            && a.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c));
        if !name_ok {
            return bad(format!("action must match [a-z0-9][a-z0-9._-]{{0,{}}}", ACTION_MAX - 1));
        }
        if self.args.len() > ARGS_MAX || self.args.iter().any(|x| x.len() > ARG_MAX_BYTES || !plain(x)) {
            return bad(format!(
                "at most {ARGS_MAX} args of {ARG_MAX_BYTES} bytes, without control characters"
            ));
        }
        if self.command.as_deref().is_some_and(|c| c.trim().is_empty() || c.len() > COMMAND_MAX_BYTES || !plain(c)) {
            return bad(format!(
                "command must be 1..{COMMAND_MAX_BYTES} bytes on one line, without control characters"
            ));
        }
        Ok(())
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// What the human side decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElevateOutcome {
    /// Approved and run: `exit_code` and `output` describe the run.
    Approved,
    /// The human said no.
    Refused,
    /// The action name is not on the consumer's allowlist.
    NotAllowed,
    /// Not run by the consumer: the human does it by hand, from the suggested `command`.
    Manual,
}

impl ElevateOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Refused => "refused",
            Self::NotAllowed => "not_allowed",
            Self::Manual => "manual",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Approved, Self::Refused, Self::NotAllowed, Self::Manual]
            .into_iter()
            .find(|o| o.as_str() == s)
    }
}

/// The `answer` line's `text`: `{"v":1,"outcome":"…","exit_code":0,"output":"…"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElevateReply {
    pub v: u32,
    pub outcome: ElevateOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// At most the last [`ELEVATE_OUTPUT_MAX`] bytes.
    #[serde(default)]
    pub output: String,
}

impl ElevateReply {
    /// Keeps the last [`ELEVATE_OUTPUT_MAX`] bytes of `output` (on a char boundary) and
    /// drops control characters other than newline and tab.
    pub fn new(outcome: ElevateOutcome, exit_code: Option<i32>, output: &str) -> Self {
        let clean: String = output.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        let mut start = clean.len().saturating_sub(ELEVATE_OUTPUT_MAX);
        while !clean.is_char_boundary(start) {
            start += 1;
        }
        Self { v: ELEVATE_V, outcome, exit_code, output: clean[start..].to_string() }
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trips_and_rejects_bad_input() {
        let req = ElevateRequest::new("pkg.install", vec!["htop".into()], Some("sudo apt install htop".into())).unwrap();
        assert_eq!(ElevateRequest::parse(&req.to_text()).unwrap(), req);
        assert_eq!(req.to_text(), r#"{"v":1,"action":"pkg.install","args":["htop"],"command":"sudo apt install htop"}"#);
        for bad in [
            r#"{"v":1,"action":"Rm -rf"}"#,
            r#"{"v":2,"action":"ok"}"#,
            r#"{"v":1,"action":"ok","extra":1}"#,
            r#"{"v":1,"action":"ok","command":"a\nb"}"#,
            "not json",
        ] {
            assert!(matches!(ElevateRequest::parse(bad), Err(MsgError::Invalid(_))), "{bad}");
        }
    }

    #[test]
    fn only_an_answer_naming_the_ask_answers_an_elevate_ask() {
        use crate::msg::{ask_answered, Message};
        let m = |id: &str, from: &str, kind: &str, r#ref: Option<&str>| Message {
            id: id.into(), ts: 10, from: from.into(), to: "x".into(), kind: kind.into(),
            text: "t".into(), r#ref: r#ref.map(Into::into),
        };
        let ask = m("m-1", "a-w", "elevate", None);
        let plain = m("m-1", "a-w", "ask", None);
        let (loose, relay, named) = (m("m-2", "x", "answer", None), m("m-3", "x", "relay", Some("m-1")), m("m-4", "x", "answer", Some("m-1")));
        assert!(ask_answered(&plain, &[loose.clone()]));
        assert!(!ask_answered(&ask, &[loose, relay]));
        assert!(ask_answered(&ask, &[named]));
    }

    #[test]
    fn reply_keeps_the_output_tail_on_a_char_boundary() {
        let out = format!("{}{}", "é".repeat(2000), "end");
        let r = ElevateReply::new(ElevateOutcome::Approved, Some(0), &out);
        assert!(r.output.len() <= ELEVATE_OUTPUT_MAX && r.output.ends_with("end"));
        for ch in ["\"", "\\", "\n"] {
            let worst = ElevateReply::new(ElevateOutcome::Approved, Some(-1), &ch.repeat(5000));
            assert_eq!(worst.output.len(), ELEVATE_OUTPUT_MAX);
            let stored = serde_json::to_string(&worst.to_text()).unwrap();
            assert!(stored.len() + 300 <= ELEVATE_ANSWER_MAX_BYTES, "{ch:?}: {}", stored.len());
        }
        assert_eq!(ElevateOutcome::parse("not_allowed"), Some(ElevateOutcome::NotAllowed));
    }
}

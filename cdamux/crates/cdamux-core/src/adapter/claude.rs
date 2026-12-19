//! Claude Code: pre-assigned `--session-id`, positional first prompt.

use super::{AgentAdapter, Caps};
use crate::{AgentEntry, AgentsConfig};

pub struct Claude;

impl AgentAdapter for Claude {
    fn name(&self) -> &'static str {
        "claude"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.claude.as_ref()
    }
    fn capabilities(&self) -> Caps {
        Caps { preassigned_session_id: true, ..Caps::default() }
    }
    fn session_id_arg(&self, id: &str) -> Option<String> {
        Some(format!("--session-id {id}"))
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(file_arg.to_string())
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --resume {id}"))
    }
}

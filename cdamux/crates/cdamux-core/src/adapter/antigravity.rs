//! Antigravity (`agy`): `-i` first prompt, `--conversation` resume.

use super::AgentAdapter;
use crate::{AgentEntry, AgentsConfig};

pub struct Antigravity;

impl AgentAdapter for Antigravity {
    fn name(&self) -> &'static str {
        "antigravity"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.antigravity.as_ref()
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(format!("-i {file_arg}"))
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --conversation {id}"))
    }
}

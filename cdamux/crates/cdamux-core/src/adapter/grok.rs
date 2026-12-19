//! Grok Build: positional first prompt, `--resume` (own tier rows).

use super::AgentAdapter;
use crate::{AgentEntry, AgentsConfig};

pub struct Grok;

impl AgentAdapter for Grok {
    fn name(&self) -> &'static str {
        "grok"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.grok.as_ref()
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(file_arg.to_string())
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --resume {id}"))
    }
}

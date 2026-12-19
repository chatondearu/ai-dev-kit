//! opencode: `--prompt` first prompt, `-m` model option, `--session` resume.

use super::AgentAdapter;
use crate::{AgentEntry, AgentsConfig};

pub struct Opencode;

impl AgentAdapter for Opencode {
    fn name(&self) -> &'static str {
        "opencode"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.opencode.as_ref()
    }
    fn model_opt(&self) -> &'static str {
        "-m"
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(format!("--prompt {file_arg}"))
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --session {id}"))
    }
}

//! Codex: positional first prompt, `-m` model option, `resume <id>` subcommand.

use super::{AgentAdapter, BoundaryReq, Caps};
use crate::{AgentEntry, AgentsConfig};

pub struct Codex;

impl AgentAdapter for Codex {
    fn name(&self) -> &'static str {
        "codex"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.codex.as_ref()
    }
    fn capabilities(&self) -> Caps {
        Caps { own_branch_rules: true, ..Caps::default() }
    }
    fn detect(&self, command: &str) -> Option<String> {
        crate::worker::codex_version_refusal(command)
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::codex_sandbox(req)
    }
    fn model_opt(&self) -> &'static str {
        "-m"
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(file_arg.to_string())
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} resume {id}"))
    }
}

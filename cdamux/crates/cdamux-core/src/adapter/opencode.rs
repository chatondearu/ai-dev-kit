//! opencode: `--prompt` first prompt, `-m` model option, `--session` resume.

use super::{words, AgentAdapter, BoundaryReq, PrintCmd};
use crate::{AgentEntry, AgentsConfig};
use std::path::Path;

pub struct Opencode;

impl AgentAdapter for Opencode {
    fn name(&self) -> &'static str {
        "opencode"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.opencode.as_ref()
    }
    fn detect(&self, command: &str) -> Option<String> {
        crate::worker_sandbox::opencode_version_refusal(command).or_else(|| {
            let key = crate::worker::opencode_key_file()?;
            (!key.is_file()).then(|| format!("opencode worker needs its dedicated Anthropic API key in {} (one line, 0600)", key.display()))
        })
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::with_opencode_boundary(req.command, req.host, req.worktree, req.web)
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
    fn print_cmd(&self, command: &str, flags: &str, prompt_file: &Path) -> PrintCmd {
        PrintCmd::stdin(words(&[command, "run", flags]), prompt_file)
    }
}

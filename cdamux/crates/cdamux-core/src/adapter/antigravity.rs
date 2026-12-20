//! Antigravity (`agy`): `-i` first prompt, `--conversation` resume.

use super::{file_arg, words, AgentAdapter, BoundaryReq, PrintCmd};
use crate::{AgentEntry, AgentsConfig};
use std::path::Path;

pub struct Antigravity;

impl AgentAdapter for Antigravity {
    fn name(&self) -> &'static str {
        "antigravity"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.antigravity.as_ref()
    }
    fn detect(&self, command: &str) -> Option<String> {
        crate::worker_sandbox::agy_version_refusal(command).or_else(|| {
            let key = crate::worker::antigravity_key_file()?;
            (!key.is_file()).then(|| format!("antigravity worker needs its dedicated Gemini API key in {} (one line, 0600)", key.display()))
        })
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::with_antigravity_boundary(req.command, req.host, req.worktree, req.web)
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(format!("-i {file_arg}"))
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --conversation {id}"))
    }
    /// Headless: `-p` takes the prompt next, the tier flags (`--effort`) follow it.
    fn print_cmd(&self, command: &str, flags: &str, prompt_file: &Path) -> PrintCmd {
        PrintCmd::arg(words(&[command, "-p", &file_arg(prompt_file), flags]))
    }
}

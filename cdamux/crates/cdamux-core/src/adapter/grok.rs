//! Grok Build: positional first prompt, `--resume` (own tier rows).

use super::{file_arg, words, AgentAdapter, BoundaryReq, Caps, PrintCmd};
use crate::{AgentEntry, AgentsConfig};
use std::path::Path;

pub struct Grok;

impl AgentAdapter for Grok {
    fn name(&self) -> &'static str {
        "grok"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.grok.as_ref()
    }
    fn capabilities(&self) -> Caps {
        // Linux has no Grok renderer yet (ADR-019 amendment 2026-12-08 (c)).
        Caps { own_branch_rules: cfg!(target_os = "macos"), ..Caps::default() }
    }
    fn detect(&self, command: &str) -> Option<String> {
        crate::worker_sandbox::grok_version_refusal(command).or_else(|| {
            let key = crate::worker::grok_key_file()?;
            (!key.is_file()).then(|| format!("grok worker needs its dedicated API key in {} (one line, 0600)", key.display()))
        })
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::with_grok_boundary(req.command, req.host, req.worktree, req.web)
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(file_arg.to_string())
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --resume {id}"))
    }
    /// Cursor's print form plus a wait that outlasts a background verify (#628).
    fn print_cmd(&self, command: &str, flags: &str, prompt_file: &Path) -> PrintCmd {
        let wait = format!("-p --trust --background-wait-timeout {}", crate::launch::grok_bg_wait());
        PrintCmd::arg(words(&[command, &wait, flags, &file_arg(prompt_file)]))
    }
}

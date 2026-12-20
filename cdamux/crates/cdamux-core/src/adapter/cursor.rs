//! Cursor CLI (`cursor-agent`, legacy): positional first prompt, `--trust` on restore.

use super::{file_arg, words, AgentAdapter, BoundaryReq, Caps, PrintCmd};
use crate::{AgentEntry, AgentsConfig};
use std::path::Path;

pub struct Cursor;

impl AgentAdapter for Cursor {
    fn name(&self) -> &'static str {
        "cursor"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.cursor.as_ref()
    }
    fn capabilities(&self) -> Caps {
        Caps { trust_on_restore: true, own_branch_rules: true, ..Caps::default() }
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::cursor_sandbox(req)
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(file_arg.to_string())
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --resume={id}"))
    }
    /// `-p --trust` skips the workspace-trust prompt, never a bypass flag (ADR-019).
    fn print_cmd(&self, command: &str, flags: &str, prompt_file: &Path) -> PrintCmd {
        PrintCmd::arg(words(&[command, "-p --trust", flags, &file_arg(prompt_file)]))
    }
}

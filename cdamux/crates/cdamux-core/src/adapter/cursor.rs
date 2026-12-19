//! Cursor CLI (`cursor-agent`, legacy): positional first prompt, `--trust` on restore.

use super::{AgentAdapter, Caps};
use crate::{AgentEntry, AgentsConfig};

pub struct Cursor;

impl AgentAdapter for Cursor {
    fn name(&self) -> &'static str {
        "cursor"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.cursor.as_ref()
    }
    fn capabilities(&self) -> Caps {
        Caps { trust_on_restore: true, ..Caps::default() }
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(file_arg.to_string())
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --resume={id}"))
    }
}

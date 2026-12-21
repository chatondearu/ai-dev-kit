//! Generic ACP client (ADR-030): any CLI that speaks the Agent Client Protocol over stdio,
//! from one `[agents.<name>] client = "acp"` block. The pane runs the `cdamux acp run`
//! bridge, which starts the CLI (under the sandbox) and turns wake lines into prompt turns.

use super::{AgentAdapter, BoundaryReq, Caps, SpawnSpec};
use crate::worker::shell_single_quote;
use crate::{AgentEntry, AgentsConfig};

pub struct Acp;

impl AgentAdapter for Acp {
    fn name(&self) -> &'static str {
        "acp"
    }
    /// No fixed slot: the blocks are the free `[agents.<name>]` ones ([`AgentsConfig::custom`]).
    fn config<'a>(&self, _agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        None
    }
    fn capabilities(&self) -> Caps {
        Caps { stream: true, ..Caps::default() }
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::acp_sandbox(req)
    }
    /// `<cdamux> acp run [--prompt-file <file>] -- <command>`: the bridge runs `command`
    /// (already sandboxed) as the agent and reads the first prompt from the file.
    fn spawn(&self, spec: &SpawnSpec<'_>) -> String {
        let mut line = format!("{} acp run", shell_single_quote(&crate::worker::cdamux_exe()));
        if let Some(f) = spec.prompt_file {
            line.push_str(&format!(" --prompt-file {}", shell_single_quote(&f.to_string_lossy())));
        }
        format!("{line} -- {}", spec.command)
    }
}

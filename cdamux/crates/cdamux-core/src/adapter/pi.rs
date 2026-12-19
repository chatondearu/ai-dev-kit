//! pi: a configured slot only (no resume, no first-prompt argument, no tier rows).

use super::AgentAdapter;
use crate::{AgentEntry, AgentsConfig};

pub struct Pi;

impl AgentAdapter for Pi {
    fn name(&self) -> &'static str {
        "pi"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.pi.as_ref()
    }
}

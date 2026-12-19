//! Client-agnostic worker boundary (ADR-028, slice 1 of #674): one [`BoundaryPlan`] per worker
//! (read set, write set, network allowlist, broker socket), rendered per OS. Today only the
//! macOS Seatbelt renderer exists ([`BoundaryPlan::seatbelt`]); `--guard=sandbox` applies it
//! to every client at spawn, `--guard=text` (the default) leaves the text guard as it was.

use crate::sandbox_profile::{seatbelt_profile, SandboxSpec};
use std::path::{Path, PathBuf};

/// `worker spawn --guard`: which boundary a worker runs under.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Guard {
    /// The ADR-019 text guard (hooks, allowlists): unchanged.
    #[default]
    Text,
    /// The cdamux OS sandbox around the client (macOS Seatbelt).
    Sandbox,
}

impl Guard {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "text" => Ok(Self::Text),
            "sandbox" => Ok(Self::Sandbox),
            other => Err(format!("unknown --guard {other:?}: expected text or sandbox")),
        }
    }
}

/// What a client needs from the network and its credentials; the rest of a plan is the same
/// for every client.
#[derive(Debug, Clone, Copy)]
pub struct ClientFacts {
    /// CONNECT targets without `--web` (`*.domain` or `host`).
    pub domains: &'static [&'static str],
    /// Variable the dedicated API key (`$CDAMUX_HOME/keys/<client>`) is put in.
    pub key_env: &'static str,
}

/// Network facts of the clients a `--guard=sandbox` worker can run (the six of ADR-028).
pub fn client_facts(client: &str) -> Option<ClientFacts> {
    use crate::worker_sandbox as ws;
    Some(match client {
        "claude" => ClientFacts {
            domains: &["api.anthropic.com", "console.anthropic.com", "statsig.anthropic.com"],
            key_env: "ANTHROPIC_API_KEY",
        },
        "codex" => ClientFacts { domains: &["api.openai.com", "auth.openai.com", "chatgpt.com"], key_env: "OPENAI_API_KEY" },
        "cursor" => ClientFacts { domains: &["*.cursor.sh", "*.cursor.com"], key_env: "CURSOR_API_KEY" },
        "grok" => ClientFacts { domains: &ws::GROK_DOMAINS, key_env: "XAI_API_KEY" },
        "opencode" => ClientFacts { domains: &ws::OPENCODE_DOMAINS, key_env: "ANTHROPIC_API_KEY" },
        "antigravity" => ClientFacts { domains: &ws::AGY_DOMAINS, key_env: "GEMINI_API_KEY" },
        _ => return None,
    })
}

/// The boundary of one worker.
#[derive(Debug, Clone)]
pub struct BoundaryPlan {
    pub client: String,
    /// CONNECT targets through the proxy (empty with `any_host`: `--web`).
    pub domains: Vec<String>,
    pub any_host: bool,
    /// Unix socket of the broker: the only one the client reaches (`cdamux worker push|fetch|pr-create`).
    pub broker: PathBuf,
    spec: SandboxSpec,
}

impl BoundaryPlan {
    /// `spec`: the read / write sets; `broker` must be among its sockets.
    pub fn new(client: &str, domains: Vec<String>, any_host: bool, broker: PathBuf, spec: SandboxSpec) -> Self {
        Self { client: client.into(), domains, any_host, broker, spec }
    }

    /// Dirs and files the client may write.
    pub fn write_set(&self) -> impl Iterator<Item = &Path> {
        self.spec.writable.iter().chain(&self.spec.writable_files).map(PathBuf::as_path)
    }

    /// The macOS Seatbelt profile; `None` when a path cannot be written as a literal.
    pub fn seatbelt(&self) -> Option<String> {
        seatbelt_profile(&self.spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker_sandbox::{sandbox_spec, SandboxRun};

    const CLIENTS: [&str; 6] = ["claude", "codex", "cursor", "grok", "opencode", "antigravity"];

    fn plan(client: &str, web: bool) -> (BoundaryPlan, PathBuf) {
        let facts = client_facts(client).unwrap();
        let wt = PathBuf::from("/work/tree");
        let dir = PathBuf::from("/state/sandbox/host");
        let run = SandboxRun {
            client: client.into(),
            worktree: wt.clone(),
            web,
            domains: facts.domains.iter().map(|d| d.to_string()).collect(),
            env: Vec::new(),
            key_file: None,
            key_env: None,
            read_only: Vec::new(),
            git_write: Vec::new(),
            git_read_only: Vec::new(),
            cda_hook: PathBuf::from("/bin/cda-hook"),
            cdamux: PathBuf::from("/bin/cdamux"),
            readable: Vec::new(),
            writable: vec![PathBuf::from("/state/client-home")],
        };
        let spec = sandbox_spec(&run, &dir, 4242, None);
        let plan = BoundaryPlan::new(client, if web { vec![] } else { run.domains.clone() }, web, dir.join("run/b.sock"), spec);
        (plan, wt)
    }

    #[test]
    fn every_client_profile_writes_the_worktree_and_reaches_only_the_proxy_and_broker() {
        for client in CLIENTS {
            let (plan, wt) = plan(client, false);
            let profile = plan.seatbelt().unwrap();
            let rule = |p: &str| format!("(allow file-write* (require-all (subpath \"{p}\")");
            assert!(profile.contains(&rule("/work/tree")), "{client}: worktree is writable");
            assert!(profile.contains(&rule("/state/sandbox/host/tmp")), "{client}: own tmp");
            assert!(profile.contains(&rule("/state/client-home")), "{client}: client home (extra write set)");
            assert!(!profile.contains("(allow file-write* (subpath \"/\")"), "{client}: no blanket write");
            assert_eq!(plan.write_set().filter(|p| *p == wt).count(), 1, "{client}");
            // Network: the proxy port, the broker socket, nothing else.
            let net: Vec<&str> = profile.lines().filter(|l| l.contains("network-outbound")).collect();
            assert!(net.contains(&"(allow network-outbound (remote ip \"localhost:4242\"))"), "{client}: {net:?}");
            assert!(net.iter().any(|l| l.contains("path-literal \"/state/sandbox/host/run/b.sock\"")), "{client}: {net:?}");
            assert!(!net.iter().any(|l| l.contains("(remote ip \"*") || l.contains("remote tcp")), "{client}: {net:?}");
            assert_eq!(plan.domains, client_facts(client).unwrap().domains, "{client}: allowlist");
            assert!(plan.domains.iter().all(|d| !d.contains("github")), "{client}: git stays behind the broker");
        }
    }

    #[test]
    fn web_opens_the_proxy_to_any_host_not_the_profile() {
        let (plan, _) = plan("claude", true);
        assert!(plan.any_host && plan.domains.is_empty());
        assert!(!plan.seatbelt().unwrap().contains("(remote ip \"*"));
    }

    #[test]
    fn guard_parses_text_and_sandbox_only() {
        assert_eq!(Guard::parse("text"), Ok(Guard::Text));
        assert_eq!(Guard::parse("sandbox"), Ok(Guard::Sandbox));
        assert!(Guard::parse("none").is_err());
        assert_eq!(Guard::default(), Guard::Text);
        assert!(client_facts("nope").is_none());
    }
}

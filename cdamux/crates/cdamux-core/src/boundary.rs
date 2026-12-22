//! Client-agnostic worker boundary (ADR-028, slice 1 of #674): one [`BoundaryPlan`] per worker
//! (read set, write set, network allowlist, broker socket), rendered per OS: macOS Seatbelt
//! ([`BoundaryPlan::seatbelt`]) and Linux bubblewrap ([`BoundaryPlan::bwrap`]); `--guard=sandbox`
//! applies it to every client at spawn, `--guard=text` (opt-in, one release) leaves the text guard as it was.

use crate::exec_view;
use crate::sandbox_profile::{canonical, seatbelt_profile, SandboxSpec};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// `worker spawn --guard`: which boundary a worker runs under.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Guard {
    /// The ADR-019 text guard (hooks, allowlists): opt-in for one release (ADR-028).
    Text,
    /// The cdamux OS sandbox around the client (macOS Seatbelt, Linux bubblewrap).
    #[default]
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

/// Network facts of the clients a `--guard=sandbox` worker can run (the six of ADR-028, and
/// the generic `acp`).
pub fn client_facts(client: &str) -> Option<ClientFacts> {
    use crate::worker_sandbox as ws;
    Some(match client {
        "claude" => ClientFacts {
            // `platform.claude.com`: the first-run connectivity check and the OAuth token
            // exchange / refresh (code.claude.com/docs/en/network-config).
            domains: &["api.anthropic.com", "platform.claude.com", "console.anthropic.com", "statsig.anthropic.com"],
            key_env: "ANTHROPIC_API_KEY",
        },
        "codex" => ClientFacts { domains: &["api.openai.com", "auth.openai.com", "chatgpt.com"], key_env: "OPENAI_API_KEY" },
        "cursor" => ClientFacts { domains: &["*.cursor.sh", "*.cursor.com"], key_env: "CURSOR_API_KEY" },
        "grok" => ClientFacts { domains: &ws::GROK_DOMAINS, key_env: "XAI_API_KEY" },
        "opencode" => ClientFacts { domains: &ws::OPENCODE_DOMAINS, key_env: "ANTHROPIC_API_KEY" },
        "antigravity" | "gemini" => ClientFacts { domains: &ws::AGY_DOMAINS, key_env: "GEMINI_API_KEY" },
        // Any ACP CLI: its hosts come from `[agents.<name>] domains`, no dedicated key.
        "acp" => ClientFacts { domains: &[], key_env: "" },
        "factory" => ClientFacts { domains: &ws::FACTORY_DOMAINS, key_env: "FACTORY_API_KEY" },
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

    /// Loopback ports the client reaches: the CONNECT proxy and the local services.
    pub fn loopback_ports(&self) -> Vec<u16> {
        let mut ports: Vec<u16> = std::iter::once(self.spec.proxy_port).chain(self.spec.loopback_ports.iter().copied()).filter(|p| *p != 0).collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    }

    /// Unix socket relaying loopback `port` out of the Linux namespace (next to the broker's).
    pub fn fwd_socket(&self, port: u16) -> PathBuf {
        self.broker.parent().unwrap_or(Path::new("/")).join("fwd").join(format!("{port}.sock"))
    }

    /// The Linux bubblewrap argv (without the `bwrap` program), running `argv` through the
    /// loopback forwarder (`<cdamux> worker sandbox-fwd`, [`crate::sandbox_fwd`]). Same read set,
    /// write set, network ports and broker socket as [`Self::seatbelt`]; `--unshare-all` with no
    /// `--share-net`, so the only way out is the forwarded ports and the broker socket. Secrets
    /// are absent from the mount namespace (only the read set is bound); those inside a bound
    /// root are masked. Later mounts win, hence the order: reads, writes, read-only paths under
    /// them, masks. `path` is the client's `PATH`: the client's install roots and the symlinks
    /// leading to what is bound are added ([`crate::exec_view`]).
    pub fn bwrap(&self, cdamux: &Path, path: &OsStr, argv: &[String]) -> Vec<String> {
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let mut a: Vec<String> = ["--die-with-parent", "--unshare-all", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]
            .map(String::from)
            .to_vec();
        let program = exec_view::program(argv);
        let home = std::env::var_os("HOME").map(PathBuf::from);
        // No config-dir override for these clients: an empty in-memory `$HOME` takes their state.
        if HOME_IN_MEMORY.contains(&self.client.as_str()) {
            if let Some(h) = home.as_deref().map(canonical).filter(|h| h.parent().is_some()) {
                a.extend(["--tmpfs".into(), s(&h)]);
            }
        }
        let mut bind = |flag: &str, p: &Path| a.extend([flag.to_string(), s(p), s(p)]);
        let policy = exec_view::Policy::host(home.as_deref()).writable(&self.write_set().map(canonical).collect::<Vec<_>>());
        let roots: Vec<PathBuf> = LINUX_SYSTEM_READ
            .iter()
            .map(PathBuf::from)
            .chain(self.spec.readable.iter().map(|p| canonical(p)))
            .chain(exec_view::exec_roots(program, path, &policy))
            .collect();
        for r in &roots {
            bind("--ro-bind-try", r);
        }
        let writable: Vec<PathBuf> = self.write_set().map(canonical).collect();
        for w in &writable {
            bind("--bind-try", w);
        }
        for r in &self.spec.read_only {
            bind("--ro-bind-try", &canonical(r));
        }
        for d in self.spec.denied.iter().map(|d| canonical(d)).filter(|d| d.exists() && roots.iter().chain(&writable).any(|r| d.starts_with(r))) {
            if d.is_dir() {
                a.extend(["--tmpfs".into(), s(&d)]);
            } else {
                a.extend(["--ro-bind".into(), "/dev/null".into(), s(&d)]);
            }
        }
        for (target, link) in exec_view::links(program, path, &[roots.as_slice(), &writable].concat()) {
            a.extend(["--symlink".into(), s(&target), s(&link)]);
        }
        // The root is bwrap's own tmpfs: without this a write outside the write set would
        // succeed (in memory) instead of failing as under Seatbelt.
        a.extend(["--remount-ro".into(), "/".into()]);
        // The worktree is the first writable dir (`sandbox_spec`).
        a.extend(["--chdir".into(), s(writable.first().map_or(Path::new("/"), PathBuf::as_path))]);
        a.extend(["--".into(), s(cdamux), "worker".into(), "sandbox-fwd".into()]);
        for p in self.loopback_ports() {
            a.extend(["--fwd".into(), format!("{p}={}", s(&self.fwd_socket(p)))]);
        }
        a.push("--".into());
        a.extend(argv.iter().cloned());
        a
    }
}

/// Clients whose sandbox sets no config dir: they write their state under `$HOME`.
const HOME_IN_MEMORY: [&str; 4] = ["cursor", "factory", "gemini", "acp"];

/// System roots a Linux client reads (missing ones are skipped by `--ro-bind-try`): the
/// FHS dirs, `/etc` (certificates, resolver, passwd), the Nix store and the NixOS system
/// profile (`PATH` finds clients under `/run/current-system/sw/bin`).
pub const LINUX_SYSTEM_READ: [&str; 9] = ["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/etc", "/nix", "/run/current-system"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker_sandbox::{sandbox_spec, SandboxRun};

    const CLIENTS: [&str; 7] = ["claude", "codex", "cursor", "grok", "opencode", "antigravity", "factory"];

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
    fn claude_reaches_the_hosts_it_needs_to_start() {
        let (plan, _) = plan("claude", false);
        for host in ["api.anthropic.com", "platform.claude.com"] {
            assert!(plan.domains.iter().any(|d| d == host), "{host}: {:?}", plan.domains);
        }
    }

    #[test]
    fn web_opens_the_proxy_to_any_host_not_the_profile() {
        let (plan, _) = plan("claude", true);
        assert!(plan.any_host && plan.domains.is_empty());
        assert!(!plan.seatbelt().unwrap().contains("(remote ip \"*"));
    }

    /// The argv of every client: the plan differs per client only in the proxy's allowlist, which
    /// the argv does not carry, so one golden covers them (proxy port 4242).
    fn golden(client: &str, argv: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = ["--die-with-parent", "--unshare-all", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]
            .map(String::from)
            .to_vec();
        if ["cursor", "factory"].contains(&client) {
            let home = canonical(Path::new(&std::env::var_os("HOME").unwrap()));
            v.extend(["--tmpfs".into(), home.to_string_lossy().into_owned()]);
        }
        for r in LINUX_SYSTEM_READ.iter().chain(&["/state/sandbox/host/home", "/state/sandbox/host/tmp", "/state/sandbox/host/guard", "/state/sandbox/host/run", "/work/tree"]) {
            v.extend(["--ro-bind-try".into(), r.to_string(), r.to_string()]);
        }
        for w in ["/work/tree", "/state/sandbox/host/home", "/state/sandbox/host/tmp", "/state/client-home"] {
            v.extend(["--bind-try".into(), w.to_string(), w.to_string()]);
        }
        v.extend(["--remount-ro", "/", "--chdir", "/work/tree", "--", "/bin/cdamux", "worker", "sandbox-fwd", "--fwd", "4242=/state/sandbox/host/run/fwd/4242.sock", "--"].map(String::from));
        v.extend(argv.iter().map(|s| s.to_string()));
        v
    }

    #[test]
    fn bwrap_argv_is_the_same_golden_for_every_client_with_and_without_web() {
        let argv: Vec<String> = ["claude", "--flag"].map(String::from).to_vec();
        for client in CLIENTS {
            for web in [false, true] {
                let (mut plan, _) = plan(client, web);
                // Drop what `sandbox_spec` adds from the host's `$HOME` (fluffmind, secrets).
                plan.spec.readable.truncate(5);
                plan.spec.writable.truncate(4);
                plan.spec.denied.clear();
                plan.spec.loopback_ports.clear();
                let got = plan.bwrap(Path::new("/bin/cdamux"), OsStr::new(""), &argv);
                assert_eq!(got, golden(client, &["claude", "--flag"]), "{client} web={web}");
                assert!(!got.iter().any(|a| a == "--share-net" || a.contains("github") || a == "/home"), "{client}: {got:?}");
            }
        }
    }

    /// On NixOS a client on `PATH` is a symlink under `/run/current-system`.
    #[test]
    fn bwrap_binds_the_nixos_system_profile_read_only() {
        let (plan, _) = plan("claude", false);
        let a = plan.bwrap(Path::new("/bin/cdamux"), OsStr::new(""), &[]);
        let p = "/run/current-system";
        assert!(a.windows(3).any(|w| w == ["--ro-bind-try", p, p]), "{a:?}");
        assert!(!a.windows(2).any(|w| w[0] == "--bind-try" && w[1].starts_with("/run")), "{a:?}");
    }

    #[test]
    fn bwrap_masks_existing_secrets_inside_a_bound_root_only() {
        let t = tempfile::tempdir().unwrap();
        let (cargo, outside) = (t.path().join(".cargo"), t.path().join(".ssh"));
        std::fs::create_dir_all(&cargo).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(cargo.join("credentials.toml"), "x").unwrap();
        let (mut plan, _) = plan("claude", false);
        plan.spec.readable.push(cargo.clone());
        plan.spec.denied = vec![cargo.join("credentials.toml"), cargo.join("missing"), outside, PathBuf::from("/nonexistent")];
        let a = plan.bwrap(Path::new("/bin/cdamux"), OsStr::new(""), &[]);
        let secret = canonical(&cargo.join("credentials.toml")).to_string_lossy().into_owned();
        assert!(a.windows(3).any(|w| w == ["--ro-bind", "/dev/null", secret.as_str()]), "{a:?}");
        assert_eq!(a.iter().filter(|x| *x == "--ro-bind").count(), 1, "missing and unbound paths are not masked: {a:?}");
    }

    #[test]
    fn guard_parses_text_and_sandbox_only() {
        assert_eq!(Guard::parse("text"), Ok(Guard::Text));
        assert_eq!(Guard::parse("sandbox"), Ok(Guard::Sandbox));
        assert!(Guard::parse("none").is_err());
        assert_eq!(Guard::default(), Guard::Sandbox);
        assert!(client_facts("nope").is_none());
    }
}

//! cdamux-provided OS sandbox for worker clients that have none of their own (ADR-019
//! amendment 2026-12-08 (c); macOS Seatbelt, Linux bubblewrap via [`crate::boundary`]).
//! Spawn renders `$CDAMUX_HOME/sandbox/<host>/` (outside the worktree):
//! - `spec.json`: what the supervisor needs (worktree, client env, proxy domains, `--web`);
//! - `home/`: the client's own config / state dir (Grok Build: `GROK_HOME`; OpenCode:
//!   `OPENCODE_CONFIG_DIR` = `home/config`, `OPENCODE_DB`; Antigravity: `HOME`), writable except its config,
//!   hooks, extension and trust files;
//! - `guard/`: the PreToolUse guard and its allowlist (readable, not writable; OpenCode: also
//!   its config file and guard plugin);
//! - `tmp/`: the commands' temp dir; `run/`: the broker socket and the profile.
//! The pane runs `<cdamux> worker sandbox-run <host> -- <client argv>`: this supervisor stays
//! outside the sandbox, starts the CONNECT proxy ([`crate::sandbox_proxy`]) and the broker
//! ([`crate::sandbox_broker`]), writes the Seatbelt profile ([`crate::sandbox_profile`]) and
//! runs the client under `/usr/bin/sandbox-exec` with a cleared agent environment.

use crate::paths::cdamux_state_dir;
use crate::boundary::BoundaryPlan;
use crate::exec_view::Policy;
use crate::sandbox_profile::SandboxSpec;
use crate::sandbox_proxy::ProxyPolicy;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Rendered at spawn, read by the supervisor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SandboxRun {
    pub client: String,
    pub worktree: PathBuf,
    pub web: bool,
    /// CONNECT targets without `--web` (`*.domain` or `host`).
    pub domains: Vec<String>,
    /// Environment set for the client (on top of the cleared one).
    pub env: Vec<(String, String)>,
    /// File holding the client's API key, put in `key_env` (never in spec / profile).
    pub key_file: Option<PathBuf>,
    pub key_env: Option<String>,
    /// Paths under the worktree / home the sandbox may read but not write.
    pub read_only: Vec<PathBuf>,
    /// Git dirs / files the sandbox may write (the worker's own gitdir, objects, branch ref).
    pub git_write: Vec<PathBuf>,
    /// Git files the sandbox may not write (they redirect git's config).
    pub git_read_only: Vec<PathBuf>,
    /// The `cda-hook` the broker runs the session hooks as (`cda-hook status|session-start`).
    pub cda_hook: PathBuf,
    pub cdamux: PathBuf,
    /// Readable exceptions inside the unreadable `$HOME` / `$CDAMUX_HOME`: toolchain dirs,
    /// the worktree and its git dirs, the cda-hook and cdamux installs, the kit.
    #[serde(default)]
    pub readable: Vec<PathBuf>,
    /// Extra dirs the client may write (its own home, when it is not under `home/`).
    #[serde(default)]
    pub writable: Vec<PathBuf>,
}

/// Toolchain dirs under `$HOME` a build reads (read-only; nothing else of `$HOME` is
/// readable): Rust, mise, nix, fnm node, corepack's package-manager cache, `~/.local/bin`.
pub const TOOLCHAIN_READ: [&str; 12] = [
    ".cargo", ".rustup", ".local/share/mise", ".local/state/mise", ".config/mise", ".cache/mise",
    ".nix-profile", ".local/state/nix", ".local/share/fnm", ".local/state/fnm_multishells", ".local/bin",
    ".cache/node/corepack",
];

/// Secrets that may sit inside a [`TOOLCHAIN_READ`] dir: denied after every allow.
pub const TOOLCHAIN_SECRETS: [&str; 2] = [".cargo/credentials.toml", ".cargo/credentials"];

/// Build tools whose install roots (found on `PATH`, links resolved) become readable.
pub const BUILD_TOOLS: [&str; 17] = [
    "cargo", "rustc", "rustup", "node", "npm", "npx", "pnpm", "corepack", "yarn", "git", "mise", "make", "just",
    "python3", "bash", "sh", "fluffmind",
];

/// Where the `fluffmind` CLI keeps its files (fluffmind `cli.rs` `credentials_file`,
/// `writer.rs` `state_dir`, `main.rs` `data_dir`; ADR-019 amendment 2026-12-16, K5).
pub struct FluffmindPaths {
    /// `<config dir>/fluffmind/credentials.toml`: read-only for workers.
    pub credentials: PathBuf,
    /// `<state dir>/fluffmind/outbox`: writable (changes queued while Fluffmind is away).
    pub outbox: PathBuf,
    /// The data dir (`fluffmind.db`, deploy keys): never read nor written by workers.
    pub data: PathBuf,
}

/// [`FluffmindPaths`] for `home`: macOS `~/Library/Application Support` for config and
/// state; elsewhere `$XDG_CONFIG_HOME` / `$XDG_STATE_HOME` (absolute) or `~/.config` /
/// `~/.local/state`; data `$FLUFFMIND_DATA_DIR` or `~/.fluffmind`.
pub fn fluffmind_paths(home: &Path) -> FluffmindPaths {
    let abs = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    let (config, state) = if cfg!(target_os = "macos") {
        let app = home.join("Library/Application Support");
        (app.clone(), app)
    } else {
        (abs("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")), abs("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local/state")))
    };
    FluffmindPaths {
        credentials: config.join("fluffmind/credentials.toml"),
        outbox: state.join("fluffmind/outbox"),
        data: abs("FLUFFMIND_DATA_DIR").unwrap_or_else(|| home.join(".fluffmind")),
    }
}

/// The port of an `http://` loopback origin (`127.0.0.1`, `localhost`, `[::1]`).
fn loopback_port(origin: &str) -> Option<u16> {
    let (host, port) = origin.strip_prefix("http://")?.trim_end_matches('/').rsplit_once(':')?;
    ["127.0.0.1", "localhost", "[::1]"].contains(&host).then(|| port.parse().ok()).flatten()
}

/// Loopback ports of the origins in `credentials.toml` (the local agent service, Settings →
/// Agents); none when the file is missing or unreadable. Remote origins are not opened.
pub fn fluffmind_loopback_ports(credentials: &Path) -> Vec<u16> {
    let Ok(doc) = fs::read_to_string(credentials).unwrap_or_default().parse::<toml::Table>() else { return Vec::new() };
    let mut ports: Vec<u16> = doc
        .get("credential")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| loopback_port(c.get("origin")?.as_str()?))
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// Open the fluffmind CLI's files in `spec` (K5): `credentials.toml` read-only, the outbox
/// writable, the data dir denied, the local service's loopback ports reachable.
pub fn add_fluffmind(spec: &mut SandboxSpec, home: &Path) {
    let fm = fluffmind_paths(home);
    spec.readable.extend([fm.credentials.clone(), fm.outbox.clone()]);
    spec.writable.push(fm.outbox);
    spec.denied.push(fm.data);
    spec.loopback_ports.extend(fluffmind_loopback_ports(&fm.credentials));
}

/// The fluffmind entries of a Codex worker's filesystem profile (K5), same split as
/// [`add_fluffmind`]. Codex's sandbox has no network without `--web`: the CLI then queues
/// its writes in the outbox (exit 4) instead of reaching the local service.
pub fn fluffmind_codex_entries(home: &Path) -> Vec<(String, &'static str)> {
    let fm = fluffmind_paths(home);
    [(fm.credentials, "read"), (fm.outbox, "write"), (fm.data, "deny")]
        .into_iter()
        .map(|(p, mode)| (p.to_string_lossy().into_owned(), mode))
        .collect()
}

/// The install root of each [`BUILD_TOOLS`] binary on `path` (the `PATH` value): the dir of
/// the binary as found and as resolved, and the prefix above a resolved `bin/`, each only
/// when [`Policy::allows`] it.
pub fn tool_roots(path: &std::ffi::OsStr, home: Option<&Path>) -> Vec<PathBuf> {
    let policy = Policy::host(home);
    let mut out = Vec::new();
    for dir in std::env::split_paths(path).filter(|d| d.is_absolute()) {
        for tool in BUILD_TOOLS {
            for r in tool_roots_of(&dir.join(tool), &policy) {
                if !out.contains(&r) {
                    out.push(r);
                }
            }
        }
    }
    out
}

/// The [`tool_roots`] of one binary; none when it is no executable or `policy` distrusts it.
pub fn tool_roots_of(found: &Path, policy: &Policy) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(real) = found.canonicalize() else { return out };
    if !crate::exec_view::is_exe(&real) || !policy.trusts(found) {
        return out;
    }
    let bin = real.parent().map(Path::to_path_buf);
    let prefix = bin.as_ref().filter(|b| b.file_name().is_some_and(|n| n == "bin")).and_then(|b| b.parent().map(Path::to_path_buf));
    let link_dir = found.parent().map(crate::sandbox_profile::canonical);
    // The bin dir stands in for a prefix that is too wide.
    for r in [prefix.or(bin.clone()), bin, link_dir].into_iter().flatten() {
        if policy.allows(&r) && !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// The active Apple developer dir (`DEVELOPER_DIR`, else `xcode-select -p`), as its `.app`
/// bundle when it is one: the linker and `xcrun` of every macOS build live there, and the
/// bundle name varies (`Xcode-26.5.0.app`).
pub fn developer_root() -> Option<PathBuf> {
    let dir = std::env::var_os("DEVELOPER_DIR").map(PathBuf::from).or_else(|| {
        let out = Command::new("/usr/bin/xcode-select").arg("-p").output().ok()?;
        out.status.success().then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
    })?;
    let app = dir.ancestors().find(|a| a.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf);
    Some(app.unwrap_or(dir))
}

/// What a sandboxed worker reads beyond the system roots: the toolchain dirs of `home`
/// that exist, the build tools' install roots on the caller's `PATH`, the active developer
/// dir, and `extra` (the worktree's git dirs, the cda-hook / cdamux installs, the kit); all
/// canonical.
pub fn readable_exceptions(home: &Path, extra: &[PathBuf]) -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let policy = Policy::host(Some(home));
    let mut out: Vec<PathBuf> = TOOLCHAIN_READ
        .iter()
        .map(|d| home.join(d))
        // A toolchain dir linked to `$HOME`, a temp or a secret dir is not bound.
        .filter(|p| p.exists() && policy.allows(&crate::sandbox_profile::canonical(p)))
        .chain(tool_roots(&path, Some(home)))
        .chain(developer_root())
        .chain(extra.iter().cloned())
        .map(|p| crate::sandbox_profile::canonical(&p))
        .collect();
    out.dedup();
    out
}

/// Why the client of `command`, found on `path`, could not start inside the Linux boundary
/// (its resolved binary is outside the read set or masked), or `None`. A program not on `path`
/// is left to the pane, whose `PATH` may differ.
pub fn linux_client_refusal(command: &str, path: &std::ffi::OsStr, home: Option<&Path>) -> Option<String> {
    let argv: Vec<String> = command.split_whitespace().map(String::from).collect();
    let name = crate::exec_view::program(&argv)?;
    let real = crate::exec_view::find(name, path)?.canonicalize().ok()?;
    let system = crate::boundary::LINUX_SYSTEM_READ.iter().map(|p| crate::sandbox_profile::canonical(Path::new(p)));
    let mut roots = system
        .chain(home.map(|h| readable_exceptions(h, &[])).unwrap_or_default())
        .chain(crate::exec_view::exec_roots(Some(name), path, &Policy::host(home)));
    let visible = roots.any(|r| real.starts_with(r)) && !home.is_some_and(|h| crate::exec_view::is_secret(&real, h));
    (!visible).then(|| {
        format!(
            "--guard=sandbox: {name} ({}) is outside what the worker can read, so it cannot start inside \
             bubblewrap; install it outside $HOME's secret dirs (system-wide, npm prefix, ~/.local/bin)",
            real.display()
        )
    })
}

/// `$CDAMUX_HOME/sandbox/<host>`.
pub fn sandbox_dir(host: &str) -> Option<PathBuf> {
    Some(cdamux_state_dir("sandbox")?.join(host))
}

/// Environment variables never passed into the sandbox: agent sockets (the helpers use the
/// recorded SSH agent outside it) and proxy settings the supervisor sets itself.
pub const STRIPPED_ENV: [&str; 11] = [
    "SSH_AUTH_SOCK", "SSH_AGENT_PID", "GPG_AGENT_INFO", "NO_PROXY", "no_proxy", "HTTPS_PROXY",
    "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy",
];

/// Paths under `$HOME` no sandboxed worker reads: the Codex worker's secret list, plus every
/// agent client's own state (credentials, other sessions' transcripts).
pub const SANDBOX_SECRET_PATHS: [&str; 17] = [
    ".ssh", ".gnupg", ".aws", ".config/gh", ".codex", ".git-credentials", ".netrc",
    ".config/git/credentials", ".grok", ".cursor", ".claude", ".config/cursor",
    ".config/opencode", ".local/share/opencode", ".local/state/opencode", ".cache/opencode", ".gemini",
];

/// The Seatbelt spec of a run: `dir` = the worker's sandbox dir, `port` the proxy, `tty` the
/// pane's terminal. Reads are closed but for the system roots, the worker's own dirs, the
/// worktree and `run.readable` (toolchains, git dirs, installs); the secret paths, the key
/// file and the SSH agent socket are denied even inside those.
pub fn sandbox_spec(run: &SandboxRun, dir: &Path, port: u16, tty: Option<PathBuf>) -> SandboxSpec {
    let home_dir = std::env::var_os("HOME").map(PathBuf::from);
    let mut denied: Vec<PathBuf> = home_dir
        .iter()
        .flat_map(|h| SANDBOX_SECRET_PATHS.iter().chain(&TOOLCHAIN_SECRETS).map(|s| h.join(s)))
        .chain(run.key_file.clone())
        .collect();
    denied.extend(std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from).filter(|p| p.is_absolute()));
    let (git_dirs, git_files): (Vec<PathBuf>, Vec<PathBuf>) = run.git_write.iter().cloned().partition(|p| p.is_dir());
    let own = ["home", "tmp", "guard", "run"].map(|d| dir.join(d));
    let mut spec = SandboxSpec {
        writable: [run.worktree.clone(), dir.join("home"), dir.join("tmp")]
            .into_iter()
            .chain(run.writable.iter().cloned())
            .chain(git_dirs)
            .collect(),
        writable_files: git_files,
        read_only: run.read_only.iter().chain(&run.git_read_only).cloned().collect(),
        readable: own.into_iter().chain([run.worktree.clone()]).chain(run.readable.iter().cloned()).collect(),
        denied,
        sockets: vec![dir.join("run/b.sock")],
        proxy_port: port,
        tty,
        loopback_ports: Vec::new(),
    };
    if let Some(h) = &home_dir {
        add_fluffmind(&mut spec, h);
    }
    spec
}

/// The supervisor's terminal (the pane's), if stdin is one.
fn own_tty() -> Option<PathBuf> {
    // SAFETY: ttyname on fd 0 returns a static C string or null.
    let p = unsafe { libc::ttyname(0) };
    (!p.is_null()).then(|| PathBuf::from(unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned()))
}

/// Environment variables the client inherits from the pane (an allowlist: `DATABASE_URL`,
/// `GH_TOKEN`, cloud credentials … never reach the worker), plus `LC_*`.
pub const ENV_ALLOW: [&str; 15] = [
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "TERM", "COLORTERM", "TERM_PROGRAM", "LANG", "TZ",
    "CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN", "SSL_CERT_FILE", "CDAMUX_AGENT_ID",
];

/// True when variable `k` passes into the sandbox ([`ENV_ALLOW`], `LC_*`).
pub fn env_allowed(k: &str) -> bool {
    ENV_ALLOW.contains(&k) || k.starts_with("LC_")
}

/// The client environment inside the sandbox: the allowed variables of the pane
/// ([`env_allowed`]), the spec's `env`, the proxy, the broker socket, `TMPDIR`, the
/// dedicated API key.
fn client_env(run: &SandboxRun, dir: &Path, port: u16) -> Result<Vec<(String, String)>, String> {
    let proxy = format!("http://127.0.0.1:{port}");
    let mut env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| env_allowed(k) && !STRIPPED_ENV.contains(&k.as_str()))
        .collect();
    env.extend(run.env.iter().cloned());
    crate::dev_shell::merge_path(&mut env);
    for k in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        env.push((k.into(), proxy.clone()));
    }
    // Loopback goes direct (the proxy refuses it); the profile opens only the listed ports.
    for k in ["NO_PROXY", "no_proxy"] {
        env.push((k.into(), "localhost,127.0.0.1,::1".into()));
    }
    let tmp = dir.join("tmp").to_string_lossy().into_owned();
    env.extend([
        ("CDAMUX_BROKER".to_string(), dir.join("run/b.sock").to_string_lossy().into_owned()),
        ("TMPDIR".into(), tmp.clone()),
        ("TMP".into(), tmp.clone()),
        ("TEMP".into(), tmp),
    ]);
    if let (Some(file), Some(var)) = (&run.key_file, &run.key_env) {
        // The subscription token is a long-lived login: refuse it when others can read it.
        if var == CLAUDE_TOKEN_ENV {
            let mode = fs::metadata(file).map_err(|e| format!("token file {}: {e}", file.display()))?.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                return Err(format!("token file {} is mode {mode:o}; chmod 600 it", file.display()));
            }
        }
        let key = fs::read_to_string(file).map_err(|e| format!("API key file {}: {e}", file.display()))?;
        let key = key.trim();
        if key.is_empty() || key.contains(['\n', '\0']) {
            return Err(format!("API key file {} is empty or not one line", file.display()));
        }
        env.push((var.clone(), key.to_string()));
    }
    Ok(env)
}

/// Variable of the `claude setup-token` subscription token
/// (code.claude.com/docs/en/authentication), and its file under `$CDAMUX_HOME/keys/`.
pub const CLAUDE_TOKEN_ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";
pub const CLAUDE_TOKEN_FILE: &str = "claude-oauth";

/// Size cap of the `.claude.json` read back from a worker's home.
const CLAUDE_STATE_MAX: u64 = 16 * 1024 * 1024;

/// Answer Claude Code's first-run screens in `<home>/.claude.json` (`home` is the worker's
/// `CLAUDE_CONFIG_DIR`): onboarding (theme picker and login), folder trust of `wt` and of the
/// main checkout of a linked worktree, and the approval of `api_key`. Other keys are kept.
fn seed_claude_state(home: &Path, wt: &Path, api_key: Option<&str>) -> std::io::Result<()> {
    use serde_json::{json, Value};
    let file = home.join(".claude.json");
    // The worker can write `home`, and on macOS a detached process of it can outlive the pane:
    // one descriptor, no link followed, so this read never leaves the sandbox. The write is
    // safe too: the profile denies renaming `home`, and `write_atomic` replaces a link.
    let old = crate::worker_git::read_nofollow(home, &file, CLAUDE_STATE_MAX).ok();
    let mut doc = old
        .and_then(|s| serde_json::from_slice::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let object = |v: &mut Value| {
        if !v.is_object() {
            *v = json!({});
        }
    };
    doc["hasCompletedOnboarding"] = json!(true);
    object(&mut doc["projects"]);
    // `<wt>/.git` of a linked worktree: `gitdir: <main>/.git/worktrees/<name>`.
    let main = fs::read_to_string(wt.join(".git")).ok().and_then(|s| {
        let gitdir = PathBuf::from(s.strip_prefix("gitdir:")?.trim());
        gitdir.ancestors().find(|a| a.ends_with(".git")).and_then(Path::parent).map(Path::to_path_buf)
    });
    for dir in std::iter::once(wt.to_path_buf()).chain(main) {
        let project = &mut doc["projects"][dir.to_string_lossy().as_ref()];
        object(project);
        project["hasTrustDialogAccepted"] = json!(true);
    }
    if let Some(key) = api_key {
        // Claude records an approved key by its last 20 characters.
        let tail: String = key.chars().skip(key.chars().count().saturating_sub(20)).collect();
        doc["customApiKeyResponses"] = json!({ "approved": [tail], "rejected": [] });
    }
    crate::state::write_atomic(&file, doc.to_string().as_bytes())
}

/// `cdamux worker sandbox-run <host> -- <argv>`: run `argv` under the worker's sandbox and
/// return its exit code. `agent_id` comes from the pane environment cdamux set at spawn.
pub fn sandbox_run(host: &str, agent_id: &str, argv: &[String]) -> Result<i32, String> {
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return Err("the cdamux worker sandbox runs on macOS and Linux only".into());
    }
    let dir = sandbox_dir(host).ok_or("no CDAMUX_HOME")?;
    let run: SandboxRun = serde_json::from_str(&fs::read_to_string(dir.join("spec.json")).map_err(|e| e.to_string())?)
        .map_err(|e| format!("spec.json: {e}"))?;
    if argv.is_empty() || agent_id.is_empty() {
        return Err("sandbox-run needs an agent id (CDAMUX_AGENT_ID) and a command".into());
    }
    let domains = if run.web { Vec::new() } else { run.domains.clone() };
    // Held until the client exits: `worker clean` keeps the cache of a renamed session.
    let _cache_lock = crate::nix_cache::watch(&run, &dir)?;
    let port = crate::sandbox_proxy::start_proxy(ProxyPolicy { domains, any_host: run.web, ports: vec![443], allow_private: false })
        .map_err(|e| format!("proxy: {e}"))?;
    let run_dir = dir.join("run");
    crate::paths::create_private_dir(&run_dir).map_err(|e| e.to_string())?;
    crate::sandbox_broker::start_broker(
        &run_dir.join("b.sock"),
        crate::sandbox_broker::BrokerConfig {
            agent_id: agent_id.into(),
            cdamux: run.cdamux.clone(),
            worktree: run.worktree.clone(),
            cda_hook: run.cda_hook.clone(),
            ref_dirs: vec![run.worktree.clone(), dir.join("tmp")],
            refs_dir: dir.join("refs"),
        },
    )
    .map_err(|e| format!("broker: {e}"))?;
    let plan = BoundaryPlan::new(
        &run.client,
        run.domains.clone(),
        run.web,
        run_dir.join("b.sock"),
        sandbox_spec(&run, &dir, port, own_tty()),
    );
    let env = client_env(&run, &dir, port)?;
    if run.client == "claude" {
        let api_key = env.iter().rev().find(|(k, _)| k == "ANTHROPIC_API_KEY").map(|(_, v)| v.as_str());
        // `env_clear` below: this can only be the dedicated key, never the pane's.
        seed_claude_state(&dir.join("home"), &run.worktree, api_key).map_err(|e| format!("claude first-run state: {e}"))?;
    }
    let mut cmd = if cfg!(target_os = "linux") {
        // Relay each loopback port the client may reach to a socket the namespace binds; a relay
        // that cannot start stops the run (never a shared network).
        crate::paths::create_private_dir(&run_dir.join("fwd")).map_err(|e| e.to_string())?;
        for p in plan.loopback_ports() {
            crate::sandbox_fwd::serve_relay(p, &plan.fwd_socket(p)).map_err(|e| format!("loopback relay {p}: {e}"))?;
        }
        // Resolved on the pane's PATH, never the worker's: a dev shell must not name the
        // program that builds the sandbox.
        let host_path = std::env::var_os("PATH").unwrap_or_default();
        let bwrap = crate::exec_view::find("bwrap", &host_path).ok_or("bwrap: not on PATH")?;
        let mut c = Command::new(bwrap);
        let path = env.iter().rev().find(|(k, _)| k == "PATH").map_or("", |(_, v)| v.as_str());
        c.args(plan.bwrap(&run.cdamux, path.as_ref(), argv));
        c
    } else {
        let profile = plan.seatbelt().ok_or("a sandbox path cannot be written in the profile")?;
        let profile_file = run_dir.join("profile.sb");
        crate::state::write_atomic(&profile_file, profile.as_bytes()).map_err(|e| e.to_string())?;
        let mut c = Command::new("/usr/bin/sandbox-exec");
        c.arg("-f").arg(&profile_file).arg("--").args(argv);
        c
    };
    let status = cmd
        .env_clear()
        .envs(env)
        .current_dir(&run.worktree)
        .status()
        .map_err(|e| format!("{}: {e}", cmd.get_program().to_string_lossy()))?;
    Ok(status.code().unwrap_or(1))
}

/// Grok Build (the Cursor CLI's successor): first release covered (hooks `failClosed`,
/// `--sandbox off`, permission modes).
pub const GROK_MIN_VERSION: [u64; 3] = [2, 0, 13];

/// Domains Grok Build needs (docs.grok.com/build/enterprise, firewall allowlist, 2026-12-08);
/// no installer / update hosts (auto-update is off).
pub const GROK_DOMAINS: [&str; 5] = ["cli-chat-proxy.grok.com", "auth.x.ai", "api.x.ai", "code.grok.com", "assets.grok.com"];

/// True when `grok --version` output names a version at or above [`GROK_MIN_VERSION`] (the
/// first `X.Y.Z` word; pre-release suffixes refused).
pub fn grok_version_ok(out: &str) -> bool {
    version_at_least(out, GROK_MIN_VERSION)
}

/// True when the first `X.Y.Z` word of `out` (a leading `v` dropped) is at or above `min`;
/// pre-release suffixes and anything else are refused.
pub fn version_at_least(out: &str, min: [u64; 3]) -> bool {
    out.split_whitespace()
        .map(|w| w.trim_start_matches('v'))
        .find(|w| w.split('.').count() == 3 && w.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .and_then(|w| w.split('.').map(|n| n.parse::<u64>().ok()).collect::<Option<Vec<u64>>>())
        .is_some_and(|n| n.as_slice() >= min.as_slice())
}

/// Why the CLI of `command` (`product`, at least `min`) may not run a worker, or `None`.
fn version_refusal(command: &str, client: &str, product: &str, min: [u64; 3]) -> Option<String> {
    let exe = command.split_whitespace().next().unwrap_or(client);
    let out = Command::new(exe).arg("--version").output().ok().filter(|o| o.status.success());
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let want = min.map(|n| n.to_string()).join(".");
    (!version_at_least(&text, min)).then(|| format!("{client} worker needs {product} >= {want}, `{exe} --version` gave {text:?}"))
}

/// Why the Grok CLI of `command` may not run a worker, or `None`.
pub fn grok_version_refusal(command: &str) -> Option<String> {
    version_refusal(command, "grok", "Grok Build", GROK_MIN_VERSION)
}

/// Read-only paths of a Grok worker: its config, hooks, trust and extension dirs in `home`,
/// and the worktree's agent config dirs (a project config could widen permissions or add
/// hooks) and `.git` pointer.
pub fn grok_read_only(home: &Path, wt: &Path) -> Vec<PathBuf> {
    let in_home = ["config.toml", "hooks", "requirements.toml", "managed_config.toml", "trusted_folders.toml", "sandbox.toml",
        "plugins", "skills", "agents", "personas", "auth.json", "mcp_credentials.json"];
    let in_wt = [".git", ".grok", ".claude", ".cursor", ".codex", ".agents"];
    in_home.iter().map(|p| home.join(p)).chain(in_wt.iter().map(|p| wt.join(p))).collect()
}

/// Read-only for any client under `--guard=sandbox` ([`crate::boundary`]): the worktree's agent
/// config dirs and `.git` pointer (a project config could widen permissions or add hooks).
pub fn guard_read_only(wt: &Path) -> Vec<PathBuf> {
    [".git", ".grok", ".claude", ".cursor", ".codex", ".agents"].iter().map(|p| wt.join(p)).collect()
}

/// Grok's `config.toml` for a worker: no permission prompt (`dontAsk`: unlisted denied), the
/// Claude worker allowlist's `Bash(…)` rules (same syntax) plus reads / edits (the sandbox
/// confines writes), its own sandbox off (nested Seatbelt fails), no telemetry, no update,
/// no Codex compat, web tools only with `web`.
pub fn grok_config(allow: &[String], deny: &[String], web: bool) -> Option<String> {
    let mut allow: Vec<String> = allow.iter().filter(|r| r.starts_with("Bash(")).cloned().collect();
    allow.extend(["Read(**)", "Edit(**)", "Write(**)"].map(String::from));
    if web {
        allow.push("WebFetch(*)".into());
    }
    let deny: Vec<String> = deny.iter().filter(|r| r.starts_with("Bash(")).cloned().collect();
    let doc = serde_json::json!({
        "disable_web_search": !web,
        "ui": { "permission_mode": "dontAsk" },
        "permission": { "allow": allow, "deny": deny },
        "sandbox": { "profile": "off" },
        "features": { "telemetry": false },
        "telemetry": { "mixpanel_enabled": false, "trace_upload": false },
        "cli": { "auto_update": false },
        "compat": { "codex": { "hooks": false, "skills": false } },
    });
    toml::to_string(&toml::Value::try_from(doc).ok()?).ok()
}

/// Grok's `hooks/cdamux.json`: the cdamux status hooks through the broker
/// (`<cdamux> worker broker-hook <status|session-start>`); no guard, the sandbox is the boundary.
pub fn grok_hooks(cdamux: &str) -> String {
    serde_json::to_string_pretty(&serde_json::json!({ "hooks": broker_hooks(cdamux, "") })).unwrap_or_default()
}

/// The `hooks` object of a sandboxed client with Claude's hook events (Grok, Claude): each runs
/// `<cdamux> worker broker-hook <status|session-start><suffix>`.
pub fn broker_hooks(cdamux: &str, suffix: &str) -> serde_json::Value {
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let hook = |name: &str, timeout: u32| {
        serde_json::json!([{ "hooks": [{ "type": "command", "command": format!("{} worker broker-hook {name}{suffix}", q(cdamux)), "timeout": timeout }] }])
    };
    serde_json::json!({
        "PreToolUse": hook("status", 5),
        "SessionStart": hook("session-start", 5),
        "UserPromptSubmit": hook("status", 5),
        "Stop": hook("status", 5),
        "SessionEnd": hook("status", 2),
        "Notification": hook("status", 5),
    })
}

/// Environment of a Grok worker: home, its sandbox off, no update / telemetry, no Claude /
/// Cursor compat import (their files are unreadable anyway), web fetch only with `web`.
pub fn grok_env(home: &Path, web: bool) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = vec![
        ("GROK_HOME".into(), home.to_string_lossy().into_owned()),
        ("GROK_SANDBOX".into(), "off".into()),
        ("GROK_DISABLE_AUTOUPDATER".into(), "1".into()),
        ("GROK_TELEMETRY_ENABLED".into(), "0".into()),
        ("GROK_WEB_FETCH".into(), if web { "1" } else { "0" }.into()),
    ];
    for tool in ["CLAUDE", "CURSOR"] {
        for what in ["SKILLS", "RULES", "AGENTS", "MCPS", "HOOKS"] {
            env.push((format!("GROK_{tool}_{what}_ENABLED"), "0".into()));
        }
    }
    env.extend(crate::worker::CODEX_WORKER_ENV.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    env
}

/// OpenCode v2 (ADR-019 amendment 2026-12-08 (d)): the release whose docs and source the
/// rendering follows (2.4.6, 2026-12-08). UNVERIFIED live: `opencode --version` output format.
pub const OPENCODE_MIN_VERSION: [u64; 3] = [2, 4, 6];

/// Domains an OpenCode worker reaches without `--web`: the Anthropic API only (the worker's
/// dedicated key is an `ANTHROPIC_API_KEY`). The model catalog (`models.opencode.ai`) and the
/// update check (`opencode.ai`) are off through [`opencode_env`].
pub const OPENCODE_DOMAINS: [&str; 1] = ["api.anthropic.com"];

/// OpenCode worker plugin: the guard on every tool call and the status hooks (template).
const OPENCODE_PLUGIN: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/worker-opencode-plugin.mjs"));

/// Why the OpenCode CLI of `command` may not run a worker, or `None`.
pub fn opencode_version_refusal(command: &str) -> Option<String> {
    version_refusal(command, "opencode", "OpenCode", OPENCODE_MIN_VERSION)
}

/// Read-only paths of an OpenCode worker: the extension dirs and config files of its config
/// dir (`home/config`: a plugin, tool or agent dropped there would load next start), and the
/// worktree's agent config (project config is off too, [`opencode_env`]) and `.git` pointer.
pub fn opencode_read_only(home: &Path, wt: &Path) -> Vec<PathBuf> {
    let in_config = ["opencode.json", "opencode.jsonc", "config.json", "plugins", "plugin", "tool", "tools", "agent",
        "agents", "command", "commands", "mode", "modes", "skill", "skills"];
    let in_wt = [".git", ".opencode", "opencode.json", "opencode.jsonc", ".grok", ".claude", ".cursor", ".codex", ".agents"];
    in_config.iter().map(|p| home.join("config").join(p)).chain(in_wt.iter().map(|p| wt.join(p))).collect()
}

/// The worker's OpenCode config (`OPENCODE_CONFIG`): the guard plugin at `plugin` (a dir),
/// no update, every permission denied but the listed ones (no prompt waits for a human),
/// web tools only with `web`, and deny-only `policies` for them as a second layer.
/// UNVERIFIED live: last matching `permissions` rule wins, `*` as an action, `policies` in a
/// config file. A config OpenCode rejects stops it: fail closed.
pub fn opencode_config(plugin: &Path, web: bool) -> String {
    let rule = |action: &str, effect: &str| serde_json::json!({ "action": action, "resource": "*", "effect": effect });
    let mut permissions = vec![rule("*", "deny")];
    let allowed = ["read", "edit", "glob", "grep", "shell", "subagent", "skill", "question"];
    permissions.extend(allowed.iter().map(|a| rule(a, "allow")));
    let mut policies = vec![serde_json::json!({ "action": "tool.use", "resource": "external_directory:*", "effect": "deny" })];
    for t in ["webfetch", "websearch"] {
        if web {
            permissions.push(rule(t, "allow"));
        } else {
            policies.push(serde_json::json!({ "action": "tool.use", "resource": format!("{t}:*"), "effect": "deny" }));
        }
    }
    serde_json::to_string_pretty(&serde_json::json!({
        "$schema": "https://opencode.ai/config.json",
        "update": "disable",
        "plugins": [plugin.to_string_lossy()],
        "permissions": permissions,
        "policies": policies,
    }))
    .unwrap_or_default()
}

/// The plugin's `index.mjs`: `cdamux` is the binary the status hooks go through
/// (`worker broker-hook`).
pub fn opencode_plugin(cdamux: &str, web: bool) -> Option<String> {
    Some(
        OPENCODE_PLUGIN
            .replace("__CDAMUX__", &serde_json::to_string(cdamux).ok()?)
            .replace("__WEB__", if web { "true" } else { "false" }),
    )
}

/// Environment of an OpenCode worker: config file and dir, database under `home`, no
/// project config (a worktree `opencode.json` could add a plugin), no Claude Code import
/// (`.claude`, `~/.claude`), no model catalog fetch, no update.
pub fn opencode_env(home: &Path, config: &Path) -> Vec<(String, String)> {
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let mut env: Vec<(String, String)> = vec![
        ("OPENCODE_CONFIG".into(), path(config)),
        ("OPENCODE_CONFIG_DIR".into(), path(&home.join("config"))),
        ("OPENCODE_DB".into(), path(&home.join("opencode.db"))),
    ];
    for k in ["OPENCODE_DISABLE_PROJECT_CONFIG", "OPENCODE_DISABLE_CLAUDE_CODE", "OPENCODE_DISABLE_MODELS_FETCH", "OPENCODE_DISABLE_AUTOUPDATE"] {
        env.push((k.into(), "1".into()));
    }
    env.extend(crate::worker::CODEX_WORKER_ENV.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    env
}

/// Antigravity CLI (ADR-019 amendment 2026-12-08 (e)): the release whose docs the rendering
/// follows (antigravity.google/docs/changelog, 2026-12-08). UNVERIFIED live: `agy --version`.
pub const AGY_MIN_VERSION: [u64; 3] = [1, 5, 16];

/// Domains an Antigravity worker reaches without `--web`: the Gemini Developer API (the
/// worker's dedicated `GEMINI_API_KEY`; UNVERIFIED, inferred: the docs list only the Google
/// Cloud hosts) and the client services host (antigravity.google/docs/enterprise).
pub const AGY_DOMAINS: [&str; 2] = ["generativelanguage.googleapis.com", "cloudcode-pa.googleapis.com"];

/// Domains a Factory worker reaches without `--web`: the Factory API and its WorkOS login.
/// UNVERIFIED live (no `droid` on the maintainer host): inferred from docs.factory.ai.
pub const FACTORY_DOMAINS: [&str; 2] = ["*.factory.ai", "api.workos.com"];

/// Why the Antigravity CLI of `command` may not run a worker, or `None`.
pub fn agy_version_refusal(command: &str) -> Option<String> {
    version_refusal(command, "agy", "Antigravity CLI", AGY_MIN_VERSION)
}

/// A Claude `Bash(…)` rule as an Antigravity `command(…)` rule: `Bash(x *)` / `Bash(x)` with
/// no other `*` → the word prefix `command(x)`; anything else → an anchored
/// `command(regex:…)` (`*` = any text). `None` for a non-`Bash` rule.
pub fn agy_command_rule(rule: &str) -> Option<String> {
    let body = rule.strip_prefix("Bash(")?.strip_suffix(')')?;
    let prefix = body.strip_suffix(" *").unwrap_or(body);
    if !prefix.contains('*') {
        return Some(format!("command({prefix})"));
    }
    let mut re = String::from("^");
    for c in body.chars() {
        match c {
            '*' => re.push_str(".*"),
            c if "\\^$.|?+()[]{}".contains(c) => {
                re.push('\\');
                re.push(c);
            }
            c => re.push(c),
        }
    }
    Some(format!("command(regex:{re}$)"))
}

/// Read-only paths of an Antigravity worker (its `HOME` is `home`): its settings, global
/// hooks / MCP / plugins / config dir, skills, and the worktree's agent config (`.agents/`
/// adds hooks, MCP servers, plugins; no switch turns project config off) and `.git` pointer.
pub fn agy_read_only(home: &Path, wt: &Path) -> Vec<PathBuf> {
    let in_home = [".gemini/antigravity-cli/settings.json", ".gemini/antigravity-cli/keybindings.json", ".gemini/config",
        ".agents"];
    let in_wt = [".git", ".agents", ".gemini", ".grok", ".claude", ".cursor", ".codex", ".opencode"];
    in_home.iter().map(|p| home.join(p)).chain(in_wt.iter().map(|p| wt.join(p))).collect()
}

/// The worker's `settings.json`: API-key provider, `strict` tool permission (never
/// `always-proceed` / `auto`), its own terminal sandbox off (nested Seatbelt), the Claude
/// allowlist's `Bash(…)` rules as `command(…)` rules, file tools allowed (the cdamux sandbox
/// confines them), MCP denied, web (`read_url`) only with `web`.
pub fn agy_settings(allow: &[String], deny: &[String], web: bool) -> String {
    let mut allow: Vec<String> = allow.iter().filter_map(|r| agy_command_rule(r)).collect();
    allow.extend(["read_file(*)", "write_file(*)"].map(String::from));
    let mut deny: Vec<String> = deny.iter().filter_map(|r| agy_command_rule(r)).collect();
    deny.push("mcp(*)".into());
    if web {
        allow.push("read_url(*)".into());
    } else {
        deny.push("read_url(*)".into());
    }
    serde_json::to_string_pretty(&serde_json::json!({
        "modelProvider": "gemini",
        "toolPermission": "strict",
        "enableTerminalSandbox": false,
        "showFeedbackSurvey": false,
        "permissions": { "allow": allow, "deny": deny, "ask": [] },
    }))
    .unwrap_or_default()
}

/// `~/.gemini/config/hooks.json` of the worker: a named `cdamux` hook with the cdamux status
/// hooks through the broker (`<cdamux> worker broker-hook <status|session-start>`), as
/// `cdamux-hooks wire antigravity` does for plain sessions. No guard.
pub fn agy_hooks(cdamux: &str) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let hook = |name: &str| serde_json::json!([{ "type": "command", "command": format!("{} worker broker-hook {name}", q(cdamux)), "timeout": 5 }]);
    serde_json::to_string_pretty(&serde_json::json!({ "cdamux": {
        "SessionStart": hook("session-start"),
        "PreInvocation": hook("status"),
        "PostInvocation": hook("status"),
        "Stop": hook("status"),
    }}))
    .unwrap_or_default()
}

/// Environment of an Antigravity worker: `HOME` = `home` (no variable relocates its config
/// or state), the Rust toolchain dirs of the real `user_home` kept by name (cargo and rustup
/// derive them from `HOME`), no editor / pager.
pub fn agy_env(home: &Path, user_home: Option<&Path>) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = vec![("HOME".into(), home.to_string_lossy().into_owned())];
    for (k, d) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
        if std::env::var_os(k).is_none() {
            env.extend(user_home.map(|h| h.join(d)).filter(|p| p.is_dir()).map(|p| (k.to_string(), p.to_string_lossy().into_owned())));
        }
    }
    env.extend(crate::worker::CODEX_WORKER_ENV.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    use crate::{hermetic::Command, sandbox_profile::seatbelt_profile};

    #[test]
    fn claude_first_run_state_answers_every_screen_and_follows_no_link() {
        let t = tempfile::tempdir().unwrap();
        let (home, wt) = (t.path().join("home"), t.path().join("wt"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join(".git"), "gitdir: /repo/.git/worktrees/wt\n").unwrap();
        // A link the worker left in its home: its target is neither read nor written.
        let outside = t.path().join("outside");
        fs::write(&outside, r#"{"secret":1}"#).unwrap();
        std::os::unix::fs::symlink(&outside, home.join(".claude.json")).unwrap();
        let read = || serde_json::from_str::<serde_json::Value>(&fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
        seed_claude_state(&home, &wt, None).unwrap();
        let doc = read();
        assert_eq!(doc["hasCompletedOnboarding"], true);
        for dir in [wt.to_str().unwrap(), "/repo"] {
            assert_eq!(doc["projects"][dir]["hasTrustDialogAccepted"], true, "{dir}");
        }
        assert!(doc.get("secret").is_none() && doc.get("customApiKeyResponses").is_none());
        assert_eq!(fs::read_to_string(&outside).unwrap(), r#"{"secret":1}"#);
        // What the client wrote itself is kept; the key is recorded by its tail only.
        fs::write(home.join(".claude.json"), r#"{"numStartups":3}"#).unwrap();
        seed_claude_state(&home, &wt, Some("sk-ant-api03-HEAD-01234567890123456789")).unwrap();
        let doc = read();
        assert_eq!(doc["numStartups"], 3);
        assert_eq!(doc["customApiKeyResponses"]["approved"][0], "01234567890123456789");
    }

    #[test]
    fn claude_token_reaches_the_env_only_from_a_private_file() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join(CLAUDE_TOKEN_FILE);
        fs::write(&file, "tok-123\n").unwrap();
        let run = SandboxRun {
            client: "claude".into(),
            worktree: t.path().into(),
            web: false,
            domains: Vec::new(),
            env: Vec::new(),
            key_file: Some(file.clone()),
            key_env: Some(CLAUDE_TOKEN_ENV.into()),
            read_only: Vec::new(),
            git_write: Vec::new(),
            git_read_only: Vec::new(),
            cda_hook: "/bin/cda-hook".into(),
            cdamux: "/bin/cdamux".into(),
            readable: Vec::new(),
            writable: Vec::new(),
        };
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let err = client_env(&run, t.path(), 1).unwrap_err();
        assert!(err.contains("chmod 600") && !err.contains("tok-123"), "{err}");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let env = client_env(&run, t.path(), 1).unwrap();
        assert!(env.contains(&(CLAUDE_TOKEN_ENV.to_string(), "tok-123".to_string())));
        assert!(!serde_json::to_string(&run).unwrap().contains("tok-123"), "never in spec.json");
    }

    /// The host's real toolchains (real `$HOME`, `PATH`) build under the worker profile with
    /// reads closed by default: cargo (offline, a crate without deps), node, pnpm when
    /// installed. Skipped where cargo is missing.
    #[cfg(target_os = "macos")]
    #[test]
    fn builds_run_under_the_worker_profile() {
        let _g = crate::paths::env_lock();
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
        let path = std::env::var_os("PATH").unwrap_or_default();
        let on_path = |t: &str| std::env::split_paths(&path).any(|d| d.join(t).is_file());
        if !on_path("cargo") {
            eprintln!("skip: no cargo on PATH");
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let (wt, tmp) = (t.path().join("wt"), t.path().join("tmp"));
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(wt.join("Cargo.toml"), "[package]\nname = \"hello\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        std::fs::write(wt.join("src/main.rs"), "fn main() { println!(\"hi\"); }\n").unwrap();
        std::fs::write(wt.join("package.json"), "{\"name\":\"hello\",\"version\":\"1.0.0\",\"private\":true}\n").unwrap();
        let spec = SandboxSpec {
            writable: vec![wt.clone(), tmp.clone()],
            readable: [wt.clone(), tmp.clone()].into_iter().chain(readable_exceptions(&home, &[])).collect(),
            denied: SANDBOX_SECRET_PATHS.iter().chain(&TOOLCHAIN_SECRETS).map(|s| home.join(s)).collect(),
            ..Default::default()
        };
        let profile = seatbelt_profile(&spec).unwrap();
        let pf = t.path().join("p.sb");
        std::fs::write(&pf, profile).unwrap();
        let run = |script: &str| {
            let mut env: Vec<(String, String)> = std::env::vars().filter(|(k, _)| env_allowed(k)).collect();
            env.extend([("TMPDIR".into(), tmp.to_string_lossy().into_owned()), ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into())]);
            let out = Command::new("/usr/bin/sandbox-exec")
                .arg("-f")
                .arg(&pf)
                .args(["/bin/bash", "-c", script])
                .env_clear()
                .envs(env)
                .current_dir(&wt)
                .output()
                .unwrap();
            (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
        };
        let (ok, log) = run("cargo build --offline -q && ./target/debug/hello");
        assert!(ok && log.contains("hi"), "cargo build in the sandbox: {log}");
        if on_path("node") {
            let (ok, log) = run("node -e 'console.log(1+1)'");
            assert!(ok && log.contains('2'), "node in the sandbox: {log}");
        }
        if on_path("pnpm") {
            let (ok, log) = run("pnpm --version && pnpm install --offline");
            assert!(ok, "pnpm in the sandbox: {log}");
        }
        eprintln!("built in the sandbox: cargo, node={}, pnpm={}", on_path("node"), on_path("pnpm"));
        // And still nothing else of $HOME.
        let (ok, _) = run(&format!("ls '{}'", home.display()));
        assert!(!ok, "$HOME listing stays closed");
    }

    #[test]
    fn fluffmind_ports_and_codex_entries() {
        let t = tempfile::tempdir().unwrap();
        let creds = t.path().join("credentials.toml");
        std::fs::write(
            &creds,
            "[[credential]]\norigin = \"http://127.0.0.1:8788\"\nvault = \"v\"\ntoken = \"t\"\nservice = true\n\
             [[credential]]\norigin = \"https://notes.example.com\"\nvault = \"v\"\ntoken = \"t\"\n\
             [[credential]]\norigin = \"http://localhost:9001/\"\nvault = \"w\"\ntoken = \"t\"\n",
        )
        .unwrap();
        assert_eq!(fluffmind_loopback_ports(&creds), [8788, 9001], "remote origins are not opened");
        assert!(fluffmind_loopback_ports(&t.path().join("missing.toml")).is_empty());
        std::fs::write(&creds, "not toml [").unwrap();
        assert!(fluffmind_loopback_ports(&creds).is_empty());
        assert_eq!(loopback_port("http://10.0.0.1:80"), None);
        let home = Path::new("/home/u");
        let modes: Vec<&str> = fluffmind_codex_entries(home).iter().map(|e| e.1).collect();
        assert_eq!(modes, ["read", "write", "deny"]);
        let e = fluffmind_codex_entries(home);
        assert!(e[0].0.ends_with("fluffmind/credentials.toml") && e[1].0.ends_with("fluffmind/outbox"), "{e:?}");
    }

    /// K5 under the real Seatbelt profile: credentials read-only, outbox writable, the data
    /// dir neither readable nor writable, the service's loopback port reachable (and not
    /// another one).
    #[cfg(target_os = "macos")]
    #[test]
    fn fluffmind_files_under_the_worker_profile() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        let fm = fluffmind_paths(home);
        let service = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = service.local_addr().unwrap().port();
        std::fs::create_dir_all(fm.credentials.parent().unwrap()).unwrap();
        std::fs::write(&fm.credentials, format!("[[credential]]\norigin = \"http://127.0.0.1:{port}\"\nvault = \"v\"\ntoken = \"t\"\n")).unwrap();
        std::fs::create_dir_all(&fm.data).unwrap();
        std::fs::write(fm.data.join("fluffmind.db"), "DB").unwrap();
        let mut spec = SandboxSpec::default();
        add_fluffmind(&mut spec, home);
        assert_eq!(spec.loopback_ports, [port]);
        let pf = home.join("p.sb");
        std::fs::write(&pf, seatbelt_profile(&spec).unwrap()).unwrap();
        let run = |script: &str| {
            Command::new("/usr/bin/sandbox-exec").arg("-f").arg(&pf).args(["/bin/bash", "-c", script]).status().unwrap().success()
        };
        let q = |p: &Path| format!("'{}'", p.display());
        assert!(run(&format!("cat {} >/dev/null", q(&fm.credentials))), "credentials readable");
        assert!(!run(&format!("echo x >> {}", q(&fm.credentials))), "credentials read-only");
        assert!(run(&format!("mkdir -p {0} && echo e > {0}/e1.json && cat {0}/e1.json", q(&fm.outbox))), "outbox writable");
        assert!(!run(&format!("cat {}", q(&fm.data.join("fluffmind.db")))), "data dir unreadable");
        assert!(!run(&format!("echo x > {}", q(&fm.data.join("new")))), "data dir unwritable");
        assert!(run(&format!("exec 3<>/dev/tcp/127.0.0.1/{port}")), "the service port");
        let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let other_port = other.local_addr().unwrap().port();
        assert!(!run(&format!("exec 3<>/dev/tcp/127.0.0.1/{other_port}")), "another local port");
    }

    #[test]
    fn only_allowed_env_names_pass() {
        for k in ["GH_TOKEN", "AWS_PROFILE", "OPENAI_API_KEY", "DATABASE_URL", "SSH_AUTH_SOCK", "TMUX", "NIX_CONFIG", "GIT_DIR"] {
            assert!(!env_allowed(k), "{k}");
        }
        for k in ["PATH", "HOME", "TERM", "LANG", "LC_ALL", "CARGO_HOME", "CDAMUX_AGENT_ID"] {
            assert!(env_allowed(k), "{k}");
        }
    }

    #[test]
    fn grok_version_gate() {
        for ok in ["2.0.13", "grok 2.0.13", "grok version 2.1.0", "v3.0.0"] {
            assert!(grok_version_ok(ok), "{ok}");
        }
        for bad in ["2.0.12", "1.0.94", "2026.12.04-3564be9", "", "grok"] {
            assert!(!grok_version_ok(bad), "{bad}");
        }
    }

    #[test]
    fn grok_config_denies_unlisted_and_web() {
        let cfg: toml::Table = grok_config(&["Bash(cargo *)".into(), "Edit(//w/**)".into()], &["Bash(sudo *)".into()], false)
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(cfg["ui"]["permission_mode"].as_str(), Some("dontAsk"));
        assert_eq!(cfg["sandbox"]["profile"].as_str(), Some("off"), "nested Seatbelt fails");
        assert_eq!(cfg["disable_web_search"].as_bool(), Some(true));
        let allow: Vec<&str> = cfg["permission"]["allow"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert!(allow.contains(&"Bash(cargo *)") && !allow.iter().any(|r| r.starts_with("WebFetch")), "{allow:?}");
        let web: toml::Table = grok_config(&[], &[], true).unwrap().parse().unwrap();
        assert_eq!(web["disable_web_search"].as_bool(), Some(false));
        let web_allow: Vec<&str> = web["permission"]["allow"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert!(web_allow.contains(&"WebFetch(*)"), "{web_allow:?}");
        let h: serde_json::Value = serde_json::from_str(&grok_hooks("/opt/cdamux")).unwrap();
        assert!(!h.to_string().contains("failClosed") && !h.to_string().contains("codex-guard"), "no guard: {h}");
        assert_eq!(h["hooks"]["Stop"][0]["hooks"][0]["command"], "'/opt/cdamux' worker broker-hook status");
        assert_eq!(h["hooks"]["SessionStart"][0]["hooks"][0]["command"], "'/opt/cdamux' worker broker-hook session-start");
    }

    #[test]
    fn agy_rendering_maps_the_allowlist_and_denies_web() {
        assert_eq!(agy_command_rule("Bash(cargo *)").as_deref(), Some("command(cargo)"));
        assert_eq!(agy_command_rule("Bash(git push)").as_deref(), Some("command(git push)"));
        assert_eq!(agy_command_rule("Bash(git push * -f *)").as_deref(), Some("command(regex:^git push .* -f .*$)"));
        assert_eq!(agy_command_rule("Bash(nix build .#*)").as_deref(), Some(r"command(regex:^nix build \.#.*$)"));
        assert_eq!(agy_command_rule("Read(//**)"), None);
        for ok in ["1.5.16", "agy 1.5.22", "v2.0.0"] {
            assert!(version_at_least(ok, AGY_MIN_VERSION), "{ok}");
        }
        for bad in ["1.5.15", "", "agy"] {
            assert!(!version_at_least(bad, AGY_MIN_VERSION), "{bad}");
        }
        let s: serde_json::Value =
            serde_json::from_str(&agy_settings(&["Bash(cargo *)".into(), "Edit(/w/**)".into()], &["Bash(sudo *)".into()], false)).unwrap();
        assert_eq!(s["toolPermission"], "strict", "never always-proceed / auto");
        assert_eq!(s["enableTerminalSandbox"], false, "nested Seatbelt");
        assert_eq!(s["modelProvider"], "gemini");
        let list = |k: &str| s["permissions"][k].as_array().unwrap().iter().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>();
        assert_eq!(list("allow"), ["command(cargo)", "read_file(*)", "write_file(*)"]);
        assert_eq!(list("deny"), ["command(sudo)", "mcp(*)", "read_url(*)"]);
        let web: serde_json::Value = serde_json::from_str(&agy_settings(&[], &[], true)).unwrap();
        assert!(web["permissions"]["allow"].as_array().unwrap().contains(&"read_url(*)".into()));
        let h: serde_json::Value = serde_json::from_str(&agy_hooks("/opt/cdamux")).unwrap();
        assert!(h["cdamux"].get("PreToolUse").is_none(), "no guard hook: {h}");
        assert_eq!(h["cdamux"]["Stop"][0]["command"], "'/opt/cdamux' worker broker-hook status");
        let ro = agy_read_only(Path::new("/s/home"), Path::new("/w"));
        for p in ["/s/home/.gemini/config", "/s/home/.gemini/antigravity-cli/settings.json", "/w/.agents", "/w/.gemini"] {
            assert!(ro.contains(&PathBuf::from(p)), "{p}");
        }
        let env = agy_env(Path::new("/s/home"), None);
        assert_eq!(env[0], ("HOME".to_string(), "/s/home".to_string()));
    }

    #[test]
    fn opencode_rendering_denies_by_default_and_web() {
        for ok in ["2.4.6", "opencode 2.4.6", "v2.5.0", "3.0.0\n"] {
            assert!(version_at_least(ok, OPENCODE_MIN_VERSION), "{ok}");
        }
        for bad in ["2.4.5", "1.14.0", "local", "", "2.4.6-beta.1"] {
            assert!(!version_at_least(bad, OPENCODE_MIN_VERSION), "{bad}");
        }
        let cfg: serde_json::Value = serde_json::from_str(&opencode_config(Path::new("/g/opencode-plugin"), false)).unwrap();
        let perms = cfg["permissions"].as_array().unwrap();
        assert_eq!(perms[0], serde_json::json!({ "action": "*", "resource": "*", "effect": "deny" }), "unlisted: denied, never asked");
        assert!(!perms.iter().any(|p| p["action"] == "webfetch" || p["action"] == "websearch" || p["action"] == "external_directory"));
        let denied: Vec<&str> = cfg["policies"].as_array().unwrap().iter().filter_map(|p| p["resource"].as_str()).collect();
        assert_eq!(denied, ["external_directory:*", "webfetch:*", "websearch:*"]);
        assert_eq!(cfg["plugins"], serde_json::json!(["/g/opencode-plugin"]));
        assert_eq!(cfg["update"], "disable");
        let web: serde_json::Value = serde_json::from_str(&opencode_config(Path::new("/g/p"), true)).unwrap();
        assert!(web["permissions"].as_array().unwrap().iter().any(|p| p["action"] == "webfetch" && p["effect"] == "allow"));
        assert_eq!(web["policies"].as_array().unwrap().len(), 1, "web tools not denied with --web");

        let env = opencode_env(Path::new("/s/home"), Path::new("/s/guard/opencode.json"));
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("OPENCODE_CONFIG"), Some("/s/guard/opencode.json"));
        assert_eq!(get("OPENCODE_CONFIG_DIR"), Some("/s/home/config"));
        for k in ["OPENCODE_DISABLE_PROJECT_CONFIG", "OPENCODE_DISABLE_CLAUDE_CODE", "OPENCODE_DISABLE_MODELS_FETCH", "OPENCODE_DISABLE_AUTOUPDATE"] {
            assert_eq!(get(k), Some("1"), "{k}");
        }
        let ro = opencode_read_only(Path::new("/s/home"), Path::new("/w"));
        for p in ["/s/home/config/plugins", "/s/home/config/opencode.json", "/w/.opencode", "/w/opencode.json", "/w/.git"] {
            assert!(ro.contains(&PathBuf::from(p)), "{p}");
        }
        let plugin = opencode_plugin("/opt/cdamux", false).unwrap();
        assert!(plugin.contains(r#"const CDAMUX = "/opt/cdamux";"#) && plugin.contains("const WEB = false;"));
        assert!(!plugin.contains("__CDAMUX__") && !plugin.contains("__WEB__") && !plugin.contains("codex-guard"));
    }
}

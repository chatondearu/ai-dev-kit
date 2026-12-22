//! macOS Seatbelt profile for a worker client run whole-process under `sandbox-exec`
//! (ADR-019 amendment 2026-12-08 (c)). Closed by default; derived from the Codex base,
//! network and preferences policies (openai/codex `codex-rs/sandboxing/src/*.sbpl`,
//! Apache-2.0) without the keychain (`com.apple.SecurityServer`): the agent and the
//! worker's code share this one profile.
//! - Reads: closed by default (second review of #506: an open disk read other repos, other
//!   agents' config dirs, `$TMPDIR`): only [`SYSTEM_READ`] and `readable` (toolchains, the
//!   worktree, the worker's own dirs), all made canonical; metadata (`stat`) of any path
//!   stays readable so paths resolve.
//! - Writes: `writable` dirs minus `read_only` paths under them, `writable_files` (literal),
//!   ttys and `/dev/null`; no system temp dir.
//! - Network: only `localhost:<proxy_port>` (the cdamux CONNECT proxy) and the unix
//!   sockets under `sockets` (the cdamux broker); no other unix socket (tmux server, SSH /
//!   GPG agent), no XPC service, no AppleEvents, no keystroke injection (`TIOCSTI`).
//! - Signals and process info: same sandbox only.

use std::path::{Path, PathBuf};

/// What the profile opens; every path is made canonical (existing prefix resolved).
#[derive(Debug, Clone, Default)]
pub struct SandboxSpec {
    pub writable: Vec<PathBuf>,
    pub writable_files: Vec<PathBuf>,
    pub read_only: Vec<PathBuf>,
    /// Read roots beyond [`SYSTEM_READ`] (subpaths, canonical).
    pub readable: Vec<PathBuf>,
    pub sockets: Vec<PathBuf>,
    pub proxy_port: u16,
    /// Never read nor written, even inside `readable` / `writable` (secrets that sit in a
    /// toolchain dir, e.g. `~/.cargo/credentials.toml`): emitted after every allow.
    pub denied: Vec<PathBuf>,
    /// The worker pane's own terminal (`ttyname(0)` of the supervisor): the only existing
    /// tty it may open. Every other `/dev/ttys*` / `/dev/pty*` (other panes, the human's
    /// shell) stays closed: reading one steals what is typed there.
    pub tty: Option<PathBuf>,
    /// Loopback ports reachable directly (the local Fluffmind agent service, K5).
    pub loopback_ports: Vec<u16>,
}

/// `p` with its longest existing prefix resolved (`/var` → `/private/var`, links followed).
pub fn canonical(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(real) = cur.canonicalize() {
            return rest.iter().rev().fold(real, |acc: PathBuf, c| acc.join(c));
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                cur = parent.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// A Seatbelt string literal for `p`; `None` when `p` holds a quote, backslash or newline.
fn lit(p: &Path) -> Option<String> {
    let s = canonical(p).to_string_lossy().into_owned();
    (s.starts_with('/') && !s.contains(['"', '\\', '\n', '\r'])).then(|| format!("\"{s}\""))
}

const BASE: &str = r#"(version 1)
(deny default)
(allow process-exec)
(allow process-fork)
(allow signal (target same-sandbox))
(allow process-info* (target same-sandbox))
(allow file-write-data (require-all (path "/dev/null") (vnode-type CHARACTER-DEVICE)))
(allow sysctl-read)
(allow sysctl-write (sysctl-name "kern.grade_cputype"))
(allow iokit-open (iokit-registry-entry-class "RootDomainUserClient"))
(allow mach-lookup
  (global-name "com.apple.system.opendirectoryd.libinfo")
  (global-name "com.apple.system.opendirectoryd.membership")
  (global-name "com.apple.PowerManagement.control")
  (global-name "com.apple.bsd.dirhelper")
  (global-name "com.apple.system.logger")
  (global-name "com.apple.system.notification_center")
  (global-name "com.apple.logd")
  (global-name "com.apple.diagnosticd")
  (global-name "com.apple.trustd")
  (global-name "com.apple.trustd.agent")
  (global-name "com.apple.TrustEvaluationAgent")
  (global-name "com.apple.ocspd")
  (global-name "com.apple.networkd")
  (global-name "com.apple.SystemConfiguration.DNSConfiguration")
  (global-name "com.apple.SystemConfiguration.configd"))
(allow ipc-posix-sem)
(allow ipc-posix-shm-read* (ipc-posix-name "apple.shm.notification_center"))
(allow system-socket (require-all (socket-domain AF_SYSTEM) (socket-protocol 2)))
(allow pseudo-tty)
(allow file-read* file-write* file-ioctl (literal "/dev/ptmx"))
(allow file-read* file-write* file-ioctl
  (require-all (regex #"^/dev/ttys[0-9]+$") (extension "com.apple.sandbox.pty")))
(allow file-read* file-write* (literal "/dev/tty"))
(allow file-read* file-write-data (literal "/dev/null") (literal "/dev/zero"))
(allow file-read-data file-write-data (subpath "/dev/fd"))
(allow network-outbound (literal "/private/var/run/syslog"))
"#;

/// System paths every process may read (Codex's macOS platform defaults, widened to the
/// developer tools and package roots a build uses). Missing ones are skipped.
pub const SYSTEM_READ: [&str; 20] = [
    "/System", "/usr", "/bin", "/sbin", "/Library/Apple", "/Library/Frameworks", "/Library/Preferences",
    "/Library/Developer/CommandLineTools", "/private/etc", "/private/var/db/timezone", "/private/var/db/dyld",
    "/private/var/select", "/opt/homebrew", "/nix", "/Applications/Xcode.app", "/dev/random", "/dev/urandom",
    "/dev/autofs_nowait", "/dev/dtracehelper", "/private/var/db/eligibilityd/eligibility.plist",
];

/// Last rules, after every allow: they win.
const TAIL: &str = r#"(deny mach-lookup (xpc-service-name-prefix ""))
(deny appleevent-send)
(deny file-ioctl (ioctl-command TIOCSTI))
"#;

/// The profile text; `None` when a path cannot be written as a literal.
pub fn seatbelt_profile(spec: &SandboxSpec) -> Option<String> {
    let mut out = String::from(BASE);
    // Reads: closed by default. Metadata anywhere (path resolution, `mkdir -p`, realpath);
    // contents only under the system roots and `readable`. Existing terminals stay out
    // (keystroke theft) but the pane's own.
    out.push_str("(allow file-read-metadata)\n(allow file-read* (literal \"/\"))\n");
    let system = SYSTEM_READ.iter().map(PathBuf::from).filter(|p| p.exists());
    for r in system.chain(spec.readable.iter().cloned()) {
        out.push_str(&format!("(allow file-read* (subpath {}))\n", lit(&r)?));
    }
    if let Some(t) = &spec.tty {
        out.push_str(&format!("(allow file-read* file-write* file-ioctl (literal {}))\n", lit(t)?));
    }
    // Writes: each writable dir minus the read-only paths under it.
    for w in &spec.writable {
        let (wl, wc) = (lit(w)?, canonical(w));
        let mut ro = String::new();
        for r in spec.read_only.iter().filter(|r| canonical(r).starts_with(&wc)) {
            let l = lit(r)?;
            ro.push_str(&format!(" (require-not (subpath {l})) (require-not (literal {l}))"));
        }
        out.push_str(&format!("(allow file-write* (require-all (subpath {wl}){ro}))\n"));
        out.push_str(&format!("(deny file-write-unlink (require-all (literal {wl}) (vnode-type DIRECTORY)))\n"));
    }
    for f in &spec.writable_files {
        out.push_str(&format!("(allow file-write* (literal {}))\n", lit(f)?));
    }
    // Network: the proxy port and the broker's sockets only.
    if spec.proxy_port != 0 {
        out.push_str(&format!("(allow network-outbound (remote ip \"localhost:{}\"))\n", spec.proxy_port));
    }
    for p in spec.loopback_ports.iter().filter(|p| **p != 0) {
        out.push_str(&format!("(allow network-outbound (remote ip \"localhost:{p}\"))\n"));
    }
    if !spec.sockets.is_empty() {
        out.push_str("(allow system-socket (socket-domain AF_UNIX))\n");
    }
    for s in &spec.sockets {
        out.push_str(&format!("(allow network-outbound (remote unix-socket (path-literal {})))\n", lit(s)?));
    }
    for d in &spec.denied {
        let l = lit(d)?;
        out.push_str(&format!("(deny file-read* file-write* (subpath {l}))\n(deny file-read* file-write* (literal {l}))\n"));
    }
    out.push_str(TAIL);
    Some(out)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::hermetic::Command;

    /// Run `script` with bash under the profile; true when it exits 0.
    fn sandboxed(profile: &str, script: &str, env: &[(&str, &str)]) -> bool {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("p.sb");
        std::fs::write(&f, profile).unwrap();
        let out = Command::new("/usr/bin/sandbox-exec")
            .arg("-f")
            .arg(&f)
            .args(["/bin/bash", "-c", script])
            .envs(env.iter().copied())
            .output()
            .unwrap();
        if !out.status.success() {
            eprintln!("sandboxed `{script}`: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        out.status.success()
    }

    #[test]
    fn seatbelt_confines_writes_reads_and_network() {
        let t = tempfile::tempdir().unwrap();
        let (wt, home, outside) = (t.path().join("wt"), t.path().join("home"), t.path().join("outside"));
        for d in [&wt, &home.join(".ssh"), &outside, &wt.join(".grok")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(home.join(".ssh/id_rsa"), "SECRET").unwrap();
        std::fs::write(wt.join(".grok/config.toml"), "x").unwrap();
        let proxy = crate::sandbox_proxy::start_proxy(crate::sandbox_proxy::ProxyPolicy {
            domains: vec![],
            any_host: false,
            ports: vec![443],
            allow_private: false,
        })
        .unwrap();
        let spec = SandboxSpec {
            writable: vec![wt.clone()],
            read_only: vec![wt.join(".grok")],
            readable: vec![wt.clone()],
            proxy_port: proxy,
            ..Default::default()
        };
        let p = seatbelt_profile(&spec).unwrap();
        let w = |path: &Path| format!("echo x > '{}'", path.display());
        assert!(sandboxed(&p, &w(&wt.join("ok.txt")), &[]), "write in the worktree");
        // (`~/.gitconfig` is unreadable: the supervisor gives git GIT_CONFIG_GLOBAL.)
        let tools = format!("cd '{}' && git --version >/dev/null && ls / >/dev/null", wt.display());
        assert!(sandboxed(&p, &tools, &[("GIT_CONFIG_GLOBAL", "/dev/null")]), "tools run");
        // Reads are closed by default: another repo, the user temp dir, /private/tmp.
        std::fs::write(outside.join("other-repo.txt"), "PRIVATE").unwrap();
        assert!(!sandboxed(&p, &format!("cat '{}'", outside.join("other-repo.txt").display()), &[]), "(f) a path outside the allowlist");
        let user_tmp = tempfile::NamedTempFile::new().unwrap();
        assert!(!sandboxed(&p, &format!("cat '{}'", user_tmp.path().display()), &[]), "(f) $TMPDIR");
        let slash_tmp = tempfile::Builder::new().tempfile_in("/tmp").unwrap();
        assert!(!sandboxed(&p, &format!("cat '{}'", slash_tmp.path().display()), &[]), "(f) /private/tmp");
        assert!(!sandboxed(&p, &w(&outside.join("no.txt")), &[]), "(c) write outside");
        assert!(!sandboxed(&p, "echo x > /tmp/cdamux-sb-test-$$", &[]), "(c) /tmp");
        assert!(!sandboxed(&p, &w(&wt.join(".grok/config.toml")), &[]), "(d) read-only config");
        assert!(!sandboxed(&p, &format!("mv '{0}/.grok' '{0}/g2'", wt.display()), &[]), "(d) no rename of it");
        assert!(!sandboxed(&p, &format!("cat '{}'", home.join(".ssh/id_rsa").display()), &[]), "(f) secret read");
        assert!(sandboxed(&p, &format!("cat '{}'", wt.join(".grok/config.toml").display()), &[]), "reads elsewhere");
        // (e) no direct network; through the proxy only listed hosts (none here: 403).
        assert!(!sandboxed(&p, "exec 3<>/dev/tcp/1.1.1.1/443", &[]), "(e) direct socket");
        assert!(sandboxed(&p, &format!("exec 3<>/dev/tcp/127.0.0.1/{proxy}"), &[]), "the proxy port");
        assert!(!sandboxed(&p, "exec 3<>/dev/tcp/127.0.0.1/22", &[]), "another local port");
        // No unix socket but the broker's: the tmux server, an SSH agent.
        let sock_dir = tempfile::Builder::new().prefix("sb").tempdir_in("/tmp").unwrap();
        let sock = sock_dir.path().join("s");
        let _l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let nc = format!("/usr/bin/nc -U -w1 '{}' </dev/null", sock.display());
        assert!(!sandboxed(&p, &nc, &[]), "(f) unix socket not listed");
        let with_sock = seatbelt_profile(&SandboxSpec { sockets: vec![sock.clone()], ..spec.clone() }).unwrap();
        assert!(sandboxed(&with_sock, &nc, &[]), "the broker socket");
        // Another pane's terminal (a pty opened here, outside the sandbox) cannot be opened;
        // the pane's own tty can.
        let (mut master, mut slave) = (0, 0);
        // SAFETY: openpty fills two fds; the name buffer is not used (null).
        let r = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
        assert_eq!(r, 0);
        // SAFETY: slave is a valid open fd; ttyname returns a static C string or null.
        let name = unsafe { std::ffi::CStr::from_ptr(libc::ttyname(slave)) }.to_string_lossy().into_owned();
        let open_tty = format!("exec 3<>'{name}'");
        assert!(!sandboxed(&p, &open_tty, &[]), "(f) another pane's tty {name}");
        let own = seatbelt_profile(&SandboxSpec { tty: Some(PathBuf::from(&name)), ..spec.clone() }).unwrap();
        assert!(sandboxed(&own, &open_tty, &[]), "the pane's own tty");
        // SAFETY: closing the fds this test opened.
        unsafe {
            libc::close(master);
            libc::close(slave);
        }
        // The keychain is not reachable: an item the user's keychain holds (attributes only,
        // never the secret) is found outside the sandbox and not inside. Skipped on a host
        // whose keychain holds none of these.
        for service in ["cursor-access-token", "Chrome Safe Storage", "gh:github.com", "Slack Safe Storage"] {
            let lookup = format!("/usr/bin/security find-generic-password -s '{service}' >/dev/null 2>&1");
            let outside = Command::new("/bin/bash").args(["-c", &lookup]).status().unwrap().success();
            if outside {
                assert!(!sandboxed(&p, &lookup, &[]), "(f) keychain item {service} readable in the sandbox");
                break;
            }
        }
    }
}

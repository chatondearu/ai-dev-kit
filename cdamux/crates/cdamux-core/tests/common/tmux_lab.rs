//! Throwaway tmux server for integration tests (#641).
//!
//! A login shell sources `/etc/profile`, which can replace `PATH` and run the real
//! `claude`. Call [`hermetic`] before the first tmux command, and install
//! [`TmuxLab::script`] as the `tmux` wrapper. Drop runs `kill-server` on panic too.

use cdamux_core::hermetic::Command;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};

static NEXT: AtomicU32 = AtomicU32::new(0);

pub struct TmuxLab {
    pub socket: String,
    real_tmux: String,
    tmpdir: PathBuf,
}

impl TmuxLab {
    /// `slug` is stable (`lifecycle`). The socket is `cdamux-{slug}-test-{pid}-{n}`.
    pub fn new(real_tmux: &str, slug: &str, tmpdir: &Path) -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let socket = format!("cdamux-{slug}-test-{}-{n}", std::process::id());
        Self {
            socket,
            real_tmux: real_tmux.to_string(),
            tmpdir: tmpdir.to_path_buf(),
        }
    }

    /// Wrapper: `default-shell` is `/bin/sh` via `-f`, and client flags such as `-C`
    /// are passed through unchanged. `conf` is an extra tmux config (`/dev/null` if none).
    #[allow(dead_code)] // binaries that only log argv call `script_before`
    pub fn script(&self, conf: &str) -> String {
        self.script_before(conf, "")
    }

    /// Like [`script`](Self::script), with shell lines inserted before the final `exec`
    /// (for example an argv log).
    pub fn script_before(&self, conf: &str, before_exec: &str) -> String {
        let generated = self.tmpdir.join(format!(".tmux-{}.conf", self.socket));
        // Pin after `source-file` so a test config cannot put the login shell back.
        let mut body = String::new();
        if conf != "/dev/null" {
            let quoted = conf.replace('\\', "\\\\").replace('"', "\\\"");
            body.push_str(&format!("source-file \"{quoted}\"\n"));
        }
        body.push_str("set -g default-shell /bin/sh\n");
        std::fs::write(&generated, body).unwrap();
        let real = sh_quote(&self.real_tmux);
        let sock = sh_quote(&self.socket);
        let file = sh_quote(&generated.to_string_lossy());
        format!(
            "#!/bin/sh\nexport SHELL=/bin/sh\n{before_exec}exec {real} -L {sock} -f {file} \"$@\"\n"
        )
    }
}

impl Drop for TmuxLab {
    fn drop(&mut self) {
        let Some(sock) = find_socket(&self.tmpdir, &self.socket) else {
            return;
        };
        let Ok(sock_real) = sock.canonicalize() else {
            return;
        };
        let Ok(root) = self.tmpdir.canonicalize() else {
            return;
        };
        let rendered = sock_real.to_string_lossy();
        if !sock_real.starts_with(&root) || rendered.contains("/default") {
            return;
        }
        let _ = Command::new(&self.real_tmux)
            .args(["-L", &self.socket, "kill-server"])
            .env("TMUX_TMPDIR", &self.tmpdir)
            .env("SHELL", "/bin/sh")
            .env_remove("TMUX")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// `SHELL=/bin/sh`, `HOME` and `XDG_CONFIG_HOME` under `home` (a temp dir).
///
/// Also writes `$HOME/.profile` so a login pane keeps this process's `PATH`
/// after `/etc/profile` (NixOS `set-environment` replaces `PATH` and the pane
/// otherwise resolves the real `claude`). The same file unsets `PROMPT_COMMAND`:
/// NixOS `/etc/bashrc` (sourced from `/etc/profile`) installs a direnv hook that
/// loads the repo `.envrc` and blocks the pane on `mise trust` before any prompt.
///
/// Bind the result (`let _env = hermetic(..)`): dropping it restores the previous values.
#[allow(dead_code)]
#[must_use]
pub fn hermetic(home: &Path) -> EnvRestore {
    let restore = EnvRestore(
        ["SHELL", "HOME", "XDG_CONFIG_HOME", "CDAMUX_HOME"]
            .into_iter()
            .map(|k| (k, std::env::var_os(k)))
            .collect(),
    );
    std::env::set_var("SHELL", "/bin/sh");
    std::env::set_var("HOME", home);
    let xdg = home.join("config");
    let _ = std::fs::create_dir_all(&xdg);
    std::env::set_var("XDG_CONFIG_HOME", &xdg);
    // #675: in-process cdamux state calls must never reach the operator's live `$CDAMUX_HOME`.
    std::env::set_var("CDAMUX_HOME", home.join("cdamux-home"));
    let mut profile = String::from("unset PROMPT_COMMAND\n");
    if let Ok(path) = std::env::var("PATH") {
        profile.push_str(&format!("export PATH={}\n", sh_quote(&path)));
    }
    std::fs::write(home.join(".profile"), profile).unwrap();
    restore
}

/// Puts the environment variables changed by [`hermetic`] back on drop.
pub struct EnvRestore(Vec<(&'static str, Option<std::ffi::OsString>)>);

impl Drop for EnvRestore {
    fn drop(&mut self) {
        for (k, v) in self.0.drain(..) {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
}

/// Temp dir for a lab's `TMUX_TMPDIR`. Under `/tmp`, not `$TMPDIR`: on macOS that is
/// `/var/folders/...`, which pushes the socket path past the 104-byte limit and tmux
/// fails with "File name too long" (#711).
#[allow(dead_code)]
pub fn short_tempdir() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("cdx").tempdir_in("/tmp").unwrap()
}

fn find_socket(tmpdir: &Path, name: &str) -> Option<PathBuf> {
    let direct = tmpdir.join(name);
    if direct.exists() {
        return Some(direct);
    }
    let rd = std::fs::read_dir(tmpdir).ok()?;
    for ent in rd.flatten() {
        let p = ent.path();
        let file_name = p.file_name()?.to_string_lossy();
        if p.is_dir() && file_name.starts_with("tmux-") {
            let sock = p.join(name);
            if sock.exists() {
                return Some(sock);
            }
        }
    }
    None
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

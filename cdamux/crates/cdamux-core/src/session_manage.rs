//! Kill, rename, fork naming, attach helpers.

use crate::send::{spawn_err, tmux_has_session, SendError};
use crate::tmux::{is_shell_command, list_tmux_sessions, HOME_SESSION_NAME, NAV_SESSION_NAME};
use std::process::{Command, Stdio};

/// Session option on `cdamux-nav` remembering where Alt-N / `q` should return.
const NAV_RETURN_OPTION: &str = "@cdamux_nav_return";

/// Run `tmux <args>`; `SendFailed` on a non-zero exit.
fn tmux_ok(args: &[&str]) -> Result<(), SendError> {
    let status = Command::new("tmux").args(args).status().map_err(spawn_err)?;
    if status.success() {
        Ok(())
    } else {
        Err(SendError::SendFailed)
    }
}

/// True when `name` is the cdamux home / dashboard session.
pub fn is_home_session(name: &str) -> bool {
    name == HOME_SESSION_NAME
}

/// True when `name` is the dedicated Fleet navigator session (#337).
pub fn is_nav_session(name: &str) -> bool {
    name == NAV_SESSION_NAME
}

/// Args for `tmux new-session -A -s cdamux cdamux` (outside-tmux dashboard entry).
pub fn home_session_new_argv() -> [&'static str; 5] {
    ["new-session", "-A", "-s", HOME_SESSION_NAME, "cdamux"]
}

/// Create the home session detached if missing (runs `cdamux` as the pane command).
/// An existing home pane running a plain shell (tmux-resurrect / continuum restore it
/// with the default shell over the stale screen) is respawned with `cdamux`.
pub fn ensure_home_session() -> Result<(), SendError> {
    if !tmux_has_session(HOME_SESSION_NAME)? {
        tmux_ok(&["new-session", "-d", "-s", HOME_SESSION_NAME, "cdamux"])?;
        neutralize_detach_on_destroy();
        return Ok(());
    }
    let target = format!("={HOME_SESSION_NAME}:");
    if pane_current_command(&target).is_some_and(|c| is_shell_command(&c)) {
        // Best effort: a failed repair must not block the kill that needs a home session.
        let _ = tmux_ok(&["respawn-pane", "-k", "-t", &target, "cdamux"]);
    }
    Ok(())
}

/// Create the navigator session detached if missing (`cdamux nav --in-session`).
pub fn ensure_nav_session() -> Result<(), SendError> {
    if !tmux_has_session(NAV_SESSION_NAME)? {
        tmux_ok(&[
            "new-session",
            "-d",
            "-s",
            NAV_SESSION_NAME,
            "cdamux",
            "nav",
            "--in-session",
        ])?;
        neutralize_detach_on_destroy();
        return Ok(());
    }
    let target = format!("={NAV_SESSION_NAME}:");
    if pane_current_command(&target).is_some_and(|c| is_shell_command(&c)) {
        let _ = tmux_ok(&[
            "respawn-pane",
            "-k",
            "-t",
            &target,
            "cdamux",
            "nav",
            "--in-session",
        ]);
    }
    Ok(())
}

fn set_nav_return(session: &str) -> Result<(), SendError> {
    // Same target style as mark_session_cdamux_return (plain name, not `=name`).
    tmux_ok(&[
        "set-option",
        "-t",
        NAV_SESSION_NAME,
        NAV_RETURN_OPTION,
        session,
    ])
}

fn nav_return_session() -> Option<String> {
    let out = Command::new("tmux")
        .args([
            "display-message",
            "-p",
            "-t",
            NAV_SESSION_NAME,
            &format!("#{{{NAV_RETURN_OPTION}}}"),
        ])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!name.is_empty() && !is_nav_session(&name)).then_some(name)
}

/// Session to land on when leaving the navigator (`q` / toggle): stored return, else home.
pub fn nav_return_or_home() -> String {
    nav_return_session()
        .filter(|s| tmux_has_session(s).unwrap_or(false))
        .unwrap_or_else(|| HOME_SESSION_NAME.to_string())
}

/// Switch `client` to the navigator (create if needed), or back to the stored return
/// session when already on it. Never join-pane into agent sessions.
pub fn toggle_nav_client(client: &str) -> Result<(), SendError> {
    use crate::sidebar::client_session;
    let current = client_session(client).map_err(|_| SendError::SendFailed)?;
    if is_nav_session(&current) {
        let back = nav_return_or_home();
        if is_home_session(&back) {
            ensure_home_session()?;
        }
        return tmux_ok(&[
            "switch-client",
            "-c",
            client,
            "-t",
            &format!("={back}"),
        ]);
    }
    ensure_nav_session()?;
    set_nav_return(&current)?;
    tmux_ok(&[
        "switch-client",
        "-c",
        client,
        "-t",
        &format!("={NAV_SESSION_NAME}"),
    ])
}

/// Leave the navigator for `session` (Enter / `q`); updates the Alt-N return target.
pub fn leave_nav_to_session(session: &str) -> Result<(), SendError> {
    if is_nav_session(session) {
        return Err(SendError::SendFailed);
    }
    if is_home_session(session) {
        ensure_home_session()?;
    } else if !tmux_has_session(session)? {
        return Err(SendError::SessionNotFound(session.to_string()));
    }
    let _ = set_nav_return(session);
    switch_client_quiet(session)
}

fn pane_current_command(target: &str) -> Option<String> {
    let out = Command::new("tmux")
        .args(["display-message", "-p", "-t", target, "#{pane_current_command}"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Current client session name when inside tmux (`None` outside or on failure).
pub fn current_tmux_session() -> Option<String> {
    if std::env::var_os("TMUX").is_none() {
        return None;
    }
    let out = Command::new("tmux")
        .args(["display-message", "-p", "#{session_name}"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// Ensure home before kill when this client is on `killing` and no other visible
/// (non-home) session would remain — so the client has a session to land on.
pub fn should_ensure_home_before_kill(
    current: Option<&str>,
    killing: &str,
    visible_non_home: &[&str],
) -> bool {
    if is_home_session(killing) {
        return false;
    }
    current == Some(killing) && !visible_non_home.iter().any(|n| *n != killing)
}

/// Read global `detach-on-destroy` (`None` if tmux missing / option unset).
fn detach_on_destroy_get() -> Option<String> {
    let out = Command::new("tmux")
        .args(["show-options", "-gv", "detach-on-destroy"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

fn detach_on_destroy_set(value: &str) -> Result<(), SendError> {
    // Captured: best effort, and `spawn --json` must not forward tmux's stderr.
    let out = Command::new("tmux")
        .args(["set-option", "-g", "detach-on-destroy", value])
        .output()
        .map_err(spawn_err)?;
    out.status.success().then_some(()).ok_or(SendError::SendFailed)
}

/// tmux 3.7.x: global `detach-on-destroy next|previous` makes ANY `kill-session`
/// (ours or a bare `tmux kill-session` from a shell/agent) exit the whole server.
/// Flip it to `on` and leave it: host configs (e.g. nix-darwin `/etc/tmux.conf`)
/// set `next` again on every server start, so callers run this whenever cdamux
/// creates a session, not only before its own kill. Best effort.
pub fn neutralize_detach_on_destroy() {
    if matches!(detach_on_destroy_get().as_deref(), Some("next" | "previous")) {
        let _ = detach_on_destroy_set("on");
    }
}

/// Switch the current client to `session` without setting `@cdamux_return`
/// (used before kill so pane-died does not reopen a popup).
fn switch_client_quiet(session: &str) -> Result<(), SendError> {
    tmux_ok(&["switch-client", "-t", &format!("={session}")])
}

pub fn kill_tmux_session(name: &str) -> Result<(), SendError> {
    if !tmux_has_session(name)? {
        return Err(SendError::SessionNotFound(name.to_string()));
    }
    let current = current_tmux_session();
    let visible: Vec<String> = list_tmux_sessions()
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.name)
        .collect();
    let visible_refs: Vec<&str> = visible.iter().map(String::as_str).collect();
    // Leave the session before destroying it so the client is not detached.
    if current.as_deref() == Some(name) && !is_home_session(name) {
        ensure_home_session()?;
        let _ = switch_client_quiet(HOME_SESSION_NAME);
    } else if should_ensure_home_before_kill(current.as_deref(), name, &visible_refs) {
        ensure_home_session()?;
    }
    neutralize_detach_on_destroy();
    tmux_ok(&["kill-session", "-t", &format!("={name}")])
}

pub fn rename_tmux_session(old: &str, new: &str) -> Result<(), SendError> {
    if new.trim().is_empty() {
        return Err(SendError::SendFailed);
    }
    if !tmux_has_session(old)? {
        return Err(SendError::SessionNotFound(old.to_string()));
    }
    if tmux_has_session(new)? {
        return Err(SendError::SendFailed);
    }
    // Exact target, and tmux's own error text never reaches a CLI caller (it may name paths).
    let status = Command::new("tmux")
        .args(["rename-session", "-t", &format!("={old}"), new])
        .stderr(Stdio::null())
        .status()
        .map_err(spawn_err)?;
    if status.success() {
        Ok(())
    } else {
        Err(SendError::SendFailed)
    }
}

/// `base`, `base-2`, `base-3`, … first name without a live session or a restore record
/// (reusing a dormant session's name would overwrite its record), and whose Nix cache is free.
pub fn unique_session_name(base: &str) -> String {
    unique_session_name_with(base, |name| {
        tmux_has_session(name).unwrap_or(false)
            || crate::session_registry::load(name).is_some()
            || crate::nix_cache::name_taken(name)
    })
}

/// Same numbering as [`unique_session_name`], for unit tests without tmux.
pub(crate) fn unique_session_name_with(base: &str, exists: impl Fn(&str) -> bool) -> String {
    if exists(base) {
        for n in 2..1000 {
            let candidate = format!("{base}-{n}");
            if !exists(&candidate) {
                return candidate;
            }
        }
    }
    base.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_name_skips_occupied_base_and_suffixes() {
        let occupied = |name: &str| matches!(name, "c-proj" | "c-proj-2");
        assert_eq!(
            unique_session_name_with("c-proj", occupied),
            "c-proj-3"
        );
        assert_eq!(unique_session_name_with("c-other", occupied), "c-other");
    }

    #[test]
    fn home_session_new_argv_is_attach_or_create() {
        assert_eq!(
            home_session_new_argv(),
            ["new-session", "-A", "-s", "cdamux", "cdamux"]
        );
        assert!(is_home_session("cdamux"));
        assert!(!is_home_session("c-proj"));
        assert!(is_nav_session("cdamux-nav"));
        assert!(!is_nav_session("cdamux"));
    }

    #[test]
    fn shell_detection_strips_login_dash() {
        assert!(is_shell_command("fish") && is_shell_command("-zsh") && is_shell_command("nu"));
        assert!(!is_shell_command("cdamux") && !is_shell_command("nvim") && !is_shell_command(""));
    }

    #[test]
    fn ensure_home_before_kill_only_for_last_attached() {
        assert!(should_ensure_home_before_kill(
            Some("work"),
            "work",
            &["work"]
        ));
        assert!(!should_ensure_home_before_kill(
            Some("work"),
            "work",
            &["work", "other"]
        ));
        assert!(!should_ensure_home_before_kill(
            Some("other"),
            "work",
            &["work"]
        ));
        assert!(!should_ensure_home_before_kill(
            Some("cdamux"),
            "cdamux",
            &[]
        ));
    }
}

/// When the agent pane exits, tmux pane-died hook can reopen cdamux (see aitools tmux template).
pub fn mark_session_cdamux_return(session: &str) -> Result<(), SendError> {
    if !tmux_has_session(session)? {
        return Err(SendError::SessionNotFound(session.to_string()));
    }
    tmux_ok(&["set-option", "-t", session, "@cdamux_return", "1"])
}

pub fn switch_client_to_session(session: &str) -> Result<(), SendError> {
    mark_session_cdamux_return(session)?;
    tmux_ok(&["switch-client", "-t", session])
}

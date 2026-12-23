//! Test fixture (#969): keep the variables of a surrounding orch session (`ORCH_TIER`,
//! `ORCH_VERIFY_TRUST`, `CDAMUX_AGENT_ID`, …) out of the tests.
//!
//! Tests spawn through [`Command`] and read the environment in-process under
//! [`crate::env_lock`]; `tests/hermetic_env.rs` fails on a test that does not. Public so the
//! integration tests and `cdamux-cli` share it; `cda-hook` includes this file by path, so it
//! uses `std` only.

use std::ffi::{OsStr, OsString};

/// Not stripped: without the sentinel `CDAMUX_HOME` of `scripts/check-hermetic-home.sh`, a test
/// that forgot its own home would write to the live one unseen (#675). The other one is typed
/// by a developer to accept snapshots.
const KEPT: [&str; 2] = ["CDAMUX_HOME", "CDAMUX_UPDATE_SNAPSHOTS"];

/// The session variables this process has now, with their values.
pub fn session_vars() -> Vec<(OsString, OsString)> {
    let is_session = |k: &str| ["ORCH_", "CDAMUX_", "CDA_"].iter().any(|p| k.starts_with(p)) && !KEPT.contains(&k);
    std::env::vars_os().filter(|(k, _)| k.to_str().is_some_and(is_session)).collect()
}

/// Stands in for `std::process::Command` in tests: `Command::new` returns a std command
/// without the session variables. A test sets the ones it needs with `.env(…)`.
pub struct Command;

impl Command {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(program: impl AsRef<OsStr>) -> std::process::Command {
        let mut cmd = std::process::Command::new(program);
        for (k, _) in session_vars() {
            cmd.env_remove(k);
        }
        cmd
    }
}

/// A fake executable for tests, written by a child shell: this process never holds a write fd
/// that a parallel test's fork could inherit, which would fail the exec with ETXTBSY.
#[allow(dead_code)] // unused where `cda-hook` includes this file
pub fn write_exe(path: &std::path::Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    // `printf` is a builtin: no PATH lookup, so tests that change PATH do not matter.
    let status = Command::new("/bin/sh")
        .args(["-c", "printf %s \"$2\" > \"$1\"", "sh"])
        .arg(path)
        .arg(body)
        .status()
        .unwrap();
    assert!(status.success(), "write {}", path.display());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// For a test that needs another `PATH`: changing it in-process breaks parallel tests that
/// spawn `git` and friends (#969). `false` in the child, which runs the test body; in the
/// parent, runs `test` (`module_path!()` and the function name) alone in a child with `path`
/// as `PATH`, panics when it fails there, and returns `true`.
#[allow(dead_code)] // unused where `cda-hook` includes this file
pub fn ran_in_child_with_path(test: &str, path: impl AsRef<OsStr>) -> bool {
    const MARK: &str = "HERMETIC_PATH_CHILD";
    // The harness names tests without the crate.
    let name = test.split_once("::").map_or(test, |(_, rest)| rest);
    if std::env::var_os(MARK).is_some_and(|v| v == name) {
        return false;
    }
    let out = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", name])
        .env(MARK, name)
        .env("PATH", path)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    // "1 passed": a mistyped name runs nothing and still succeeds.
    assert!(out.status.success() && stdout.contains("1 passed"), "{name} in a child:\n{stdout}");
    true
}

/// Run the calling test binary again, without `this_test` (the caller), as inside an orch
/// session: with the variables that broke the suite in #969. Panics when a test fails there.
#[allow(dead_code)] // unused where `cda-hook` includes this file
pub fn passes_inside_an_orch_session(this_test: &str) {
    let out = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--skip", this_test])
        .envs([
            ("ORCH_VERIFY_TRUST", "untrusted"),
            ("ORCH_MAX_PARALLEL", "1"),
            ("ORCH_MAX_ITER", "1"),
            ("ORCH_TIER", "large"),
            ("ORCH_TIER_WORKER", "large"),
            ("ORCH_AGENT_WORKER", "false"),
            ("ORCH_RUN_ID", "r-parent"),
            ("ORCH_REPO", "/nonexistent/parent-repo"),
            ("ORCH_SILENT_GRAPH_SECS", "900"),
            ("CDAMUX_AGENT_ID", "a-parent"),
        ])
        .output()
        .expect("run the test binary");
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "fails inside an orch session:\n{stdout}\n{stderr}");
    assert!(!stdout.contains("running 0 tests"), "nothing ran:\n{stdout}");
}

#[cfg(test)]
mod tests {
    #[test]
    fn unit_tests_pass_inside_an_orch_session() {
        super::passes_inside_an_orch_session("unit_tests_pass_inside_an_orch_session");
    }
}

//! Spawn-time detection of bubblewrap with working unprivileged user namespaces (PLAN-686).
//! A real probe, not `/proc/sys/kernel/unprivileged_userns_clone`: that file reads `1` on Ubuntu
//! 24.04 while AppArmor (`kernel.apparmor_restrict_unprivileged_userns`) still blocks the
//! namespace.

use std::process::Command;

/// The probe: creates a user namespace and runs `true` in it.
pub const PROBE_ARGS: [&str; 5] = ["--unshare-user", "--ro-bind", "/", "/", "true"];

/// What the probe run gave: `None` when `bwrap` could not be started (missing binary).
pub struct ProbeOutcome<'a> {
    pub success: bool,
    pub stderr: &'a str,
}

/// Why the sandbox cannot run, or `None` when the probe succeeded. Pure.
pub fn probe_refusal(outcome: Option<ProbeOutcome>) -> Option<String> {
    let Some(o) = outcome else {
        return Some("--guard=sandbox on Linux needs bubblewrap (`bwrap`) on PATH: install the bubblewrap package".into());
    };
    if o.success {
        return None;
    }
    let err = o.stderr.trim();
    let denied = ["Operation not permitted", "Permission denied", "No permissions to create", "setting up uid map", "Creating new namespace failed"];
    Some(if denied.iter().any(|m| err.contains(m)) {
        format!(
            "--guard=sandbox: unprivileged user namespaces are blocked on this host (bwrap: {err}); \
             on Ubuntu 24.04 run `sudo sysctl kernel.apparmor_restrict_unprivileged_userns=0` \
             (or allow bwrap in an AppArmor profile), elsewhere enable `kernel.unprivileged_userns_clone=1`"
        )
    } else {
        format!("--guard=sandbox: the bubblewrap probe failed ({err})")
    })
}

/// Run the probe on this host.
pub fn probe() -> Option<String> {
    let out = Command::new("bwrap").args(PROBE_ARGS).output().ok();
    let stderr = out.as_ref().map(|o| String::from_utf8_lossy(&o.stderr).into_owned()).unwrap_or_default();
    probe_refusal(out.as_ref().map(|o| ProbeOutcome { success: o.status.success(), stderr: &stderr }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(success: bool, stderr: &str) -> Option<String> {
        probe_refusal(Some(ProbeOutcome { success, stderr }))
    }

    #[test]
    fn probe_outputs_map_to_a_refusal_naming_the_fix() {
        assert_eq!(refusal(true, ""), None);
        let apparmor = refusal(false, "bwrap: setting up uid map: Permission denied\n").unwrap();
        assert!(apparmor.contains("kernel.apparmor_restrict_unprivileged_userns=0"), "{apparmor}");
        let eperm = refusal(false, "bwrap: No permissions to create new namespace, likely because the kernel does not allow non-privileged user namespaces").unwrap();
        assert!(eperm.contains("kernel.apparmor_restrict_unprivileged_userns=0"), "{eperm}");
        assert!(probe_refusal(None).unwrap().contains("bubblewrap"));
        let other = refusal(false, "bwrap: execvp true: No such file or directory").unwrap();
        assert!(other.contains("probe failed") && !other.contains("sysctl"), "{other}");
    }
}

//! Native sandbox flags and deny patterns stacked inside the cdamux boundary (ADR-028, slice 3
//! of #674), all behind `--guard=sandbox`. Pure renderers: whether a native sandbox nests in
//! the cdamux one is a live check (#741), so the native flags are rendered and tested here but
//! not yet put on a launch line. The shell rules and the `Write` rules are wired for Claude.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Codex: its own sandbox, write set limited to the workspace.
#[allow(dead_code)] // rendered and tested; put on a launch line after the live check (#741)
pub fn codex_flags() -> &'static str {
    "--sandbox workspace-write"
}

/// Gemini CLI: its container / Seatbelt sandbox switch (the backend is `GEMINI_SANDBOX`).
pub fn gemini_flags() -> &'static str {
    "--sandbox"
}

/// Claude Code: `sandbox.enabled` in the settings file.
#[allow(dead_code)] // as codex_flags
pub fn claude_settings() -> Value {
    json!({ "sandbox": { "enabled": true } })
}

/// Factory droid: `sandbox.mode` in its settings file (name from the audit §5.2; the value is
/// unverified until #741).
#[allow(dead_code)] // as codex_flags
pub fn factory_settings() -> Value {
    json!({ "sandbox": { "mode": "workspace-write" } })
}

/// Effects the sandbox cannot judge by itself (network tools, remote shells, wide deletes and
/// permission changes, raw disks, the GitHub API and repo deletion), for clients that take
/// deny rules (Claude rule syntax).
pub const DENY_PATTERNS: [&str; 15] = [
    "Bash(curl *)",
    "Bash(wget *)",
    "Bash(nc *)",
    "Bash(ncat *)",
    "Bash(ssh *)",
    "Bash(scp *)",
    "Bash(rsync *)",
    "Bash(rm -rf /*)",
    "Bash(rm -rf ~*)",
    "Bash(chmod -R *)",
    "Bash(dd *)",
    "Bash(mkfs*)",
    "Bash(gh api *)",
    "Bash(gh auth *)",
    "Bash(gh repo delete*)",
];

/// Files a worker's prompts ask it to write outside the worktree: the report and the commit
/// message, both in the sandbox's own temp dir (`<sandbox dir>/tmp`, always in the write set).
pub fn scratch_files(sandbox_dir: &Path) -> [PathBuf; 2] {
    let tmp = sandbox_dir.join("tmp");
    [tmp.join("report.md"), tmp.join("commit-msg.txt")]
}

/// `Write(//<path>)` rules for the [`scratch_files`] that lie inside one of `write_set`; a
/// path with a rule metacharacter yields none.
pub fn write_rules<'a>(sandbox_dir: &Path, write_set: impl IntoIterator<Item = &'a Path>) -> Vec<String> {
    let set: Vec<&Path> = write_set.into_iter().collect();
    scratch_files(sandbox_dir)
        .into_iter()
        .filter(|f| set.iter().any(|w| f.starts_with(w)))
        .filter_map(|f| {
            let p = f.to_str()?;
            (p.starts_with('/') && !p.contains(['\'', '"', '(', ')', '*'])).then(|| format!("Write(/{p})"))
        })
        .collect()
}

/// Rules of a sandboxed worker for clients that take Claude-syntax rules (Claude, Grok,
/// Antigravity): every shell command is allowed (the OS sandbox judges effects, not spelling),
/// except the [`DENY_PATTERNS`].
pub fn shell_rules() -> (Vec<String>, Vec<String>) {
    (vec!["Bash(*)".into()], DENY_PATTERNS.iter().map(|s| s.to_string()).collect())
}

/// Claude worker settings under `--guard=sandbox`: no guard hook and no allowlist, the shell
/// rules of [`shell_rules`], reads, edits in `worktree` and the scratch `write` rules; the secret
/// dirs stay denied as a second layer (the sandbox denies reading them too). The status hooks go
/// through the broker: without them no `turn` is written and `cdamux msg` never types its wake
/// line (#1091). `|| true`: a broker failure never blocks a tool call or a turn end.
pub fn sandbox_settings(cdamux: &str, worktree: &str, write: &[String], web: bool) -> Option<String> {
    // A path with a rule metacharacter would widen or break the `Edit` rule.
    if !worktree.starts_with('/') || worktree.contains(['\'', '"', '(', ')', '*']) {
        return None;
    }
    let (mut allow, mut deny) = shell_rules();
    allow.extend(["Read(//**)".to_string(), format!("Edit(/{worktree}/**)")]);
    if web {
        allow.extend(["WebSearch".to_string(), "WebFetch".to_string()]);
    }
    allow.extend(write.iter().cloned());
    deny.extend(["~/.ssh", "~/.gnupg", "~/.aws", "~/.config/gh"].map(|d| format!("Read({d}/**)")));
    // `theme`: no theme question in the fresh config dir of an unattended worker.
    let hooks = crate::worker_sandbox::broker_hooks(cdamux, " || true");
    serde_json::to_string_pretty(&json!({ "theme": "dark", "permissions": { "allow": allow, "deny": deny }, "hooks": hooks })).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Claude rule match: `*` is any run of characters.
    fn matches(pattern: &str, command: &str) -> bool {
        let inner = pattern.strip_prefix("Bash(").and_then(|p| p.strip_suffix(')')).unwrap();
        let parts: Vec<&str> = inner.split('*').collect();
        let (first, last) = (parts[0], parts[parts.len() - 1]);
        if parts.len() == 1 {
            return command == inner;
        }
        let mut rest = match command.strip_prefix(first) {
            Some(r) => r,
            None => return false,
        };
        for mid in &parts[1..parts.len() - 1] {
            match rest.find(mid) {
                Some(i) => rest = &rest[i + mid.len()..],
                None => return false,
            }
        }
        rest.ends_with(last)
    }

    #[test]
    fn native_flags_render_as_each_client_spells_them() {
        assert_eq!(codex_flags(), "--sandbox workspace-write");
        assert_eq!(gemini_flags(), "--sandbox");
        assert_eq!(claude_settings().to_string(), r#"{"sandbox":{"enabled":true}}"#);
        assert_eq!(factory_settings().to_string(), r#"{"sandbox":{"mode":"workspace-write"}}"#);
    }

    #[test]
    fn deny_patterns_match_their_effect_not_read_only_commands() {
        assert_eq!(DENY_PATTERNS.len(), 15);
        for (cmd, pat) in [
            ("curl https://x.test", "Bash(curl *)"),
            ("rm -rf /usr", "Bash(rm -rf /*)"),
            ("rm -rf ~/work", "Bash(rm -rf ~*)"),
            ("gh api repos/o/r", "Bash(gh api *)"),
            ("gh repo delete o/r --yes", "Bash(gh repo delete*)"),
            ("mkfs.ext4 /dev/sda", "Bash(mkfs*)"),
        ] {
            assert!(DENY_PATTERNS.contains(&pat) && matches(pat, cmd), "{pat} must deny {cmd}");
        }
        for cmd in ["git log -3", "gh pr view 12", "cargo test", "ls -la", "cat src/main.rs", "rm notes.txt", "grep curl README.md"] {
            assert!(!DENY_PATTERNS.iter().any(|p| matches(p, cmd)), "{cmd} is not denied");
        }
    }

    #[test]
    fn report_and_commit_message_paths_are_in_the_write_set() {
        let dir = Path::new("/state/sandbox/host");
        let set = [PathBuf::from("/work/tree"), dir.join("home"), dir.join("tmp")];
        let rules = write_rules(dir, set.iter().map(PathBuf::as_path));
        assert_eq!(rules, ["Write(//state/sandbox/host/tmp/report.md)", "Write(//state/sandbox/host/tmp/commit-msg.txt)"]);
        for f in scratch_files(dir) {
            assert!(set.iter().any(|w| f.starts_with(w)), "{f:?} outside the write set");
        }
        // Outside the write set: no rule.
        assert!(write_rules(dir, [Path::new("/work/tree")]).is_empty());
        assert!(write_rules(Path::new("/s/a(b)"), [Path::new("/s/a(b)/tmp")]).is_empty());
    }

    #[test]
    fn sandbox_settings_allow_every_shell_command_and_only_status_hooks() {
        let write = vec!["Write(//s/tmp/report.md)".to_string()];
        let render = |wt: &str, web: bool| sandbox_settings("/opt/cdamux", wt, &write, web);
        assert!(render("/w/a)b", false).is_none() && render("/w/x*", false).is_none());
        let web: Value = serde_json::from_str(&render("/w/t", true).unwrap()).unwrap();
        assert!(web["permissions"]["allow"].as_array().unwrap().contains(&json!("WebFetch")));
        let v: Value = serde_json::from_str(&render("/w/t", false).unwrap()).unwrap();
        assert!(!v["permissions"]["allow"].as_array().unwrap().contains(&json!("WebFetch")), "no web without --web");
        // #1091: without these no `turn` is written and an idle pane is never woken.
        for event in ["SessionStart", "UserPromptSubmit", "PreToolUse", "Stop", "SessionEnd", "Notification"] {
            let script = if event == "SessionStart" { "session-start" } else { "status" };
            assert_eq!(
                v["hooks"][event][0]["hooks"][0]["command"],
                format!("'/opt/cdamux' worker broker-hook {script} || true"),
                "{event}"
            );
        }
        assert!(!v.to_string().contains("guard"), "no guard hook: {v}");
        let allow = v["permissions"]["allow"].as_array().unwrap();
        for rule in ["Bash(*)", "Read(//**)", "Edit(//w/t/**)", "Write(//s/tmp/report.md)"] {
            assert!(allow.contains(&json!(rule)), "{rule} in {allow:?}");
        }
        let deny = v["permissions"]["deny"].as_array().unwrap();
        assert!(DENY_PATTERNS.iter().all(|p| deny.contains(&json!(p))));
        assert!(deny.contains(&json!("Read(~/.ssh/**)")));
        // What the text guard refused: backticks, a sed chain, plain reads.
        for cmd in ["grep `cat f` src", "sed -n 1p a | sed s/x/y/", "git log --oneline -3"] {
            assert!(!DENY_PATTERNS.iter().any(|p| matches(p, cmd)), "{cmd}");
        }
    }
}

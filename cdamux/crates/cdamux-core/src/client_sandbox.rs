//! Native sandbox flags and deny patterns stacked inside the cdamux boundary (ADR-028, slice 3
//! of #674), all behind `--guard=sandbox`. Pure renderers: whether a native sandbox nests in
//! the cdamux one is a live check (#741), so the native flags are rendered and tested here but
//! not yet put on a launch line. The deny patterns and the `Write` rules are wired for Claude.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Codex: its own sandbox, write set limited to the workspace.
#[allow(dead_code)] // rendered and tested; put on a launch line after the live check (#741)
pub fn codex_flags() -> &'static str {
    "--sandbox workspace-write"
}

/// Gemini CLI: its container / Seatbelt sandbox switch.
#[allow(dead_code)] // as codex_flags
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

/// Claude worker `settings` with [`DENY_PATTERNS`] added to `deny` and `write` to `allow`
/// (already present rules are not repeated). `None` when `settings` is not the expected shape.
pub fn harden_settings(settings: &str, write: &[String]) -> Option<String> {
    let mut v: Value = serde_json::from_str(settings).ok()?;
    let mut add = |key: &str, rules: &mut dyn Iterator<Item = String>| -> Option<()> {
        let list = v["permissions"][key].as_array_mut()?;
        for r in rules {
            if !list.iter().any(|x| x == r.as_str()) {
                list.push(Value::from(r));
            }
        }
        Some(())
    };
    add("allow", &mut write.iter().cloned())?;
    add("deny", &mut DENY_PATTERNS.iter().map(|s| s.to_string()))?;
    serde_json::to_string_pretty(&v).ok()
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
    fn harden_adds_deny_and_write_once() {
        let base = r#"{"permissions":{"allow":["Read(//**)"],"deny":["Bash(sudo *)","Bash(curl *)"]}}"#;
        let write = vec!["Write(//s/tmp/report.md)".to_string()];
        let once = harden_settings(base, &write).unwrap();
        let v: Value = serde_json::from_str(&once).unwrap();
        assert_eq!(v["permissions"]["allow"], json!(["Read(//**)", "Write(//s/tmp/report.md)"]));
        let deny = v["permissions"]["deny"].as_array().unwrap();
        assert_eq!(deny.len(), 2 + DENY_PATTERNS.len() - 1, "curl was already denied");
        assert_eq!(harden_settings(&once, &write).unwrap(), once, "idempotent");
        assert!(harden_settings("{}", &write).is_none());
    }
}

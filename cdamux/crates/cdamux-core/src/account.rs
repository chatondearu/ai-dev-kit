//! Claude accounts (PRD-513): a label names a Claude config dir; a worker on that account
//! runs with `CLAUDE_CONFIG_DIR=<dir>` (one login per config dir). cdamux never reads or
//! stores credentials.

use crate::client_name::normalize_client_name;
use crate::worker::shell_single_quote;
use crate::AgentsConfig;
use std::path::{Path, PathBuf};

/// A resolved account: the label recorded on the agent doc and its config dir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub label: String,
    pub dir: PathBuf,
}

/// `~` / `~/x` → `$HOME[/x]`; anything else as is.
fn expand_tilde(dir: &str, home: Option<PathBuf>) -> PathBuf {
    match (dir.strip_prefix('~'), home) {
        (Some(""), Some(h)) => h,
        (Some(rest), Some(h)) if rest.starts_with('/') => h.join(&rest[1..]),
        _ => PathBuf::from(dir),
    }
}

/// Allow rules of an account's `settings.json` that no worker may inherit: Claude Code adds
/// the allow rules of every scope up, so a blanket one would reopen the ADR-019 boundary
/// (deny rules still win, but the allowlist is the boundary). Narrow user allows are the
/// same accepted residual as the primary config dir (ADR-019 amendment 2026-12-09).
fn blanket_allow(rule: &str) -> bool {
    let rule = rule.trim();
    let (tool, spec) = match rule.split_once('(') {
        Some((t, s)) => (t.trim(), Some(s.trim_end_matches(')').trim())),
        None => (rule, None),
    };
    let broad_spec = matches!(spec, None | Some("") | Some("*") | Some(":*") | Some("**"));
    match tool {
        "Bash" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "PowerShell" => broad_spec,
        _ => false,
    }
}

/// Why the config dir's `settings.json` cannot back a worker, if so. A missing or unreadable
/// file is fine (nothing to inherit); one that does not parse is refused rather than guessed.
fn settings_refusal(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("settings.json")).ok()?;
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Some(format!("{}/settings.json is not valid JSON", dir.display()));
    };
    let rule = v["permissions"]["allow"]
        .as_array()?
        .iter()
        .filter_map(|r| r.as_str())
        .find(|r| blanket_allow(r))?;
    Some(format!(
        "{}/settings.json allows `{rule}` for every project, which would reopen the ADR-019 \
         worker boundary: narrow or remove that rule, or use another account",
        dir.display()
    ))
}

/// Pick the account of a worker or session: `flag` (`--account`), else `inherited` (the
/// caller's, ADR-010), else `[agents.claude] default_account`, else none (today's
/// behaviour). Claude only. An unknown label, a dir that does not exist or a settings file
/// that widens the boundary is an error, checked before anything is spawned.
pub fn resolve_account(
    agents: &AgentsConfig,
    client: &str,
    flag: Option<&str>,
    inherited: Option<&str>,
) -> Result<Option<Account>, String> {
    if normalize_client_name(client) != "claude" {
        return match flag {
            Some(_) => Err(format!("--account is only supported for claude workers, not {client}")),
            None => Ok(None),
        };
    }
    let entry = agents.claude.as_ref();
    let label = flag
        .or(inherited)
        .or(entry.and_then(|e| e.default_account.as_deref()))
        .filter(|l| !l.is_empty());
    let Some(label) = label else { return Ok(None) };
    let known = entry.map(|e| &e.accounts);
    let Some(dir) = known.and_then(|a| a.get(label)) else {
        let names: Vec<&str> = known.map(|a| a.keys().map(String::as_str).collect()).unwrap_or_default();
        return Err(format!(
            "unknown account '{label}' (configured: {}): add it under [agents.claude.accounts]",
            if names.is_empty() { "none".to_string() } else { names.join(", ") }
        ));
    };
    let dir = expand_tilde(dir, std::env::var_os("HOME").map(PathBuf::from));
    if !dir.is_dir() {
        return Err(format!("account '{label}': config dir {} does not exist", dir.display()));
    }
    if let Some(why) = settings_refusal(&dir) {
        return Err(format!("account '{label}': {why}"));
    }
    Ok(Some(Account { label: label.to_string(), dir }))
}

/// Run `command` with the account's config dir. Applied after the ADR-019 boundary is
/// rendered, to the final command, so an account never changes the boundary flags.
pub fn with_account(command: &str, account: Option<&Account>) -> String {
    match account {
        Some(a) => format!("env CLAUDE_CONFIG_DIR={} {command}", shell_single_quote(&a.dir.to_string_lossy())),
        None => command.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AgentEntry;

    fn agents(accounts: &[(&str, &Path)], default: Option<&str>) -> AgentsConfig {
        AgentsConfig {
            claude: Some(AgentEntry {
                accounts: accounts.iter().map(|(l, d)| (l.to_string(), d.display().to_string())).collect(),
                default_account: default.map(str::to_string),
                ..Default::default()
            }),
            ..AgentsConfig::default()
        }
    }

    fn label(a: Result<Option<Account>, String>) -> Option<String> {
        a.unwrap().map(|a| a.label)
    }

    #[test]
    fn flag_beats_caller_beats_default_and_none_means_today() {
        let (w, p) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let cfg = agents(&[("work", w.path()), ("perso", p.path())], Some("work"));
        assert_eq!(label(resolve_account(&cfg, "claude", Some("perso"), Some("work"))).as_deref(), Some("perso"));
        assert_eq!(label(resolve_account(&cfg, "claude", None, Some("perso"))).as_deref(), Some("perso"));
        assert_eq!(label(resolve_account(&cfg, "claude", None, None)).as_deref(), Some("work"));
        let bare = agents(&[("work", w.path())], None);
        assert_eq!(resolve_account(&bare, "claude", None, None), Ok(None));
        assert_eq!(with_account("claude", None), "claude");
        // Another client neither inherits nor accepts an account.
        assert_eq!(resolve_account(&cfg, "codex", None, Some("work")), Ok(None));
        assert!(resolve_account(&cfg, "codex", Some("work"), None).is_err());
    }

    #[test]
    fn unknown_label_and_missing_dir_are_refused() {
        let w = tempfile::tempdir().unwrap();
        let cfg = agents(&[("work", w.path()), ("gone", &w.path().join("nope"))], None);
        let err = resolve_account(&cfg, "claude", Some("x"), None).unwrap_err();
        assert!(err.contains("unknown account 'x'") && err.contains("work"), "{err}");
        let err = resolve_account(&cfg, "claude", Some("gone"), None).unwrap_err();
        assert!(err.contains("does not exist"), "{err}");
        // A label in no config at all (e.g. removed after the caller started) is refused too.
        assert!(resolve_account(&AgentsConfig::default(), "claude", None, Some("old")).is_err());
    }

    #[test]
    fn env_prefix_quotes_the_dir() {
        let a = Account { label: "p".into(), dir: PathBuf::from("/a b/it's") };
        assert_eq!(
            with_account("claude --x", Some(&a)),
            "env CLAUDE_CONFIG_DIR='/a b/it'\\''s' claude --x"
        );
        let plain = Account { label: "p".into(), dir: PathBuf::from("/c/p") };
        assert_eq!(with_account("claude", Some(&plain)), "env CLAUDE_CONFIG_DIR=/c/p claude");
    }

    #[test]
    fn permissive_account_settings_are_refused_narrow_ones_pass() {
        let d = tempfile::tempdir().unwrap();
        let cfg = agents(&[("a", d.path())], None);
        let write = |allow: &str| {
            std::fs::write(d.path().join("settings.json"), format!(r#"{{"permissions":{{"allow":[{allow}]}}}}"#)).unwrap()
        };
        for blanket in [r#""Bash""#, r#""Bash(*)""#, r#""Bash(:*)""#, r#""Edit""#, r#""Write(**)""#] {
            write(blanket);
            let err = resolve_account(&cfg, "claude", Some("a"), None).unwrap_err();
            assert!(err.contains("ADR-019"), "{blanket}: {err}");
        }
        write(r#""Bash(git status)", "Read(//tmp/**)", "WebFetch", "mcp__x""#);
        assert!(resolve_account(&cfg, "claude", Some("a"), None).unwrap().is_some());
        std::fs::write(d.path().join("settings.json"), "{ not json").unwrap();
        assert!(resolve_account(&cfg, "claude", Some("a"), None).is_err());
        std::fs::remove_file(d.path().join("settings.json")).unwrap();
        assert!(resolve_account(&cfg, "claude", Some("a"), None).unwrap().is_some());
    }

    #[test]
    fn tilde_expands_to_home() {
        let h = || Some(PathBuf::from("/h"));
        assert_eq!(expand_tilde("~/a", h()), PathBuf::from("/h/a"));
        assert_eq!(expand_tilde("~", h()), PathBuf::from("/h"));
        assert_eq!(expand_tilde("/x/~y", h()), PathBuf::from("/x/~y"));
        assert_eq!(expand_tilde("~/a", None), PathBuf::from("~/a"));
    }
}

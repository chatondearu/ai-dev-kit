//! Launch flags of `worker spawn` / `orch new` (`--tier`, `--model`; ADR-010 amendment
//! 2026-12-07): model and effort flags put on the agent command and kept on the agent
//! record (`launch_flags`) so `restore` / `restart` start the session with the same ones.

use crate::client_name::normalize_client_name;

/// Kit tier table (`cli<TAB>tier<TAB>flags`), kept identical to
/// `skills/core/cda-dev/config/tiers.tsv` (checked by `test_agents.sh`).
const KIT_TIERS: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/tiers.tsv"));

/// Model-selection options an explicit choice replaces on a configured command.
const MODEL_OPTS: &[&str] = &["--model", "-m", "--effort", "--variant"];

/// What the caller asked for: a tier of the table, or one model id (escape hatch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch<'a> {
    Tier(&'a str),
    Model(&'a str),
}

fn tier_row<'a>(table: &'a str, cli: &str, tier: &str) -> Option<&'a str> {
    table
        .lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| {
            let mut cols = l.splitn(3, '\t');
            (cols.next()? == cli && cols.next()? == tier).then(|| cols.next())?
        })
        .map(str::trim)
        .filter(|f| !f.is_empty())
}

/// Flags for `client`: the tier's row of `ORCH_TIERS_FILE` (else the kit table, as
/// orch.sh), or `--model <id>` (`-m` for opencode and codex). `Err`: unreadable table, no row for
/// this client and tier, or a model id that is not a plain id (it is typed into a shell).
pub fn launch_flags(client: &str, launch: Launch<'_>) -> Result<String, String> {
    let cli = normalize_client_name(client);
    match launch {
        Launch::Model(m) => {
            let plain = m.starts_with(|c: char| c.is_ascii_alphanumeric())
                && m.chars().all(|c| c.is_ascii_alphanumeric() || "._/:@-".contains(c));
            if !plain {
                return Err(format!("invalid model id '{m}'"));
            }
            let opt = if matches!(cli, "opencode" | "codex") { "-m" } else { "--model" };
            Ok(format!("{opt} {m}"))
        }
        Launch::Tier(t) => {
            let table = match std::env::var("ORCH_TIERS_FILE") {
                Ok(f) if !f.is_empty() => std::fs::read_to_string(&f)
                    .map_err(|e| format!("tiers file not readable: {f}: {e}"))?,
                _ => KIT_TIERS.to_string(),
            };
            tier_row(&table, cli, t)
                .map(str::to_string)
                .ok_or_else(|| format!("no tier '{t}' for {cli} in the tier table"))
        }
    }
}

/// `command` with `flags` appended; a model-selection option `flags` sets replaces the
/// one `command` already pins (`--model x`, `--model=x`).
pub fn with_launch_flags(command: &str, flags: Option<&str>) -> String {
    let Some(flags) = flags.map(str::trim).filter(|f| !f.is_empty()) else {
        return command.to_string();
    };
    let set: Vec<&str> = flags.split_whitespace().filter(|t| MODEL_OPTS.contains(t)).collect();
    let pinned = |t: &str| {
        set.iter().any(|o| t == *o || t.strip_prefix(o).is_some_and(|r| r.starts_with('=')))
    };
    if !command.split_whitespace().any(pinned) {
        return format!("{command} {flags}");
    }
    // shortcut: whitespace tokens, so a quoted value holding a space is not understood;
    // parse with a shell lexer when a configured command needs one.
    let mut kept = Vec::new();
    let mut toks = command.split_whitespace().peekable();
    while let Some(t) = toks.next() {
        if !pinned(t) {
            kept.push(t);
        } else if !t.contains('=') && toks.peek().is_some_and(|n| !n.starts_with('-')) {
            toks.next();
        }
    }
    format!("{} {flags}", kept.join(" "))
}

/// Claude Code setting that makes a long-lived orchestrator auto-compact early: it
/// re-reads its whole context on every wake (#662). A `--settings` flag, not the env
/// var, so workers started from the orchestrator's shell do not inherit it.
const ORCH_COMPACT_SETTINGS: &str = r#"--settings '{"autoCompactWindow":120000}'"#;

/// `command` of an orchestrator session of `client`, with the compaction window.
/// Other clients and a command that already passes `--settings` are left alone.
pub fn with_orchestrator_compaction(command: &str, client: &str) -> String {
    if client != "claude" || command.contains("--settings") {
        return command.to_string();
    }
    format!("{command} {ORCH_COMPACT_SETTINGS}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_and_model_flags_per_client() {
        let _g = crate::paths::env_lock();
        std::env::remove_var("ORCH_TIERS_FILE");
        assert_eq!(launch_flags("claude", Launch::Tier("large")).unwrap(), "--model opus --effort high");
        assert_eq!(launch_flags("claude", Launch::Tier("xxl")).unwrap(), "--model fable --effort high");
        assert_eq!(launch_flags("claude", Launch::Tier("medium")).unwrap(), "--model sonnet --effort medium");
        // `agent` / `cursor-agent` are the `cursor` rows; `grok` has its own rows (same flags).
        assert_eq!(
            launch_flags("cursor-agent", Launch::Tier("small")).unwrap(),
            launch_flags("cursor", Launch::Tier("small")).unwrap()
        );
        assert_eq!(
            launch_flags("grok", Launch::Tier("small")).unwrap(),
            launch_flags("cursor", Launch::Tier("small")).unwrap()
        );
        assert!(launch_flags("claude", Launch::Tier("huge")).unwrap_err().contains("no tier 'huge'"));
        assert!(launch_flags("pi", Launch::Tier("small")).is_err());
        assert_eq!(launch_flags("claude", Launch::Model("fable-5.2")).unwrap(), "--model fable-5.2");
        assert_eq!(launch_flags("opencode", Launch::Model("a/b-1")).unwrap(), "-m a/b-1");
        for bad in ["", "-x", "a b", "a;b", "$(x)"] {
            assert!(launch_flags("claude", Launch::Model(bad)).is_err(), "{bad}");
        }
        // ORCH_TIERS_FILE replaces the whole table; a missing file is an error.
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("tiers.tsv");
        std::fs::write(&file, "# custom\nclaude\tmedium\t--model haiku\n").unwrap();
        std::env::set_var("ORCH_TIERS_FILE", &file);
        let medium = launch_flags("claude", Launch::Tier("medium"));
        let large = launch_flags("claude", Launch::Tier("large"));
        std::env::set_var("ORCH_TIERS_FILE", tmp.path().join("nope.tsv"));
        let missing = launch_flags("claude", Launch::Tier("medium"));
        std::env::remove_var("ORCH_TIERS_FILE");
        assert_eq!(medium.unwrap(), "--model haiku");
        assert!(large.is_err());
        assert!(missing.unwrap_err().contains("not readable"));
    }

    #[test]
    fn orchestrator_compaction_is_claude_only() {
        assert_eq!(
            with_orchestrator_compaction("claude", "claude"),
            r#"claude --settings '{"autoCompactWindow":120000}'"#
        );
        assert_eq!(with_orchestrator_compaction("codex", "codex"), "codex");
        assert_eq!(with_orchestrator_compaction("claude --settings x.json", "claude"), "claude --settings x.json");
    }

    #[test]
    fn launch_flags_replace_a_pinned_model() {
        assert_eq!(with_launch_flags("claude", None), "claude");
        assert_eq!(with_launch_flags("claude", Some(" ")), "claude");
        assert_eq!(with_launch_flags("claude --x", Some("--model opus --effort high")), "claude --x --model opus --effort high");
        assert_eq!(
            with_launch_flags("env A=1 claude --model sonnet --effort=low --x", Some("--model opus --effort high")),
            "env A=1 claude --x --model opus --effort high"
        );
        // Only what the flags set is replaced: a pinned model survives an effort-only tier.
        assert_eq!(with_launch_flags("agy --model g --effort low", Some("--effort high")), "agy --model g --effort high");
        assert_eq!(with_launch_flags("opencode -m a/b", Some("-m c/d --variant high")), "opencode -m c/d --variant high");
    }
}

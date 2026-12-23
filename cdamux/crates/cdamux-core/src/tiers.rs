//! Launch flags of `worker spawn` / `orch new` (`--tier`, `--model`; ADR-010 amendment
//! 2026-12-07): model and effort flags put on the agent command and kept on the agent
//! record (`launch_flags`) so `restore` / `restart` start the session with the same ones.

use crate::client_name::normalize_client_name;

/// Kit tier table (`cli<TAB>tier<TAB>flags`), kept identical to
/// `skills/core/cda-dev/config/tiers.tsv`.
const KIT_TIERS: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/tiers.tsv"));

/// Model-selection options an explicit choice replaces on a configured command.
const MODEL_OPTS: &[&str] = &["--model", "-m", "--effort", "--variant", "--reasoning-effort"];

/// What the caller asked for: a tier of the table, or one model id (escape hatch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch<'a> {
    Tier(&'a str),
    Model(&'a str),
}

/// Effort levels a tier row may name, lowest first.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// `flags` with the effort one step up and the model untouched: the loop's own quality
/// retry (ADR-024 §2). A row without an effort setting (the model slug carries it, or the
/// command is pinned) and `max` are returned as they are.
pub fn bump_effort(flags: &str) -> String {
    let up = |v: &str| EFFORTS.iter().position(|e| *e == v).and_then(|i| EFFORTS.get(i + 1)).copied();
    let mut prev = "";
    let words: Vec<String> = flags
        .split_whitespace()
        .map(|w| {
            let next = if matches!(prev, "--effort" | "--variant" | "--reasoning-effort") {
                up(w).map(str::to_string)
            } else if let Some((model, v)) = w.split_once('#') {
                // opencode: `provider/model#variant`.
                up(v).map(|v| format!("{model}#{v}"))
            } else {
                ["model_reasoning_effort=", "--effort=", "--variant="]
                    .iter()
                    .find_map(|k| Some(format!("{k}{}", up(w.strip_prefix(k)?)?)))
            };
            prev = w;
            next.unwrap_or_else(|| w.to_string())
        })
        .collect();
    words.join(" ")
}

/// Flags of `tier` for product client `cli`: its row of `ORCH_TIERS_FILE` (else the kit
/// table). `Err`: unreadable table, or no row for this client and tier.
pub(crate) fn tier_flags(cli: &str, tier: &str) -> Result<String, String> {
    let table = tier_table()?;
    tier_row(&table, cli, tier)
        .map(str::to_string)
        .ok_or_else(|| format!("no tier '{tier}' for {cli} in the tier table"))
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

/// The tier table: `ORCH_TIERS_FILE` when set (replaces the kit table), else the kit table.
fn tier_table() -> Result<String, String> {
    match std::env::var("ORCH_TIERS_FILE") {
        Ok(f) if !f.is_empty() => std::fs::read_to_string(&f)
            .map_err(|e| format!("tiers file not readable: {f}: {e}")),
        _ => Ok(KIT_TIERS.to_string()),
    }
}

/// Tiers from lowest to highest.
pub const TIERS: [&str; 4] = ["small", "medium", "large", "xxl"];

/// Position of `tier` in [`TIERS`]; `None` for any other value.
pub fn tier_rank(tier: &str) -> Option<usize> {
    TIERS.iter().position(|t| *t == tier)
}

/// `tier` raised to `floor` when both are in [`TIERS`]; any other value is kept.
pub fn tier_at_least(tier: String, floor: &str) -> String {
    match (tier_rank(&tier), tier_rank(floor)) {
        (Some(t), Some(f)) if t < f => floor.to_string(),
        _ => tier,
    }
}

/// Tier of `role`. A role-specific choice is, first set wins, `explicit` (`--tier`),
/// `role_flag` (`--tier-<role>`), `ORCH_TIER_<ROLE>`.
///
/// - `reviewer`: the choice, never below `large`. `ORCH_TIER` is the writer's tier and is
///   ignored, so an `xxl` run is reviewed at `large`.
/// - `verifier`: the choice, never below the writer's (`worker`) tier.
/// - others: `explicit`, `ORCH_TIER` (set by the parent, ADR-024), flag, variable, then the
///   default (`integrator` small, `planner` and `research` large, else medium).
///
/// Not validated: an unknown tier has no table row.
pub fn resolve_tier(role: &str, explicit: Option<&str>, role_flag: Option<&str>) -> String {
    let set = |v: Option<String>| v.filter(|v| !v.is_empty());
    let role_var = format!("ORCH_TIER_{}", role.to_uppercase().replace('-', "_"));
    let explicit = set(explicit.map(str::to_string));
    let role_choice = || set(role_flag.map(str::to_string)).or_else(|| set(std::env::var(role_var).ok()));
    match role {
        "reviewer" => tier_at_least(explicit.or_else(role_choice).unwrap_or_else(|| "large".into()), "large"),
        "verifier" => {
            let writer = resolve_tier("worker", None, None);
            match explicit.or_else(role_choice) {
                Some(own) => tier_at_least(own, &writer),
                None => writer,
            }
        }
        _ => explicit
            .or_else(|| set(std::env::var("ORCH_TIER").ok()))
            .or_else(role_choice)
            .unwrap_or_else(|| {
                let default = match role {
                    "integrator" => "small",
                    "planner" | "research" => "large",
                    _ => "medium",
                };
                default.to_string()
            }),
    }
}

/// One step up from a tier, bounded by a ceiling (default `large`, as `ORCH_TIER_MAX`).
#[derive(Debug, PartialEq, Eq)]
pub enum Escalation {
    Raised(&'static str),
    AtCeiling,
    /// The current tier is not one of [`TIERS`].
    NotApplicable,
}

pub fn escalate(current: &str, max: Option<&str>) -> Escalation {
    let Some(rank) = tier_rank(current) else { return Escalation::NotApplicable };
    let max_rank = max.and_then(tier_rank).unwrap_or(2);
    if rank < max_rank { Escalation::Raised(TIERS[rank + 1]) } else { Escalation::AtCeiling }
}

/// Tier and flags of agent `command` run as `role`: `("pinned", "")` when the command picks
/// its own model, else the resolved tier and its table row (empty, with a warning on
/// stderr, when the table has none). `Err`: unreadable table. Mirrors `orch_agent_tier`;
/// the first word of `command` names the cli, by basename.
pub fn agent_tier(
    command: &str,
    role: &str,
    explicit: Option<&str>,
    role_flag: Option<&str>,
) -> Result<(String, String), String> {
    let words: Vec<&str> = command.split_whitespace().collect();
    if words.iter().any(|w| *w == "--model" || *w == "-m" || w.starts_with("--model=")) {
        return Ok(("pinned".into(), String::new()));
    }
    let tier = resolve_tier(role, explicit, role_flag);
    let cli = words.first().map_or("", |w| w.rsplit('/').next().unwrap_or(w));
    let cli = normalize_client_name(cli);
    let table = tier_table()?;
    let flags = tier_row(&table, cli, &tier).unwrap_or_else(|| {
        eprintln!("orch: warn: no tier row for {cli}/{tier}; running it without model flags");
        ""
    });
    Ok((tier, flags.to_string()))
}

/// Flags for `client`: the tier's row of `ORCH_TIERS_FILE` (else the kit table, as
/// for [`tier_flags`]), or `--model <id>` (`-m` for opencode and codex). `Err`: unreadable table, no row for
/// this client and tier, or a model id that is not a plain id (it is typed into a shell).
pub fn launch_flags(client: &str, launch: Launch<'_>) -> Result<String, String> {
    let cli = normalize_client_name(client);
    let adapter = crate::adapter::get(cli);
    match launch {
        Launch::Model(m) => {
            let plain = m.starts_with(|c: char| c.is_ascii_alphanumeric())
                && m.chars().all(|c| c.is_ascii_alphanumeric() || "._/:@-".contains(c));
            if !plain {
                return Err(format!("invalid model id '{m}'"));
            }
            let opt = adapter.map_or("--model", |a| a.model_opt());
            Ok(format!("{opt} {m}"))
        }
        Launch::Tier(t) => match adapter {
            Some(a) => a.tier_flags(t),
            None => Err(format!("no tier '{t}' for {cli} in the tier table")),
        },
    }
}

/// `command` with `flags` appended; a model-selection option `flags` sets replaces the
/// one `command` already pins (`--model x`, `--model=x`). Flags naming a model replace
/// them all: a pinned effort does not fit another model.
pub fn with_launch_flags(command: &str, flags: Option<&str>) -> String {
    let Some(flags) = flags.map(str::trim).filter(|f| !f.is_empty()) else {
        return command.to_string();
    };
    let mut set: Vec<&str> = flags.split_whitespace().filter(|t| MODEL_OPTS.contains(t)).collect();
    if set.iter().any(|o| *o == "--model" || *o == "-m") {
        set = MODEL_OPTS.to_vec();
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kit_and_cdamux_tier_tables_are_copies() {
        assert_eq!(KIT_TIERS, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../skills/core/cda-dev/config/tiers.tsv")));
    }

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
    fn effort_bump_keeps_the_model() {
        for (flags, want) in [
            ("--model sonnet --effort medium", "--model sonnet --effort high"),
            ("--model opus --effort high", "--model opus --effort xhigh"),
            ("--effort max", "--effort max"),
            ("-m a/b --variant low", "-m a/b --variant medium"),
            ("-m gpt-x -c model_reasoning_effort=high", "-m gpt-x -c model_reasoning_effort=xhigh"),
            ("--model grok-4.7", "--model grok-4.7"),
            ("-m a/b#low", "-m a/b#medium"),
            ("-m x --reasoning-effort high", "-m x --reasoning-effort xhigh"),
            ("", ""),
        ] {
            assert_eq!(bump_effort(flags), want, "{flags}");
        }
    }

    #[test]
    fn tier_precedence_default_clamp_escalate() {
        let _g = crate::paths::env_lock();
        for v in ["ORCH_TIER", "ORCH_TIER_PR_FIX", "ORCH_TIER_WORKER", "ORCH_TIERS_FILE"] {
            std::env::remove_var(v);
        }
        assert_eq!(resolve_tier("worker", None, None), "medium");
        assert_eq!(resolve_tier("integrator", None, None), "small");
        assert_eq!(resolve_tier("reviewer", None, None), "large");
        assert_eq!(resolve_tier("verifier", None, None), "medium");
        assert_eq!(resolve_tier("planner", None, None), "large");
        assert_eq!(resolve_tier("research", None, None), "large");
        // --tier-<role> beats the default; ORCH_TIER_<ROLE> too, a flag beats its env.
        assert_eq!(resolve_tier("worker", None, Some("large")), "large");
        std::env::set_var("ORCH_TIER_PR_FIX", "large");
        assert_eq!(resolve_tier("pr-fix", None, None), "large");
        std::env::set_var("ORCH_TIER_WORKER", "xxl");
        assert_eq!(resolve_tier("worker", None, Some("small")), "small");
        // The current tier (--tier / ORCH_TIER) beats any role tier.
        assert_eq!(resolve_tier("worker", Some("small"), Some("large")), "small");
        std::env::set_var("ORCH_TIER", "large");
        std::env::set_var("ORCH_TIER_WORKER", "small");
        assert_eq!(resolve_tier("worker", None, Some("xxl")), "large");
        assert_eq!(resolve_tier("worker", Some("medium"), None), "medium");
        for v in ["ORCH_TIER", "ORCH_TIER_PR_FIX", "ORCH_TIER_WORKER"] {
            std::env::remove_var(v);
        }
        // Reviewer floor and verifier-follows-writer, per run tier:
        // (ORCH_TIER, reviewer, verifier).
        for (run, reviewer, verifier) in [
            ("small", "large", "small"),
            ("medium", "large", "medium"),
            ("large", "large", "large"),
            ("xxl", "large", "xxl"),
        ] {
            std::env::set_var("ORCH_TIER", run);
            assert_eq!(resolve_tier("reviewer", None, None), reviewer, "{run}");
            assert_eq!(resolve_tier("verifier", None, None), verifier, "{run}");
        }
        std::env::remove_var("ORCH_TIER");
        // A role choice may raise either one, never lower it under the floor.
        assert_eq!(resolve_tier("reviewer", None, Some("small")), "large");
        assert_eq!(resolve_tier("reviewer", None, Some("xxl")), "xxl");
        assert_eq!(resolve_tier("verifier", Some("small"), None), "medium");
        assert_eq!(resolve_tier("verifier", None, Some("large")), "large");
        assert_eq!(tier_rank("xxl"), Some(3));
        assert_eq!(tier_rank("huge"), None);
        assert_eq!(escalate("medium", Some("xxl")), Escalation::Raised("large"));
        assert_eq!(escalate("large", Some("large")), Escalation::AtCeiling);
        assert_eq!(escalate("medium", None), Escalation::Raised("large"));
        assert_eq!(escalate("large", Some("bogus")), Escalation::AtCeiling);
        assert_eq!(escalate("huge", None), Escalation::NotApplicable);
        // A pinned model gets no flags; the others get their table row.
        assert_eq!(agent_tier("codex -m gpt-x", "worker", None, None).unwrap(), ("pinned".into(), String::new()));
        assert_eq!(
            agent_tier("/usr/bin/claude -p", "worker", Some("large"), None).unwrap(),
            ("large".into(), "--model opus --effort high".into())
        );
        assert_eq!(agent_tier("custom-stub", "worker", None, None).unwrap(), ("medium".into(), String::new()));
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
        // A row that names a model also drops the pinned effort.
        assert_eq!(with_launch_flags("agy --effort low", Some("--model g-high")), "agy --model g-high");
        assert_eq!(with_launch_flags("opencode --variant=low -m a/b", Some("-m c/d#high")), "opencode -m c/d#high");
    }
}

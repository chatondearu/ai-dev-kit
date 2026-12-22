//! Agent accounts (PRD-513): a label names a Claude config dir or a Codex home. A Claude
//! session on that account runs with `CLAUDE_CONFIG_DIR=<dir>` (one login per config dir); a
//! Codex worker gets that home's `auth.json` linked into its own `CODEX_HOME`
//! (`with_codex_boundary`). cdamux never reads or stores credentials.

use crate::client_name::normalize_client_name;
use crate::worker::shell_single_quote;
use crate::AgentsConfig;
use std::path::{Path, PathBuf};

/// A resolved account: the label recorded on the agent doc and its config dir / Codex home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub label: String,
    pub dir: PathBuf,
    /// `claude` or `codex`: the table the label came from.
    pub client: &'static str,
}

/// `~` / `~/x` → `$HOME[/x]`; anything else as is.
pub(crate) fn expand_tilde(dir: &str, home: Option<PathBuf>) -> PathBuf {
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
/// caller's, ADR-010), else the client's `default_account`, else none (today's behaviour).
/// Claude and Codex only. An unknown label or a dir that does not exist is an error, and so
/// is a Claude settings file that widens the boundary or a Codex home without `auth.json`
/// (a keyring login cannot be linked), all checked before anything is spawned.
pub fn resolve_account(
    agents: &AgentsConfig,
    client: &str,
    flag: Option<&str>,
    inherited: Option<&str>,
) -> Result<Option<Account>, String> {
    let (client, entry) = match normalize_client_name(client) {
        "claude" => ("claude", agents.claude.as_ref()),
        "codex" => ("codex", agents.codex.as_ref()),
        _ => {
            return match flag {
                Some(_) => Err(format!("--account is only supported for claude and codex, not {client}")),
                None => Ok(None),
            }
        }
    };
    let label = flag
        .or(inherited)
        .or(entry.and_then(|e| e.default_account.as_deref()))
        .filter(|l| !l.is_empty());
    let Some(label) = label else { return Ok(None) };
    let known = entry.map(|e| &e.accounts);
    let Some(dir) = known.and_then(|a| a.get(label)) else {
        let names: Vec<&str> = known.map(|a| a.keys().map(String::as_str).collect()).unwrap_or_default();
        return Err(format!(
            "unknown account '{label}' (configured: {}): add it under [agents.{client}.accounts]",
            if names.is_empty() { "none".to_string() } else { names.join(", ") }
        ));
    };
    let dir = expand_tilde(dir, std::env::var_os("HOME").map(PathBuf::from));
    if !dir.is_dir() {
        return Err(format!("account '{label}': config dir {} does not exist", dir.display()));
    }
    let refusal = if client == "codex" {
        // Today the link is skipped silently and the worker asks to log in.
        (!dir.join("auth.json").is_file()).then(|| {
            format!(
                "{}/auth.json is missing: run `CODEX_HOME={} codex login` with a file credential store \
                 (`cli_auth_credentials_store = \"file\"`), a keyring login cannot be shared with a worker",
                dir.display(),
                dir.display()
            )
        })
    } else {
        settings_refusal(&dir)
    };
    if let Some(why) = refusal {
        return Err(format!("account '{label}': {why}"));
    }
    Ok(Some(Account { label: label.to_string(), dir, client }))
}

/// Run `command` with the account's config dir. Applied after the ADR-019 boundary is
/// rendered, to the final command, so an account never changes the boundary flags. A Codex
/// account is applied by the boundary itself (it links `auth.json` into the worker's own
/// `CODEX_HOME`), so the command stays as it is.
pub fn with_account(command: &str, account: Option<&Account>) -> String {
    match account {
        Some(a) if a.client == "claude" => {
            format!("env CLAUDE_CONFIG_DIR={} {command}", shell_single_quote(&a.dir.to_string_lossy()))
        }
        _ => command.to_string(),
    }
}

/// Files an account dir shares with the primary config dir (PRD-513).
const SHARED: [&str; 4] = ["skills", "CLAUDE.md", "settings.json", "agents"];

/// The `cdamux-hooks` script: next to the binary (Nix package), in the checkout the binary
/// was built from (`cdamux/target/<profile>/cdamux`), else on `PATH`.
pub fn find_hooks_script() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("cdamux-hooks"), dir.join("../../hooks/cdamux-hooks")]
        .into_iter()
        .find(|p| p.is_file())
        .or_else(|| crate::command_on_path("cdamux-hooks").then(|| PathBuf::from("cdamux-hooks")))
}

/// `cdamux account add <label> <dir>`: make `dir` a usable Claude account dir and register
/// it under `[agents.claude.accounts]`. Shared files are linked from `primary` (never
/// overwritten), the cdamux hooks are wired with `hooks` (fail-open: a failure is a printed
/// note), and the label is written to the config at `cfg_path`. Idempotent; a label that
/// already points elsewhere is refused. Returns the lines to print. Never logs in and never
/// reads credentials: the caller prints the login command.
pub fn account_add(
    cfg_path: &Path,
    primary: &Path,
    hooks: Option<&Path>,
    label: &str,
    dir: &str,
) -> Result<Vec<String>, String> {
    if label.is_empty() {
        return Err("account label must not be empty".into());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dir = expand_tilde(dir, home.clone());
    if dir.is_relative() {
        dir = std::env::current_dir().map_err(|e| e.to_string())?.join(dir);
    }
    let mut cfg = crate::load_config_from(cfg_path).map_err(|e| e.to_string())?;
    let entry = cfg.agents.claude.get_or_insert_with(Default::default);
    let known = entry.accounts.get(label).map(|d| expand_tilde(d, home));
    if known.as_ref().is_some_and(|k| *k != dir) {
        return Err(format!(
            "account '{label}' already points to {}: pick another label, or edit [agents.claude.accounts]",
            known.unwrap().display()
        ));
    }

    let mut out = Vec::new();
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    for name in SHARED {
        let (src, target) = (primary.join(name), dir.join(name));
        // symlink_metadata: a dangling link at the target still counts as "exists".
        if src.exists() && target.symlink_metadata().is_err() {
            std::os::unix::fs::symlink(&src, &target).map_err(|e| format!("link {}: {e}", target.display()))?;
            out.push(format!("link {name} -> {}", src.display()));
        }
    }
    out.push(match hooks.map(|h| wire_hooks(h, &dir)) {
        Some(Ok(lines)) => lines,
        Some(Err(why)) => format!("hooks not wired ({why}): run `CLAUDE_CONFIG_DIR={} cdamux-hooks wire claude`", dir.display()),
        None => format!("hooks not wired (cdamux-hooks not found): run `CLAUDE_CONFIG_DIR={} cdamux-hooks wire claude`", dir.display()),
    });
    if let Some(why) = settings_refusal(&dir) {
        out.push(format!("warning: workers on this account will be refused: {why}"));
    }
    if known.is_none() {
        entry.accounts.insert(label.to_string(), dir.to_string_lossy().into_owned());
        crate::save_config_to(&cfg, cfg_path).map_err(|e| e.to_string())?;
        out.push(format!("registered '{label}' in {}", cfg_path.display()));
    }
    out.push(format!("log in yourself: CLAUDE_CONFIG_DIR={} claude /login", shell_single_quote(&dir.to_string_lossy())));
    Ok(out)
}

fn wire_hooks(script: &Path, dir: &Path) -> Result<String, String> {
    let out = std::process::Command::new(script)
        .args(["wire", "claude"])
        .env("CLAUDE_CONFIG_DIR", dir)
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    if out.status.success() { Ok(text) } else { Err(format!("{}: {text}", out.status)) }
}

/// Whether the account dir shows a Claude login. A presence check only (no file is read):
/// `.credentials.json` where the login is a file, `.claude.json` where it is the keychain.
/// The default dir keeps its `.claude.json` next to it, in `$HOME`.
fn logged_in(dir: &Path) -> bool {
    let home_json = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.join(".claude") == dir).map(|h| h.join(".claude.json"));
    [dir.join(".credentials.json"), dir.join(".claude.json")]
        .into_iter()
        .chain(home_json)
        .any(|p| p.is_file())
}

/// `cdamux account list`: one line per account, sorted by label (a header first).
pub fn account_list_lines(agents: &AgentsConfig) -> Vec<String> {
    let Some(entry) = agents.claude.as_ref().filter(|e| !e.accounts.is_empty()) else {
        return vec!["no accounts: add one with `cdamux account add <label> <dir>`".into()];
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let width = entry.accounts.keys().map(String::len).max().unwrap_or(0).max("LABEL".len());
    let mut lines = vec![format!("{:<width$}  DEFAULT  LOGIN  DIR", "LABEL")];
    for (label, dir) in &entry.accounts {
        let dir = expand_tilde(dir, home.clone());
        lines.push(format!(
            "{label:<width$}  {:<7}  {:<5}  {}",
            if entry.default_account.as_deref() == Some(label) { "yes" } else { "-" },
            if logged_in(&dir) { "yes" } else { "no" },
            dir.display()
        ));
    }
    lines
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
        assert_eq!(resolve_account(&cfg, "cursor", None, Some("work")), Ok(None));
        assert!(resolve_account(&cfg, "cursor", Some("work"), None).is_err());
    }

    #[test]
    fn codex_account_needs_a_file_login_and_never_prefixes_the_command() {
        let d = tempfile::tempdir().unwrap();
        let cfg = AgentsConfig {
            codex: Some(AgentEntry {
                accounts: [("perso".to_string(), d.path().display().to_string())].into(),
                default_account: Some("perso".into()),
                ..Default::default()
            }),
            ..AgentsConfig::default()
        };
        // Keyring-only home: no auth.json, refused (flag or default) rather than a silent no-login.
        let err = resolve_account(&cfg, "codex", None, None).unwrap_err();
        assert!(err.contains("auth.json is missing") && err.contains("keyring"), "{err}");
        std::fs::write(d.path().join("auth.json"), "{}").unwrap();
        let a = resolve_account(&cfg, "codex", None, None).unwrap().unwrap();
        assert_eq!((a.label.as_str(), a.client, a.dir.as_path()), ("perso", "codex", d.path()));
        assert_eq!(with_account("codex -m x", Some(&a)), "codex -m x");
        // Labels are per client: a Claude label is unknown to Codex.
        let err = resolve_account(&cfg, "codex", Some("work"), None).unwrap_err();
        assert!(err.contains("[agents.codex.accounts]") && err.contains("perso"), "{err}");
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
        let a = Account { label: "p".into(), dir: PathBuf::from("/a b/it's"), client: "claude" };
        assert_eq!(
            with_account("claude --x", Some(&a)),
            "env CLAUDE_CONFIG_DIR='/a b/it'\\''s' claude --x"
        );
        let plain = Account { label: "p".into(), dir: PathBuf::from("/c/p"), client: "claude" };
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

    /// Temp primary dir (skills/, CLAUDE.md, settings.json with a foreign hook) + config path.
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let primary = t.path().join("primary");
        std::fs::create_dir_all(primary.join("skills")).unwrap();
        std::fs::write(primary.join("CLAUDE.md"), "rules").unwrap();
        std::fs::write(primary.join("settings.json"), r#"{"model":"opus"}"#).unwrap();
        let cfg = t.path().join("cfg").join("config.toml");
        (t, primary, cfg)
    }

    /// The real wiring script in a hooks dir of its own, with a stub `cda-hook` (call under
    /// `env_lock`): it links `cda-hook` next to itself, which parallel runs of the checkout share.
    fn own_hooks(root: &Path) -> PathBuf {
        let hooks = root.join("cdamux/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        crate::write_exe(&hooks.join("cdamux-hooks"), include_str!("../../../hooks/cdamux-hooks"));
        let stub = root.join("cda-hook-stub");
        crate::write_exe(&stub, "#!/bin/sh\nexit 0\n");
        std::env::set_var("CDA_HOOK", &stub);
        hooks.join("cdamux-hooks")
    }

    #[test]
    fn add_links_wires_registers_and_second_run_is_a_noop() {
        let _g = crate::paths::env_lock();
        let (t, primary, cfg) = setup();
        let dir = t.path().join("perso");
        let hooks = own_hooks(t.path());
        let add = || account_add(&cfg, &primary, Some(&hooks), "perso", dir.to_str().unwrap()).unwrap();
        let first = add();
        // Shared files linked when the primary has them; absent ones (agents/) are skipped.
        assert!(dir.join("skills").is_symlink() && dir.join("CLAUDE.md").is_symlink());
        assert!(!dir.join("agents").exists());
        assert!(first.iter().any(|l| l.contains("claude /login")), "{first:?}");
        // Hooks wiring (needs jq, as install.sh): settings.json becomes the account's own
        // copy (the primary one is untouched) and keeps what it had.
        if command_exists("jq") {
            let s: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
            assert_eq!(s["model"], "opus");
            assert!(s["hooks"]["SessionStart"].to_string().contains("/cdamux/hooks/"), "{s}");
            assert_eq!(std::fs::read_to_string(primary.join("settings.json")).unwrap(), r#"{"model":"opus"}"#);
        }
        let loaded = crate::load_config_from(&cfg).unwrap();
        assert_eq!(loaded.agents.claude.unwrap().accounts["perso"], dir.to_str().unwrap());

        let (settings, config) = (std::fs::read(dir.join("settings.json")).unwrap(), std::fs::read(&cfg).unwrap());
        let again = add();
        assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), settings);
        assert_eq!(std::fs::read(&cfg).unwrap(), config);
        assert!(!again.iter().any(|l| l.starts_with("link ") || l.starts_with("registered")), "{again:?}");
    }

    fn command_exists(c: &str) -> bool {
        crate::command_on_path(c)
    }

    #[test]
    fn add_keeps_existing_files_and_refuses_a_label_pointing_elsewhere() {
        let (t, primary, cfg) = setup();
        let dir = t.path().join("w");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("CLAUDE.md"), "mine").unwrap();
        account_add(&cfg, &primary, None, "w", dir.to_str().unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap(), "mine");
        let err = account_add(&cfg, &primary, None, "w", t.path().join("other").to_str().unwrap()).unwrap_err();
        assert!(err.contains("already points to"), "{err}");
        assert!(!t.path().join("other").exists(), "refused before anything is created");
        assert!(account_add(&cfg, &primary, None, "", "/x").is_err());
    }

    #[test]
    fn add_without_hooks_script_says_how_to_wire() {
        let (t, primary, cfg) = setup();
        let out = account_add(&cfg, &primary, None, "w", t.path().join("w").to_str().unwrap()).unwrap();
        assert!(out.iter().any(|l| l.contains("hooks not wired") && l.contains("cdamux-hooks wire claude")), "{out:?}");
    }

    #[test]
    fn list_shows_default_and_login_presence_sorted() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join(".credentials.json"), "{}").unwrap();
        let lines = account_list_lines(&agents(&[("work", &b), ("alpha", &a)], Some("work")));
        assert_eq!(lines[0], "LABEL  DEFAULT  LOGIN  DIR");
        assert_eq!(lines[1], format!("alpha  -        no     {}", a.display()));
        assert_eq!(lines[2], format!("work   yes      yes    {}", b.display()));
        assert_eq!(account_list_lines(&AgentsConfig::default()).len(), 1);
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

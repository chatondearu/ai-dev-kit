//! Resolved-model guard of the Claude tier rows (#975): they name aliases, and an older CLI
//! silently resolves one to an earlier model. The id the CLI picked is the `model` of its
//! `system/init` stream event: a run reads it from its own stream, `run --dry-run` asks for
//! it with [`probe`]. A mismatch warns, it never refuses.

use crate::adapter;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

/// Set by [`crate::launch`] in every agent it starts: a run agent has no `CDAMUX_AGENT_ID`,
/// so this is what tells its dry runs apart from a plain shell.
pub const AGENT_MARKER: &str = "CDAMUX_AGENT_RUN";

/// Model each alias of `config/tiers.tsv` must resolve to, as the table of
/// `doc/orchestration.md` (a test keeps the two equal).
const EXPECTED: [(&str, &str); 3] =
    [("opus", "claude-opus-5-6"), ("sonnet", "claude-sonnet-5-6"), ("fable", "claude-fable-5-2")];

/// How long [`probe`] waits for the init event (session start hooks run before it).
pub const PROBE_WAIT: Duration = Duration::from_secs(30);

/// The alias `flags` select (`--model sonnet`) and the model it must resolve to; `None` for
/// any other model (a full id, an alias the table does not name).
pub fn expected(flags: &str) -> Option<(&'static str, &'static str)> {
    let mut words = flags.split_whitespace().skip_while(|w| *w != "--model");
    let alias = words.nth(1)?;
    EXPECTED.iter().find(|(a, _)| *a == alias).copied()
}

/// The warning when `got` is not the model the alias of `flags` stands for. A provider
/// prefix or a date suffix around the expected id is the same model.
pub fn mismatch(flags: &str, got: &str) -> Option<String> {
    let (alias, want) = expected(flags)?;
    (!got.contains(want)).then(|| {
        format!("model mismatch: `{alias}` resolved to {got}, the tier expects {want} (update Claude Code: `claude update`)")
    })
}

/// The model of the `system/init` event in a print-mode `output` of `client`.
pub fn init_model(client: &str, output: &str) -> Option<String> {
    let a = adapter::get(client)?;
    output.lines().flat_map(|l| a.parse(l)).find_map(|p| {
        (p.data["phase"] == "start").then(|| p.data["model"].as_str().map(String::from)).flatten()
    })
}

/// Ask the claude `command` what `--model <alias>` resolves to: start a one-turn print run
/// in `cwd` and stop it at the init event. `Err`: no init event within `wait`.
pub fn probe(command: &str, alias: &str, cwd: &Path, wait: Duration) -> Result<String, String> {
    // No `exec`: bash already replaces itself, and a command may start with `VAR=value`.
    let line = format!("{command} -p --model {alias} --output-format stream-json --verbose --max-turns 1");
    let mut child = Command::new("bash")
        .args(["-c", &line])
        .current_dir(cwd)
        .env_remove("CDAMUX_AGENT_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run bash: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // A CLI that exits without reading its prompt is reported by the missing event.
        let _ = stdin.write_all(b"Reply with: ok\n");
    }
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    // Not joined: a helper process of the CLI may keep the pipe open past the kill.
    std::thread::spawn(move || {
        let found = BufReader::new(stdout).lines().map_while(Result::ok).find_map(|l| init_model("claude", &l));
        let _ = tx.send(found);
    });
    let found = rx.recv_timeout(wait);
    let _ = child.kill();
    let _ = child.wait();
    match found {
        Ok(Some(model)) => Ok(model),
        Ok(None) | Err(RecvTimeoutError::Disconnected) => Err("the CLI exited without reporting a model".to_string()),
        Err(RecvTimeoutError::Timeout) => Err(format!("no model reported within {}s", wait.as_secs())),
    }
}

/// Whether this caller is no worker: a plain shell (no `CDAMUX_AGENT_ID`, no [`AGENT_MARKER`],
/// no sandbox broker) or an orchestrator. An unknown id is a worker. It gates what a worker
/// must not do: starting the CLI from a dry run (workers are allowed `cdamux run --dry-run *`
/// because it runs nothing, and `--agent` names any executable) and `merge --no-verdict`.
pub fn caller_is_human_or_orchestrator() -> bool {
    if std::env::var_os("CDAMUX_BROKER").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    if std::env::var_os(AGENT_MARKER).is_some() {
        return false;
    }
    match std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty()) {
        Some(id) => crate::agent_record_any(&id).is_some_and(|r| r["role"] == "orchestrator"),
        None => true,
    }
}

/// The `model:` line of `run --dry-run` for `client` running `flags`; `None` when there is
/// nothing to check (another client, a pinned or unlisted model). The CLI starts in `/`, so
/// no project settings or hooks of the dry-run repository run.
pub fn dry_run_line(client: &str, command: &str, flags: &str) -> Option<String> {
    let (alias, _) = expected(flags).filter(|_| client == "claude")?;
    if !caller_is_human_or_orchestrator() {
        return Some(format!("model: `{alias}` not checked (a worker session starts no CLI)"));
    }
    Some(match probe(command, alias, Path::new("/"), PROBE_WAIT) {
        Ok(got) => mismatch(flags, &got).unwrap_or_else(|| format!("model: {got}")),
        Err(e) => format!("model: `{alias}` not checked ({e})"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const INIT: &str = r#"{"type":"system","subtype":"init","session_id":"s","model":"claude-sonnet-5-5"}"#;

    #[test]
    fn only_a_listed_alias_on_an_older_model_is_a_mismatch() {
        let flags = "--model sonnet --effort medium";
        assert_eq!(init_model("claude", &format!("noise\n{INIT}\n")).as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(init_model("claude", "noise"), None);
        assert!(mismatch(flags, "claude-sonnet-5-5").unwrap().contains("expects claude-sonnet-5-6"));
        assert_eq!(mismatch(flags, "claude-sonnet-5-6"), None);
        assert_eq!(mismatch(flags, "us.anthropic.claude-sonnet-5-6-v1:0"), None);
        for unchecked in ["", "--model haiku", "--model claude-sonnet-5-5"] {
            assert_eq!(mismatch(unchecked, "claude-sonnet-5-5"), None, "{unchecked}");
        }
    }

    #[test]
    fn every_claude_tier_row_and_the_doc_table_agree_with_expected() {
        for tier in crate::tiers::TIERS {
            let row = include_str!("../../../config/tiers.tsv")
                .lines()
                .find_map(|l| l.strip_prefix(&format!("claude\t{tier}\t")))
                .unwrap();
            assert!(expected(row).is_some(), "{tier}: {row}");
        }
        let doc = include_str!("../../../../doc/orchestration.md");
        for (alias, id) in EXPECTED {
            let row = doc.lines().find(|l| l.starts_with(&format!("| `{alias}` |")));
            assert!(row.is_some_and(|r| r.contains(&format!("(`{id}`)"))), "{alias}: {row:?}");
        }
    }
}

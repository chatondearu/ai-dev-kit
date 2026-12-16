//! `cda-hook`: the kit hooks and worker guards as one standalone binary (PRD-533).
//!
//! Callers name it by absolute path and, for guards, append `|| exit 2`: a missing or
//! crashing binary blocks the call (ADR-019, fail closed). The cdamux session hooks
//! (`status`, `session-start`, `subagent`) are fail-open: wired by `cdamux-hooks wire`. So are
//! the kiss hooks (`kiss …`): wired by `install.sh` / `kiss-hooks wire`.

mod agy_hook;
mod codex_guard;
mod fluffmind;
mod js;
mod kiss;
mod ledger;
mod proc;
mod push_guard;
mod rtk;
mod session_start;
mod sha1;
mod sha256;
mod status;
mod subagent;

use std::process::ExitCode;

const USAGE: &str = "usage: cda-hook push-guard <own> <default> <worktree> <kit>
       cda-hook codex-guard <own> <default> <worktree> <kit> <settings.json> <cdamux>
       cda-hook agy-hook <web 0|1> <guard argv…>
       cda-hook status | session-start | subagent <claude|cursor|opencode>
       cda-hook kiss <activate|subagent|mode-tracker|grok-pretool|opencode-system> [SKILL.md] | kiss opencode-mode [level]";

fn main() -> ExitCode {
    // Lossy: a path that is not UTF-8 matches nothing, which only refuses more.
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let rest = args.get(1..).unwrap_or_default();
    ExitCode::from(match args.first().map(String::as_str) {
        Some("push-guard") => push_guard::run(rest),
        Some("codex-guard") => codex_guard::run(rest),
        Some("agy-hook") => agy_hook::run(rest),
        Some("status") => status::run(),
        Some("session-start") => session_start::run(),
        Some("subagent") => subagent::run(rest),
        Some("kiss") => kiss::run(rest),
        // Exit 2: an unknown guard must block, never pass.
        _ => {
            eprintln!("{USAGE}");
            2
        }
    })
}

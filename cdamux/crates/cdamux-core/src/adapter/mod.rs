//! One adapter per agent client (ADR-030): how to launch, resume and flag it.
//!
//! The registry is keyed by the persisted product name of [`crate::client_name`]. Callers
//! look a client up here instead of matching on its name; a client the registry does not
//! know (`shell`, a typo) gets the neutral defaults of the free helpers below.

mod acp;
mod antigravity;
mod claude;
mod codex;
mod cursor;
mod factory;
pub mod gemini;
mod grok;
mod opencode;
mod pi;
pub mod stream;

use crate::{AgentEntry, AgentsConfig};
use std::path::Path;

/// What a client can do beyond the common launch path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caps {
    /// The launch command takes a pre-assigned conversation id, so a spawn can record it.
    pub preassigned_session_id: bool,
    /// A restored session keeps `--trust` (no "Trust this workspace" prompt again).
    pub trust_on_restore: bool,
    /// A worker gets own-branch rules, so a restore checks it is still on its spawn branch.
    pub own_branch_rules: bool,
    /// Its status hooks report `needs_input`. Cursor has hooks without that event: `false`.
    pub reports_needs_input: bool,
    /// Its pane runs a structured stream (ACP, stream-json), not a TUI with prompts.
    pub stream: bool,
}

/// What [`AgentAdapter::sandbox`] needs to wrap one worker's launch command.
#[derive(Debug, Clone, Copy)]
pub struct BoundaryReq<'a> {
    /// Configured executable and its flags.
    pub command: &'a str,
    pub host: &'a str,
    pub worktree: &'a Path,
    /// `--web`: the web tools stay on.
    pub web: bool,
    pub account: Option<&'a crate::account::Account>,
    /// Hosts of a generic client (`[agents.<name>] domains`); empty for a built-in one.
    pub domains: &'a [String],
}

/// What [`AgentAdapter::spawn`] composes into the typed command.
#[derive(Debug, Clone, Copy, Default)]
pub struct SpawnSpec<'a> {
    /// Configured executable and its flags.
    pub command: &'a str,
    /// File holding the first prompt, read on the command line.
    pub prompt_file: Option<&'a Path>,
    /// Conversation id to pre-assign.
    pub session_id: Option<&'a str>,
}

pub trait AgentAdapter: Sync {
    /// Persisted product name (ADR-011 §1).
    fn name(&self) -> &'static str;
    /// The `[agents.<name>]` slot of the configuration.
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry>;
    fn capabilities(&self) -> Caps {
        Caps::default()
    }
    /// Model-selection option `--model <id>` is typed with.
    fn model_opt(&self) -> &'static str {
        "--model"
    }
    /// Argument that pre-assigns the conversation id (needs `preassigned_session_id`).
    fn session_id_arg(&self, _id: &str) -> Option<String> {
        None
    }
    /// Argument that reads the first prompt from `file_arg` (a shell word); `None`: the
    /// prompt is pasted after the client starts.
    fn prompt_arg(&self, _file_arg: &str) -> Option<String> {
        None
    }
    /// Built-in resume command of `command` on conversation `id`; `None`: no resume.
    fn resume(&self, _command: &str, _id: &str) -> Option<String> {
        None
    }
    /// Launch command: the first prompt argument, then the pre-assigned id.
    fn spawn(&self, spec: &SpawnSpec<'_>) -> String {
        let prompt = spec.prompt_file.and_then(|f| self.prompt_arg(&file_arg(f)));
        let id = spec.session_id.and_then(|id| self.session_id_arg(id));
        [Some(spec.command.to_string()), prompt, id].into_iter().flatten().collect::<Vec<_>>().join(" ")
    }
    /// Events of one line of the client's print-mode stream; unknown lines give none.
    fn parse(&self, _line: &str) -> Vec<stream::Parsed> {
        Vec::new()
    }
    /// Events of one hook payload (JSON on the hook's stdin); an unknown event gives none.
    fn hook(&self, _payload: &str) -> Vec<stream::Parsed> {
        Vec::new()
    }
    /// Why a worker of this client cannot run now (version, dedicated key), or `None`.
    fn detect(&self, _command: &str) -> Option<String> {
        None
    }
    /// Launch command of a worker under the cdamux sandbox with the client's native flags
    /// stacked inside it (ADR-028); `None`: a file cannot be written or the client has no
    /// boundary.
    fn sandbox(&self, _req: &BoundaryReq<'_>) -> Option<String> {
        None
    }
    /// Flags of `tier` in the tier table (`ORCH_TIERS_FILE`, else the kit table).
    fn tier_flags(&self, tier: &str) -> Result<String, String> {
        crate::tiers::tier_flags(self.name(), tier)
    }
    /// Print mode: `command` (configured executable and flags) run once on the prompt in
    /// `prompt_file`, with the tier `flags` after the client's own print arguments. A prompt
    /// the client reads on stdin comes back in [`PrintCmd::stdin`], so a boundary wraps the
    /// command and the redirect stays outside it. Default: the prompt on stdin.
    fn print_cmd(&self, command: &str, flags: &str, prompt_file: &Path) -> PrintCmd {
        PrintCmd::stdin(words(&[command, flags]), prompt_file)
    }
    /// Extra print arguments that make a worker run print its line stream, which `launch`
    /// then ingests (`usage`, `agent.exit`). `Some("")`: the client already streams in print
    /// mode; `None` (default): plain text output, nothing to ingest.
    fn print_stream_args(&self) -> Option<&'static str> {
        None
    }
}

/// A client's print-mode command line ([`AgentAdapter::print_cmd`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintCmd {
    /// The words to wrap in a boundary.
    pub command: String,
    /// File typed on the command's stdin, when the prompt is not an argument.
    pub stdin: Option<std::path::PathBuf>,
}

impl PrintCmd {
    pub(crate) fn stdin(command: String, prompt_file: &Path) -> Self {
        Self { command, stdin: Some(prompt_file.to_path_buf()) }
    }
    pub(crate) fn arg(command: String) -> Self {
        Self { command, stdin: None }
    }
}

/// The non-empty `parts` joined by one space.
pub(crate) fn words(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

/// `"$(cat '<file>')"`: the file's content as one shell word.
pub(crate) fn file_arg(file: &Path) -> String {
    format!("\"$(cat {})\"", crate::worker::shell_single_quote(&file.to_string_lossy()))
}

static ADAPTERS: [&dyn AgentAdapter; 10] = [
    &acp::Acp,
    &antigravity::Antigravity,
    &claude::Claude,
    &codex::Codex,
    &cursor::Cursor,
    &factory::Factory,
    &gemini::Gemini,
    &grok::Grok,
    &opencode::Opencode,
    &pi::Pi,
];

/// The adapter of persisted product name `name` (already normalised).
pub fn get(name: &str) -> Option<&'static dyn AgentAdapter> {
    ADAPTERS.iter().copied().find(|a| a.name() == name)
}

/// [`AgentAdapter::capabilities`] of `name`; none for an unknown client.
pub fn capabilities(name: &str) -> Caps {
    get(name).map(|a| a.capabilities()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Golden strings of every client, as typed before the adapters existed.
    #[test]
    fn spawn_resume_and_tier_flags_equal_the_historic_strings() {
        let _g = crate::paths::env_lock();
        std::env::remove_var("ORCH_TIERS_FILE");
        let file = Path::new("/p/it's.md");
        let word = "\"$(cat '/p/it'\\''s.md')\"";
        let spec = |command| SpawnSpec { command, prompt_file: Some(file), session_id: Some("u1") };
        let golden = [
            // (client, spawn, resume, tier `small`)
            ("claude", format!("c {word} --session-id u1"), Some("c --resume i1"), Some("--model sonnet --effort low")),
            ("cursor", format!("c {word}"), Some("c --resume=i1"), Some("--model composer-2.5")),
            ("opencode", format!("c --prompt {word}"), Some("c --session i1"), Some("-m anthropic/claude-sonnet-5-6#low")),
            ("codex", format!("c {word}"), Some("c resume i1"), Some("-m gpt-6-luna -c model_reasoning_effort=high")),
            ("antigravity", format!("c -i {word}"), Some("c --conversation i1"), Some("--model gemini-helium-low")),
            ("gemini", format!("c -i {word}"), Some("c --resume i1"), Some("-m gemini-2.5-flash")),
            ("grok", format!("c {word}"), Some("c --resume i1"), Some("--model composer-2.5")),
            ("factory", format!("c exec -o stream-json {word}"), Some("c -s i1"), Some("--auto low -m claude-sonnet-5-6 --reasoning-effort low")),
            ("pi", "c".to_string(), None, None),
        ];
        let golden_len = golden.len();
        for (client, spawn, resume, tier) in golden {
            let a = get(client).unwrap_or_else(|| panic!("{client} not registered"));
            assert_eq!(a.name(), client);
            assert_eq!(a.spawn(&spec("c")), spawn, "{client} spawn");
            assert_eq!(a.resume("c", "i1").as_deref(), resume, "{client} resume");
            assert_eq!(a.tier_flags("small").ok().as_deref(), tier, "{client} tier");
            assert_eq!(a.spawn(&SpawnSpec { command: "c", ..Default::default() }), "c");
        }
        // `acp` is the one client whose launch is not its command: tested below.
        assert_eq!(golden_len + 1, ADAPTERS.len());
        // Model option and capabilities.
        for (client, opt) in [("claude", "--model"), ("opencode", "-m"), ("codex", "-m"), ("gemini", "--model"), ("grok", "--model")] {
            assert_eq!(get(client).unwrap().model_opt(), opt, "{client}");
        }
        assert!(capabilities("claude").preassigned_session_id && !capabilities("cursor").preassigned_session_id);
        assert!(capabilities("cursor").trust_on_restore && !capabilities("claude").trust_on_restore);
        assert_eq!(capabilities("shell"), Caps::default());
        // Own-branch rules: claude, codex, cursor and (macOS) grok.
        for (client, rules) in [("claude", true), ("codex", true), ("cursor", true), ("grok", cfg!(target_os = "macos")), ("opencode", false), ("antigravity", false), ("factory", false), ("gemini", false), ("pi", false)] {
            assert_eq!(capabilities(client).own_branch_rules, rules, "{client}");
        }
        assert!(get("shell").is_none() && get("agy").is_none());
    }

    #[test]
    fn acp_runs_its_command_through_the_bridge_and_has_no_fixed_slot() {
        let a = get("acp").expect("acp registered");
        let file = Path::new("/p/first.md");
        let spec = SpawnSpec { command: "sb -- gemini --acp", prompt_file: Some(file), session_id: None };
        let line = a.spawn(&spec);
        assert!(line.ends_with(" acp run --prompt-file /p/first.md -- sb -- gemini --acp"), "{line}");
        assert!(a.spawn(&SpawnSpec { command: "c", ..Default::default() }).ends_with(" acp run -- c"));
        assert!(a.config(&AgentsConfig::default()).is_none() && a.resume("c", "i").is_none());
    }
}

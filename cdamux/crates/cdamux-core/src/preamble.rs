//! The first-message preamble of a worker, built for its client and boundary (slice 1.10 of
//! PLAN-factory-throughput): one publishing route, and what the worker can run.

use crate::boundary::Guard;
use crate::client_name::normalize_client_name;

const COMMON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../prompts/worker-preamble.md"));
const SANDBOX: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../prompts/worker-preamble-sandbox.md"));
const TEXT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../prompts/worker-preamble-text.md"));

/// Sandboxed clients that type `cdamux` by name. Codex (its exec-policy rules name the
/// absolute path), Grok and a client not listed here get the absolute path.
const BARE_CDAMUX: [&str; 7] = ["claude", "cursor", "opencode", "antigravity", "factory", "gemini", "acp"];

/// What the preamble of one worker depends on.
#[derive(Debug, Clone)]
pub struct Preamble<'a> {
    /// The orchestrator's agent id, written in literally: a worker may not type `$(…)`.
    pub parent: &'a str,
    pub client: &'a str,
    /// The text guard is Claude's only: any other client gets the sandbox text.
    pub guard: Guard,
    /// The sandbox proxy reaches any host (`--web`, or an ACP agent with no domain list).
    pub open_net: bool,
    /// The host is Linux: a sandbox there has its own loopback, so a server can listen.
    pub linux: bool,
    /// The worker's checkout has a publishing route. A sandboxed `--here` has one only in a
    /// linked worktree on the worker's own branch: the broker refuses any other.
    pub publish: bool,
    /// cdamux's absolute path.
    pub cdamux: &'a str,
    /// The kit's board script.
    pub board: &'a str,
}

impl Preamble<'_> {
    pub fn render(&self) -> String {
        let client = normalize_client_name(self.client);
        let text_guard = self.guard == Guard::Text && client == "claude";
        let cdamux = if text_guard || BARE_CDAMUX.contains(&client) { "cdamux" } else { self.cdamux };
        let (boundary, finish) = if text_guard {
            (TEXT.trim().to_string(), "publish and open the PR")
        } else {
            self.sandbox()
        };
        COMMON
            .trim()
            .replace("__BOUNDARY__", &boundary)
            .replace("__FINISH__", finish)
            .replace("__PARENT__", self.parent)
            .replace("__CDAMUX__", cdamux)
            .replace("__BOARD__", self.board)
    }

    fn sandbox(&self) -> (String, &'static str) {
        let (publish, finish) = if self.publish {
            (
                "- Publish: `__CDAMUX__ worker push`, then `__CDAMUX__ worker pr-create --title \"…\" --body-file <file>`\n  \
                 (a file of your worktree).\n\
                 - Catch up by rebasing, never merging: `__CDAMUX__ worker fetch`, `git rebase origin/<default>`,\n  \
                 verify, then `__CDAMUX__ worker push --force-with-lease`.",
                "publish and open the PR",
            )
        } else {
            ("- Publishing: none from this checkout (not a branch of your own).", "ask your parent to commit and publish your changes")
        };
        let network = if self.open_net {
            "the proxy reaches any host on port 443"
        } else {
            "only your agent's own hosts (model API, configured domains)"
        };
        let (server, nix) = if self.linux {
            ("loopback only, reachable from inside your sandbox", ", in a Nix repo `nix develop -c <command>`")
        } else {
            ("none, the sandbox does not let you listen", "")
        };
        let text = SANDBOX
            .trim()
            .replace("__PUBLISH__", publish)
            .replace("__NETWORK__", network)
            .replace("__SERVER__", server)
            .replace("__NIX__", nix);
        (text, finish)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// The one template every client got before slice 1.10, in bytes, unfilled.
    const FORMER_LEN: usize = 5201;
    const ABS: &str = "/opt/kit/bin/cdamux";

    /// One golden per client and boundary pair.
    const PAIRS: [(&str, Guard); 11] = [
        ("claude", Guard::Text),
        ("claude", Guard::Sandbox),
        ("codex", Guard::Sandbox),
        ("cursor", Guard::Sandbox),
        ("grok", Guard::Sandbox),
        ("opencode", Guard::Sandbox),
        ("antigravity", Guard::Sandbox),
        ("factory", Guard::Sandbox),
        ("gemini", Guard::Sandbox),
        ("acp", Guard::Sandbox),
        ("someone-new", Guard::Sandbox),
    ];

    fn spec(client: &str, guard: Guard) -> Preamble<'_> {
        Preamble {
            parent: "a-orch1",
            client,
            guard,
            open_net: false,
            linux: true,
            publish: true,
            cdamux: ABS,
            board: "/opt/kit/foam-board.sh",
        }
    }

    fn golden_path(client: &str, guard: Guard) -> std::path::PathBuf {
        let guard = if guard == Guard::Text { "text" } else { "sandbox" };
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/preamble/{client}-{guard}.txt"))
    }

    #[test]
    fn each_client_and_boundary_pair_has_its_golden_text() {
        for (client, guard) in PAIRS {
            let (file, got) = (golden_path(client, guard), spec(client, guard).render() + "\n");
            if std::env::var_os("CDAMUX_UPDATE_SNAPSHOTS").is_some() {
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, &got).unwrap();
            }
            let want = std::fs::read_to_string(&file).unwrap_or_default();
            assert_eq!(got, want, "{client} {guard:?}: rerun with CDAMUX_UPDATE_SNAPSHOTS=1 if intended");
            assert!(got.len() < FORMER_LEN, "{client} {guard:?}: {} bytes", got.len());
            assert!(!got.contains("__"), "{client} {guard:?}: unfilled placeholder");
        }
    }

    #[test]
    fn every_supported_client_has_a_pair() {
        for client in crate::AGENT_IDS {
            let client = normalize_client_name(client);
            if crate::boundary::client_facts(client).is_some() {
                assert!(PAIRS.contains(&(client, Guard::Sandbox)), "{client}");
            }
        }
    }

    #[test]
    fn no_text_holds_the_route_of_another_boundary() {
        for (client, guard) in PAIRS {
            let p = spec(client, guard).render();
            let broker = ["worker push", "worker fetch", "worker pr-create"];
            let direct = ["git push", "git fetch", "gh pr create"];
            let (own, other) = if guard == Guard::Text { (direct, broker) } else { (broker, direct) };
            assert!(own.iter().all(|c| p.contains(c)), "{client} {guard:?}: {p}");
            assert!(!other.iter().any(|c| p.contains(c)), "{client} {guard:?}: {p}");
        }
    }

    #[test]
    fn cdamux_is_spelled_as_the_client_must_type_it() {
        for (client, guard) in PAIRS {
            let p = spec(client, guard).render();
            let absolute = matches!(client, "codex" | "grok" | "someone-new");
            assert_eq!(p.contains(ABS), absolute, "{client} {guard:?}");
            assert_eq!(p.contains("`cdamux msg send"), !absolute, "{client} {guard:?}");
        }
    }

    #[test]
    fn an_unknown_client_never_gets_the_claude_text_guard() {
        assert_eq!(spec("someone-new", Guard::Text).render(), spec("someone-new", Guard::Sandbox).render());
        assert_eq!(spec("claude-code", Guard::Text).render(), spec("claude", Guard::Text).render());
    }

    #[test]
    fn it_says_what_runs_and_keeps_native_worktrees_off() {
        for (client, guard) in PAIRS {
            let p = spec(client, guard).render();
            for fact in ["Dependencies:", "Network:", "Local server:", "Browser:", "own worktree feature off"] {
                assert!(p.contains(fact), "{client} {guard:?}: {fact}");
            }
            // Grants are appended at spawn, for granted projects only.
            assert!(!p.contains("gh-read") && !p.contains("worker note"), "{client} {guard:?}");
        }
        let closed = spec("cursor", Guard::Sandbox);
        let open = Preamble { open_net: true, ..closed.clone() }.render();
        let mac = Preamble { linux: false, ..closed.clone() }.render();
        let closed = closed.render();
        assert!(closed.contains("only your agent's own hosts") && !closed.contains("any host"), "{closed}");
        assert!(open.contains("any host on port 443"), "{open}");
        assert!(closed.contains("loopback only") && closed.contains("nix develop -c"), "{closed}");
        // Seatbelt has no bind rule and no Nix daemon socket.
        assert!(mac.contains("does not let you listen") && !mac.contains("nix develop"), "{mac}");
    }

    #[test]
    fn a_checkout_with_no_route_quotes_none() {
        let p = Preamble { publish: false, ..spec("codex", Guard::Sandbox) }.render();
        assert!(p.contains("Publishing: none") && p.contains("ask your parent to commit and publish"), "{p}");
        assert!(!p.contains("worker push") && !p.contains("pr-create") && !p.contains("open the PR"), "{p}");
    }

    /// The backticked spans that are command lines.
    fn commands(p: &str) -> Vec<String> {
        p.split('`')
            .skip(1)
            .step_by(2)
            .filter(|s| s.contains(' ') && !s.starts_with("--"))
            .map(str::to_string)
            .collect()
    }

    /// What the sandbox boundary refuses: the deny patterns, the Codex `forbidden` rules and
    /// the network git a sandbox has no route for.
    #[test]
    fn no_sandbox_text_quotes_a_refused_command() {
        let denied: Vec<&str> = crate::client_sandbox::DENY_PATTERNS
            .iter()
            .filter_map(|p| p.strip_prefix("Bash(")?.strip_suffix(')'))
            .map(|p| p.trim_end_matches('*'))
            .collect();
        let refused = ["git push", "git fetch", "git pull", "git ls-remote", "gh ", "sudo ", "brew ", "nix-env ", "darwin-rebuild", "nixos-rebuild"];
        for (client, guard) in PAIRS.into_iter().filter(|(_, g)| *g == Guard::Sandbox) {
            for (linux, open_net, publish) in [(true, false, true), (false, true, false)] {
                let p = Preamble { linux, open_net, publish, ..spec(client, guard) }.render();
                for c in commands(&p) {
                    assert!(!denied.iter().chain(&refused).any(|d| c.starts_with(d)), "{client}: {c}");
                }
            }
        }
    }

    /// Codex lets out of its sandbox only these cdamux commands, by absolute path.
    #[test]
    fn codex_cdamux_commands_match_its_exec_rules() {
        let rules = include_str!("../../../config/worker-codex.rules");
        assert!(rules.contains(r#"["__CDAMUX__", "msg"]"#));
        assert!(rules.contains(r#"["push", "fetch", "pr-create", "gh-read", "note"]"#));
        let p = spec("codex", Guard::Sandbox).render();
        let mine: Vec<String> = commands(&p).into_iter().filter(|c| c.contains("cdamux")).collect();
        assert!(mine.len() >= 7, "{mine:?}");
        for c in mine {
            let rest = c.strip_prefix(ABS).unwrap_or_else(|| panic!("not the absolute path: {c}"));
            let ok = [" msg ", " worker push", " worker fetch", " worker pr-create"].iter().any(|r| rest.starts_with(r));
            assert!(ok, "{c}");
        }
    }
}

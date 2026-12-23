//! `cdamux run --mode headless` (PLAN-905, ADR-033 decision 8): port of the former bash headless loop. One agent
//! against a repo with the verify loop: no issue, no PR, no worktree. The prompt is written to
//! `<repo>/.orch/headless/prompt.md`; the agent is launched by [`crate::launch`] (boundary,
//! trust preflight, tier, print mode) and logs next to it. The loop is [`crate::run_loop`],
//! and the grounding verifier gates a green verify as in `orch_loop_worker` (ADR-006,
//! `ORCH_GRAPH_VERIFY=0` turns it off).

use crate::grounding::{self, VerifierCtx};
use crate::launch::Resolved;
use crate::run_agent;
use crate::run_loop::{self, AgentEnd, VerifyEnd};
use crate::verify::{self, Level, VerifyEnv};
use crate::AgentsConfig;
use std::path::{Path, PathBuf};

const HEADER: &str = "# Headless task\n\nWork only in this repository. Do not open PRs unless asked.\n\
When done, leave the tree in a state that passes local verify.\n\n## Task\n\n";

/// Where the prompt of a headless run is written.
pub fn prompt_path(repo: &Path) -> PathBuf {
    repo.join(".orch/headless/prompt.md")
}

/// Write the prompt file (header + task) and return its path.
pub fn write_prompt(repo: &Path, task: &str) -> Result<PathBuf, String> {
    let path = prompt_path(repo);
    let text = format!("{HEADER}{}\n", task.trim_end_matches('\n'));
    std::fs::create_dir_all(path.parent().unwrap_or(repo)).and_then(|()| std::fs::write(&path, text)).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

/// One agent of `role` in `dir` on `prompt`; `Err` is why it did not start.
fn hop(role: &str, retry: bool, client: &Resolved, agents: &AgentsConfig, dir: &Path, prompt: &Path) -> Result<i32, String> {
    let at = dir.to_string_lossy();
    let log = dir.join(format!(".orch/headless/{role}.log"));
    let env = [("ORCH_WT", at.as_ref()), ("ORCH_REPO", at.as_ref())];
    run_agent::run(&run_agent::Hop { role, retry, client, agents, repo: dir, cwd: dir, prompt, env: &env, log: &log }, &|| false)
}

/// Run the loop; `Outcome.rc` is the exit code of the command (0 done, 1 cap, 4 stopped, 5 blocked).
pub fn run(repo: &Path, client: &Resolved, agents: &AgentsConfig, prompt: &Path, max_iter: u32) -> run_loop::Outcome {
    let log = repo.join(".orch/verify.log");
    let env = VerifyEnv::from_env();
    run_loop::run(
        max_iter,
        |iter| {
            // Hops after the first get the tail of the failed verify (`orch_verify_retry_prompt`).
            let input = if iter > 1 { verify::write_retry_prompt(prompt, repo, &log, false).unwrap_or_else(|_| prompt.to_path_buf()) } else { prompt.to_path_buf() };
            let _ = std::fs::remove_file(repo.join(".orch/agent-ok"));
            let (rc, refused) = match hop("worker", iter > 1, client, agents, repo, &input) {
                Ok(rc) => (rc, None),
                Err(why) => (127, Some(why)),
            };
            AgentEnd { rc, agent_ok: repo.join(".orch/agent-ok").exists(), silent: None, refused }
        },
        || {
            let end = match verify::run(repo, Level::Slice, &env, &log) {
                Ok(r) => VerifyEnd { rc: r.rc, class: r.class, detail: String::new() },
                // Nothing ran (no command, refused): a fix hop cannot help.
                Err(detail) => VerifyEnd { rc: 1, class: "hostlab", detail },
            };
            if end.rc != 0 || !grounding::verifier_enabled(std::env::var("ORCH_GRAPH_VERIFY").ok().as_deref()) {
                return end;
            }
            grounding::verify_end(&ground(repo, client, agents))
        },
        |rc, class| run_loop::emit_agent_exit(repo, rc, class),
    )
}

fn ground(repo: &Path, client: &Resolved, agents: &AgentsConfig) -> grounding::Verdict {
    let candidates = crate::run_pr_fix_host::template_candidates(repo, "ORCH_VERIFIER_PROMPT", "verifier.md");
    let template = candidates.iter().find(|p| p.is_file()).or(candidates.first()).cloned().unwrap_or_default();
    let ctx = VerifierCtx { wt: repo, template: &template, issue: "headless", plan: "none", default_branch: "", constraints: "" };
    grounding::run_verifier(&ctx, |prompt| hop("verifier", false, client, agents, repo, prompt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_file_has_header_and_task() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_prompt(dir.path(), "fix it\n").unwrap();
        assert_eq!(p, dir.path().join(".orch/headless/prompt.md"));
        let text = std::fs::read_to_string(p).unwrap();
        assert!(text.starts_with("# Headless task\n"));
        assert!(text.ends_with("## Task\n\nfix it\n"));
    }
}

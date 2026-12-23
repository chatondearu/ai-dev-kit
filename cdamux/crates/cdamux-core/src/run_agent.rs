//! One agent hop of `cdamux run --mode pr-fix` / `--mode headless` through [`crate::launch`]
//! (#959, ADR-019): the same client resolution, tier flags, print mode, boundary and trust
//! preflight as an issue run. The guard is `$ORCH_GUARD` (default `sandbox`, which these
//! runs cannot use yet); `ORCH_UNGUARDED=1` runs without a boundary.

use crate::launch::{self, LaunchReq, Mode, Resolved};
use crate::watchdog::Watch;
use crate::AgentsConfig;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

pub(crate) struct Hop<'a> {
    pub role: &'a str,
    /// The loop's quality retry ([`LaunchReq::retry`]).
    pub retry: bool,
    pub client: &'a Resolved,
    pub agents: &'a AgentsConfig,
    /// Main checkout, for the trust preflight.
    pub repo: &'a Path,
    /// Where the agent works.
    pub cwd: &'a Path,
    pub prompt: &'a Path,
    pub env: &'a [(&'a str, &'a str)],
    /// What the agent prints goes here (replaced on each hop).
    pub log: &'a Path,
}

/// Worker id of an agent working in `dir`: names its boundary files, so it differs per
/// directory and stays the same from one run to the next.
fn host_id(role: &str, dir: &Path) -> String {
    let mut h = DefaultHasher::new();
    dir.hash(&mut h);
    format!("{role}-{:x}", h.finish())
}

/// Run the hop to its end, or until `interrupt` says stop. The rc is 127 when the agent
/// could not start (the reason is on stderr).
pub(crate) fn run(hop: &Hop<'_>, interrupt: &dyn Fn() -> bool) -> i32 {
    let guard = match crate::run_issue_host::guard() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("run: {e}");
            return 127;
        }
    };
    let host = host_id(hop.role, hop.cwd);
    let run = std::env::var("ORCH_RUN_ID").ok().filter(|r| !r.is_empty());
    let req = LaunchReq {
        role: hop.role,
        client: hop.client,
        tier: None,
        role_tier: None,
        retry: hop.retry,
        agents: hop.agents,
        prompt_file: hop.prompt,
        cwd: hop.cwd,
        repo: Some(hop.repo),
        host: &host,
        run: run.as_deref(),
        agent_id: None,
        env: hop.env,
        guard,
        unguarded: std::env::var("ORCH_UNGUARDED").as_deref() == Ok("1"),
        web: false,
        mode: Mode::Print,
        log: None,
        keep: false,
    };
    if let Some(dir) = hop.log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::remove_file(hop.log);
    // No silence bound here: the watch only polls `interrupt` (a steer) and stops the tree.
    let watch = Watch {
        bound_ms: u64::MAX / 4,
        worktree: hop.cwd,
        log: hop.log,
        events: None,
        run: None,
        agent: None,
        pane: &|| 0,
        paused: &|| false,
        interrupt,
    };
    match launch::launch_watched(&req, Some(&watch)) {
        Ok(h) => {
            eprintln!("run: {} agent log: {}", hop.role, hop.log.display());
            h.rc
        }
        Err(e) => {
            eprintln!("{e}");
            127
        }
    }
}

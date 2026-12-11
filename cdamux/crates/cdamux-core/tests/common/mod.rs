//! Shared setup of the tmux integration tests.

/// Write `<config_dir>/.claude.json` trusting `repo`: a Claude spawn in an untrusted repo
/// is refused (#531). Point `CLAUDE_CONFIG_DIR` there, never at the live config.
#[allow(dead_code)]
pub fn trust_claude(config_dir: &std::path::Path, repo: &std::path::Path) {
    std::fs::create_dir_all(config_dir).unwrap();
    let repo = repo.canonicalize().unwrap();
    let doc = serde_json::json!({"projects": {repo.to_string_lossy(): {"hasTrustDialogAccepted": true}}});
    std::fs::write(config_dir.join(".claude.json"), doc.to_string()).unwrap();
}

/// Point `CDA_HOOK` at a guard binary (call under `env_lock`): a guarded worker spawn or
/// restore is refused without one. Uses the workspace build, one level above the test
/// binary, else a stub for a run that did not build it (`cargo test -p cdamux-core`):
/// these tests only need the file to exist.
#[allow(dead_code)]
pub fn use_test_cda_hook() {
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    let deps = exe.parent().unwrap();
    let mut hook = deps.parent().unwrap().join("cda-hook");
    if !hook.is_file() {
        hook = deps.join("cda-hook-test-stub");
        std::fs::write(&hook, "#!/bin/sh\nexit 2\n").unwrap();
    }
    std::env::set_var("CDA_HOOK", hook);
}

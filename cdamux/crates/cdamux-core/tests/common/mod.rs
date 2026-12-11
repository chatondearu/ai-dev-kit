//! Shared setup of the tmux integration tests.

/// Point `CDA_HOOK` at a guard binary (call under `env_lock`): a guarded worker spawn or
/// restore is refused without one. Uses the workspace build, one level above the test
/// binary, else a stub for a run that did not build it (`cargo test -p cdamux-core`):
/// these tests only need the file to exist.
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

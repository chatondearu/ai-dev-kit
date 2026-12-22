//! Live check of the Linux boundary on a real host (#746 owner checks), ignored by default:
//! `cargo build -p cdamux-cli && cargo test -p cdamux-core --test bwrap_live -- --ignored --nocapture`.
//! Needs bubblewrap, `claude`, `git`, `curl` and network access.

#![cfg(target_os = "linux")]

use cdamux_core::boundary::BoundaryPlan;
use cdamux_core::hermetic::Command;
use cdamux_core::sandbox_proxy::{start_proxy, ProxyPolicy};
use cdamux_core::worker_sandbox::{readable_exceptions, sandbox_spec, SandboxRun};
use std::path::PathBuf;

#[test]
#[ignore = "needs a real bubblewrap host"]
fn the_client_starts_and_the_boundary_holds() {
    let t = tempfile::tempdir().unwrap();
    let (wt, dir) = (t.path().join("wt"), t.path().join("sb"));
    for d in [wt.clone(), dir.join("home"), dir.join("tmp"), dir.join("guard"), dir.join("run/fwd")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let git = |args: &[&str]| {
        let out = Command::new("git").current_dir(&wt).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "a `tick`"]);

    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let path = std::env::var_os("PATH").unwrap();
    // target/<profile>/deps/bwrap_live-… -> target/<profile>/cdamux
    let cdamux = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("cdamux");
    assert!(cdamux.is_file(), "build cdamux-cli first: {}", cdamux.display());
    let run = SandboxRun {
        client: "claude".into(),
        worktree: wt.clone(),
        web: false,
        domains: vec!["api.anthropic.com".into()],
        env: Vec::new(),
        key_file: None,
        key_env: None,
        read_only: Vec::new(),
        git_write: Vec::new(),
        git_read_only: Vec::new(),
        cda_hook: cdamux.clone(),
        cdamux: cdamux.clone(),
        readable: readable_exceptions(&home, &[cdamux.parent().unwrap().to_path_buf()]),
        writable: Vec::new(),
    };
    let port = start_proxy(ProxyPolicy { domains: run.domains.clone(), any_host: false, ports: vec![443], allow_private: false }).unwrap();
    let plan = BoundaryPlan::new("claude", run.domains.clone(), false, dir.join("run/b.sock"), sandbox_spec(&run, &dir, port, None));
    for p in plan.loopback_ports() {
        cdamux_core::sandbox_fwd::serve_relay(p, &plan.fwd_socket(p)).unwrap();
    }
    let inside = |script: &str| {
        let argv: Vec<String> = ["sh", "-c", script].map(String::from).to_vec();
        // The client is what the plan resolves install roots and links for.
        let mut args = plan.bwrap(&cdamux, &path, &["claude".to_string()]);
        args.pop();
        args.extend(argv);
        let out = Command::new("bwrap")
            .args(args)
            .env_clear()
            .env("PATH", &path)
            .env("HOME", &home)
            .env("HTTPS_PROXY", format!("http://127.0.0.1:{port}"))
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        println!("$ {script}\n  exit {:?}: {}", out.status.code(), text.trim());
        (out.status.success(), text)
    };
    assert!(inside("command -v claude && claude --version").0, "client");
    // #746 1: a write outside the worktree fails.
    assert!(!inside("touch \"$HOME/outside-test\"").0, "outside write");
    assert!(!home.join("outside-test").exists());
    assert!(inside("touch inside-test").0, "worktree write");
    // #746 2: no network outside the proxy.
    assert!(!inside("curl -sS -m 10 --noproxy '*' https://1.1.1.1").0, "direct network");
    // #746 3: an allowlisted domain through the proxy, not another.
    assert!(inside("curl -sS -m 20 -o /dev/null -w '%{http_code}' https://api.anthropic.com").0, "allowlisted");
    assert!(!inside("curl -sS -m 20 -o /dev/null https://example.com").0, "refused domain");
    // A client with no config-dir override writes a `$HOME` that stays in memory.
    let other = BoundaryPlan::new("factory", run.domains.clone(), false, dir.join("run/b.sock"), sandbox_spec(&run, &dir, port, None));
    let mut args = other.bwrap(&cdamux, &path, &["claude".to_string()]);
    args.pop();
    args.extend(["sh", "-c", "touch \"$HOME/in-memory\""].map(String::from));
    assert!(Command::new("bwrap").args(args).env("HOME", &home).status().unwrap().success(), "in-memory HOME");
    assert!(!home.join("in-memory").exists());
    // #746 4: backticks are plain text inside the boundary.
    assert!(inside("git log --oneline --grep='`tick`' | grep '`tick`'").0, "git log | grep");
}

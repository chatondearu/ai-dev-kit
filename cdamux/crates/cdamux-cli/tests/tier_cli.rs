//! `cdamux tier resolve` equals `orch_agent_tier` of `lib/agents.sh` on every tier row
//! and every precedence level (PLAN-679 slice 2).

use cdamux_core::hermetic::Command;
use std::path::PathBuf;

fn agents_sh() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../skills/core/cda-dev/scripts/lib/agents.sh")
}

fn rust(command: &str, role: &str, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_cdamux"))
        .args(["tier", "resolve", "--command", command, "--role", role])
        .args(args)
        .env_remove("ORCH_TIER")
        .env_remove("ORCH_TIERS_FILE")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()
}

fn bash(command: &str, role: &str, env: &[(&str, &str)]) -> String {
    let out = Command::new("bash")
        .arg("-c")
        .arg(format!(". '{}'; orch_agent_tier \"$1\" \"$2\" 2>/dev/null", agents_sh().display()))
        .args(["bash", command, role])
        .env_remove("ORCH_TIER")
        .env_remove("ORCH_TIERS_FILE")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn matches_bash_on_every_tier_row() {
    if Command::new("bash").arg("-c").arg("echo ${BASH_VERSINFO[0]}").output().map_or(true, |o| o.stdout.as_slice() < &b"4"[..]) {
        return; // `${var^^}` in lib/agents.sh needs bash 4+
    }
    let clis = ["claude", "cursor", "agent", "cursor-agent", "grok", "opencode", "codex", "agy", "antigravity", "custom-stub"];
    for cli in clis {
        for tier in ["small", "medium", "large", "xxl", "huge"] {
            let env = [("ORCH_TIER", tier)];
            assert_eq!(rust(cli, "worker", &["--tier", tier], &[]), bash(cli, "worker", &env), "{cli}/{tier}");
        }
        for role in ["worker", "reviewer", "verifier", "integrator", "pr-fix", "planner", "research"] {
            assert_eq!(rust(cli, role, &[], &[]), bash(cli, role, &[]), "{cli}/{role} default");
            let var = format!("ORCH_TIER_{}", role.to_uppercase().replace('-', "_"));
            let env = [(var.as_str(), "large")];
            assert_eq!(rust(cli, role, &[], &env), bash(cli, role, &env), "{cli}/{role} env");
            let flag = format!("--tier-{role}");
            assert_eq!(rust(cli, role, &[&flag, "large"], &[]), bash(cli, role, &env), "{cli}/{role} flag");
        }
    }
    // The run's tier and a role choice together: reviewer floor, verifier follows the writer.
    for run in ["small", "medium", "large", "xxl", "huge"] {
        for role in ["worker", "reviewer", "verifier", "planner"] {
            let var = format!("ORCH_TIER_{}", role.to_uppercase());
            for own in ["", "small", "xxl"] {
                let env = [("ORCH_TIER", run), (var.as_str(), own)];
                assert_eq!(rust("claude", role, &[], &env), bash("claude", role, &env), "{run}/{role}/{own}");
            }
        }
    }
    assert!(rust("claude", "reviewer", &[], &[("ORCH_TIER", "medium")]).starts_with("large\t"));
    assert!(rust("codex -m gpt-x", "worker", &[], &[]).starts_with("pinned"));
    assert_eq!(rust("codex -m gpt-x", "worker", &[], &[]), bash("codex -m gpt-x", "worker", &[]));
}

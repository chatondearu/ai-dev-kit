//! `cdamux tier resolve` on every tier row and every precedence level (PLAN-679 slice 2).

use cdamux_core::hermetic::Command;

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

const TIERS: [&str; 5] = ["small", "medium", "large", "xxl", "huge"];

/// Flags per tier of [`TIERS`]; `huge` has no row.
const CLAUDE: [&str; 5] = ["--model sonnet --effort low", "--model sonnet --effort medium", "--model opus --effort high", "--model fable --effort high", ""];
const CURSOR: [&str; 5] = ["--model composer-2.5", "--model grok-4.7", "--model grok-4.7", "--model grok-4.7", ""];
const OPENCODE: [&str; 5] = [
    "-m anthropic/claude-sonnet-5-6#low",
    "-m anthropic/claude-sonnet-5-6#medium",
    "-m anthropic/claude-sonnet-5-6#high",
    "-m anthropic/claude-opus-5-6#high",
    "",
];
const CODEX: [&str; 5] = [
    "-m gpt-6-luna -c model_reasoning_effort=high",
    "-m gpt-6.2-sol -c model_reasoning_effort=medium",
    "-m gpt-6.2-sol -c model_reasoning_effort=high",
    "-m gpt-6.3-astra -c model_reasoning_effort=high",
    "",
];
const AGY: [&str; 5] = ["--model gemini-helium-low", "--model gemini-helium-medium", "--model gemini-4-neon-high", "--model gemini-4-neon-xhigh", ""];
const NONE: [&str; 5] = [""; 5];

fn line(flags: &[&str; 5], tier: &str) -> String {
    format!("{tier}\t{}\n", flags[TIERS.iter().position(|t| *t == tier).unwrap()])
}

#[test]
fn every_tier_row_and_precedence_level() {
    let clis = [
        ("claude", CLAUDE),
        ("cursor", CURSOR),
        ("agent", CURSOR),
        ("cursor-agent", CURSOR),
        ("grok", CURSOR),
        ("opencode", OPENCODE),
        ("codex", CODEX),
        ("agy", AGY),
        ("antigravity", AGY),
        ("custom-stub", NONE),
    ];
    let roles = [
        ("worker", "medium"),
        ("reviewer", "large"),
        ("verifier", "medium"),
        ("integrator", "small"),
        ("pr-fix", "medium"),
        ("planner", "large"),
        ("research", "large"),
    ];
    for (cli, flags) in &clis {
        for tier in TIERS {
            assert_eq!(rust(cli, "worker", &["--tier", tier], &[]), line(flags, tier), "{cli}/{tier}");
        }
        for (role, default) in roles {
            assert_eq!(rust(cli, role, &[], &[]), line(flags, default), "{cli}/{role} default");
            let var = format!("ORCH_TIER_{}", role.to_uppercase().replace('-', "_"));
            let env = [(var.as_str(), "large")];
            assert_eq!(rust(cli, role, &[], &env), line(flags, "large"), "{cli}/{role} env");
            let flag = format!("--tier-{role}");
            assert_eq!(rust(cli, role, &[&flag, "large"], &[]), line(flags, "large"), "{cli}/{role} flag");
        }
    }
    // The run's tier and a role choice together: reviewer floor, verifier follows the writer.
    // Per run tier: the result for a role choice of none, `small`, `xxl`.
    for run in TIERS {
        let reviewer = ["large", "large", "xxl"];
        let verifier = match run {
            "huge" => ["huge", "small", "xxl"],
            _ => [run, run, "xxl"],
        };
        for (role, want) in [("worker", [run; 3]), ("reviewer", reviewer), ("verifier", verifier), ("planner", [run; 3])] {
            let var = format!("ORCH_TIER_{}", role.to_uppercase());
            for (own, tier) in ["", "small", "xxl"].into_iter().zip(want) {
                let env = [("ORCH_TIER", run), (var.as_str(), own)];
                assert_eq!(rust("claude", role, &[], &env), line(&CLAUDE, tier), "{run}/{role}/{own}");
            }
        }
    }
    assert_eq!(rust("codex -m gpt-x", "worker", &[], &[]), "pinned\t\n");
}

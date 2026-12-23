//! The agents of `cdamux run --mode pr-fix` and `--mode headless` get the launcher boundary
//! (#959, ADR-019): a fake `claude` records the command line and settings it was given.

use cdamux_core::hermetic::{write_exe, Command};
use std::path::{Path, PathBuf};
use std::process::Output;

const CLAUDE: &str = r#"#!/usr/bin/env bash
cat >/dev/null
printf '%s\n' "$*" >>"$LAB/args"
prev=
for a in "$@"; do
  [ "$prev" != --settings ] || cp "$a" "$LAB/settings.json"
  prev="$a"
done
"#;

const GH: &str = r#"#!/usr/bin/env bash
case "$*" in
  *"pr view"*headRefName*) printf '{"headRefName":"feat/x","headRefOid":"%s","isCrossRepository":false,"state":"OPEN"}' "$(git -C "$LAB/repo" rev-parse HEAD)" ;;
  *"repo view"*) echo '{"defaultBranchRef":{"name":"main"}}' ;;
  *"pr view"*reviews*) echo '{"reviews":[],"comments":[],"commits":[{"committedDate":"2026-11-10T10:00:00Z"}]}' ;;
  *"api graphql"*) echo '{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}}' ;;
  *"pr checks"*) echo '[{"name":"ci","state":"FAILURE","bucket":"fail"}]' ;;
  *"pr checkout"*) git checkout -q -b feat/x ;;
  *) exit 0 ;;
esac
"#;

struct Lab {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Lab {
    fn new(trusted: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for d in ["bin", "repo", "claude"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        write_exe(&root.join("bin/claude"), CLAUDE);
        write_exe(&root.join("bin/gh"), GH);
        write_exe(&root.join("bin/cda-hook"), "#!/bin/sh\nexit 2\n");
        let repo = root.join("repo");
        std::fs::write(repo.join("AGENTS.md"), "verify: true\n").unwrap();
        for a in [&["init", "-q", "-b", "main"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"], &["add", "-A"], &["commit", "-qm", "init"]] {
            assert!(Command::new("git").arg("-C").arg(&repo).args(a).status().unwrap().success());
        }
        let trust = format!(r#"{{"projects":{{"{}":{{"hasTrustDialogAccepted":{trusted}}}}}}}"#, repo.display());
        std::fs::write(root.join("claude/.claude.json"), trust).unwrap();
        std::fs::write(root.join("pr-fix.md"), "fix {{PR}}\n").unwrap();
        Lab { _tmp: tmp, root }
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let path = format!("{}:{}", self.root.join("bin").display(), std::env::var("PATH").unwrap_or_default());
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .arg("run")
            .args(args)
            .arg("--repo")
            .arg(self.root.join("repo"))
            .env("LAB", &self.root)
            .env("PATH", path)
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("xdg"))
            .env("CLAUDE_CONFIG_DIR", self.root.join("claude"))
            .env("CDAMUX_HOME", self.root.join("home"))
            .env("CDA_HOOK", self.root.join("bin/cda-hook"))
            .env("ORCH_GRAPH_VERIFY", "0")
            .env("ORCH_MAX_ITER", "1")
            .env("ORCH_MIN_FREE_GIB", "0")
            .env("ORCH_PR_FIX_PROMPT", self.root.join("pr-fix.md"))
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.root.join(file)).unwrap_or_default()
    }
}

const MODES: [(&[&str], &str); 2] = [
    (&["--mode", "headless", "--prompt", "noop", "--agent", "claude"], "repo"),
    (&["--mode", "pr-fix", "--pr", "7", "--agent", "claude"], "repo/.orch/worktrees/pr-7-fix"),
];

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn both_modes_launch_claude_in_print_mode_under_the_text_guard() {
    for (args, cwd) in MODES {
        let lab = Lab::new(true);
        let out = lab.run(args, &[("ORCH_GUARD", "text")]);
        let got = lab.read("args");
        assert!(got.starts_with("-p --model sonnet --effort medium"), "{args:?}: {got:?} {}", stderr(&out));
        assert!(got.contains("--permission-mode dontAsk --settings "), "{args:?}: {got}");
        // A bare `claude` may still edit where it works, and only there.
        let settings = lab.read("settings.json");
        let edit = format!("Edit(/{}/**)", lab.root.join(cwd).display());
        assert!(settings.contains(&edit), "{args:?}: no {edit} in {settings}");
    }
}

#[test]
fn a_guard_that_can_never_launch_is_refused_before_a_worktree_or_a_claim() {
    let lab = Lab::new(true);
    let modes: [&[&str]; 3] = [
        &["--issue", "7", "--agent", "claude"],
        &["--mode", "pr-fix", "--pr", "7", "--agent", "claude"],
        &["--watch", "--once", "--agent", "claude"],
    ];
    for args in modes {
        // No blocker lookup: the stub `gh` has no issue body.
        let out = lab.run(args, &[("ORCH_FRONTIER", "0")]);
        assert!(!out.status.success(), "{args:?}");
        assert!(stderr(&out).contains("infra: agent did not start: orch:"), "{args:?}: {}", stderr(&out));
        assert!(!lab.root.join("repo/.orch/worktrees").exists(), "{args:?}: a worktree was made");
        assert!(!lab.root.join("home/proj/tasks.json").exists(), "{args:?}: a task was claimed");
    }
}

#[test]
fn watch_checks_the_client_its_jobs_will_run() {
    let lab = Lab::new(true);
    let refused = |agent: &str, worker: &str| {
        let env = [("ORCH_GUARD", "text"), ("ORCH_AGENT_WORKER", worker)];
        stderr(&lab.run(&["--watch", "--once", "--agent", agent], &env)).contains("agent did not start: orch: --guard=text covers Claude only")
    };
    assert!(refused("claude", "codex"), "ORCH_AGENT_WORKER wins in the job");
    assert!(!refused("codex", "claude"));
}

#[test]
fn both_modes_refuse_to_start_an_agent_without_a_boundary_or_trust() {
    let table: [(bool, &[(&str, &str)], &str); 2] = [
        (true, &[], "cannot use --guard=sandbox yet"),
        (false, &[("ORCH_GUARD", "text")], "is not a trusted Claude folder"),
    ];
    for (args, _) in MODES {
        for (trusted, env, why) in table {
            let lab = Lab::new(trusted);
            let out = lab.run(args, env);
            assert!(!out.status.success(), "{args:?}");
            assert!(stderr(&out).contains(why), "{args:?}: {}", stderr(&out));
            assert!(!Path::new(&lab.root.join("args")).exists(), "{args:?}: the agent ran");
        }
    }
}

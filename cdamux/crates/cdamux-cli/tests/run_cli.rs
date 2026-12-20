//! `cdamux run --repo R --issue N` through the binary (slice 5b of #679): a fixture repo with
//! a bare origin, a stub agent (shell script) and a `gh` stub. Loop cases (fix hop, cap,
//! merged mid-run, open-PR step) are also unit-tested in `run_issue.rs`; here the whole path
//! is walked, event log included.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CARD: &str = "---\ntitle: \"Card one\"\nstatus: ready\n---\n\n## Goal\n\nMake feature.txt.\n\n## Acceptance\n\n- [ ] feature.txt exists\n";
const ISSUE: &str = "card-1";
const BRANCH: &str = "feat/card-1-issue-card-1";

fn write_exec(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "init.defaultBranch=main"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

struct Lab {
    dir: tempfile::TempDir,
}

impl Lab {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // The stub's "PR" is a marker file: only the open-PR step (the helpers in real life) makes it.
        write_exec(
            &bin.join("gh"),
            &format!(
                "#!/usr/bin/env bash\ncase \"$*\" in\n  *\"pr list\"*)\n    if [ -n \"${{GH_STUB_STATE:-}}\" ]; then printf '[{{\"number\":9,\"state\":\"%s\"}}]' \"$GH_STUB_STATE\"\n    elif [ -e {0}/pr-opened ]; then echo '[{{\"number\":7,\"state\":\"OPEN\"}}]'\n    else echo '[]'; fi ;;\n  *) exit 0 ;;\nesac\n",
                root.display()
            ),
        );
        // Hop N writes feature.txt only from hop STUB_FIX_AT on; the open-PR prompt makes the "PR".
        // STUB_STEER=k: the first k hops write a steer for the run's task, then hang until the loop
        // stops them. STUB_SILENT=1: the first hop hangs with no output and no edit.
        write_exec(
            &bin.join("stub-agent"),
            &format!(
                "#!/usr/bin/env bash\nlab={0}\nmkdir -p \"$lab/prompts\"\nn=$(( $(ls \"$lab/prompts\" | wc -l) + 1 ))\ncat >\"$lab/prompts/$n\"\ncase \"$(cat \"$lab/prompts/$n\")\" in\n  *\"open a pull request\"*) touch \"$lab/pr-opened\"; exit 0 ;;\nesac\nif [ \"$n\" -le \"${{STUB_STEER:-0}}\" ]; then\n  id=$(grep '\"type\":\"task.create\"' \"$CDAMUX_HOME/log/events.jsonl\" | head -1 | grep -o '\"task\":\"[^\"]*\"' | head -1 | cut -d'\"' -f4)\n  \"$CDAMUX_BIN\" task steer \"$id\" \"use the other API\"\n  sleep 60\nfi\n[ -n \"${{STUB_SILENT:-}}\" ] && [ \"$n\" -eq 1 ] && sleep 60\n[ \"$n\" -ge \"${{STUB_FIX_AT:-1}}\" ] && echo ok >feature.txt\nexit 0\n",
                root.display()
            ),
        );
        std::fs::write(root.join("worker.md"), "Implement issue {{ISSUE}} ({{LANE}}) in {{WORKTREE}} on {{BRANCH}}.\n").unwrap();

        let (origin, repo) = (root.join("origin.git"), root.join("repo"));
        git(root, &["init", "-q", "--bare", origin.to_str().unwrap()]);
        std::fs::create_dir_all(repo.join("foam/board")).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("foam/board/card-1.md"), CARD).unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "init"]);
        git(&repo, &["branch", "-M", "main"]);
        git(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&repo, &["push", "-q", "origin", "main"]);
        git(&repo, &["fetch", "-q", "origin"]);
        git(&repo, &["remote", "set-head", "origin", "main"]);
        Lab { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    fn worktree(&self) -> PathBuf {
        self.root().join("repo/.orch/worktrees/card-1-issue-card-1")
    }

    fn cdamux(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let path = format!("{}:{}", self.root().join("bin").display(), std::env::var("PATH").unwrap_or_default());
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(args)
            .env("PATH", path)
            .env("HOME", self.root())
            .env("XDG_CONFIG_HOME", self.root().join("xdg"))
            .env("CDAMUX_HOME", self.home())
            .env("CDAMUX_BIN", env!("CARGO_BIN_EXE_cdamux"))
            .env("ORCH_AGENT", self.root().join("bin/stub-agent"))
            .env("ORCH_UNGUARDED", "1")
            .env("ORCH_MIN_FREE_GIB", "0")
            .env("ORCH_WORKER_PROMPT", self.root().join("worker.md"))
            .env("ORCH_VERIFY", "test -f feature.txt")
            .env_remove("CDAMUX_AGENT_ID")
            .env_remove("ORCH_RUN_ID")
            .env_remove("ORCH_AGENT_WORKER")
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }

    fn run(&self, env: &[(&str, &str)]) -> Output {
        self.cdamux(&["run", "--issue", ISSUE, "--repo", self.root().join("repo").to_str().unwrap()], env)
    }

    fn prompts(&self) -> Vec<String> {
        let dir = self.root().join("prompts");
        let mut names: Vec<_> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        names.sort();
        names.iter().map(|p| std::fs::read_to_string(p).unwrap()).collect()
    }

    fn events(&self) -> Vec<Value> {
        std::fs::read_to_string(self.home().join("log/events.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn kinds(&self) -> Vec<String> {
        self.events().iter().map(|e| e["type"].as_str().unwrap().to_string()).collect()
    }

    fn tasks_json(&self) -> String {
        let out = self.cdamux(&["proj", "tasks", "--json"], &[]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        text(&out.stdout)
    }

    fn verify_classes(&self) -> Vec<String> {
        self.events().iter().filter(|e| e["type"] == "verify.end").map(|e| e["data"]["class"].as_str().unwrap().to_string()).collect()
    }

    fn agent_exit_classes(&self) -> Vec<String> {
        self.events().iter().filter(|e| e["type"] == "agent.exit").map(|e| e["data"]["class"].as_str().unwrap().to_string()).collect()
    }

    /// The same `proj tasks` comes back from the log alone once every cache is gone; returns it.
    fn fold_equals_caches(&self) -> String {
        let before = self.tasks_json();
        let rebuilt = self.cdamux(&["proj", "rebuild"], &[]);
        assert!(rebuilt.status.success(), "{}", text(&rebuilt.stderr));
        assert!(std::fs::read_dir(self.home().join("runs")).unwrap().flatten().count() >= 1, "the run JSON cache is a projection");
        for entry in std::fs::read_dir(self.home()).unwrap().flatten() {
            if entry.file_name() != "log" {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        assert_eq!(self.tasks_json(), before);
        before
    }
}

#[test]
fn a_fix_hop_and_the_open_pr_step_end_with_a_branch_a_green_verify_and_a_pr() {
    let lab = Lab::new();
    // Hop 1 writes nothing (verify fails), hop 2 writes feature.txt, hop 3 is the open-PR step.
    let out = lab.run(&[("STUB_FIX_AT", "2")]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("done: PR #7 open"), "{}", text(&out.stdout));

    let git_ok = |args: &[&str]| Command::new("git").arg("-C").arg(lab.root().join("repo")).args(args).output().unwrap().status.success();
    assert!(git_ok(&["rev-parse", "--verify", "-q", BRANCH]), "the issue branch exists");
    assert!(lab.worktree().join("feature.txt").is_file());
    let prompts = lab.prompts();
    assert_eq!(prompts.len(), 3, "implement, fix, open-pr");
    assert!(prompts[0].starts_with("Implement issue card-1 (fast) in "), "{}", prompts[0]);
    assert!(prompts[1].contains("Previous verify output (failed)"), "the fix hop gets the retry prompt");
    assert!(prompts[2].contains("cdamux worker push") && prompts[2].contains("cdamux worker pr-create"), "{}", prompts[2]);

    // Events: the run, the hops, the verifies, the task.
    let kinds = lab.kinds();
    let count = |k: &str| kinds.iter().filter(|x| *x == k).count();
    assert_eq!((kinds.first().map(String::as_str), kinds.last().map(String::as_str)), (Some("run.start"), Some("run.end")));
    assert_eq!((count("agent.spawn"), count("verify.start"), count("verify.end")), (3, 2, 2));
    assert!(count("task.create") == 1 && count("task.update") >= 2 && count("agent.exit") == 3, "{kinds:?}");
    let verify_classes: Vec<String> = lab.events().iter().filter(|e| e["type"] == "verify.end").map(|e| e["data"]["class"].as_str().unwrap().to_string()).collect();
    assert_eq!(verify_classes, ["product", "ok"]);

    let before = lab.fold_equals_caches();
    assert!(before.contains("\"done\"") && before.contains("card-1"), "{before}");
}

#[test]
fn a_host_lab_verify_failure_is_blocked_rc_5_and_never_retried() {
    let lab = Lab::new();
    let out = lab.run(&[("ORCH_VERIFY", "echo 'Cannot connect to the Docker daemon' >&2; exit 1")]);
    assert_eq!(out.status.code(), Some(5), "{}", text(&out.stderr));
    assert_eq!(lab.prompts().len(), 1, "no fix hop, no open-PR step");
    assert_eq!(lab.verify_classes(), ["hostlab"]);
    assert_eq!(lab.agent_exit_classes(), ["ok"]);
    lab.fold_equals_caches();
}

#[test]
fn a_steer_is_consumed_once_and_the_agent_relaunches_with_a_correction() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_STEER", "1")]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let prompts = lab.prompts();
    assert_eq!(prompts.len(), 3, "steered hop, relaunch, open-pr");
    assert!(prompts[1].contains("## Correction") && prompts[1].contains("use the other API"), "{}", prompts[1]);
    assert_eq!(lab.agent_exit_classes()[0], "steered");
    let kinds = lab.kinds();
    assert_eq!(kinds.iter().filter(|k| *k == "task.steer").count(), 1);
    assert_eq!(kinds.iter().filter(|k| *k == "task.steer.ack").count(), 1, "consumed once");
    lab.fold_equals_caches();
}

#[test]
fn a_second_steer_stops_the_run_with_rc_4() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_STEER", "2")]);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("steered twice; parent decides"), "{}", text(&out.stderr));
    assert_eq!(lab.prompts().len(), 2, "no open-PR step");
    assert_eq!(lab.agent_exit_classes(), ["steered", "steered"]);
    lab.fold_equals_caches();
}

#[test]
fn a_silent_agent_is_stopped_at_the_threshold_with_rc_6() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_SILENT", "1"), ("ORCH_SILENT_GRAPH_SECS", "3")]);
    assert_eq!(out.status.code(), Some(6), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("silent implement 1/10"), "{}", text(&out.stderr));
    assert_eq!(lab.prompts().len(), 1, "the next hop is skipped");
    assert_eq!(lab.agent_exit_classes(), ["silent"]);
    assert!(lab.verify_classes().is_empty(), "a silent agent is not verified");
    lab.fold_equals_caches();
}

#[test]
fn a_crashing_agent_is_infra_rc_4() {
    let lab = Lab::new();
    let crash = lab.root().join("bin/crash-agent");
    write_exec(&crash, "#!/usr/bin/env bash\ncat >/dev/null\nexit 3\n");
    let out = lab.run(&[("ORCH_AGENT", crash.to_str().unwrap())]);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("blocked: infra: agent exited 3"), "{}", text(&out.stderr));
    assert_eq!(lab.agent_exit_classes(), ["infra"]);
}

#[test]
fn a_second_failed_verify_stops_with_rc_4_and_no_pr_step() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_FIX_AT", "99"), ("ORCH_MAX_ITER", "5")]);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("blocked: quality: verify failed; parent decides the next tier"), "{}", text(&out.stderr));
    assert_eq!(lab.prompts().len(), 2, "one same-tier retry, then stop; no open-PR step");
    assert!(lab.kinds().last().is_some_and(|k| k == "run.end"));
}

#[test]
fn a_stale_merged_pr_of_the_branch_does_not_end_a_rerun() {
    let lab = Lab::new();
    // The stub's MERGED PR is not at the worktree head: an earlier run's PR.
    let out = lab.run(&[("GH_STUB_STATE", "MERGED")]);
    let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert_eq!(out.status.code(), Some(1), "{all}");
    assert!(all.contains("no PR for branch") && !all.contains("merged by maintainer"), "{all}");
    assert!(!lab.prompts().is_empty(), "the agent ran: the stale PR did not end the run");
}

#[test]
fn dry_run_prints_the_resolved_plan_and_spawns_nothing() {
    let lab = Lab::new();
    let out = lab.cdamux(&["run", "--issue", ISSUE, "--repo", lab.root().join("repo").to_str().unwrap(), "--dry-run"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let so = text(&out.stdout);
    for want in [
        "branch: feat/card-1-issue-card-1",
        "client: stub-agent (override)",
        "tier: medium",
        "max_iter: 10",
        "verify: ",
        "spec_ref: .orch/brief.md",
        "lane: fast",
    ] {
        assert!(so.contains(want), "{want:?} missing from:\n{so}");
    }
    assert!(!lab.worktree().exists() && lab.prompts().is_empty() && lab.kinds().is_empty(), "a dry run writes nothing");
}

//! `cdamux pr watch` end to end (PLAN-681 slice 5, #754): the cases of `test_verify_ci.sh`
//! (CI green / red / none / timeout, grace, mergeable) and the CI cases of
//! `test_pr_merged_midrun.sh` (merged by the maintainer during the watch) against a `gh`
//! stub, plus the `pr` events and their idempotency keys. No test runs an agent, so none
//! needs the `MIDRUN_TEST_TIMEOUT` watchdog; every wait is bounded by a few hundred ms.
//!
//! The stub's behaviour lives in files of its dir: `checks` (the `gh pr checks` JSON),
//! `checks-err` (count of "no checks reported" answers first), `unknown` (count of UNKNOWN
//! mergeable answers first), `mergeable` (answer, default MERGEABLE), `merged-after` (the
//! PR reads MERGED from that call on), `state` (fixed PR state).

use cdamux_core::hermetic::Command;
use serde_json::Value;
use std::path::PathBuf;

const PASS: &str = r#"[{"name":"ci","state":"SUCCESS","bucket":"pass"}]"#;
const FAIL: &str = r#"[{"name":"ci","state":"FAILURE","bucket":"fail"}]"#;
const WAIT: &str = r#"[{"name":"ci","state":"PENDING","bucket":"pending"}]"#;

const GH_STUB: &str = r#"#!/usr/bin/env bash
d="$(dirname "$0")"
echo "$*" >>"$d/gh.log"
count() { n="$(cat "$d/$1" 2>/dev/null || echo 0)"; if [ "$n" -gt 0 ]; then echo $((n - 1)) >"$d/$1"; return 0; fi; return 1; }
case "$*" in
  *"pr checks"*)
    if count checks-err; then echo "no checks reported on the 'feat/x' branch" >&2; exit 1; fi
    cat "$d/checks" ;;
  *"state,headRefOid"*)
    n="$(cat "$d/views" 2>/dev/null || echo 0)"; echo $((n + 1)) >"$d/views"
    st="$(cat "$d/state" 2>/dev/null || echo OPEN)"
    if [ -e "$d/merged-after" ] && [ "$n" -ge "$(cat "$d/merged-after")" ]; then st=MERGED; fi
    printf '{"state":"%s","headRefOid":"abc123"}\n' "$st" ;;
  *"mergeable,state"*)
    if count unknown; then m=UNKNOWN; else m="$(cat "$d/mergeable" 2>/dev/null || echo MERGEABLE)"; fi
    printf '{"mergeable":"%s","state":"OPEN"}\n' "$m" ;;
  *) exit 0 ;;
esac
"#;

struct Lab {
    tmp: tempfile::TempDir,
}

struct Ran {
    rc: i32,
    stdout: String,
    stderr: String,
}

impl Lab {
    fn new(checks: &str) -> Self {
        let lab = Lab { tmp: tempfile::tempdir().unwrap() };
        for d in [lab.stub(), lab.home(), lab.repo()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let gh = lab.stub().join("gh");
        std::fs::write(&gh, GH_STUB).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        lab.set("checks", checks);
        lab
    }

    fn stub(&self) -> PathBuf {
        self.tmp.path().join("stub")
    }
    fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }
    fn repo(&self) -> PathBuf {
        self.tmp.path().join("repo")
    }

    fn set(&self, name: &str, v: &str) {
        std::fs::write(self.stub().join(name), format!("{v}\n")).unwrap();
    }

    fn watch(&self, env: &[(&str, &str)]) -> Ran {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cdamux"));
        c.args(["pr", "watch", "--repo"]).arg(self.repo()).arg("7");
        let path = format!("{}:{}", self.stub().display(), std::env::var("PATH").unwrap_or_default());
        c.env("PATH", path)
            .env("CDAMUX_HOME", self.home().join("cdamux"))
            .env("HOME", self.home())
            // Fast clocks; the grace is 0 unless a case sets it.
            .env("ORCH_CI_POLL", "0.05")
            .env("ORCH_CI_TIMEOUT", "5")
            .env("ORCH_CI_NO_CHECKS_GRACE", "0")
            .env("ORCH_MERGEABLE_WAIT", "0")
            .env("ORCH_MERGEABLE_POLL", "0.05");
        for k in ["ORCH_RUN_ID", "ORCH_ALLOW_NO_CHECKS", "_ORCH_CI_NO_CHECKS_GRACE", "GH_REPO"] {
            c.env_remove(k);
        }
        let out = c.envs(env.iter().copied()).output().unwrap();
        Ran {
            rc: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).trim().to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    fn pr_events(&self) -> Vec<Value> {
        std::fs::read_to_string(self.home().join("cdamux/log/events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["type"] == "pr")
            .collect()
    }

    /// `action:state-or-mergeable` of every `pr` event, in order.
    fn trail(&self) -> Vec<String> {
        self.pr_events()
            .iter()
            .map(|e| {
                let d = &e["data"];
                let v = d["state"].as_str().or(d["mergeable"].as_str()).unwrap_or("");
                format!("{}:{v}", d["action"].as_str().unwrap_or(""))
            })
            .collect()
    }
}

#[test]
fn green_ci_then_mergeable_is_done() {
    let lab = Lab::new(PASS);
    let r = lab.watch(&[]);
    assert_eq!((r.rc, r.stdout.as_str()), (0, "green"), "{}", r.stderr);
    assert!(r.stderr.contains("mergeable=MERGEABLE"), "{}", r.stderr);
    assert_eq!(lab.trail(), ["checks:green", "mergeable:MERGEABLE"]);
}

#[test]
fn red_ci_returns_at_once_not_at_the_bound() {
    let lab = Lab::new(FAIL);
    let t = std::time::Instant::now();
    let r = lab.watch(&[("ORCH_CI_TIMEOUT", "600")]);
    assert_eq!((r.rc, r.stdout.as_str()), (1, "red"));
    assert!(t.elapsed().as_secs() < 30);
    assert_eq!(lab.trail(), ["checks:red"]);
}

#[test]
fn no_checks_is_none_without_the_marker_and_green_with_it() {
    let lab = Lab::new("[]");
    let r = lab.watch(&[]);
    assert_eq!((r.rc, r.stdout.as_str()), (1, "none"));
    assert!(r.stderr.contains("has no checks"), "{}", r.stderr);

    // Real gh on a PR without checks: empty stdout, exit 1, message on stderr.
    let lab = Lab::new("");
    lab.set("checks-err", "1000");
    let r = lab.watch(&[("ORCH_CI_TIMEOUT", "600")]);
    assert_eq!((r.rc, r.stdout.as_str()), (1, "none"), "grace spent: {}", r.stderr);

    // The marker comes from the checkout's AGENTS.md, or from the env.
    let lab = Lab::new("[]");
    std::fs::write(lab.repo().join("AGENTS.md"), "# x\n\norch: allow-no-checks\n").unwrap();
    let r = lab.watch(&[]);
    assert_eq!((r.rc, r.stdout.as_str()), (0, "green"), "{}", r.stderr);
    let lab = Lab::new("[]");
    let r = lab.watch(&[("ORCH_ALLOW_NO_CHECKS", "1")]);
    assert_eq!((r.rc, r.stdout.as_str()), (0, "green"), "{}", r.stderr);
}

#[test]
fn no_checks_reported_inside_the_grace_waits_for_late_checks() {
    let lab = Lab::new(PASS);
    lab.set("checks-err", "2");
    let r = lab.watch(&[("ORCH_CI_NO_CHECKS_GRACE", "30")]);
    assert_eq!((r.rc, r.stdout.as_str()), (0, "green"), "{}", r.stderr);
    assert_eq!(lab.trail(), ["checks:pending", "checks:green", "mergeable:MERGEABLE"]);
}

#[test]
fn pending_ci_at_the_bound_is_timeout_not_red() {
    let lab = Lab::new(WAIT);
    let r = lab.watch(&[("ORCH_CI_TIMEOUT", "0.3")]);
    assert_eq!((r.rc, r.stdout.as_str()), (1, "timeout"));
    assert_eq!(lab.trail(), ["checks:pending", "checks:timeout"]);
    // `--timeout` overrides the env: one look.
    let t = std::time::Instant::now();
    let mut c = Command::new(env!("CARGO_BIN_EXE_cdamux"));
    let path = format!("{}:{}", lab.stub().display(), std::env::var("PATH").unwrap_or_default());
    let out = c
        .args(["pr", "watch", "--timeout", "0", "--repo"])
        .arg(lab.repo())
        .arg("7")
        .env("PATH", path)
        .env("CDAMUX_HOME", lab.home().join("cdamux"))
        .env("ORCH_CI_TIMEOUT", "600")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "timeout");
    assert!(t.elapsed().as_secs() < 30);
}

#[test]
fn merged_by_the_maintainer_during_the_watch_is_done() {
    let lab = Lab::new(WAIT);
    lab.set("merged-after", "2");
    let r = lab.watch(&[("ORCH_CI_TIMEOUT", "30")]);
    assert_eq!((r.rc, r.stdout.as_str()), (0, "merged"), "{}", r.stderr);
    assert_eq!(lab.trail(), ["checks:pending", "state:MERGED"]);

    // Merged before the first look: no checks lookup, no wait.
    let lab = Lab::new(WAIT);
    lab.set("state", "MERGED");
    let r = lab.watch(&[]);
    assert_eq!((r.rc, r.stdout.as_str()), (0, "merged"));
    assert!(!std::fs::read_to_string(lab.stub().join("gh.log")).unwrap().contains("pr checks"));

    // A closed PR ends the watch too, not as done.
    let lab = Lab::new(WAIT);
    lab.set("state", "CLOSED");
    let r = lab.watch(&[]);
    assert_eq!((r.rc, r.stdout.as_str()), (1, "closed"));
}

#[test]
fn mergeable_unknown_is_re_asked_then_refused() {
    let lab = Lab::new(PASS);
    lab.set("unknown", "2");
    let r = lab.watch(&[("ORCH_MERGEABLE_WAIT", "30")]);
    assert_eq!((r.rc, r.stdout.as_str()), (0, "green"), "{}", r.stderr);
    assert_eq!(lab.trail(), ["checks:green", "mergeable:MERGEABLE"], "UNKNOWN is not a transition");

    let lab = Lab::new(PASS);
    lab.set("unknown", "1000");
    let r = lab.watch(&[]);
    assert_eq!(r.rc, 1, "UNKNOWN past the wait is refused");
    assert!(r.stderr.contains("mergeable=UNKNOWN"), "{}", r.stderr);

    let lab = Lab::new(PASS);
    lab.set("mergeable", "CONFLICTING");
    let r = lab.watch(&[]);
    assert_eq!((r.rc, r.stdout.as_str()), (1, "green"));
    assert_eq!(lab.trail(), ["checks:green", "mergeable:CONFLICTING"]);
}

#[test]
fn every_transition_is_a_pr_event_with_an_idempotency_key() {
    let lab = Lab::new(PASS);
    lab.watch(&[]);
    lab.watch(&[]);
    let events = lab.pr_events();
    assert_eq!(events.len(), 2, "a second watch of the same head appends nothing: {events:?}");
    for e in &events {
        let idem = e["idem"].as_str().unwrap_or_default();
        assert!(idem.starts_with("pr.") && idem.contains("#7:abc123:"), "{idem}");
        assert_eq!(e["data"]["number"], 7);
        assert_eq!(e["data"]["head"], "abc123");
    }
    // Fail-open: an unwritable event log never stops the watch.
    let lab = Lab::new(PASS);
    std::fs::write(lab.home().join("cdamux"), "not a dir").unwrap();
    let r = lab.watch(&[]);
    assert_eq!((r.rc, r.stdout.as_str()), (0, "green"), "{}", r.stderr);
}

#[test]
fn usage_without_a_pr_is_exit_2() {
    let out = Command::new(env!("CARGO_BIN_EXE_cdamux")).args(["pr", "watch"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

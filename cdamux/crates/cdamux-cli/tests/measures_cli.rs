//! Binary test of `cdamux measures` with a fake `gh` and a real git history: merged PRs,
//! the delay of cards (git and Fluffmind) and issues, recorded facts, `unknown` when nothing
//! was measured, no write.

use cdamux_core::hermetic::{write_exe, Command};
use serde_json::{json, Value};
use std::path::Path;

fn git(repo: &Path, date: &str, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn commit(repo: &Path, date: &str, card: &str, front: &str) {
    std::fs::write(repo.join(format!("foam/board/{card}.md")), format!("---\n{front}\n---\n")).unwrap();
    git(repo, date, &["add", "."]);
    git(repo, date, &["commit", "--allow-empty", "-qm", front]);
}

struct Lab {
    tmp: tempfile::TempDir,
}

impl Lab {
    fn new() -> Self {
        let lab = Self { tmp: tempfile::tempdir().unwrap() };
        std::fs::create_dir_all(lab.repo().join("foam/board")).unwrap();
        std::fs::create_dir_all(lab.tmp.path().join("bin")).unwrap();
        git(&lab.repo(), "2026-01-05T00:00:00Z", &["init", "-q"]);
        lab
    }

    fn repo(&self) -> std::path::PathBuf {
        self.tmp.path().join("repo")
    }

    fn home(&self) -> std::path::PathBuf {
        self.tmp.path().join("home")
    }

    /// A `gh` that lists `prs` and knows the label events of issue 7 only.
    fn gh(&self, prs: &Value) {
        let script = format!(
            "#!/bin/sh\ncase \"$1 $2\" in\n'pr list') cat <<'EOF'\n{prs}\nEOF\n;;\n\
             'api repos/o/r/issues/7/events') echo '2026-01-06T00:00:00Z triage:ready-for-agent' ;;\n\
             'api repos/o/r/issues/8/events') echo '2026-01-06T00:00:00Z type:feat' ;;\n*) exit 1 ;;\nesac\n"
        );
        write_exe(&self.tmp.path().join("bin/gh"), &script);
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        let path = std::env::var("PATH").unwrap_or_default();
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(args)
            .current_dir(self.repo())
            .env("CDAMUX_HOME", self.home())
            .env("PATH", format!("{}:{path}", self.tmp.path().join("bin").display()))
            .output()
            .expect("spawn cdamux")
    }

    fn week(&self) -> Value {
        let out = self.run(&["measures", "--since", "2026-01-07", "--json"]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["since"], "2026-01-05");
        report["rows"][0].clone()
    }
}

fn pr(number: u64, merged: &str, files: &[&str]) -> Value {
    let files: Vec<Value> = files.iter().map(|f| json!({ "path": f })).collect();
    let changed = files.len();
    json!({"number": number, "url": format!("https://github.com/o/r/pull/{number}"), "mergedAt": merged,
           "additions": 8, "deletions": 2, "changedFiles": changed, "files": files, "body": "",
           "closingIssuesReferences": []})
}

fn closing(mut pr: Value, issue: u64) -> Value {
    pr["closingIssuesReferences"] = json!([{"number": issue, "url": format!("https://github.com/o/r/issues/{issue}")}]);
    pr
}

#[test]
fn measures_read_gh_git_and_the_log_and_write_nothing() {
    let lab = Lab::new();
    commit(&lab.repo(), "2026-01-05T00:00:00Z", "card", "status: ready");
    commit(&lab.repo(), "2026-01-07T00:00:00Z", "card", "status: in-review");
    let card = ["foam/board/card.md", "src/a.rs"];
    lab.gh(&json!([pr(4, "2026-01-07T00:00:00Z", &card)]));
    let week = lab.week();
    assert_eq!(week["merged_prs"], 1);
    assert_eq!(week["ready_to_merged_s"]["median"], 2 * 86_400);
    assert_eq!(week["diff_lines"]["median"], 10);
    for unmeasured in ["interventions_per_pr", "cost_per_pr", "review_rounds_per_pr", "findings_accepted", "findings_rejected"] {
        assert!(week[unmeasured].is_null(), "{unmeasured}: {week}");
    }
    assert!(!lab.home().exists(), "read-only");

    // gh cannot answer: the count is unknown, not zero.
    write_exe(&lab.tmp.path().join("bin/gh"), "#!/bin/sh\necho 'not logged in' >&2\nexit 1\n");
    let text = String::from_utf8(lab.run(&["measures", "--since", "2026-01-05"]).stdout).unwrap();
    assert!(text.contains("| 2026-01-05 | unknown |"), "{text}");
    assert!(text.contains("Merged PRs unknown:") && text.contains("not logged in"), "{text}");

    assert_eq!(lab.run(&["measures", "--since", "last week"]).status.code(), Some(2));
}

#[test]
fn spend_of_a_global_orchestrator_is_shown_as_unattributed() {
    let lab = Lab::new();
    // As `cdamux orch new --global` records it: its run names a plain directory.
    let global = lab.home().join("global");
    for dir in ["global", "agents", "runs"] {
        std::fs::create_dir_all(lab.home().join(dir)).unwrap();
    }
    let write = |file: &str, v: Value| std::fs::write(lab.home().join(file), v.to_string()).unwrap();
    write("runs/r-g.json", json!({"id": "r-g", "parent": "a-g", "repo": global}));
    write("agents/a-g.json", json!({"id": "a-g", "role": "orchestrator", "run": "r-g"}));
    write("agents/a-w.json", json!({"id": "a-w", "role": "worker", "repo": lab.repo()}));
    for (agent, amount) in [("a-w", 2), ("a-g", 9)] {
        let data = json!({"unit": "usd", "amount": amount, "source": "result"}).to_string();
        assert!(lab.run(&["log", "append", "--type", "usage", "--agent", agent, "--data", &data]).status.success());
    }
    let today = cdamux_core::proj::utc_day(cdamux_core::log::now_millis());
    lab.gh(&json!([pr(1, &format!("{today}T00:00:00Z"), &["src/a.rs"])]));
    let out = lab.run(&["measures", "--since", &today, "--json"]);
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let week = &report["rows"][0];
    assert_eq!(week["cost_per_pr"], json!({"usd": 2.0}), "{report}");
    assert_eq!(week["cost_lower_bound"], true);
    assert_eq!(report["unattributed"]["cost"], json!({"usd": 9.0}));
    let text = String::from_utf8(lab.run(&["measures", "--since", &today]).stdout).unwrap();
    assert!(text.contains("Not counted above, no repo known: 0 intervention(s), cost 9.00 usd."), "{text}");
}

#[test]
fn a_ticket_counts_once_and_an_unknown_date_is_shown_not_dropped() {
    let lab = Lab::new();
    commit(&lab.repo(), "2026-01-05T00:00:00Z", "card", "status: ready");
    let card = ["foam/board/card.md", "src/a.rs"];
    lab.gh(&json!([
        pr(1, "2026-01-07T00:00:00Z", &card),
        // The same card again: already delivered.
        pr(2, "2026-01-08T00:00:00Z", &card),
        // Only foam: no delay is expected of it.
        pr(3, "2026-01-08T00:00:00Z", &["foam/board/card.md"]),
        // An issue with no card: its ready label dates it.
        closing(pr(4, "2026-01-09T00:00:00Z", &["src/b.rs"]), 7),
        // No ready label, and no ticket at all.
        closing(pr(5, "2026-01-09T00:00:00Z", &["src/c.rs"]), 8),
        pr(6, "2026-01-09T00:00:00Z", &["src/d.rs"]),
    ]));
    let week = lab.week();
    assert_eq!(week["merged_prs"], 6);
    assert_eq!(week["ready_to_merged_s"], json!({"median": 2 * 86_400, "p90": 3 * 86_400, "n": 2}));
    assert_eq!(week["ready_to_merged_unknown"], 3);
    let text = String::from_utf8(lab.run(&["measures", "--since", "2026-01-05"]).stdout).unwrap();
    assert!(text.contains("2.0d (n=2/5)"), "{text}");
}

#[test]
fn a_card_moved_through_fluffmind_is_dated_by_its_move_not_its_commit() {
    let lab = Lab::new();
    std::fs::write(lab.repo().join(".fluffmind.toml"), "vault = \"v\"\nfolder = \"foam\"\n").unwrap();
    // Moved on the 5th, committed on the 8th, after the card already went on to in-review.
    commit(&lab.repo(), "2026-01-08T00:00:00Z", "slow", "status: ready\nupdated: 2026-01-05");
    commit(&lab.repo(), "2026-01-08T12:00:00Z", "slow", "status: in-review\nupdated: 2026-01-07");
    // Moved by hand, `updated` untouched: the commit time is all there is.
    commit(&lab.repo(), "2026-01-05T00:00:00Z", "stale", "status: backlog\nupdated: 2026-01-01");
    commit(&lab.repo(), "2026-01-06T00:00:00Z", "stale", "status: ready\nupdated: 2026-01-01");
    let body = |number, text: &str| {
        let mut pr = pr(number, "2026-01-07T00:00:00Z", &["src/a.rs"]);
        pr["body"] = json!(text);
        pr
    };
    lab.gh(&json!([
        // A mention is no delivery: PR 2 still gets the card.
        body(1, "Follow-up: foam/board/slow"),
        body(2, "- Card: foam/board/slow."),
        body(3, "Card: foam/board/never-committed"),
        body(4, "**Card**: foam/board/stale"),
    ]));
    let week = lab.week();
    // From the end of the 5th, the day of the move, to the merge at the start of the 7th.
    assert_eq!(week["ready_to_merged_s"], json!({"median": 86_400, "p90": 86_401, "n": 2}), "{week}");
    assert_eq!(week["ready_to_merged_unknown"], 2);
    let text = String::from_utf8(lab.run(&["measures", "--since", "2026-01-05"]).stdout).unwrap();
    assert!(text.contains("| >=1.0d (n=2/4) | >=1.0d |"), "late dates are lower bounds: {text}");
}

#[test]
fn an_incomplete_view_of_a_pr_is_unknown_not_a_shorter_delay() {
    let lab = Lab::new();
    commit(&lab.repo(), "2026-01-05T00:00:00Z", "card", "status: ready\ngithub_issue: 7");
    let mut cut = pr(1, "2026-01-07T00:00:00Z", &["foam/x.md"]);
    cut["changedFiles"] = json!(101);
    // Issue 7 of another repo is not the card's, and has no label to read.
    let mut elsewhere = pr(2, "2026-01-07T00:00:00Z", &["src/a.rs"]);
    elsewhere["closingIssuesReferences"] = json!([{"number": 7, "url": "https://github.com/o/other/issues/7"}]);
    // Two issues, one without a date: it may be the longer wait.
    let mut both = closing(pr(3, "2026-01-07T00:00:00Z", &["src/b.rs"]), 8);
    both["closingIssuesReferences"].as_array_mut().unwrap().push(json!({"number": 9, "url": "https://github.com/o/r/issues/9"}));
    lab.gh(&json!([cut, elsewhere, both]));
    let week = lab.week();
    assert!(week["ready_to_merged_s"].is_null(), "{week}");
    assert_eq!(week["ready_to_merged_unknown"], 3);
    // The card is still there for its own issue.
    lab.gh(&json!([closing(pr(4, "2026-01-07T00:00:00Z", &["src/c.rs"]), 7)]));
    assert_eq!(lab.week()["ready_to_merged_s"]["median"], 2 * 86_400);
}

//! Allow / deny tables of the worker guards (ADR-019), run against the built binary.
//!
//! `fixtures/guard_cases.jsonl` was recorded from the node push guard this crate replaced:
//! every command the former bash suite fed it, with the verdict it gave (`rc`). `{R}`, `{W}` and
//! `{O}` are the fixture directories built by [`Fixtures::new`]. Changed on purpose since:
//! `gh issue create` needs `--issue-create` (amendment 2026-12-11, `writer_flow.rs`).

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Output, Stdio};
use tempfile::{tempdir, TempDir};

#[path = "../../cdamux-core/src/hermetic.rs"]
mod hermetic;
use hermetic::Command;

const BIN: &str = env!("CARGO_BIN_EXE_cda-hook");
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

/// `cda-hook <args>` with `stdin`, and git config limited to the repo's own.
fn hook(args: &[&str], stdin: &str, env: &[(&str, &str)]) -> Output {
    let mut child = Command::new(BIN)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn repo(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
    git(dir, &["switch", "-q", "-c", "feat/a"]);
}

fn touch(root: &Path, files: &[&str]) {
    for f in files {
        let p = root.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "").unwrap();
    }
}

struct Fixtures {
    /// A repo on `feat/a` with body files, links out of it and foreign repos inside it.
    r: TempDir,
    /// A worktree with scripts.
    w: TempDir,
    /// Outside any worktree.
    o: TempDir,
    _other: TempDir,
}

impl Fixtures {
    fn new() -> Self {
        let (r, w, o, other) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
        let root = r.path();
        repo(root);
        touch(root, &["b.md", "c.md", "target/pr-body.md", "pr-body.md", "305", "https:/github.com/o/r/pull/9", "secret"]);
        fs::create_dir_all(root.join("artifacts")).unwrap();
        fs::create_dir_all(root.join("secret#")).unwrap();
        symlink("/tmp", root.join("link")).unwrap();
        symlink("/etc/hosts", root.join("target/out.md")).unwrap();
        git(other.path(), &["init", "-q"]);
        git(root, &["init", "-q", "--bare", "evil"]);
        git(root, &["init", "-q", "nested"]);
        fs::create_dir_all(root.join("sub2")).unwrap();
        fs::write(root.join("sub2/.git"), format!("gitdir: {}/.git\n", other.path().display())).unwrap();
        touch(o.path(), &["x.sh"]);
        touch(
            w.path(),
            &[
                "scripts/verify.sh",
                "cdamux/hooks/test.sh",
                "lab/e2e.sh",
                "a.sh",
                "scripts/ci-local.sh",
                "scripts/android-build.sh",
                "gradlew",
                "crates/neomind/tests/fixtures/console-harness.js",
            ],
        );
        fs::create_dir_all(w.path().join("sub")).unwrap();
        symlink(o.path().join("x.sh"), w.path().join("scripts/out.sh")).unwrap();
        Fixtures { r, w, o, _other: other }
    }

    fn fill(&self, s: &str) -> String {
        [("{R}", &self.r), ("{W}", &self.w), ("{O}", &self.o)]
            .iter()
            .fold(s.to_string(), |s, (k, d)| s.replace(k, &d.path().to_string_lossy()))
    }
}

/// Exit code of the push guard of own branch `own` on `cmd` run from `cwd`.
fn push_guard(own: &str, wt: &str, kit: &str, cwd: &str, cmd: &str) -> (i32, String) {
    let payload = json!({ "tool_name": "Bash", "tool_input": { "command": cmd }, "cwd": cwd });
    let out = hook(&["push-guard", own, "main", wt, kit], &payload.to_string(), &[]);
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn recorded_cases_get_the_same_verdict() {
    let f = Fixtures::new();
    let table = include_str!("fixtures/guard_cases.jsonl");
    let mut wrong = Vec::new();
    for line in table.lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let get = |k: &str| f.fill(case[k].as_str().unwrap());
        let (rc, why) = push_guard(&get("own"), &get("wt"), &get("kit"), &get("cwd"), &get("cmd"));
        if i64::from(rc) != case["rc"].as_i64().unwrap() {
            wrong.push(format!("{line}\n  got {rc} {why}"));
        }
    }
    assert!(table.lines().count() > 700, "the table is whole");
    assert!(wrong.is_empty(), "{} verdicts differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// ADR-019 rtk amendment: with every command allowed, the `rtk` form of a recorded plain
/// tool line gets the verdict of the line itself, except that an rtk push is always refused.
#[test]
fn rtk_forms_get_the_same_verdict() {
    let f = Fixtures::new();
    let d = tempdir().unwrap();
    let settings = d.path().join("settings.json");
    fs::write(&settings, r#"{"permissions":{"allow":["Bash(*)"]}}"#).unwrap();
    let settings = format!("--settings={}", settings.display());
    let cdamux = format!("--cdamux-home={}", d.path().display());
    let env = [("HOME", d.path().to_str().unwrap()), ("XDG_CONFIG_HOME", d.path().to_str().unwrap())];
    let (mut seen, mut wrong) = (0, Vec::new());
    for line in include_str!("fixtures/guard_cases.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let get = |k: &str| f.fill(case[k].as_str().unwrap());
        let cmd = get("cmd");
        let tool = ["git ", "gh ", "cargo ", "npm ", "pnpm ", "rg ", "find "].iter().any(|t| cmd.starts_with(t));
        if !tool || cmd.contains(['$', '`', ';', '&', '|', '<', '>', '(', ')', '{', '}', '#', '\n', '\\', '*']) {
            continue;
        }
        let (own, wt, kit, cwd) = (get("own"), get("wt"), get("kit"), get("cwd"));
        let rc = |command: &str| {
            let input = json!({"tool_name": "Bash", "cwd": cwd, "tool_input": {"command": command}});
            hook(&["push-guard", &own, "main", &wt, &kit, &cdamux, &settings], &input.to_string(), &env).status.code()
        };
        let lower = cmd.replace(['\'', '"'], "").to_ascii_lowercase();
        let push = ["push", "send-pack", "receive-pack"].iter().any(|n| lower.contains(n));
        let expected = if push { Some(2) } else { rc(&cmd) };
        seen += 1;
        if rc(&format!("rtk {cmd}")) != expected {
            wrong.push(format!("{cmd}: expected {expected:?}"));
        }
    }
    assert!(seen > 100, "only {seen} cases have an rtk form");
    assert!(wrong.is_empty(), "{} verdicts differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Git state that could still redirect the explicit push, or that the guard cannot read,
/// refuses it (fail closed). Every accepted form is probed under each key.
#[test]
fn push_redirecting_git_state_is_refused() {
    let dir = tempdir().unwrap();
    let r = dir.path();
    repo(r);
    let cwd = r.to_string_lossy().into_owned();
    let lease = format!("git push --force-with-lease=refs/heads/feat/a:{SHA} origin HEAD:refs/heads/feat/a");
    let forms = [
        "git push origin HEAD:refs/heads/feat/a",
        "git push -u origin HEAD:refs/heads/feat/a",
        "git push --force-with-lease origin HEAD:refs/heads/feat/a",
        lease.as_str(),
    ];
    let rc = |c: &str| push_guard("feat/a", "", "", &cwd, c).0;
    for c in forms {
        assert_eq!(rc(c), 0, "{c}");
    }
    for (key, value) in [
        ("push.followTags", "true"),
        ("push.recurseSubmodules", "on-demand"),
        ("submodule.recurse", "true"),
        ("url.git@x:.pushInsteadOf", "https://x/"),
        ("url.git@x:.insteadOf", "https://x/"),
        ("remote.origin.pushurl", "/elsewhere"),
        ("push.default", "nothing"),
        ("push.default", "matching"),
        ("remote.origin.push", "refs/heads/feat/a:refs/heads/main"),
        ("remote.origin.mirror", "true"),
        ("remote.pushDefault", "other"),
        ("branch.feat/a.pushRemote", "other"),
        ("core.sshCommand", "/x/ssh"),
        ("credential.helper", "!/x/helper"),
        ("credential.https://x.helper", "store"),
        ("remote.origin.vcs", "x"),
        ("remote.origin.receivepack", "/x/rp"),
        ("protocol.ext.allow", "always"),
    ] {
        git(r, &["config", key, value]);
        for c in forms {
            assert_eq!(rc(c), 2, "{c} with {key}={value}");
        }
        git(r, &["config", "--unset", key]);
    }
    git(r, &["config", "push.default", "simple"]);
    git(r, &["config", "credential.helper", "osxkeychain"]);
    assert_eq!(rc(forms[2]), 0, "push.default=simple and a stock credential helper are modeled");

    // More than 1 MB of config output: read in full, the refmap is found.
    let config = r.join(".git/config");
    let clean = fs::read_to_string(&config).unwrap();
    let big = "[push]\n\tdefault = simple\n".repeat(60_000);
    fs::write(&config, format!("{clean}{big}[remote \"origin\"]\n\tpush = refs/heads/feat/a:refs/heads/main\n")).unwrap();
    assert_eq!(rc(forms[0]), 2, "a refmap after >1 MB of config");
    fs::write(&config, format!("{clean}[broken\n")).unwrap();
    assert_eq!(rc(forms[0]), 2, "unreadable git config");
    fs::write(&config, clean).unwrap();
    assert_eq!(rc(forms[0]), 0, "clean config");

    // A symbolic refs/heads/<own> would land the push on its target.
    git(r, &["switch", "-q", "main"]);
    git(r, &["branch", "-q", "-D", "feat/a"]);
    git(r, &["symbolic-ref", "refs/heads/feat/a", "refs/heads/main"]);
    assert_eq!(rc(forms[0]), 2, "symbolic refs/heads/<own>");
}

/// The own branch must be a plain branch name: a refs/, heads/, tags/ or remotes/ prefix
/// would land elsewhere (HEAD:heads/main reached main).
#[test]
fn prefixed_or_missing_own_branch_never_pushes() {
    let dir = tempdir().unwrap();
    repo(dir.path());
    let cwd = dir.path().to_string_lossy().into_owned();
    for own in ["heads/main", "refs/heads/x", "tags/v1", "remotes/origin/x", "+x", "-x", "", "main"] {
        let cmd = format!("git push origin HEAD:refs/heads/{own}");
        assert_eq!(push_guard(own, "", "", &cwd, &cmd).0, 2, "own branch {own:?}");
    }
}

#[test]
fn refusals_name_the_way_out_and_bad_payloads_never_pass() {
    let f = Fixtures::new();
    let r = f.fill("{R}");
    let (rc, why) = push_guard("feat/a", &r, "", &r, "gh pr edit 305 --body-file target/pr-body.md");
    assert_eq!(rc, 2);
    assert!(why.starts_with("worker push guard: ") && why.contains("gh pr edit --body-file <file> with no number"), "{why}");
    assert!(why.contains("(ADR-019)"), "{why}");

    let guard = ["push-guard", "feat/a", "main", r.as_str(), ""];
    let code = |stdin: &str| hook(&guard, stdin, &[]).status.code();
    assert_eq!(code(""), Some(0), "no payload: nothing to judge");
    assert_eq!(code(r#"{"tool_name":"Read","tool_input":{"command":"sudo ls"}}"#), Some(0), "not Bash");
    assert_eq!(code("not json"), Some(2));
    // A lone surrogate (JSON.stringify emits it) must not make the command unjudged.
    assert_eq!(code(r#"{"tool_name":"Bash","tool_input":{"command":"sudo ls \ud800"}}"#), Some(2));
    assert_eq!(hook(&["no-such-guard"], "", &[]).status.code(), Some(2), "unknown subcommand blocks");
    assert_eq!(hook(&[], "", &[]).status.code(), Some(2));
}

/// ADR-019 amendment 2026-12-10: `push.autoSetupRemote` and what `gh auth setup-git`
/// writes do not block the explicit push; any other value does.
#[test]
fn writer_flow_git_config_is_modeled() {
    let dir = tempdir().unwrap();
    let r = dir.path();
    repo(r);
    let cwd = r.to_string_lossy().into_owned();
    let rc = || push_guard("feat/a", "", "", &cwd, "git push -u origin HEAD:refs/heads/feat/a").0;
    let with = |key: &str, value: &str| {
        git(r, &["config", key, value]);
        let code = rc();
        git(r, &["config", "--unset-all", key]);
        code
    };
    for v in ["true", "false", "yes", "no", "on", "off", "1", "0", "TRUE"] {
        assert_eq!(with("push.autoSetupRemote", v), 0, "push.autoSetupRemote={v}");
    }
    assert_eq!(with("push.autoSetupRemote", "maybe"), 2);
    let config = r.join(".git/config");
    let clean = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("{clean}[push]\n\tautoSetupRemote\n")).unwrap();
    assert_eq!(rc(), 0, "valueless push.autoSetupRemote");
    fs::write(&config, clean).unwrap();

    const HELPER: &str = "credential.https://github.com.helper";
    for ok in [
        "",
        "!/usr/bin/gh auth git-credential",
        "!/gh auth git-credential",
        "!/nix/store/abc123-gh-2.104.0/bin/.gh-wrapped auth git-credential",
    ] {
        assert_eq!(with(HELPER, ok), 0, "{ok:?}");
    }
    for bad in [
        "store",
        "!cmd",
        "!gh auth git-credential",
        "!/usr/bin/xgh auth git-credential",
        "!/usr/bin/gh auth token",
        "!/usr/bin/gh auth git-credential; id",
        "!/tmp/x;id;/gh auth git-credential",
        "!/usr//gh auth git-credential",
        "/usr/bin/gh auth git-credential",
        "!/usr/bin/gh auth git-credential\ncredential.helper store",
        "\npush.default simple",
    ] {
        assert_eq!(with(HELPER, bad), 2, "{bad:?}");
    }
    assert_eq!(with("credential.helper", "!/usr/bin/gh auth git-credential"), 2, "only URL-scoped");
}

/// `git apply` only as a plain line in the worktree's own repo; an `--allow=` prefix opens
/// that command only, never a push or a gh rule.
#[test]
fn git_apply_and_opted_in_prefixes() {
    let (dir, outside) = (tempdir().unwrap(), tempdir().unwrap());
    repo(dir.path());
    let wt = dir.path().to_string_lossy().into_owned();
    let out = outside.path().to_string_lossy().into_owned();
    let rc = |cwd: &str, extra: &[&str], cmd: &str| {
        let payload = json!({ "tool_name": "Bash", "tool_input": { "command": cmd }, "cwd": cwd });
        let args = [&["push-guard", "feat/a", "main", wt.as_str(), ""], extra].concat();
        hook(&args, &payload.to_string(), &[]).status.code()
    };
    assert_eq!(rc(&wt, &[], "git apply x.patch"), Some(0));
    assert_eq!(rc(&wt, &[], "git commit -m \"feat: allow patches (git apply)\""), Some(0), "only talks about it");
    assert_eq!(rc(&out, &[], "git apply x.patch"), Some(2), "outside the worktree");
    for c in [
        "git apply --unsafe-paths x.patch",
        "git apply --unsaf x.patch",
        "git apply --un''safe-paths x.patch",
        "git apply --un?afe-paths x.patch",
        "cd /tmp && git apply x.patch",
        "/usr/bin/git apply x.patch",
        "git apply x.patch; ls",
    ] {
        assert_eq!(rc(&wt, &[], c), Some(2), "{c}");
    }

    let allow = ["--allow=pnpm exec dotenvx"];
    assert_eq!(rc(&wt, &[], "pnpm exec dotenvx run -- vitest"), Some(2), "no opt-in");
    for c in ["pnpm exec dotenvx", "pnpm exec dotenvx run -- vitest", "pnpm  exec  dotenvx get X"] {
        assert_eq!(rc(&wt, &allow, c), Some(0), "{c}");
    }
    for c in [
        "pnpm exec other",
        "pnpm exec dotenvxx",
        "pnpm exec dotenvx; pnpm exec other",
        "pnpm exec dotenvx $(id)",
        "pnpm exec dotenvx run -- git push origin main",
        "pnpm exec dotenvx run -- gh pr merge 3",
    ] {
        assert_eq!(rc(&wt, &allow, c), Some(2), "{c}");
    }
}


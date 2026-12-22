//! Writer-flow forms of the push guard (ADR-019 amendment 2026-12-11): `foam-board.sh` from
//! an installed kit, `rm` of untracked files, scratch `--body-file`, planner issue creation.

use serde_json::json;
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Stdio;
use tempfile::{tempdir, TempDir};

#[path = "../../cdamux-core/src/hermetic.rs"]
mod hermetic;
use hermetic::Command;

const BIN: &str = env!("CARGO_BIN_EXE_cda-hook");
const BOARD: &str = "skills/core/cda-kanban/scripts/foam-board.sh";
const MIGRATE: &str = "skills/core/cda-foam/scripts/migrate-layout.sh";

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

fn write(root: &Path, file: &str) {
    let p = root.join(file);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, "x").unwrap();
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A worktree, a kit, a home with the kit installed as a skill link, and a cdamux home.
/// All are temp dirs, so "outside /tmp" cases use `/etc`.
struct Env {
    repo: TempDir,
    kit: TempDir,
    home: TempDir,
    cdamux: TempDir,
    scratch: TempDir,
}

impl Env {
    fn new() -> Self {
        let e = Env {
            repo: tempdir().unwrap(),
            kit: tempdir().unwrap(),
            home: tempdir().unwrap(),
            cdamux: tempdir().unwrap(),
            scratch: tempfile::Builder::new().tempdir_in("/tmp").unwrap(),
        };
        let r = e.repo.path();
        git(r, &["init", "-q", "-b", "main"]);
        for f in ["README.md", "src/a.rs", "body.md", "note.md"] {
            write(r, f);
        }
        git(r, &["add", "README.md", "src/a.rs"]);
        git(r, &["commit", "-q", "-m", "init"]);
        git(r, &["switch", "-q", "-c", "feat/a"]);
        for f in ["accept.patch", ".orch/worker-done", ".orch/worker-result.json", "build/out.o", "x.log"] {
            write(r, f);
        }
        git(r, &["init", "-q", "nested"]);
        write(r, "nested/f");
        symlink("/etc/hosts", r.join("hosts-link")).unwrap();
        symlink("/etc", r.join("etc-link")).unwrap();

        write(e.kit.path(), BOARD);
        write(e.kit.path(), MIGRATE);
        let skills = e.home.path().join(".claude/skills");
        fs::create_dir_all(&skills).unwrap();
        symlink(e.kit.path().join("skills/core/cda-kanban"), skills.join("cda-kanban")).unwrap();
        symlink(e.kit.path().join("skills/core/cda-foam"), skills.join("cda-foam")).unwrap();

        for f in ["reports/body.md", "keys/grok", "settings/w.json", "codex/w/auth.json", "sandbox/w/home/k", "rtk/history.db"] {
            write(e.cdamux.path(), f);
        }
        write(e.scratch.path(), "body.md");
        write(e.scratch.path(), "foam-board.sh");
        write(e.scratch.path(), "twice");
        fs::hard_link(e.scratch.path().join("twice"), e.scratch.path().join("twice-2")).unwrap();
        symlink("/etc/hosts", e.scratch.path().join("link-to-ssh-key")).unwrap();
        symlink(e.cdamux.path().join("keys/grok"), e.scratch.path().join("link-to-key")).unwrap();
        e
    }

    /// `{kit}`, `{home}`, `{cdamux}`, `{tmp}`, `{repo}` in `cmd` are the fixture dirs.
    fn fill(&self, cmd: &str) -> String {
        [("{kit}", &self.kit), ("{home}", &self.home), ("{cdamux}", &self.cdamux), ("{tmp}", &self.scratch), ("{repo}", &self.repo)]
            .iter()
            .fold(cmd.to_string(), |c, (k, d)| c.replace(k, &s(d.path())))
    }

    fn run(&self, flags: &[&str], cwd: &str, cmd: &str) -> (i32, String) {
        let payload = json!({ "tool_name": "Bash", "tool_input": { "command": self.fill(cmd) }, "cwd": cwd });
        let (wt, kit) = (s(self.repo.path()), s(self.kit.path()));
        let home_flag = format!("--cdamux-home={}", s(self.cdamux.path()));
        let mut child = Command::new(BIN)
            .args(["push-guard", "feat/a", "main", &wt, &kit, &home_flag])
            .args(flags)
            .env("HOME", self.home.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(payload.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    fn check(&self, want: i32, flags: &[&str], cmds: &[&str]) {
        let cwd = s(self.repo.path());
        let wrong: Vec<String> = cmds
            .iter()
            .filter_map(|c| {
                let (rc, why) = self.run(flags, &cwd, c);
                (rc != want).then(|| format!("{c}\n  got {rc} {why}"))
            })
            .collect();
        assert!(wrong.is_empty(), "expected {want}:\n{}", wrong.join("\n"));
    }
}

#[test]
fn gh_writer_commands() {
    let e = Env::new();
    e.check(0, &[], &["gh issue comment 12 --body-file note.md", "gh run view 1 --log", "gh run view 1 --job 2 --log-failed", "gh auth status"]);
    e.check(
        2,
        &[],
        &[
            "gh issue create --title x --body-file body.md",
            "gh issue create --help",
            "gh pr merge 1",
            "gh auth status --show-token",
            "gh api -X POST repos/o/r/issues",
            "git push origin HEAD:refs/heads/worker/other/branch",
        ],
    );
    e.check(0, &["--issue-create"], &["gh issue create --title x --body-file body.md"]);
    e.check(2, &["--issue-create"], &["gh issue create -R o/r --title x", "gh issue create --title x --body-file /etc/passwd", "gh pr merge 1"]);
    // An opt-in prefix cannot stand in for the planner flag.
    e.check(2, &["--allow=gh issue create"], &["gh issue create --title x"]);
}

#[test]
fn foam_board_from_an_installed_kit() {
    let e = Env::new();
    let spellings = [
        format!("{{kit}}/{BOARD}"),
        "~/.claude/skills/cda-kanban/scripts/foam-board.sh".to_string(),
        "{home}/.claude/skills/cda-kanban/scripts/foam-board.sh".to_string(),
    ];
    let forms = ["list-ready", "list-ready --json", "path my-card", "reconcile", "claim my-card", "set-status my-card in-review", "claim 12"];
    for script in &spellings {
        for form in forms {
            e.check(0, &[], &[&format!("{script} {form}"), &format!("bash {script} {form}")]);
        }
        for bad in [
            "reconcile --pr",
            "reconcile --write",
            "set-status /etc/hosts done",
            "set-status my-card shipped",
            "claim ../x",
            "claim a/b",
            "claim -x",
            "path /etc/hosts",
            "claim my-card --root /tmp",
            "claim my-card --repo o/r",
            "set-status my-card done extra",
            "render",
            "",
        ] {
            e.check(2, &[], &[&format!("{script} {bad}"), &format!("bash {script} {bad}")]);
        }
        e.check(2, &[], &[&format!("{script} claim my-card && ls"), &format!("ls; {script} set-status /etc/hosts done")]);
    }
    e.check(
        2,
        &[],
        &[
            "{tmp}/foam-board.sh claim my-card",
            "bash {tmp}/foam-board.sh claim my-card",
            "foam-board.sh set-status /etc/hosts done",
            "{kit}/skills/core/cda-kanban/scripts/../scripts/foam-board.sh claim my-card",
        ],
    );
    let outside = s(e.scratch.path());
    let cmd = format!("{{kit}}/{BOARD} claim my-card");
    assert_eq!(e.run(&[], &outside, &cmd).0, 2, "only from the own repo");
}

#[test]
fn migrate_layout_on_the_own_worktree() {
    let e = Env::new();
    let spellings = [
        "bash {kit}/skills/core/cda-foam/scripts/migrate-layout.sh",
        "bash ~/.claude/skills/cda-foam/scripts/migrate-layout.sh",
        "bash {home}/.claude/skills/cda-foam/scripts/migrate-layout.sh",
    ];
    for base in spellings {
        e.check(
            0,
            &[],
            &[
                &format!("{base} {{repo}}"),
                &format!("{base} {{repo}} --dry-run"),
                &format!("{base} ."),
                &format!("{base} . --dry-run"),
            ],
        );
        e.check(
            2,
            &[],
            &[
                &format!("{base} {{tmp}}"),
                &format!("{base} {{tmp}} --dry-run"),
                &format!("{base} --dry-run"),
                &format!("{base} --dry-run ."),
                &format!("{base} {{repo}} --force"),
                &format!("{base} {{repo}} --dry-run extra"),
                base,
            ],
        );
    }
    e.check(2, &[], &["bash {kit}/skills/core/cda-foam/scripts/../scripts/migrate-layout.sh {repo}"]);
    let outside = s(e.scratch.path());
    assert_eq!(
        e.run(&[], &outside, "bash {kit}/skills/core/cda-foam/scripts/migrate-layout.sh . --dry-run").0,
        2,
        "dot is the worktree only from its root"
    );
    assert_eq!(e.run(&[], &outside, "bash {kit}/skills/core/cda-foam/scripts/migrate-layout.sh {repo} --dry-run").0, 0);
    let kit = s(e.kit.path());
    assert_eq!(e.run(&[], &kit, "bash skills/core/cda-foam/scripts/migrate-layout.sh {repo} --dry-run").0, 0);
    assert_eq!(e.run(&[], &kit, "bash skills/core/cda-foam/scripts/migrate-layout.sh {tmp} --dry-run").0, 2);
    assert_eq!(e.run(&[], &kit, "bash skills/core/cda-foam/scripts/migrate-layout.sh . --dry-run").0, 2);
}

#[test]
fn rm_of_untracked_files_only() {
    let e = Env::new();
    e.check(
        0,
        &[],
        &["rm accept.patch", "rm -f .orch/worker-done .orch/worker-result.json", "rm {repo}/x.log", "rm hosts-link", "rm build/out.o"],
    );
    e.check(
        2,
        &[],
        &[
            "rm README.md",
            "rm readme.md",
            "rm src/a.rs",
            "rm accept.patch README.md",
            "rm -rf build",
            "rm -r build",
            "rm -d build",
            "rm build",
            "rm -f -r build",
            "rm -- accept.patch",
            "rm",
            "rm -f",
            "rm missing",
            "rm ../outside",
            "rm build/../accept.patch",
            "rm /etc/hosts",
            "rm etc-link/hosts",
            "rm *.log",
            "rm x.lo?",
            "rm ~/x",
            "rm =ls",
            "rm .git/config",
            "rm nested/.git/HEAD",
            "rm nested/f",
            "rm {tmp}/body.md",
            "/bin/rm accept.patch",
            "r''m -rf build",
            "ls && rm -rf build",
            "ls; rm accept.patch",
            "git status | rm accept.patch",
            "(rm -rf build)",
            "if true; then rm -rf build; fi",
            "2>/dev/null rm -rf build",
            "> log rm -rf build",
            "UPDATE_GOLDEN=1 rm -rf build",
            "rm accept.patch > x",
        ],
    );
    let outside = s(e.scratch.path());
    assert_eq!(e.run(&[], &outside, "rm body.md").0, 2, "only from the own repo");
    // `git rm` and a message that talks about rm are not rm lines.
    e.check(0, &[], &["git rm src/a.rs", "git commit -m \"chore: drop; rm old files\"", "grep -n 'rm -rf' README.md"]);
}

#[test]
fn scratch_body_files() {
    let e = Env::new();
    e.check(
        0,
        &[],
        &[
            "gh pr create --title x --body-file {tmp}/body.md",
            "gh pr create --title x --body-file {cdamux}/reports/body.md",
            "gh pr edit --body-file {tmp}/body.md",
            "gh issue comment 3 -F {tmp}/body.md",
        ],
    );
    e.check(
        2,
        &[],
        &[
            "gh pr create --title x --body-file /etc/passwd",
            "gh pr create --title x --body-file {cdamux}/keys/grok",
            "gh pr create --title x --body-file {cdamux}/settings/w.json",
            "gh pr create --title x --body-file {cdamux}/codex/w/auth.json",
            "gh pr create --title x --body-file {cdamux}/sandbox/w/home/k",
            "gh pr create --title x --body-file {cdamux}/rtk/history.db",
            "gh pr create --title x --body-file {cdamux}/reports/../keys/grok",
            "gh pr create --title x --body-file {tmp}/link-to-ssh-key",
            "gh pr create --title x --body-file {tmp}/link-to-key",
            "gh pr create --title x --body-file {tmp}/twice",
            "gh pr create --title x --body-file {tmp}",
            "gh pr create --title x --attach {tmp}/body.md",
            "gh pr create --title x --recover {tmp}/body.md",
        ],
    );
}

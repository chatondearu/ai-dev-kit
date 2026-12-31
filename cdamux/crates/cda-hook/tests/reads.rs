//! Read-only forms of the worker push guard (ADR-019 amendment 2026-12-31 (b)): one
//! assertion per command, against the built binary and temporary repos.

use serde_json::json;
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tempfile::{tempdir, TempDir};

#[path = "../../cdamux-core/src/hermetic.rs"]
mod hermetic;
use hermetic::Command;

const BIN: &str = env!("CARGO_BIN_EXE_cda-hook");
const REV: &str = "0123456789abcdef0123456789abcdef01234567";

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

/// A repo `main` (origin `o/r`) with a linked worktree `sib`, and an unrelated repo `other`
/// with its own linked worktree. `wt` is the worker's worktree (`main`).
struct Lab {
    _dir: TempDir,
    main: PathBuf,
    sib: PathBuf,
    other: PathBuf,
    other_wt: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let [main, sib, other, other_wt] = ["main", "sib-push", "other", "other-wt"].map(|n| base.join(n));
        for repo in [&main, &other] {
            fs::create_dir(repo).unwrap();
            git(repo, &["init", "-q", "-b", "main"]);
            git(repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
        }
        git(&main, &["remote", "add", "origin", "https://github.com/o/r.git"]);
        git(&main, &["worktree", "add", "-q", "-b", "feat/b", sib.to_str().unwrap()]);
        git(&other, &["worktree", "add", "-q", "-b", "feat/c", other_wt.to_str().unwrap()]);
        git(&main, &["switch", "-q", "-c", "feat/a"]);
        fs::create_dir(main.join("sub")).unwrap();
        Lab { _dir: dir, main, sib, other, other_wt }
    }

    fn fill(&self, s: &str) -> String {
        [("<main>", &self.main), ("<sib>", &self.sib), ("<other-wt>", &self.other_wt), ("<other>", &self.other)]
            .iter()
            .fold(s.to_string(), |s, (k, p)| s.replace(k, &p.to_string_lossy()))
    }

    /// Exit code and stderr of the guard on `cmd` run in the worktree.
    fn guard(&self, extra: &[&str], cmd: &str) -> (i32, String) {
        let main = self.main.to_str().unwrap();
        let input = json!({"tool_name": "Bash", "cwd": main, "tool_input": {"command": self.fill(cmd)}});
        let mut child = Command::new(BIN)
            .args(["push-guard", "feat/a", "main", main, ""])
            .args(extra)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    /// Every line of `table` gets exit code `want`.
    fn expect(&self, extra: &[&str], want: i32, table: &[&str]) {
        let wrong: Vec<String> = table
            .iter()
            .filter_map(|cmd| {
                let (rc, why) = self.guard(extra, cmd);
                (rc != want).then(|| format!("{cmd}: got {rc} {why}"))
            })
            .collect();
        assert!(wrong.is_empty(), "want {want}:\n{}", wrong.join("\n"));
    }
}

#[test]
fn a_word_in_a_reader_argument_is_not_a_command() {
    let lab = Lab::new();
    lab.expect(&[], 0, &[
        "cat cdamux/config/worker-push-guard.mjs",
        "grep -nE 'push\\.default|remote\\.pushdefault' cdamux/config/worker-push-guard.mjs",
        "grep -ohiE \".{0,140}(dontAsk|guard:).{0,160}\" events.jsonl",
        "grep -n 'git remote add' notes.md",
        "git log --grep=push --oneline -5",
        "git log --oneline -5 | grep push | head -3",
        "git diff --stat -- push_guard.rs",
        "cdamux msg send --to a-x --kind done \"pushed; PR open\"",
        "ls push-notes && wc -l push.md",
    ]);
    lab.expect(&[], 2, &[
        "cat push.md > copy.txt",
        "cat push.md | xargs git push",
        "cat push.md && git push -f origin HEAD:refs/heads/main",
        "cdamux msg send --to a-x \"pushed\" && gh pr merge 1",
        "git commit -m \"git push\"",
        "rg --pre sh push .",
        "find . -name push -delete",
        "git log --output=/tmp/x --grep=push",
        "env",
    ]);
}

#[test]
fn a_quoted_pattern_with_an_equals_sign_is_not_an_assignment() {
    let lab = Lab::new();
    lab.expect(&[], 0, &[
        "grep -E \"x;KEY=\" f | sort",
        "grep -rn \"(a|FOO=1)\" . | uniq -c",
        "cdamux msg send --to a-x \"set (A=1) first\" | sort",
    ]);
    lab.expect(&[], 2, &["FOO=1 ls | sort", "ls | FOO=1 sort", "grep x f | env sort", "sort f; GH_REPO=a/b ls"]);
}

#[test]
fn refusals_show_the_accepted_form() {
    let lab = Lab::new();
    for (cmd, form) in [
        ("grep push f 2>/dev/null", "literal reads (cat, grep"),
        ("git grep -O x", "git grep runs only as: git grep [-n"),
        ("git branch new", "git branch runs only as:"),
        ("git ls-remote .", "git ls-remote runs only as:"),
        ("git worktree add x", "git worktree list [--porcelain]"),
        ("git for-each-ref --shell", "git for-each-ref runs only as:"),
        ("git -C <sib> status", "git --no-optional-locks -C"),
        ("git -C /x status > out.txt", "git --no-optional-locks -C"),
        ("cd /tmp && git status", "git --no-optional-locks -C"),
        ("tmux kill-server", "tmux ls | tmux list-sessions"),
        ("cdamux worker ls --json", "cdamux worker ls [--all]"),
        ("gh api repos/o/r/compare/main...x -X GET", "gh api repos/<this repo>/compare/<base>...<head>"),
    ] {
        let (rc, why) = lab.guard(&[], cmd);
        assert!(rc == 2 && why.contains(form), "{cmd}: {rc} {why}");
    }
}

#[test]
fn git_read_forms() {
    let lab = Lab::new();
    lab.expect(&[], 0, &[
        "git grep -niE 'autosetupremote|worker.*allow' -- foam/board prd plans",
        "git grep -n 'pushRemote' -- cdamux",
        "git grep -n -A 3 -e 'a*' --cached",
        "git grep -n -E \"Bash\\((nix|grep|rg)\\b\" -- cdamux skills",
        "git grep -n -i -E \"nix (eval|flake|build)\" -- foam/decisions prd",
        "git grep -n -i \"ADR-019 amendment\\|^## Amendment\\|nix flake\" -- foam/decisions",
        "git branch",
        "git branch -r --list \"origin/feat/worker-writer-flow*\"",
        "git branch --show-current",
        "git branch -r --merged origin/main",
        "git branch --merged main",
        "git branch --no-merged main",
        "git branch --all",
        "git branch --remotes --verbose",
        "git ls-remote --heads origin",
        "git ls-remote origin 'refs/heads/feat/*'",
        "git worktree list",
        "git worktree list --porcelain",
        "git for-each-ref refs/heads",
        "git for-each-ref --count=5 --sort=-committerdate refs/heads",
        "git for-each-ref --format='%(refname:short) %(objectname:short)' refs/heads",
        "git for-each-ref --merged main refs/heads",
        "git ls-tree -r HEAD",
        "git rev-parse --git-path info/exclude",
        "grep -rn 'nix-ld' nix --include='*.nix'",
        "grep -rn nix-ld aitools --include=\"*.nix\"",
    ]);
    lab.expect(&[], 2, &[
        "git grep -Ovim x",
        "git grep -nOsh x",
        "git grep --open-files-in-pager=sh x",
        "git grep --op=sh x",
        "git grep --textconv x",
        "git grep --no-index x /etc",
        "git grep x > out.txt",
        "git grep \"$X\"",
        "git grep `id`",
        "git grep x -- *.rs",
        "git branch -D x",
        "git branch new-branch",
        "git branch --list -D x",
        "git branch -m a b",
        "git branch --edit-description",
        "git branch -u origin/main",
        "git branch --merged -D x",
        "git branch --merged main new",
        "git branch --contains main",
        "if git grep -Ovim x; then ls; fi",
        "UPDATE_GOLDEN=1 git grep -Ovim x",
        "if git ls-remote --upload-pack=vim .; then ls; fi",
        "git --no-pager grep -Ovim x",
        "git -P branch new",
        "if tmux kill-server; then ls; fi",
        "UPDATE_GOLDEN=1 cdamux worker ls --json",
        "git 2>/dev/null grep -Ovim x",
        "git > out.txt grep -Ovim x",
        "git --no-pager grep -Ovim x > out.txt",
        "git ls-remote --upload-pack=sh origin",
        "git ls-remote origin --upload-pack=sh",
        "git ls-remote --upload-p=sh origin",
        "git ls-remote ext::sh",
        "git ls-remote .",
        "git ls-remote https://example.com/r.git",
        "git worktree add --detach ../x",
        "git worktree remove x",
        "git for-each-ref --shell refs/heads",
        "git for-each-ref --perl refs/heads",
        "git for-each-ref --python refs/heads",
        "git for-each-ref --tcl refs/heads",
        "git for-each-ref --format='%(refname);id' refs/heads",
        "git for-each-ref --format='$(id)' refs/heads",
        "git for-each-ref --format='%(signature)' refs/heads",
        "git for-each-ref --stdin",
        "git diff --output=/tmp/x",
    ]);
}

#[test]
fn sibling_worktree_reads() {
    let lab = Lab::new();
    lab.expect(&[], 0, &[
        "git --no-optional-locks -C <sib> status",
        "git --no-optional-locks -C <sib> status --porcelain",
        "git --no-optional-locks -C <sib> status -sb",
        "git --no-optional-locks -C <main> status",
        "git -C <sib> log --oneline -n 5",
        "git -C <sib> log -5 main",
        "git -C <sib> rev-parse --abbrev-ref HEAD",
        "git -C <sib> rev-parse --git-common-dir",
        "git --no-optional-locks -C <sib> diff --stat --no-ext-diff --no-textconv main",
        "git --no-optional-locks -C <sib> diff --name-only --no-ext-diff --no-textconv main...HEAD",
        "git -C <sib> branch --show-current",
        "git -C <sib> worktree list --porcelain",
        // A default worker branch holds a `+`.
        "git -C <sib> log main..worker/r1+w/w",
        "git -C <sib> rev-parse worker/r1+w/w",
        "git --no-optional-locks -C <sib> diff --stat --no-ext-diff --no-textconv worker/r1+w/w",
    ]);
    lab.expect(&[], 2, &[
        "git -C <sib> status",
        "git -C <sib> status --porcelain",
        "git -C <sib> diff --name-only --no-ext-diff --no-textconv main",
        "git -C <main> status",
        "git -C /tmp status",
        "git -C <other> log",
        "git -C <other-wt> log",
        "git -C <sib>/.. log",
        "git -C relative/path log",
        "git -C <sib> -C <main> log",
        "git -C <sib> -c core.pager=sh log",
        "git -C <sib> --git-dir=/x log",
        "git --no-optional-locks -C <sib> status --ignored",
        "git --no-optional-locks -C <sib> status -- file",
        "git -C <sib> log -p",
        "git -C <sib> log --output=/tmp/x",
        "git -C <sib> log -S x",
        "git --no-optional-locks -C <sib> diff --stat",
        "git --no-optional-locks -C <sib> diff --stat --no-ext-diff",
        "git --no-optional-locks -C <sib> diff -p --no-ext-diff --no-textconv",
        "git --no-optional-locks -C <sib> diff --ext-diff --stat",
        "git --no-optional-locks -C <sib> diff --stat --no-ext-diff --no-textconv /etc/hosts /dev/null",
        "git --no-optional-locks -C <sib> log",
        "git -C <sib> branch -D x",
        "git -C <sib> branch new",
        "git -C <sib> checkout x",
        "git -C <sib> commit -m x",
        "git -C <sib> config core.pager sh",
        "git -C <sib> push origin HEAD:refs/heads/x",
        "git -C <sib> fetch",
        "git -C <sib> worktree remove x",
        "git -C <sib> log > out.txt",
        "git -C <sib> log && git push -f",
        "git -C $X log",
        "git -C <sib> log | cat",
        "cd <sib> && git status",
        "cd <sib> ; git log",
        "cd && git status",
        "if cd <sib>; then git status; fi",
        "if git -C <sib> log; then ls; fi",
        "UPDATE_GOLDEN=1 git -C <sib> log",
        "git --no-pager -C <sib> log",
        "cd /tmp && cd sub && git status",
    ]);
}

/// git runs inside a sibling only when nothing there can make it run a program.
#[test]
fn an_unsafe_sibling_is_refused() {
    let lab = Lab::new();
    let log = "git -C <sib> log";
    let status = "git --no-optional-locks -C <sib> status";

    // A submodule's own config runs on status, not on log.
    let head = Command::new("git").arg("-C").arg(&lab.sib).args(["rev-parse", "HEAD"]).output().unwrap();
    let head = String::from_utf8_lossy(&head.stdout).trim().to_string();
    git(&lab.sib, &["update-index", "--add", "--cacheinfo", &format!("160000,{head},nested")]);
    lab.expect(&[], 2, &[status]);
    lab.expect(&[], 0, &[log]);
    git(&lab.sib, &["update-index", "--force-remove", "nested"]);

    let own = lab.main.join(".git/worktrees/sib-push/config.worktree");
    fs::write(&own, "").unwrap();
    lab.expect(&[], 2, &[log, status]);
    fs::remove_file(&own).unwrap();
    git(&lab.main, &["config", "extensions.worktreeConfig", "true"]);
    lab.expect(&[], 2, &[log]);
    git(&lab.main, &["config", "--unset", "extensions.worktreeConfig"]);

    // Its `.git` rewritten to lead to another repo, or gone.
    let dot = lab.sib.join(".git");
    let kept = fs::read_to_string(&dot).unwrap();
    fs::write(&dot, format!("gitdir: {}/.git\n", lab.other.display())).unwrap();
    lab.expect(&[], 2, &[log]);
    fs::remove_file(&dot).unwrap();
    lab.expect(&[], 2, &[log]);
    fs::write(&dot, kept).unwrap();
    lab.expect(&[], 0, &[log, status]);

    // A link to a sibling is that sibling; a listed tree that is gone is not.
    symlink(&lab.sib, lab.main.join("sub/link")).unwrap();
    lab.expect(&[], 0, &["git -C <main>/sub/link log"]);
    fs::remove_dir_all(&lab.sib).unwrap();
    lab.expect(&[], 2, &[log]);
}

#[test]
fn tmux_and_worker_listing() {
    let lab = Lab::new();
    lab.expect(&[], 0, &["tmux ls", "tmux list-sessions", "cdamux worker ls", "cdamux worker ls --all"]);
    lab.expect(&[], 2, &[
        "tmux ls -F '#(id)'",
        "tmux ls -f '#(id)'",
        "tmux ls -L x",
        "tmux ls -S /tmp/s",
        "tmux kill-server",
        "tmux list-sessions -F x",
        "cdamux worker ls --json",
        "cdamux worker ls --pick",
    ]);
}

#[test]
fn compare_read_of_the_own_repo_only() {
    let lab = Lab::new();
    lab.expect(&[], 0, &[
        "gh api repos/o/r/compare/main...feat/a",
        "gh api repos/o/r/compare/main...fix/push-guard",
        "gh api repos/o/r/compare/main...worker/r1+w/w",
        &format!("gh api repos/o/r/compare/{REV}...main"),
    ]);
    lab.expect(&[], 2, &[
        "gh api repos/o/r/compare/main...feat/a -X POST",
        "gh api -X POST repos/o/r/compare/main...feat/a",
        "gh api repos/o/r/compare/main...feat/a -X GET",
        "gh api repos/o/r/compare/main...feat/a --method=DELETE",
        "gh api repos/o/r/compare/main...feat/a -f x=1",
        "gh api repos/o/r/compare/main...feat/a -F x=1",
        "gh api repos/o/r/compare/main...feat/a --field x=1",
        "gh api repos/o/r/compare/main...feat/a --raw-field x=1",
        "gh api repos/o/r/compare/main...feat/a --input body.json",
        "gh api repos/other/repo/compare/main...feat/a",
        "gh api repos/o/r/compare/main...other:feat/a",
        "gh api repos/o/r/compare/main...feat/a/../../../pulls",
        "gh api repos/o/r/pulls --jq x/compare/y",
        "gh api repos/o/r/compare/main...feat/a > out.json",
    ]);
}

#[test]
fn nix_read_forms() {
    let lab = Lab::new();
    lab.expect(&[], 0, &[
        "nix flake metadata --no-update-lock-file --no-allow-import-from-derivation",
        "nix flake metadata --no-update-lock-file --no-allow-import-from-derivation --json",
        "nix flake show --no-update-lock-file --no-allow-import-from-derivation --json",
        "nix eval .#nixosConfigurations.host.config.programs.nix-ld.libraries --apply builtins.length",
        "nix eval .#packages --json --apply builtins.attrNames",
    ]);
    lab.expect(&[], 2, &[
        "nix flake metadata",
        "nix flake show --json",
        "nix flake metadata --no-update-lock-file",
        "nix flake show --no-allow-import-from-derivation",
        "nix flake show --no-update-lock-file --no-allow-import-from-derivation --impure",
        "nix flake metadata --no-update-lock-file --no-allow-import-from-derivation --override-input nixpkgs github:o/r",
        "nix eval .#x --impure",
        "nix eval --expr 1",
        "nix eval github:o/r#x --apply builtins.length",
        "nix eval .#x --apply builtins.exec",
        "nix eval .#x --apply 'x: builtins.fetchurl x'",
        "nix eval .#x --apply builtins.length --impure",
        "nix run .#x",
    ]);
}

#[test]
fn a_remote_flake_ref_needs_the_project_listing() {
    let lab = Lab::new();
    let flags = "--no-update-lock-file --no-allow-import-from-derivation --json";
    let listed = ["--flake-ref=github:o/kit"];
    let ok = [
        format!("nix flake metadata github:o/kit {flags}"),
        format!("nix flake show github:o/kit/{REV} {flags}"),
    ];
    let ok: Vec<&str> = ok.iter().map(String::as_str).collect();
    lab.expect(&listed, 0, &ok);
    lab.expect(&[], 2, &ok);
    let bad = [
        format!("nix flake metadata github:o/kit-evil {flags}"),
        format!("nix flake metadata github:o/kit/main {flags}"),
        "nix flake metadata github:o/kit".to_string(),
        "nix eval github:o/kit#x".to_string(),
        "nix build github:o/kit#x".to_string(),
    ];
    lab.expect(&listed, 2, &bad.iter().map(String::as_str).collect::<Vec<_>>());
}

/// A read form refusal does not undo a project's own opt-in.
#[test]
fn an_opted_in_prefix_keeps_its_command() {
    let lab = Lab::new();
    lab.expect(&["--allow=tmux new"], 0, &["tmux new -d"]);
    lab.expect(&["--allow=docker ps", "--allow=docker logs", "--allow=docker inspect"], 0, &[
        "docker ps -a",
        "docker logs --tail 100 web",
        "docker inspect web",
    ]);
}

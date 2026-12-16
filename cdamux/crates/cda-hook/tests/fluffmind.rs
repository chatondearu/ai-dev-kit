//! Fluffmind rules of the worker guards (ADR-019 amendment 2026-12-16), run against the
//! built binary: the mapped-folder guard (K3) and the worker `fluffmind` forms (K5).

use serde_json::json;
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::{tempdir, TempDir};

const BIN: &str = env!("CARGO_BIN_EXE_cda-hook");
const TEMPLATE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/worker-settings.json");

/// Exit code and stderr of `cda-hook <args>` fed `payload`.
fn hook(args: &[&str], payload: &serde_json::Value) -> (i32, String) {
    let mut child = Command::new(BIN)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(payload.to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// A git repo at `dir` with `mapping` as its `.fluffmind.toml` (none when `None`), a
/// `foam/board/x.md` card and a `src/a.rs`.
fn repo(dir: &Path, mapping: Option<&str>) {
    let ok = Command::new("git").arg("-C").arg(dir).args(["init", "-q", "-b", "main"]).status().unwrap().success();
    assert!(ok);
    for f in ["foam/board/x.md", "src/a.rs", "notes.md"] {
        fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        fs::write(dir.join(f), "x\n").unwrap();
    }
    if let Some(m) = mapping {
        fs::write(dir.join(".fluffmind.toml"), m).unwrap();
    }
}

fn mapped() -> TempDir {
    let d = tempdir().unwrap();
    repo(d.path(), Some("vault = \"kit\"\nfolder = \"foam\" # project memory\n"));
    symlink(d.path().join("foam"), d.path().join("docs")).unwrap();
    d
}

/// The push-guard (Claude worker hook) on a `tool` call from `cwd`.
fn claude(r: &Path, cwd: &Path, tool: &str, input: serde_json::Value) -> (i32, String) {
    let wt = r.to_string_lossy();
    hook(&["push-guard", "feat/a", "main", &wt, ""], &json!({ "tool_name": tool, "tool_input": input, "cwd": cwd }))
}

fn bash(r: &Path, cmd: &str) -> (i32, String) {
    claude(r, r, "Bash", json!({ "command": cmd }))
}

fn codex(r: &Path, tool: &str, input: serde_json::Value) -> (i32, String) {
    let wt = r.to_string_lossy();
    let payload = json!({ "tool_name": tool, "tool_input": input, "cwd": r });
    hook(&["codex-guard", "feat/a", "main", &wt, "", TEMPLATE, "/opt/cdamux"], &payload)
}

fn k3_refused(v: &(i32, String)) -> bool {
    v.0 == 2 && v.1.contains("cda-fluffmind") && v.1.contains("maps to a Fluffmind vault")
}

#[test]
fn k3_writes_under_the_mapped_folder_are_refused() {
    let d = mapped();
    let r = d.path();
    let card = r.join("foam/board/x.md");
    for (tool, input) in [
        ("Edit", json!({ "file_path": card, "old_string": "x", "new_string": "y" })),
        ("Write", json!({ "file_path": r.join("foam/new.md"), "content": "y" })),
        ("MultiEdit", json!({ "file_path": card, "edits": [] })),
        ("NotebookEdit", json!({ "notebook_path": r.join("foam/n.ipynb"), "new_source": "" })),
        ("Write", json!({ "file_path": r.join("docs/via-link.md"), "content": "y" })),
    ] {
        let v = claude(r, r, tool, input.clone());
        assert!(k3_refused(&v), "{tool} {input}: {v:?}");
    }
    for cmd in [
        "echo x > foam/a.md",
        "echo x >> foam/board/x.md",
        "cat src/a.rs 2>foam/err.log",
        "echo x | tee foam/a.md",
        "echo x | tee -a src/b.rs foam/a.md",
        "mv foam/board/x.md src/x.md",
        "mv src/a.rs foam/",
        "rm foam/board/x.md",
        "rm -f -- foam/board/x.md",
        "cp src/a.rs foam/b.md",
        "cp -t foam src/a.rs",
        "git add foam/board/x.md",
        "git add -- foam",
        "git rm foam/board/x.md",
        "git -C foam add board/x.md",
        "cd foam && rm board/x.md",
        "echo x > \"foam/q d.md\"",
        "echo x > ./docs/a.md",
    ] {
        assert!(k3_refused(&bash(r, cmd)), "{cmd}: {:?}", bash(r, cmd));
    }
    // From a subdir of the folder, relative targets resolve against it.
    let v = claude(r, &r.join("foam/board"), "Bash", json!({ "command": "rm x.md" }));
    assert!(k3_refused(&v), "{v:?}");
    // Codex / Grok: apply_patch and shell lines through the codex guard.
    let patch = "*** Begin Patch\n*** Update File: foam/board/x.md\n@@\n-x\n+y\n*** End Patch\n";
    assert!(k3_refused(&codex(r, "apply_patch", json!({ "command": patch }))));
    let v = codex(r, "Bash", json!({ "command": "rm foam/board/x.md" }));
    assert!(k3_refused(&v), "{v:?}");
}

#[test]
fn k3_reads_and_other_paths_stay_allowed() {
    let d = mapped();
    let r = d.path();
    for cmd in ["cat foam/board/x.md", "grep -r x foam", "ls foam/board", "head -n 3 docs/board/x.md"] {
        assert_eq!(bash(r, cmd).0, 0, "{cmd}: {:?}", bash(r, cmd));
    }
    // Not under the folder: K3 says nothing (other rules may still judge the line).
    for cmd in ["echo x > src/b.rs", "cp foam/board/x.md src/copy.md", "git add src/a.rs", "echo x 2>&1 > notes.md", "git add ."] {
        assert!(!bash(r, cmd).1.contains("fluffmind guard"), "{cmd}: {:?}", bash(r, cmd));
    }
    let v = claude(r, r, "Edit", json!({ "file_path": r.join("src/a.rs"), "old_string": "x", "new_string": "y" }));
    assert_eq!(v.0, 0, "{v:?}");
    let patch = "*** Begin Patch\n*** Update File: src/a.rs\n@@\n-x\n+y\n*** End Patch\n";
    assert_eq!(codex(r, "apply_patch", json!({ "command": patch })).0, 0);
}

#[test]
fn k3_needs_a_valid_mapping() {
    let edit = |r: &Path, f: &str| claude(r, r, "Edit", json!({ "file_path": r.join(f), "old_string": "x", "new_string": "y" }));
    let none = tempdir().unwrap();
    repo(none.path(), None);
    assert_eq!(edit(none.path(), "foam/board/x.md").0, 0, "no .fluffmind.toml");
    for bad in ["folder = \"../x\"\n", "folder = \"/abs\"\n", "folder = [\n", "this is not toml\n", "folder = 3\n"] {
        let d = tempdir().unwrap();
        repo(d.path(), Some(bad));
        assert_eq!(edit(d.path(), "foam/board/x.md").0, 0, "{bad:?}: no guard, no crash");
    }
    // A link is not a mapping file (fluffmind refuses it too).
    let linked = tempdir().unwrap();
    repo(linked.path(), None);
    let target = linked.path().join("m.toml");
    fs::write(&target, "folder = \"foam\"\n").unwrap();
    symlink(&target, linked.path().join(".fluffmind.toml")).unwrap();
    assert_eq!(edit(linked.path(), "foam/board/x.md").0, 0);
    // No `folder` key: the vault root, i.e. the whole repo, the root itself included.
    let root = tempdir().unwrap();
    repo(root.path(), Some("vault = \"kit\"\n"));
    assert!(k3_refused(&edit(root.path(), "notes.md")));
    for cmd in ["git rm -r .", "mv . ../moved", "rm -rf ."] {
        assert!(k3_refused(&bash(root.path(), cmd)), "{cmd}: {:?}", bash(root.path(), cmd));
    }
    // A multi-line array under another key does not turn the guard off.
    let multi = tempdir().unwrap();
    repo(multi.path(), Some("vault = \"kit\"\ntags = [\n  \"a\",\n  \"b\",\n]\nfolder = \"foam\"\n"));
    assert!(k3_refused(&edit(multi.path(), "foam/board/x.md")));
    assert_eq!(edit(multi.path(), "src/a.rs").0, 0);
}

#[test]
fn k3_the_mapping_file_is_protected() {
    let d = mapped();
    let r = d.path();
    let refused = |v: (i32, String)| v.0 == 2 && v.1.contains("mapping file");
    let v = claude(r, r, "Edit", json!({ "file_path": r.join(".fluffmind.toml"), "old_string": "foam", "new_string": "x" }));
    assert!(refused(v.clone()), "{v:?}");
    for cmd in ["echo 'folder = \"x\"' > .fluffmind.toml", "rm .fluffmind.toml", "git rm .fluffmind.toml", "mv .fluffmind.toml m"] {
        assert!(refused(bash(r, cmd)), "{cmd}: {:?}", bash(r, cmd));
    }
    assert_eq!(bash(r, "cat .fluffmind.toml").0, 0, "reading it stays allowed");
}

#[test]
fn k3_git_apply_restore_checkout() {
    let d = mapped();
    let r = d.path();
    let patch = |name: &str, path: &str| {
        let f = r.join(name);
        fs::write(&f, format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-x\n+y\n")).unwrap();
    };
    patch("in.patch", "foam/board/x.md");
    patch("out.patch", "src/a.rs");
    for cmd in ["git apply in.patch", "git apply -p1 --index in.patch", "git restore foam/board/x.md", "git restore --source main -- foam", "git checkout main -- foam/board/x.md", "git checkout -- foam"] {
        assert!(k3_refused(&bash(r, cmd)), "{cmd}: {:?}", bash(r, cmd));
    }
    // From a subdir: patch paths are from the repo top.
    let v = claude(r, &r.join("src"), "Bash", json!({ "command": "git apply ../in.patch" }));
    assert!(k3_refused(&v), "{v:?}");
    for cmd in ["git apply out.patch", "git restore src/a.rs", "git checkout main", "git checkout -- src/a.rs"] {
        assert!(!bash(r, cmd).1.contains("fluffmind guard"), "{cmd}: {:?}", bash(r, cmd));
    }
}

#[test]
fn k3_through_the_agy_hook() {
    let d = mapped();
    let r = d.path();
    let wt = r.to_string_lossy().into_owned();
    let guard = [BIN, "codex-guard", "feat/a", "main", &wt, "", TEMPLATE, "/opt/cdamux"];
    let decide = |name: &str, args: serde_json::Value| {
        let payload = json!({ "hookEventName": "PreToolUse", "cwd": r, "toolCall": { "name": name, "args": args } });
        let mut argv = vec!["agy-hook", "0"];
        argv.extend(guard);
        let mut child = Command::new(BIN).args(&argv).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(payload.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        (v["decision"].as_str().unwrap().to_string(), v["reason"].as_str().unwrap_or("").to_string())
    };
    let card = r.join("foam/board/x.md").to_string_lossy().into_owned();
    for (name, key) in [
        ("write_to_file", "TargetFile"),
        ("replace_file_content", "TargetFile"),
        ("multi_replace_file_content", "TargetFile"),
        ("write_file", "path"),
        ("edit_file", "file_path"),
        ("write_to_file", "AbsolutePath"),
    ] {
        let args = serde_json::Value::Object([(key.to_string(), json!(card))].into_iter().collect());
        let (d, why) = decide(name, args);
        assert!(d == "deny" && why.contains("cda-fluffmind"), "{name} {key}: {d} {why}");
    }
    let (d, why) = decide("write_to_file", json!({ "TargetFile": "foam/rel.md" }));
    assert_eq!(d, "deny", "relative to the call's cwd: {why}");
    assert_eq!(decide("write_to_file", json!({ "TargetFile": r.join("src/b.rs") })).0, "allow");
    assert_eq!(decide("view_file", json!({ "AbsolutePath": card })).0, "allow", "reads stay allowed");
}

/// Grok Build: its shell tool (`run_terminal_command`) reaches the codex guard, K3 included.
/// Its file tools are not hooked (the worker hooks match `Bash` only): not covered.
#[test]
fn k3_through_the_grok_payload() {
    let d = mapped();
    let r = d.path();
    let wt = r.to_string_lossy().into_owned();
    let payload = json!({ "toolName": "run_terminal_command", "toolInput": { "command": "rm foam/board/x.md" }, "cwd": r });
    let v = hook(&["codex-guard", "feat/a", "main", &wt, "", TEMPLATE, "/opt/cdamux"], &payload);
    assert!(k3_refused(&v), "{v:?}");
}

#[test]
fn k3_codex_write_with_a_file_path() {
    let d = mapped();
    let r = d.path();
    assert!(k3_refused(&codex(r, "Write", json!({ "file_path": r.join("foam/x.md") }))));
    assert_eq!(codex(r, "Write", json!({ "file_path": r.join("src/x.rs") })).0, 0);
    assert_eq!(codex(r, "Write", json!({ "file_path": "/etc/hosts" })).0, 2, "outside the worktree");
}

#[test]
fn k5_worker_fluffmind_forms() {
    let d = mapped();
    let r = d.path();
    let hash = "a".repeat(64);
    for cmd in [
        "fluffmind note read foam/index".to_string(),
        "fluffmind note query --folder foam/board --where status=ready --keys title,priority".into(),
        format!("fluffmind note patch foam/board/x --set status=done --expect {hash}"),
        "fluffmind outbox list".into(),
        "fluffmind outbox retry".into(),
        "fluffmind agent status".into(),
    ] {
        assert_eq!(bash(r, &cmd).0, 0, "{cmd}: {:?}", bash(r, &cmd));
        assert_eq!(codex(r, "Bash", json!({ "command": cmd })).0, 0, "codex {cmd}: {:?}", codex(r, "Bash", json!({ "command": cmd })));
    }
    for cmd in ["fluffmind outbox apply e1", "fluffmind outbox drop e1", "fluffmind agent login", "fluffmind agent login --desktop"] {
        let v = bash(r, cmd);
        assert!(v.0 == 2 && v.1.contains("--kind ask"), "{cmd}: {v:?}");
        assert_eq!(codex(r, "Bash", json!({ "command": cmd })).0, 2, "codex {cmd}");
    }
    for cmd in [
        "fluffmind",
        "fluffmind serve",
        "fluffmind mcp",
        "fluffmind --port 9000",
        "/usr/local/bin/fluffmind serve",
        "fluffmind note read foam/index; fluffmind serve",
        "fluffmind note read x --data-dir /tmp/d",
    ] {
        let v = bash(r, cmd);
        assert!(v.0 == 2 && v.1.contains("not for workers"), "{cmd}: {v:?}");
        assert_eq!(codex(r, "Bash", json!({ "command": cmd })).0, 2, "codex {cmd}");
    }
    let v = bash(r, "fluffmind note write foam/x --stdin <<EOF\nx\nEOF");
    assert!(v.0 == 2 && v.1.contains("plain literal line"), "{v:?}");
    // Launchers and services: off the allowlist, and denied by rule (a user-level allow
    // cannot reopen them).
    for cmd in [
        "open -a Fluffmind",
        "launchctl kickstart gui/501/app.fluffmind",
        "systemctl --user start fluffmind",
        "schtasks /run /tn fluffmind",
        "brew services start fluffmind",
    ] {
        let v = codex(r, "Bash", json!({ "command": cmd }));
        assert!(v.0 == 2 && v.1.contains("denied for workers"), "{cmd}: {v:?}");
    }
}

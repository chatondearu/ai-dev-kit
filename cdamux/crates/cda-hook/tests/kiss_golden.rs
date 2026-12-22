//! `cda-hook kiss …` against the node kiss hooks it replaced (PLAN-536): every case in
//! fixtures/kiss_golden.json was recorded from `skills/quality/cda-kiss/hooks/*.js` and
//! `opencode/kiss.mjs` (stdout per step, then the state files left behind), with
//! fixtures/kiss_skill.md as SKILL.md. PATH holds only `git`: the hooks never need node.

use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

#[path = "../../cdamux-core/src/hermetic.rs"]
mod hermetic;
use hermetic::Command;

const BIN: &str = env!("CARGO_BIN_EXE_cda-hook");
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn git_bin() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on PATH")
}

fn walk(dir: &Path, root: &str, out: &mut BTreeMap<String, String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, root, out);
        } else {
            let rel = p.strip_prefix(format!("{root}/")).unwrap().to_string_lossy().into_owned();
            out.insert(rel, std::fs::read_to_string(&p).unwrap().replace(root, "{root}"));
        }
    }
}

#[test]
fn kiss_hooks_match_the_node_hooks() {
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(format!("{FIXTURES}/kiss_golden.json")).unwrap()).unwrap();
    let skill = std::fs::read_to_string(format!("{FIXTURES}/kiss_skill.md")).unwrap();
    let git = git_bin();
    for case in golden["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap().to_string_lossy().into_owned();
        let at = |p: &str| format!("{root}/{p}");
        for d in ["home", "claude", "xdg", "bin", "kit"] {
            std::fs::create_dir_all(at(d)).unwrap();
        }
        std::os::unix::fs::symlink(&git, at("bin/git")).unwrap();
        let skill_path = at("kit/SKILL.md");
        if case["skill"] != "missing" {
            let filler = "- filler rule line.\n".repeat(case["filler"].as_u64().unwrap_or(0) as usize);
            std::fs::write(&skill_path, format!("{skill}{filler}")).unwrap();
        }
        let repo = at("repo");
        for f in golden["repo_files"].as_array().unwrap() {
            let p = Path::new(&repo).join(f.as_str().unwrap());
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        if case["graph"] == true {
            std::fs::create_dir_all(at("repo/graphify-out")).unwrap();
            std::fs::write(at("repo/graphify-out/graph.json"), "{}").unwrap();
        }
        for args in [&["init", "-q"][..], &["add", "."]] {
            assert!(Command::new(&git).args(args).current_dir(&repo).status().unwrap().success());
        }
        for (f, body) in case["write"].as_object().into_iter().flatten() {
            std::fs::write(at(f), body.as_str().unwrap().replace("{root}", &root)).unwrap();
        }
        for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let hook = step["hook"].as_str().unwrap();
            let last = if hook == "opencode-mode" { step["arg"].as_str().unwrap().to_string() } else { skill_path.clone() };
            let mut cmd = Command::new(BIN);
            cmd.args(["kiss", hook, &last]).current_dir(&repo).env_clear();
            cmd.env("HOME", at("home")).env("CLAUDE_CONFIG_DIR", at("claude")).env("XDG_CONFIG_HOME", at("xdg")).env("PATH", at("bin"));
            // The recorded node hooks mapped by default; the map is opt-in now (#676).
            cmd.env("KISS_MAP", "1");
            for (k, v) in step["env"].as_object().into_iter().flatten() {
                match v.as_str() {
                    Some(v) => cmd.env(k, v.replace("{root}", &root)),
                    None => cmd.env_remove(k),
                };
            }
            let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(step["stdin"].as_str().unwrap_or("").as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{name} step {i}: exit {:?}", out.status);
            let got = String::from_utf8(out.stdout).unwrap().replace(&root, "{root}");
            assert_eq!(got, step["expect"].as_str().unwrap(), "{name} step {i} ({hook})");
        }
        let mut files = BTreeMap::new();
        for d in ["home", "claude", "xdg"] {
            walk(Path::new(&at(d)), &root, &mut files);
        }
        let want: BTreeMap<String, String> = serde_json::from_value(case["files"].clone()).unwrap();
        assert_eq!(files, want, "{name}: state files");
    }
}

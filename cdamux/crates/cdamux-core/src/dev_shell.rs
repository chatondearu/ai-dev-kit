//! Dev shell of a sandboxed worker (#1036, ADR-028 amendment 2026-12-23): for a project opted
//! in with `dev_shell = true` in the host config, `nix print-dev-env` runs on the host at
//! spawn, before the worker exists. It evaluates a copy of `origin/<default>` fetched from the
//! remote into `$CDAMUX_HOME/devshell-src/<host>`: never the worktree, whose git objects
//! sandboxed workers can write. The shellHook is not run. Only `PATH` and a few `*_HOME`
//! entries under the Nix store are kept, in `$CDAMUX_HOME/sandbox/<host>/devshell.json`
//! (outside the worker's write set): restore reads that file and never evaluates again.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::worker_sandbox::SandboxRun;
use crate::WorkerConfig;

const FILE: &str = "devshell.json";

/// Variables kept beside `PATH`. A list, not `*_HOME`: `GROK_HOME`, `CODEX_HOME` and the
/// like are cdamux's own to set.
const KEPT: [&str; 5] = ["JAVA_HOME", "JDK_HOME", "ANDROID_HOME", "GRADLE_HOME", "MAVEN_HOME"];

const FETCH_TIMEOUT: Duration = Duration::from_secs(120);
const EVAL_TIMEOUT: Duration = Duration::from_secs(600);

/// Store dirs prepended to the pane's `PATH` by the supervisor.
pub const DEV_PATH: &str = "CDAMUX_DEV_PATH";

/// The variables kept from `nix print-dev-env --json`.
fn pick(json: &str) -> Result<Vec<(String, String)>, String> {
    let doc: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("unreadable nix output: {e}"))?;
    let vars = doc["variables"].as_object().ok_or("nix output has no `variables`")?;
    let stored = |p: &&str| p.starts_with("/nix/store/") && !p.split('/').any(|c| c == "..");
    let mut out = Vec::new();
    for (name, v) in vars {
        let (Some("exported"), Some(value)) = (v["type"].as_str(), v["value"].as_str()) else { continue };
        if name == "PATH" {
            let dirs: Vec<&str> = value.split(':').filter(stored).collect();
            if !dirs.is_empty() {
                out.push((DEV_PATH.to_string(), dirs.join(":")));
            }
        } else if KEPT.contains(&name.as_str()) && stored(&value) && !value.contains(':') {
            out.push((name.clone(), value.to_string()));
        }
    }
    Ok(out)
}

/// Is the project of `repo` (any of its checkouts) opted in?
fn opted_in(cfg: &WorkerConfig, repo: &Path) -> bool {
    crate::worker_optin::main_checkout(repo).is_some_and(|m| crate::worker_optin::projects_of(cfg, &m).any(|p| p.dev_shell))
}

/// Run `cmd` within `timeout`, output in files under `dir` (a full pipe would look like a
/// hang). Its stdout on success, else the tail of its stderr.
fn run_bounded(mut cmd: Command, dir: &Path, timeout: Duration) -> Result<String, String> {
    let (out, err) = (dir.join("out"), dir.join("err"));
    let file = |p: &Path| fs::File::create(p).map(Stdio::from).map_err(|e| e.to_string());
    let mut child = cmd
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(file(&out)?)
        .stderr(file(&err)?)
        .spawn()
        .map_err(|e| format!("cannot run {}: {e}", cmd.get_program().to_string_lossy()))?;
    let status = crate::worktree::wait_with_timeout(&mut child, timeout, "dev_shell step").map_err(|e| e.to_string())?;
    if !status.success() {
        let log = fs::read_to_string(&err).unwrap_or_default();
        let mut tail: Vec<&str> = log.lines().rev().take(8).collect();
        tail.reverse();
        return Err(tail.join("\n"));
    }
    fs::read_to_string(&out).map_err(|e| e.to_string())
}

/// The files of `branch` as the remote `origin` of `repo` has them now, in `dest`: a new
/// repository, so no object comes from the one workers can write. No `.git` is left (nix
/// refuses a shallow repository).
fn fetch_copy(repo: &Path, branch: &str, dest: &Path, scratch: &Path) -> Result<(), String> {
    let git = |dir: &Path, args: &[&str]| {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(dir).args(args);
        run_bounded(cmd, scratch, FETCH_TIMEOUT)
    };
    let url = git(repo, &["remote", "get-url", "origin"])?;
    fs::create_dir(dest).map_err(|e| e.to_string())?;
    git(dest, &["init", "-q"])?;
    git(dest, &["fetch", "-q", "--depth", "1", url.trim(), &format!("refs/heads/{branch}")])?;
    git(dest, &["checkout", "-q", "FETCH_HEAD"])?;
    fs::remove_dir_all(dest.join(".git")).map_err(|e| e.to_string())
}

/// The kept variables of the flake of `repo`'s `origin/<branch>`; empty without a flake.
fn evaluate(repo: &Path, branch: &str, work: &Path) -> Result<Vec<(String, String)>, String> {
    let src = work.join("src");
    fetch_copy(repo, branch, &src, work)?;
    if !src.join("flake.nix").is_file() {
        return Ok(Vec::new());
    }
    let mut nix = Command::new("nix");
    nix.args(["--extra-experimental-features", "nix-command flakes", "print-dev-env", "--json"])
        .args(["--no-write-lock-file", "--option", "accept-flake-config", "false"])
        .arg(format!("path:{}", src.display()))
        .current_dir(&src);
    let json = run_bounded(nix, work, EVAL_TIMEOUT)
        .map_err(|e| format!("`nix print-dev-env` failed (fix the flake or unset dev_shell):\n{e}"))?;
    pick(&json)
}

/// Spawn side. Forgets what an earlier worker of `host` left, then, for an opted-in project,
/// computes its dev shell. `base` is the revision the new worktree was created from, `None`
/// for an existing checkout (`--here`: nothing is evaluated). An error refuses the spawn.
pub fn prepare(cfg: &WorkerConfig, host: &str, repo: &Path, base: Option<&str>) -> Result<(), String> {
    let sandbox = crate::worker_sandbox::sandbox_dir(host).ok_or("no CDAMUX_HOME")?;
    let file = sandbox.join(FILE);
    match fs::remove_file(&file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("dev_shell: {}: {e}", file.display())),
        _ => {}
    }
    let Some(base) = base else { return Ok(()) };
    if !opted_in(cfg, repo) {
        return Ok(());
    }
    let Some(branch) = base.strip_prefix("origin/") else {
        return Err(format!(
            "dev_shell: the flake is only evaluated on a freshly fetched origin/<default>, not on {base}; \
             restore access to origin, or unset dev_shell for this project"
        ));
    };
    let work = crate::paths::cdamux_state_dir("devshell-src").ok_or("no CDAMUX_HOME")?.join(host);
    crate::nix_cache::wipe(&work).map_err(|e| format!("dev_shell: {}: {e}", work.display()))?;
    crate::paths::create_private_dir(&work).map_err(|e| format!("dev_shell: {e}"))?;
    let vars = evaluate(repo, branch, &work);
    // Nothing of the copy is kept (the store holds what the dev shell needs).
    let _ = crate::nix_cache::wipe(&work);
    let vars = vars.map_err(|e| format!("dev_shell: {e}"))?;
    crate::paths::create_private_dir(&sandbox).map_err(|e| format!("dev_shell: {e}"))?;
    let doc = serde_json::to_vec(&vars).map_err(|e| format!("dev_shell: {e}"))?;
    crate::state::write_atomic(&file, &doc).map_err(|e| format!("dev_shell: {e}"))
}

/// Render side (spawn and restore): add what [`prepare`] stored, only while the project at
/// `main` is still opted in.
pub fn add_to_run(run: &mut SandboxRun, cfg: &WorkerConfig, main: Option<&Path>, sandbox: &Path) {
    if !main.is_some_and(|m| crate::worker_optin::projects_of(cfg, m).any(|p| p.dev_shell)) {
        return;
    }
    let stored = fs::read(sandbox.join(FILE)).ok().and_then(|s| serde_json::from_slice::<Vec<(String, String)>>(&s).ok());
    run.env.extend(stored.unwrap_or_default());
}

/// Supervisor side: put the stored dirs in front of the pane's `PATH`.
pub fn merge_path(env: &mut Vec<(String, String)>) {
    let Some(i) = env.iter().position(|(k, _)| k == DEV_PATH) else { return };
    let (_, mut path) = env.remove(i);
    if let Some((_, host)) = env.iter().rev().find(|(k, _)| k == "PATH") {
        path = format!("{path}:{host}");
    }
    env.retain(|(k, _)| k != "PATH");
    env.push(("PATH".into(), path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_store_paths_of_path_and_home_variables_are_kept() {
        let var = |t: &str, v: &str| serde_json::json!({ "type": t, "value": v });
        let doc = serde_json::json!({ "variables": {
            "PATH": var("exported", "/nix/store/a-node/bin:/home/u/.ssh:rel:/nix/store/../../tmp:/nix/store/b-jdk/bin"),
            "JAVA_HOME": var("exported", "/nix/store/b-jdk"),
            "HOME": var("exported", "/homeless-shelter"),
            "CODEX_HOME": var("exported", "/tmp/x"),
            "LOCAL_HOME": var("var", "/nix/store/c"),
            "SECRET": var("exported", "/nix/store/d"),
            "shellHook": var("exported", "touch /tmp/pwned"),
        }});
        let mut got = pick(&doc.to_string()).unwrap();
        got.sort();
        assert_eq!(
            got,
            [
                (DEV_PATH.to_string(), "/nix/store/a-node/bin:/nix/store/b-jdk/bin".to_string()),
                ("JAVA_HOME".to_string(), "/nix/store/b-jdk".to_string()),
            ]
        );
        assert!(pick("{}").is_err() && pick("nope").is_err());

        let mut env = vec![("PATH".to_string(), "/usr/bin".to_string()), got[0].clone()];
        merge_path(&mut env);
        assert_eq!(env, [("PATH".to_string(), "/nix/store/a-node/bin:/nix/store/b-jdk/bin:/usr/bin".to_string())]);
    }

    #[test]
    fn nothing_is_evaluated_unless_opted_in_on_a_fresh_base() {
        let _home = crate::paths::TempHome::new();
        let t = tempfile::tempdir().unwrap();
        let repo = t.path().canonicalize().unwrap();
        assert!(crate::hermetic::Command::new("git").arg("-C").arg(&repo).args(["init", "-q"]).status().unwrap().success());
        fs::write(repo.join("flake.nix"), "{}").unwrap();
        let mut cfg = WorkerConfig::default();
        assert!(prepare(&cfg, "h", &repo, Some("origin/main")).is_ok(), "not opted in");
        cfg.projects.insert(repo.display().to_string(), crate::WorkerProject { dev_shell: true, ..Default::default() });
        assert!(prepare(&cfg, "h", &repo, None).is_ok(), "--here");
        let err = prepare(&cfg, "h", &repo, Some("main")).unwrap_err();
        assert!(err.contains("origin/<default>"), "{err}");
    }

    #[test]
    fn the_evaluated_copy_comes_from_the_remote_not_the_checkout() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let (origin, repo) = (root.join("origin"), root.join("repo"));
        let git = |dir: &Path, args: &[&str]| {
            let id = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
            let ok = crate::hermetic::Command::new("git").arg("-C").arg(dir).args(id).args(args).status().unwrap();
            assert!(ok.success(), "git {args:?}");
        };
        fs::create_dir(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        fs::write(origin.join("flake.nix"), "from the remote").unwrap();
        git(&origin, &["add", "."]);
        git(&origin, &["commit", "-qm", "c"]);
        git(&root, &["clone", "-q", "origin", "repo"]);
        fs::write(repo.join("flake.nix"), "tampered").unwrap();
        git(&repo, &["commit", "-qam", "local"]);
        git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        fetch_copy(&repo, "main", &root.join("copy"), &root).unwrap();
        assert_eq!(fs::read_to_string(root.join("copy/flake.nix")).unwrap(), "from the remote");
        assert!(!root.join("copy/.git").exists());
    }
}

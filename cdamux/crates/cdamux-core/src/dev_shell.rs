//! Dev shell of a sandboxed worker (#1036, ADR-028 amendment 2026-12-23): for a project opted
//! in with `dev_shell = true` in the host config, `nix print-dev-env` runs on the host at
//! spawn, on the fresh `origin/<default>` checkout, before the worker exists. Its shellHook
//! is not run. Only `PATH` and `*_HOME` entries under the Nix store are kept, in
//! `$CDAMUX_HOME/sandbox/<host>/devshell.json` (outside the worker's write set): restore
//! reads that file and never evaluates the flake again.

use std::fs;
use std::path::Path;

use crate::worker_sandbox::SandboxRun;
use crate::WorkerConfig;

const FILE: &str = "devshell.json";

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
        } else if name.ends_with("_HOME") && stored(&value) && !value.contains(':') {
            out.push((name.clone(), value.to_string()));
        }
    }
    Ok(out)
}

/// Is the project of `repo` (any of its checkouts) opted in?
fn opted_in(cfg: &WorkerConfig, repo: &Path) -> bool {
    crate::worker_optin::main_checkout(repo).is_some_and(|m| crate::worker_optin::projects_of(cfg, &m).any(|p| p.dev_shell))
}

/// Spawn side. Forgets what an earlier worker of `host` left, then, for an opted-in project,
/// computes the dev shell of `checkout`. `base` is the revision the new worktree was created
/// from, `None` for an existing checkout (`--here`: nothing is evaluated). An error refuses
/// the spawn.
pub fn prepare(cfg: &WorkerConfig, host: &str, repo: &Path, checkout: &Path, base: Option<&str>) -> Result<(), String> {
    let sandbox = crate::worker_sandbox::sandbox_dir(host).ok_or("no CDAMUX_HOME")?;
    let file = sandbox.join(FILE);
    let _ = fs::remove_file(&file);
    let Some(base) = base else { return Ok(()) };
    if !checkout.join("flake.nix").is_file() || !opted_in(cfg, repo) {
        return Ok(());
    }
    if !base.starts_with("origin/") {
        return Err(format!(
            "dev_shell: the flake is only evaluated on a freshly fetched origin/<default>, not on {base}; \
             restore access to origin, or unset dev_shell for this project"
        ));
    }
    let out = std::process::Command::new("nix")
        .args(["--extra-experimental-features", "nix-command flakes", "print-dev-env", "--json"])
        .args(["--no-write-lock-file", "--option", "accept-flake-config", "false"])
        .arg(checkout)
        .current_dir(checkout)
        .output()
        .map_err(|e| format!("dev_shell: cannot run nix: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let mut tail: Vec<&str> = err.lines().rev().take(8).collect();
        tail.reverse();
        return Err(format!("dev_shell: `nix print-dev-env` failed (fix the flake or unset dev_shell):\n{}", tail.join("\n")));
    }
    let vars = pick(&String::from_utf8_lossy(&out.stdout)).map_err(|e| format!("dev_shell: {e}"))?;
    crate::paths::create_private_dir(&sandbox).map_err(|e| format!("dev_shell: {e}"))?;
    let doc = serde_json::to_vec(&vars).map_err(|e| format!("dev_shell: {e}"))?;
    crate::state::write_atomic(&file, &doc).map_err(|e| format!("dev_shell: {e}"))
}

/// Render side (spawn and restore): add what [`prepare`] stored, if anything.
pub fn add_to_run(run: &mut SandboxRun, sandbox: &Path) {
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
        assert!(prepare(&cfg, "h", &repo, &repo, Some("origin/main")).is_ok(), "not opted in");
        cfg.projects.insert(repo.display().to_string(), crate::WorkerProject { dev_shell: true, ..Default::default() });
        assert!(prepare(&cfg, "h", &repo, &repo, None).is_ok(), "--here");
        let err = prepare(&cfg, "h", &repo, &repo, Some("main")).unwrap_err();
        assert!(err.contains("origin/<default>"), "{err}");
    }
}

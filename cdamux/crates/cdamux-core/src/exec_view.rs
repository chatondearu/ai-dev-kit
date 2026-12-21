//! What a Linux client needs to start inside the bubblewrap boundary (#686), derived from how
//! the host resolves its `PATH`, the client and the build tools: nothing is distro-specific.
//! A missing path is skipped.

use crate::worker_sandbox::{tool_roots_of, BUILD_TOOLS, SANDBOX_SECRET_PATHS};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

/// The program `argv` runs, past a leading `env [-u NAME] [NAME=value]…`.
pub fn program(argv: &[String]) -> Option<&str> {
    let mut words = argv.iter().map(String::as_str);
    let first = words.next()?;
    if first != "env" && !first.ends_with("/env") {
        return Some(first);
    }
    while let Some(w) = words.next() {
        if w == "-u" {
            words.next();
        } else if !w.starts_with('-') && !w.contains('=') {
            return Some(w);
        }
    }
    None
}

/// `name` as a shell finds it on `path`; a name with a `/` is itself.
pub fn find(name: &str, path: &OsStr) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    std::env::split_paths(path).filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| p.is_file())
}

/// Install roots of the client `name` (canonical), so that one installed anywhere (`/opt`,
/// `~/.local/share`, an npm prefix) is readable, and of the Homebrew trees it and the build
/// tools link against. Never a root holding a secret path.
pub fn exec_roots(name: Option<&str>, path: &OsStr, home: Option<&Path>) -> Vec<PathBuf> {
    let client = name.and_then(|n| find(n, path));
    let mut out = client.as_deref().map(|c| tool_roots_of(c, home)).unwrap_or_default();
    let tools = BUILD_TOOLS.iter().filter_map(|t| find(t, path)).chain(client);
    for real in tools.filter_map(|t| t.canonicalize().ok()) {
        let Some(cellar) = real.ancestors().find(|a| a.file_name().is_some_and(|n| n == "Cellar")) else { continue };
        let Some(prefix) = cellar.parent() else { continue };
        for dir in ["Cellar", "opt", "lib"].map(|d| prefix.join(d)) {
            if dir.is_dir() && !out.contains(&dir) {
                out.push(dir);
            }
        }
    }
    out
}

/// True when `real` (canonical) lies under a secret path of `home`: masked in the sandbox.
pub fn is_secret(real: &Path, home: &Path) -> bool {
    SANDBOX_SECRET_PATHS.iter().any(|s| real.starts_with(crate::sandbox_profile::canonical(&home.join(s))))
}

/// Every symlink met while resolving `path`, as `(target as written, link)`; each link path has
/// no symlink among its parents, so it can be recreated as is.
fn hops(path: &Path) -> Vec<(PathBuf, PathBuf)> {
    let split = |p: &Path| p.components().map(|c| c.as_os_str().to_os_string()).collect::<Vec<OsString>>();
    let mut todo: VecDeque<OsString> = split(path).into();
    let mut at = PathBuf::new();
    let mut out = Vec::new();
    while let Some(part) = todo.pop_front() {
        match Path::new(&part).components().next() {
            Some(Component::ParentDir) => {
                at.pop();
            }
            Some(Component::CurDir) | None => {}
            // `push` of the root replaces `at`.
            _ => {
                at.push(&part);
                let Ok(target) = std::fs::read_link(&at) else { continue };
                out.push((target.clone(), at.clone()));
                if out.len() > 40 {
                    break;
                }
                at.pop();
                for p in split(&target).into_iter().rev() {
                    todo.push_front(p);
                }
            }
        }
    }
    out
}

/// `(target, link)` symlinks the namespace lacks for the `path` dirs, the client `name` and the
/// build tools to resolve as on the host. Only for what ends inside `bound`, so the read set
/// does not grow; a link lexically inside a bound root already exists.
pub fn links(name: Option<&str>, path: &OsStr, bound: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
    let inside = |p: &Path| bound.iter().any(|r| p.starts_with(r));
    let dirs = std::env::split_paths(path).filter(|d| d.is_absolute());
    let bins = name.into_iter().chain(BUILD_TOOLS).filter_map(|n| find(n, path));
    let mut out: Vec<(PathBuf, PathBuf)> = Vec::new();
    for p in dirs.chain(bins) {
        if !p.canonicalize().is_ok_and(|real| inside(&real)) {
            continue;
        }
        for (target, link) in hops(&p) {
            if !inside(&link) && !out.iter().any(|(_, l)| *l == link) {
                out.push((target, link));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn exe(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn link(target: &Path, at: &Path) {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        symlink(target, at).unwrap();
    }

    fn root() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let r = t.path().canonicalize().unwrap();
        (t, r)
    }

    #[test]
    fn nixos_like_path_entries_are_recreated_down_to_the_store() {
        let (_t, r) = root();
        let (store, home) = (r.join("nix/store"), r.join("home/u"));
        exe(&store.join("claude-1/bin/claude"));
        link(&store.join("claude-1/bin/claude"), &store.join("system/sw/bin/claude"));
        link(&store.join("system"), &r.join("run/current-system"));
        // home-manager: `~/.nix-profile` -> profiles/profile -> profile-1-link -> store.
        std::fs::create_dir_all(store.join("profile/bin")).unwrap();
        let profiles = home.join(".local/state/nix/profiles");
        link(&store.join("profile"), &profiles.join("profile-1-link"));
        link(Path::new("profile-1-link"), &profiles.join("profile"));
        link(&profiles.join("profile"), &home.join(".nix-profile"));
        let path = std::env::join_paths([r.join("run/current-system/sw/bin"), home.join(".nix-profile/bin")]).unwrap();
        let got = links(Some("claude"), &path, std::slice::from_ref(&store));
        let want = [
            (store.join("system"), r.join("run/current-system")),
            (profiles.join("profile"), home.join(".nix-profile")),
            (PathBuf::from("profile-1-link"), profiles.join("profile")),
            (store.join("profile"), profiles.join("profile-1-link")),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn fhs_like_installs_are_bound_and_linked_without_widening() {
        let (_t, r) = root();
        let (home, usr) = (r.join("home/u"), r.join("usr"));
        // Native installer: `~/.local/bin/claude` -> `~/.local/share/claude/versions/2`.
        exe(&home.join(".local/share/claude/versions/2"));
        link(&home.join(".local/share/claude/versions/2"), &home.join(".local/bin/claude"));
        // npm global prefix, and a tool under `/opt` reached from `/usr/local/bin`.
        let pkg = home.join(".npm-global/lib/node_modules/codex/bin");
        exe(&pkg.join("codex"));
        link(Path::new("../lib/node_modules/codex/bin/codex"), &home.join(".npm-global/bin/codex"));
        exe(&r.join("opt/node/bin/node"));
        link(&r.join("opt/node/bin/node"), &usr.join("local/bin/node"));
        // Linuxbrew.
        let brew = r.join("linuxbrew");
        exe(&brew.join("Cellar/git/2/bin/git"));
        std::fs::create_dir_all(brew.join("lib")).unwrap();
        link(Path::new("../Cellar/git/2/bin/git"), &brew.join("bin/git"));
        let path = std::env::join_paths([home.join(".local/bin"), home.join(".npm-global/bin"), usr.join("local/bin"), brew.join("bin"), r.join("missing")]).unwrap();

        let roots = exec_roots(Some("claude"), &path, Some(&home));
        assert!(roots.contains(&home.join(".local/share/claude/versions")), "{roots:?}");
        assert!(roots.contains(&brew.join("Cellar")) && roots.contains(&brew.join("lib")), "{roots:?}");
        assert!(!roots.iter().any(|p| home.starts_with(p) || *p == home.join(".local") || *p == home.join(".local/share")), "{roots:?}");
        assert!(exec_roots(Some("codex"), &path, Some(&home)).contains(&home.join(".npm-global/lib/node_modules/codex")));

        // `usr` is a system root: its links exist already; `~/.local/bin` is a toolchain dir and
        // `tool_roots` binds Homebrew's `bin`.
        let bound: Vec<PathBuf> = [usr, home.join(".local/bin"), brew.join("bin")].into_iter().chain(roots).collect();
        assert!(links(Some("claude"), &path, &bound).is_empty());
        // Without `~/.local/bin` bound, the client's own link is recreated.
        let bound = [home.join(".local/share/claude/versions")];
        assert_eq!(links(Some("claude"), &path, &bound), [(bound[0].join("2"), home.join(".local/bin/claude"))]);
    }

    #[test]
    fn spawn_refuses_a_client_only_when_it_would_be_unreadable() {
        use crate::worker_sandbox::linux_client_refusal;
        let (_t, home) = root();
        exe(&home.join(".claude/local/claude"));
        exe(&home.join(".local/bin/claude"));
        let refusal = |dir: &str| linux_client_refusal("claude --x", home.join(dir).as_os_str(), Some(&home));
        assert!(refusal(".claude/local").unwrap().contains("cannot start"));
        assert_eq!(refusal(".local/bin"), None);
        assert_eq!(refusal("missing"), None);
    }

    #[test]
    fn the_program_is_found_past_env_and_secrets_are_told_apart() {
        let argv = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(program(&argv("claude --x")), Some("claude"));
        assert_eq!(program(&argv("env -u A B=1 /usr/bin/codex -a")), Some("/usr/bin/codex"));
        assert_eq!(program(&argv("env A=1")), None);
        assert!(is_secret(Path::new("/h/.claude/local/claude"), Path::new("/h")));
        assert!(!is_secret(Path::new("/h/.local/bin/claude"), Path::new("/h")));
    }
}

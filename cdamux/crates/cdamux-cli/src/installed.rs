//! Which commit is installed, and whether the local kit checkout has moved past it
//! (`--version`, `doctor`). Reads local Git objects only: no network.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Set by `build.rs`: a short hash, maybe with `-dirty`, or `unknown`.
const COMMIT: &str = env!("CDAMUX_COMMIT");

/// What follows `cdamux` in `cdamux --version`.
pub(crate) const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (commit ", env!("CDAMUX_COMMIT"), ")");

/// The kit lines of `cdamux doctor`: `(is a warning, line)`.
pub(crate) fn doctor_line() -> (bool, String) {
    match kit_checkout(|name| std::env::var_os(name)) {
        Some(kit) => compare(&kit, COMMIT),
        None => (false, "kit: no checkout found through an installed skill link, build not compared".into()),
    }
}

/// The checkout `install.sh` (or nix-maid) linked the skills from, whichever agent they were
/// linked into: `<skills dir>/cda-kanban` → `<kit>/skills/core/cda-kanban`.
fn kit_checkout(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |name: &str| env(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = var("HOME");
    let under_home = |dir: &str| home.as_ref().map(|h| h.join(dir));
    // The same directories as `skill_dir_for` in install.sh.
    let skills = [
        var("CLAUDE_CONFIG_DIR").or_else(|| under_home(".claude")),
        var("CURSOR_HOME").or_else(|| under_home(".cursor")),
        var("XDG_CONFIG_HOME").or_else(|| under_home(".config")).map(|d| d.join("opencode")),
        var("AGENTS_HOME").or_else(|| under_home(".agents")),
        var("GEMINI_HOME").or_else(|| under_home(".gemini")).map(|d| d.join("config")),
    ];
    skills.into_iter().flatten().find_map(|dir| {
        let skill = dir.join("skills/cda-kanban").canonicalize().ok()?;
        let kit = skill.ancestors().nth(3)?;
        // Without its own `.git` (a copy of the sources) git would answer for a parent repository.
        (kit.join("cdamux/Cargo.toml").is_file() && kit.join(".git").exists()).then(|| kit.to_path_buf())
    })
}

/// `built` against the `HEAD` of `kit`, counting only commits that touch `cdamux/`.
fn compare(kit: &Path, built: &str) -> (bool, String) {
    let at = kit.display();
    let hash = built.strip_suffix("-dirty").unwrap_or(built);
    // Not a hash (`unknown`, or anything odd passed at build time): never given to git.
    if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return (true, format!("warning: this build has no known commit, cannot tell whether {at} is newer"));
    }
    let range = format!("{hash}..HEAD");
    match git(kit, &["rev-list", "--count", &range, "--", "cdamux"]).and_then(|n| n.parse::<u32>().ok()) {
        Some(0) => (false, format!("kit: {at} has no cdamux/ commit newer than this build")),
        Some(n) => (true, format!("warning: {at} has {n} cdamux/ commit(s) newer than this build: reinstall cdamux")),
        None => (true, format!("warning: cannot compare this build ({hash}) with {at}: commit not found there")),
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        // A partial clone would otherwise download the missing commit.
        .env("GIT_NO_LAZY_FETCH", "1")
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cdamux_core::hermetic;

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = hermetic::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(dir: &Path, file: &str) -> String {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, file).unwrap();
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-q", "--no-verify", "-m", file]);
        run(dir, &["rev-parse", "--short=12", "HEAD"])
    }

    #[test]
    fn warns_only_for_newer_commits_under_cdamux() {
        let tmp = tempfile::tempdir().unwrap();
        let kit = tmp.path();
        run(kit, &["init", "-q"]);
        let built = commit(kit, "cdamux/a");
        commit(kit, "skills/b");
        assert!(!compare(kit, &built).0, "{:?}", compare(kit, &built));

        commit(kit, "cdamux/c");
        for built in [built.clone(), format!("{built}-dirty")] {
            let (warns, line) = compare(kit, &built);
            assert!(warns && line.contains("has 1 cdamux/ commit(s)"), "{line}");
        }
    }

    #[test]
    fn finds_the_checkout_through_any_agents_skill_link() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let kit = root.join("kit");
        std::fs::create_dir_all(kit.join("cdamux")).unwrap();
        std::fs::write(kit.join("cdamux/Cargo.toml"), "").unwrap();
        std::fs::create_dir_all(kit.join("skills/core/cda-kanban")).unwrap();
        // Linked for Cursor only: the lookup must not depend on one client.
        let skills = root.join("home/.cursor/skills");
        std::fs::create_dir_all(&skills).unwrap();
        std::os::unix::fs::symlink(kit.join("skills/core/cda-kanban"), skills.join("cda-kanban")).unwrap();

        let home = |name: &str| (name == "HOME").then(|| root.join("home").into_os_string());
        assert_eq!(kit_checkout(home), None, "a copy without .git is not a checkout");
        std::fs::create_dir(kit.join(".git")).unwrap();
        assert_eq!(kit_checkout(home), Some(kit.clone()));
        assert_eq!(kit_checkout(|_| None), None);
    }

    #[test]
    fn says_when_it_cannot_compare() {
        let tmp = tempfile::tempdir().unwrap();
        run(tmp.path(), &["init", "-q"]);
        commit(tmp.path(), "cdamux/a");
        let (warns, line) = compare(tmp.path(), "unknown");
        assert!(warns && line.contains("no known commit"), "{line}");
        let (warns, line) = compare(tmp.path(), "0123456789ab");
        assert!(warns && line.contains("commit not found"), "{line}");
    }
}

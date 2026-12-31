//! Records the commit the binary is built from, for `--version` and `doctor`.
//! `CDAMUX_COMMIT` wins (the Nix source has no `.git`), else the Git checkout, else `unknown`.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=CDAMUX_COMMIT");
    let commit = std::env::var("CDAMUX_COMMIT").ok().filter(|c| !c.is_empty()).or_else(from_git);
    let commit = commit.map_or_else(|| "unknown".to_string(), |c| short(&c));
    println!("cargo:rustc-env=CDAMUX_COMMIT={commit}");
}

/// 12 characters of the hash, keeping the `-dirty` mark.
fn short(commit: &str) -> String {
    let (hash, dirty) = match commit.strip_suffix("-dirty") {
        Some(hash) => (hash, "-dirty"),
        None => (commit, ""),
    };
    format!("{}{dirty}", hash.chars().take(12).collect::<String>())
}

fn from_git() -> Option<String> {
    // Sources unpacked inside someone else's repository must not take its commit.
    git(&["ls-files", "--error-unmatch", "Cargo.toml"])?;
    let head = git(&["rev-parse", "HEAD"])?;
    // Run again on a commit or switch, and on a source change (the dirty mark).
    let mut watched = vec!["../../crates".to_string(), "../../Cargo.toml".into(), "../../Cargo.lock".into()];
    watched.extend(["HEAD", "logs/HEAD"].iter().filter_map(|f| git(&["rev-parse", "--git-path", f])));
    for path in watched.iter().filter(|p| Path::new(p).exists()) {
        println!("cargo:rerun-if-changed={path}");
    }
    let dirty = git(&["status", "--porcelain", "--untracked-files=no", "--", "../.."])?;
    Some(if dirty.is_empty() { head } else { format!("{head}-dirty") })
}

/// Runs in the package directory (cargo's cwd for build scripts).
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

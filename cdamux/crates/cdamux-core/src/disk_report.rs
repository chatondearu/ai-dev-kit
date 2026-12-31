//! What a spawn refused for lack of space says: the five largest folders cdamux made, why each
//! is still there, and the one command that frees space. Read from cdamux state, tmux and git,
//! so it holds for any agent client.

use crate::collect::{ended, CollectMode, Facts, Use};
use crate::worktree_clean::{
    branch_name, clean_listed, dir_size, find_worktrees, format_bytes, is_linked_worktree, is_marked, CleanItem, PrState,
    Verdict,
};
use std::fs;
use std::path::{Path, PathBuf};

/// How many folders the refusal names.
const LISTED: usize = 5;
/// The command that frees space.
pub const CLEAN_COMMAND: &str = "cdamux worker clean";

pub struct Places<'a> {
    /// Where `worker spawn` creates worktrees: what `worker clean` scans.
    pub worktree_root: Option<&'a Path>,
    /// `<repo>/.orch/worktrees` of the spawn's repo (`cdamux run`), which it does not scan.
    pub run_worktrees: Option<&'a Path>,
    /// `$CDAMUX_HOME`: the sandbox and Codex folders of sessions.
    pub home: Option<&'a Path>,
}

enum Kind {
    Worktree,
    RunWorktree,
    /// A folder of the session with this host name.
    Session(String),
}

fn subdirs(dir: &Path) -> Vec<(String, PathBuf)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect()
}

/// The largest folders first.
fn largest(places: &Places<'_>) -> Vec<(u64, Kind, PathBuf)> {
    let mut all: Vec<(Kind, PathBuf)> = Vec::new();
    let worktrees = |root: Option<&Path>| root.map(find_worktrees).unwrap_or_default();
    all.extend(worktrees(places.worktree_root).into_iter().map(|p| (Kind::Worktree, p)));
    all.extend(worktrees(places.run_worktrees).into_iter().map(|p| (Kind::RunWorktree, p)));
    if let Some(home) = places.home {
        all.extend(subdirs(&home.join("sandbox")).into_iter().map(|(host, p)| (Kind::Session(host), p)));
        all.extend(subdirs(&home.join("codex")).into_iter().map(|(name, p)| {
            (Kind::Session(name.strip_suffix(".tmp").unwrap_or(&name).to_string()), p)
        }));
    }
    let mut sized: Vec<(u64, Kind, PathBuf)> = all.into_iter().map(|(k, p)| (dir_size(&p), k, p)).collect();
    sized.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    sized.truncate(LISTED);
    sized
}

fn worktree_why(item: Option<&CleanItem>, wt: &Path, facts: &Facts<'_>) -> String {
    let Some(item) = item else {
        // `worker clean` says nothing of this one: why it does not look at it.
        return if !is_linked_worktree(wt) || branch_name(wt).is_none() {
            "not on a branch of a linked worktree, never touched".into()
        } else if !is_marked(wt) {
            // The pass marks every worktree an agent ran in, so this one is nobody's.
            "not created by cdamux, never touched".into()
        } else if facts.sessions.is_none() {
            "tmux sessions unreadable".into()
        } else {
            match facts.use_of(wt) {
                Use::Live => "session live".into(),
                Use::Resumable => "worker resumable".into(),
                Use::Failed => "failed worker, kept 7 days".into(),
                Use::Finished | Use::Unowned => "no build folder to remove, and no finished worker owns it".into(),
            }
        };
    };
    let stays = item.stays.as_ref().map(|s| format!(": {s}")).unwrap_or_default();
    match item.verdict {
        Verdict::Clean(why) if item.whole.is_some() => format!("`worker clean` removes it ({why})"),
        Verdict::Clean(_) => format!("`worker clean` frees its build folders ({}), the rest stays{stays}", format_bytes(item.bytes())),
        Verdict::Keep(why) => format!("{why}{stays}"),
    }
}

/// Does `worker clean` still have something to empty in this folder of an ended session? A
/// sandbox folder: its temp folder or Nix cache; a `<host>.tmp`: all of it; else nothing.
fn emptiable(dir: &Path) -> bool {
    let filled = |d: PathBuf| fs::read_dir(d).is_ok_and(|mut r| r.next().is_some());
    if dir.parent().is_some_and(|p| p.ends_with("sandbox")) {
        filled(dir.join("tmp")) || filled(dir.join("nix-cache"))
    } else {
        dir.extension().is_some_and(|e| e == "tmp") && filled(dir.to_path_buf())
    }
}

fn session_why(home: &Path, host: &str, dir: &Path, facts: &Facts<'_>) -> String {
    let Some(sessions) = facts.sessions else {
        return "tmux sessions unreadable".into();
    };
    if sessions.iter().any(|(n, _)| n == host) {
        "session live".into()
    } else if facts.resumable.iter().any(|r| r.name == host) {
        "worker resumable".into()
    } else if !emptiable(dir) {
        "only the client home (transcripts) is left, `worker clean` frees nothing here".into()
    } else if ended(home, host, facts) {
        "session ended: `worker clean` empties its temp folder and Nix cache, the client home stays".into()
    } else {
        "its checkout is in use or unknown".into()
    }
}

/// The text appended to the refusal. `held` is why the command would remove nothing today.
pub fn disk_report(
    places: &Places<'_>,
    patterns: &[String],
    facts: &Facts<'_>,
    pr_lookup: &dyn Fn(&Path, &str) -> PrState,
    held: Option<&str>,
) -> String {
    let top = largest(places);
    // Only the listed worktrees are judged: `gh` is asked a handful of times at most.
    let judged: Vec<PathBuf> =
        top.iter().filter(|(_, k, _)| matches!(k, Kind::Worktree)).map(|(_, _, p)| p.clone()).collect();
    let never = || -> crate::collect::Snapshot { unreachable!("a dry run removes nothing, so never looks again") };
    let items = clean_listed(judged, patterns, true, facts, pr_lookup, &never);
    let mut out = String::new();
    if !top.is_empty() {
        out.push_str("\nLargest folders:");
    }
    for (bytes, kind, path) in &top {
        let why = match kind {
            Kind::Worktree => worktree_why(items.iter().find(|i| &i.worktree == path), path, facts),
            Kind::RunWorktree => "`cdamux run` worktree, `worker clean` does not scan it (`cdamux run cleanup`)".into(),
            Kind::Session(host) => places.home.map_or_else(String::new, |h| session_why(h, host, path, facts)),
        };
        out.push_str(&format!("\n  {}  {}  ({why})", format_bytes(*bytes), path.display()));
    }
    out.push_str(&format!("\nFree space with:\n  {CLEAN_COMMAND}"));
    if let Some(held) = held {
        out.push_str(&format!("\n({held})"));
    }
    out
}

/// Why `worker clean` would remove nothing now, from `[worktrees].collect` and the first-week
/// stamp in `logs`. Reads only: the week starts with the first pass, not with a refusal.
pub fn held_back(mode: CollectMode, logs: Option<&Path>, now: u64) -> Option<String> {
    match mode {
        CollectMode::Off => Some("[worktrees].collect = \"off\": it removes nothing until that changes".into()),
        CollectMode::DryRun => Some("[worktrees].collect = \"dry-run\": it only lists until that changes".into()),
        CollectMode::Auto => {
            let first = logs
                .and_then(|d| fs::read_to_string(d.join(crate::collect::FIRST_PASS_STAMP)).ok())
                .and_then(|s| s.trim().parse::<u64>().ok());
            match first.map(|f| f.saturating_add(crate::collect::DRY_RUN_SECS)) {
                None => Some("its first week on a host only lists, nothing is removed yet".into()),
                Some(end) if now < end => Some(format!(
                    "first-week dry run: nothing is removed for {} more day(s)",
                    (end - now).div_ceil(86_400)
                )),
                Some(_) => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::AgentFact;

    fn git(dir: &Path, args: &[&str]) {
        let out = crate::hermetic::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn fill(dir: &Path, kib: usize) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("big"), vec![1u8; kib * 1024]).unwrap();
    }

    #[test]
    fn five_largest_folders_with_their_reason_and_one_command() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        let (main, root, home) = (t.join("main"), t.join("root"), t.join("cdh"));
        fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        fs::write(main.join(".gitignore"), "target/\n").unwrap();
        git(&main, &["add", ".gitignore"]);
        git(&main, &["commit", "-q", "-m", "init"]);
        let add = |name: &str, kib: usize| {
            let wt = root.join("run").join(name);
            git(&main, &["worktree", "add", "-q", "-b", name, wt.to_str().unwrap()]);
            fill(&wt.join("target"), kib);
            wt
        };
        let (live, hand, small) = (add("live", 900), add("hand", 700), add("small", 16));
        // As `worker spawn` leaves them; `hand` was made by hand.
        for wt in [&live, &small] {
            crate::worktree_clean::mark_managed(wt).unwrap();
        }
        fill(&home.join("sandbox/c-live/tmp"), 800);
        fill(&home.join("sandbox/c-gone/tmp"), 600);
        fs::write(
            home.join("sandbox/c-gone/spec.json"),
            serde_json::json!({ "worktree": t.join("gone") }).to_string(),
        )
        .unwrap();
        fill(&home.join("codex/c-x.tmp"), 500);

        let sessions = [("c-live".to_string(), live.clone())];
        let agents: [AgentFact; 0] = [];
        let facts = Facts { agents: &agents, resumable: &[], sessions: Some(&sessions), spawn_root: Some(&root) };
        let places = Places { worktree_root: Some(&root), run_worktrees: None, home: Some(&home) };
        let out = disk_report(&places, &["target".into()], &facts, &|_, _| PrState::None, None);
        let lines: Vec<&str> = out.lines().filter(|l| l.starts_with("  ") && l.contains('(')).collect();
        assert_eq!(lines.len(), 5, "{out}");
        for (line, (path, why)) in lines.iter().zip([
            (live, "session live"),
            (home.join("sandbox/c-live"), "session live"),
            (hand, "not created by cdamux"),
            (home.join("sandbox/c-gone"), "session ended"),
            (home.join("codex/c-x.tmp"), "checkout is in use or unknown"),
        ]) {
            assert!(line.contains(&path.display().to_string()) && line.contains(why), "{why}: {out}");
        }
        assert!(!out.contains(&small.display().to_string()), "{out}");
        assert!(out.ends_with("Free space with:\n  cdamux worker clean"), "{out}");
        assert_eq!(out.matches("Free space with").count(), 1);
        // Once emptied, the same folder no longer promises anything.
        fs::remove_file(home.join("sandbox/c-gone/tmp/big")).unwrap();
        fill(&home.join("sandbox/c-gone/home"), 600);
        let out = disk_report(&places, &["target".into()], &facts, &|_, _| PrState::None, None);
        assert!(out.contains("sandbox/c-gone  (only the client home"), "{out}");
    }

    #[test]
    fn the_refusal_says_when_the_command_would_remove_nothing() {
        let t = tempfile::tempdir().unwrap();
        let week = crate::collect::DRY_RUN_SECS;
        assert!(held_back(CollectMode::Off, None, 0).unwrap().contains("off"));
        assert!(held_back(CollectMode::DryRun, None, 0).unwrap().contains("dry-run"));
        assert!(held_back(CollectMode::Auto, Some(t.path()), 0).unwrap().contains("first week"));
        assert!(!t.path().join(crate::collect::FIRST_PASS_STAMP).exists(), "a refusal starts no week");
        fs::write(t.path().join(crate::collect::FIRST_PASS_STAMP), "100").unwrap();
        assert!(held_back(CollectMode::Auto, Some(t.path()), 101).unwrap().contains("7 more day"));
        assert_eq!(held_back(CollectMode::Auto, Some(t.path()), 100 + week), None);
    }
}

//! `cdamux run --watch`: one Ready-pickup tick (ADR-002 poller, ported from the former bash poller;
//! ADR-015 decision 1: it runs under the global orchestrator, no daemon).
//!
//! A tick lists the Ready cards, orders them by priority, drops what is not eligible
//! (open PR, held by an open blocker, no resolvable spec, claimed by another watcher) and
//! claims up to `cap` of the rest with a lease, so two concurrent ticks never start one issue.
//! Every card that does not start has a reason. Starting (queue + drain) is the caller's.

use crate::task;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Lease of a claim (`ORCH_WATCH_LEASE_SECS`): longer than a run, so a live worker's card is
/// never taken; a crashed watcher frees it on expiry.
pub const LEASE_SECS: u64 = 6 * 3600;

pub struct Card {
    pub id: String,
    pub title: String,
    pub priority: String,
    pub github_issue: Option<u64>,
}

/// What a tick reads from the outside world; tests swap it.
pub trait Host {
    /// Ready cards, in board order.
    fn ready(&self) -> Result<Vec<Card>, String>;
    /// Why `id` must not start (open PR, open blocker, ready-for-human), fail closed.
    fn gate(&self, id: &str) -> Option<String>;
    /// A spec `cdamux run` can resolve, or the missing piece.
    fn spec(&self, id: &str) -> Result<(), String>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Start,
    Skip(String),
}

pub struct Opts<'a> {
    pub cap: usize,
    /// Report only: nothing is claimed.
    pub dry: bool,
    pub owner: &'a str,
    pub lease_secs: u64,
}

/// `P0` < `P1` < ...; a card without one comes last.
fn rank(priority: &str) -> u32 {
    priority.strip_prefix('P').and_then(|n| n.parse().ok()).unwrap_or(u32::MAX)
}

/// One pass over the Ready cards: `(id, outcome)` in start order, `Start` rows first.
pub fn tick(h: &dyn Host, o: &Opts) -> Result<Vec<(String, Outcome)>, String> {
    let mut cards = h.ready()?;
    cards.sort_by_key(|c| rank(&c.priority));
    let (mut rows, mut started) = (vec![], 0);
    for c in cards {
        let skip = |why: String| (c.id.clone(), Outcome::Skip(why));
        if let Some(why) = h.gate(&c.id) {
            rows.push(skip(why));
        } else if let Err(why) = h.spec(&c.id) {
            rows.push(skip(format!("no spec: {why}")));
        } else if started >= o.cap {
            rows.push(skip(format!("cap {} reached", o.cap)));
        } else if o.dry {
            started += 1;
            rows.push((c.id.clone(), Outcome::Start));
        } else {
            match task::claim_card(&c.id, &c.title, c.github_issue, o.owner, o.lease_secs) {
                Ok(_) => {
                    started += 1;
                    rows.push((c.id.clone(), Outcome::Start));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => rows.push(skip("claimed by another watcher".into())),
                Err(e) => rows.push(skip(format!("claim failed: {e}; fail closed"))),
            }
        }
    }
    rows.sort_by_key(|(_, o)| *o != Outcome::Start);
    Ok(rows)
}

/// The real host: `foam-board.sh`, `gh` and the spec resolution of `cdamux run`.
pub struct GhHost {
    pub repo: PathBuf,
    board: PathBuf,
    slug: String,
}

impl GhHost {
    pub fn new(repo: &Path) -> Result<Self, String> {
        let board = board_script(repo).ok_or("foam-board.sh not found (install the cda-kanban skill)")?;
        let slug = gh(repo, &["repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"])
            .map(|s| s.trim().to_string())
            .filter(|s| s.contains('/'))
            .ok_or("not a GitHub repo (or gh not authed)")?;
        Ok(Self { repo: repo.to_path_buf(), board, slug })
    }
}

/// `ORCH_FOAM_BOARD` (legacy `ORCH_GH_BOARD`), the repo's own copy, then the installed skill.
pub(crate) fn board_script(repo: &Path) -> Option<PathBuf> {
    let env = ["ORCH_FOAM_BOARD", "ORCH_GH_BOARD"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    let home = std::env::var("HOME").unwrap_or_default();
    env.map(PathBuf::from)
        .into_iter()
        .chain([
            repo.join("skills/core/cda-kanban/scripts/foam-board.sh"),
            Path::new(&home).join(".claude/skills/cda-kanban/scripts/foam-board.sh"),
            Path::new(&home).join(".cursor/skills/cda-kanban/scripts/foam-board.sh"),
        ])
        .find(|p| p.is_file())
}

fn gh(dir: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("gh").current_dir(dir).env_remove("GH_REPO").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

impl Host for GhHost {
    fn ready(&self) -> Result<Vec<Card>, String> {
        let o = Command::new("bash")
            .arg(&self.board)
            .args(["list-ready", "--json"])
            .current_dir(&self.repo)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("list-ready failed: {e}"))?;
        if !o.status.success() {
            return Err("list-ready failed".into());
        }
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).map_err(|e| format!("list-ready: bad JSON: {e}"))?;
        let s = |c: &serde_json::Value, k: &str| c[k].as_str().unwrap_or_default().to_string();
        Ok(v.as_array()
            .map(|a| {
                a.iter()
                    .map(|c| Card {
                        id: s(c, "id"),
                        title: s(c, "title"),
                        priority: s(c, "priority"),
                        github_issue: c["github_issue"].as_str().and_then(|n| n.parse().ok()),
                    })
                    .filter(|c| !c.id.is_empty())
                    .collect()
            })
            .unwrap_or_default())
    }

    fn gate(&self, id: &str) -> Option<String> {
        let numeric = id.chars().all(|c| c.is_ascii_digit());
        if numeric {
            let labels = gh(&self.repo, &["issue", "view", id, "--repo", &self.slug, "--json", "labels"])
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|v| v["labels"].as_array().cloned());
            let Some(labels) = labels else {
                return Some("labels lookup failed; fail closed".into());
            };
            if labels.iter().any(|l| l["name"] == "triage:ready-for-human") {
                return Some("ready-for-human".into());
            }
            if let Some((_, why)) = crate::queue::gh_held(&self.slug, &[id.to_string()]).into_iter().next() {
                return Some(crate::queue::held_phrase(&why));
            }
        }
        let branch = crate::run_issue_host::branch_of(id);
        let prs = gh(&self.repo, &["pr", "list", "--repo", &self.slug, "--head", &branch, "--state", "open", "--json", "number"])
            .and_then(|r| serde_json::from_str::<serde_json::Value>(&r).ok())
            .and_then(|v| v.as_array().map(Vec::len));
        match prs {
            None => Some("open-PR lookup failed; fail closed".into()),
            Some(0) => None,
            Some(_) => Some(format!("open PR on {branch}")),
        }
    }

    fn spec(&self, id: &str) -> Result<(), String> {
        let comments = id.chars().all(|c| c.is_ascii_digit()).then(|| crate::task_pick::gh_comments(&self.repo, id));
        crate::task_pick::pick(&self.repo, None, id, "HEAD", comments).map(|_| ()).map_err(|p| p.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::TempHome;
    use std::collections::HashMap;

    /// The five-card fixture: priorities out of order, one blocked, one without a spec.
    struct Fixture;

    impl Host for Fixture {
        fn ready(&self) -> Result<Vec<Card>, String> {
            let card = |id: &str, p: &str| Card { id: id.into(), title: format!("card {id}"), priority: p.into(), github_issue: None };
            Ok(vec![card("late", "P2"), card("blocked", "P0"), card("nospec", "P0"), card("urgent", "P0"), card("next", "P1")])
        }

        fn gate(&self, id: &str) -> Option<String> {
            match id {
                "blocked" => Some("blocked by open #5".into()),
                _ => None,
            }
        }

        fn spec(&self, id: &str) -> Result<(), String> {
            if id == "nospec" { Err("no plan, brief or card".into()) } else { Ok(()) }
        }
    }

    fn opts(owner: &str, dry: bool) -> Opts<'_> {
        Opts { cap: 2, dry, owner, lease_secs: 60 }
    }

    fn table(rows: Vec<(String, Outcome)>) -> HashMap<String, Outcome> {
        rows.into_iter().collect()
    }

    #[test]
    fn two_eligible_start_in_priority_order_and_every_other_card_has_a_reason() {
        TempHome::with(|_| {
            let rows = tick(&Fixture, &opts("w1", false)).unwrap();
            let started: Vec<&str> = rows.iter().filter(|(_, o)| *o == Outcome::Start).map(|(i, _)| i.as_str()).collect();
            assert_eq!(started, ["urgent", "next"]);
            let t = table(rows);
            assert_eq!(t["blocked"], Outcome::Skip("blocked by open #5".into()));
            assert_eq!(t["nospec"], Outcome::Skip("no spec: no plan, brief or card".into()));
            assert_eq!(t["late"], Outcome::Skip("cap 2 reached".into()));
        });
    }

    #[test]
    fn dry_run_claims_nothing() {
        TempHome::with(|_| {
            let rows = tick(&Fixture, &opts("w1", true)).unwrap();
            assert_eq!(rows.iter().filter(|(_, o)| *o == Outcome::Start).count(), 2);
            assert!(task::Tasks::load().tasks.is_empty());
        });
    }

    #[test]
    fn two_concurrent_ticks_start_each_issue_once() {
        TempHome::with(|_| {
            let (a, b) = std::thread::scope(|s| {
                let a = s.spawn(|| tick(&Fixture, &Opts { cap: 5, ..opts("w1", false) }).unwrap());
                let b = s.spawn(|| tick(&Fixture, &Opts { cap: 5, ..opts("w2", false) }).unwrap());
                (a.join().unwrap(), b.join().unwrap())
            });
            let mut started: Vec<String> =
                a.into_iter().chain(b).filter(|(_, o)| *o == Outcome::Start).map(|(i, _)| i).collect();
            started.sort();
            assert_eq!(started, ["late", "next", "urgent"]);
        });
    }
}

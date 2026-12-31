//! The merged PRs of `cdamux measures` and, for each, how long its ticket waited since it
//! became ready. A ticket is a `foam/board` card (moved by git, or through Fluffmind) or a
//! GitHub issue. A PR with no known ready date is counted as unknown, never left out.

use crate::measures::{parse_day, parse_time, repo_key, week_name};
use crate::merge::run_in;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Most merged PRs read per repo; a full answer makes the count a lower bound.
const PR_LIMIT: usize = 500;
/// A ticket must have been ready this long before the merge: a rebase merge dates the PR's
/// own commits at the merge, so a card the PR itself made ready does not count.
const READY_MARGIN_S: i64 = 60;
const BOARD: &str = "foam/board/";

/// One merged PR.
#[derive(Debug, Clone)]
pub(crate) struct Pr {
    pub repo: String,
    pub number: u64,
    pub merged: i64,
    pub lines: Option<u64>,
    pub files: Option<u64>,
    /// Changes something outside `foam/`, so it has a ready-to-merged delay, known or not.
    pub code: bool,
    pub delay: Option<i64>,
    /// The repo dates moves late (Fluffmind): the delay may be longer.
    pub low: bool,
}

/// What a PR says it delivers.
#[derive(Default)]
struct Tickets {
    /// Card path → whether the PR changes the card file.
    cards: BTreeMap<String, bool>,
    /// Closed issues with no card, by URL.
    issues: Vec<String>,
}

/// The default branch of a checkout, as last fetched.
struct Board<'a> {
    repo: &'a Path,
    branch: &'static str,
    /// Cards move through Fluffmind (`.fluffmind.toml`): git dates a move late.
    mapped: bool,
}

impl Board<'_> {
    fn git(&self, args: &[&str]) -> Option<String> {
        let out = run_in(self.repo, "git", args);
        (out.ok && !out.stdout.trim().is_empty()).then(|| out.stdout.trim().to_string())
    }

    fn status_before(&self, card: &str, merged: i64) -> Option<String> {
        let before = format!("--before=@{}", merged - READY_MARGIN_S);
        let at = self.git(&["log", "-1", "--format=%H", &before, self.branch, "--", card])?;
        field(&self.git(&["show", &format!("{at}:{card}")])?, "status")
    }

    /// Seconds the epoch had when `card` first became `ready`. Through Fluffmind the move
    /// writes `updated` and is committed later: the end of that day, if earlier, wins.
    fn card_ready(&self, card: &str) -> Option<i64> {
        let log = self.git(&["log", "--reverse", "--format=%H %ct", "-G^status: ready", self.branch, "--", card])?;
        let (sha, time) = log.lines().next()?.split_once(' ')?;
        let committed: i64 = time.parse().ok()?;
        let updated = |rev: String| field(&self.git(&["show", &format!("{rev}:{card}")])?, "updated");
        let moved = self
            .mapped
            .then(|| updated(sha.to_string()))
            .flatten()
            // A commit that left `updated` alone did not record a move with it.
            .filter(|day| updated(format!("{sha}^")).as_ref() != Some(day))
            .and_then(|day| parse_day(&day))
            .map(|day| (day as i64 + 1) * 86_400 - 1);
        Some(moved.map_or(committed, |m| m.min(committed)))
    }

    fn cards_of_issue(&self, number: u64) -> Vec<String> {
        let line = format!("^github_issue: {number}$");
        let found = self.git(&["grep", "-l", "-E", &line, self.branch, "--", BOARD]).unwrap_or_default();
        found.lines().filter_map(|l| Some(l.split_once(':')?.1.to_string())).collect()
    }

    /// The first time a `ready…` label was put on the issue at `url`.
    fn issue_ready(&self, url: &str) -> Option<i64> {
        let path = format!("repos/{}/events", url.split_once("github.com/")?.1);
        let out = run_in(self.repo, "gh", &["api", &path, "--paginate", "--jq",
            r#".[] | select(.event == "labeled") | "\(.created_at) \(.label.name)""#]);
        if !out.ok {
            return None;
        }
        out.stdout
            .lines()
            .filter_map(|l| l.split_once(' '))
            .filter(|(_, label)| label.rsplit(':').next().is_some_and(|l| l.trim().starts_with("ready")))
            .filter_map(|(at, _)| parse_time(at))
            .min()
    }

    fn tickets(&self, pr: &Value, files: &[&str]) -> Tickets {
        let mut out = Tickets::default();
        for card in files.iter().filter(|f| f.starts_with(BOARD) && f.ends_with(".md")) {
            out.cards.insert((*card).to_string(), true);
        }
        // A PR of a mapped repo cannot change a card: a `Card:` line of its body names it.
        // Any other mention is only a reference.
        if self.mapped {
            let lines = pr["body"].as_str().unwrap_or_default().lines();
            let named = lines.filter_map(|l| l.trim_start_matches([' ', '-', '*']).strip_prefix("Card"));
            for line in named.filter_map(|l| l.trim_start_matches('*').strip_prefix(':')) {
                for after in line.split(BOARD).skip(1) {
                    let id: String = after.chars().take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).collect();
                    let id = id.trim_end_matches('.').trim_end_matches(".md");
                    if !id.is_empty() {
                        out.cards.entry(format!("{BOARD}{id}.md")).or_insert(false);
                    }
                }
            }
        }
        // Cards carry the issue numbers of this repo only.
        let own = pr["url"].as_str().and_then(|u| Some(u.split_once("/pull/")?.0));
        for issue in pr["closingIssuesReferences"].as_array().into_iter().flatten() {
            let (Some(number), Some(url)) = (issue["number"].as_u64(), issue["url"].as_str()) else { continue };
            let here = own.is_some_and(|own| url.split_once("/issues/").is_some_and(|(repo, _)| repo == own));
            let cards = if here { self.cards_of_issue(number) } else { Vec::new() };
            if cards.is_empty() {
                out.issues.push(url.to_string());
            }
            for card in cards {
                out.cards.entry(card).or_insert(false);
            }
        }
        out
    }

    /// The longest wait among the tickets this PR delivers first; `None` when there is none,
    /// or when one of them has no ready date: it may be the longest.
    fn delay(&self, tickets: &Tickets, merged: i64, delivered: &mut BTreeSet<String>) -> Option<i64> {
        let mut waits: Vec<(&String, Option<i64>)> = Vec::new();
        let since = |ready: Option<i64>| ready.map(|r| merged - r).filter(|w| *w >= READY_MARGIN_S);
        for (card, in_pr) in &tickets.cards {
            // A card the PR changes was still waiting; one it only names may already show
            // `in-review`.
            let open = match self.status_before(card, merged).as_deref() {
                Some("ready" | "in-progress") => true,
                Some("done") => false,
                _ => !in_pr,
            };
            if open && !delivered.contains(card) {
                waits.push((card, since(self.card_ready(card))));
            }
        }
        for url in tickets.issues.iter().filter(|u| !delivered.contains(*u)) {
            waits.push((url, since(self.issue_ready(url))));
        }
        delivered.extend(waits.iter().map(|(key, _)| (*key).clone()));
        waits.into_iter().map(|(_, wait)| wait).collect::<Option<Vec<_>>>()?.into_iter().max()
    }
}

/// `key: value` of a card's front matter.
fn field(card: &str, key: &str) -> Option<String> {
    let value = card.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?.trim();
    Some(value.trim_matches(['"', '\'']).to_string()).filter(|v| !v.is_empty())
}

/// Merged PRs of `repo` since the Monday `from`, and whether the list was cut. The four
/// weeks before are read too, so a ticket they delivered is not counted again.
pub(crate) fn merged_prs(repo: &Path, from: u64) -> Result<(Vec<Pr>, bool), String> {
    let (limit, search) = (PR_LIMIT.to_string(), format!("merged:>={}", week_name(from.saturating_sub(28))));
    let out = run_in(repo, "gh", &["pr", "list", "--state", "merged", "--limit", &limit, "--search", &search,
        "--json", "number,url,mergedAt,additions,deletions,changedFiles,files,body,closingIssuesReferences"]);
    if !out.ok {
        return Err(out.stderr.lines().last().unwrap_or("gh failed").trim().to_string());
    }
    let list: Vec<Value> = serde_json::from_str(&out.stdout).map_err(|e| format!("gh answer unreadable: {e}"))?;
    let cut = list.len() >= PR_LIMIT;
    let branch = if run_in(repo, "git", &["rev-parse", "--verify", "-q", "origin/HEAD"]).ok { "origin/HEAD" } else { "HEAD" };
    let board = Board { repo, branch, mapped: repo.join(".fluffmind.toml").is_file() };
    let mut prs: Vec<(Pr, &Value)> = list
        .iter()
        .filter_map(|v| {
            let pr = Pr {
                repo: repo_key(repo),
                number: v["number"].as_u64()?,
                merged: parse_time(v["mergedAt"].as_str()?)?,
                lines: v["additions"].as_u64().zip(v["deletions"].as_u64()).map(|(a, d)| a + d),
                files: v["changedFiles"].as_u64(),
                code: true,
                delay: None,
                low: board.mapped,
            };
            Some((pr, v))
        })
        .collect();
    prs.sort_by_key(|(p, _)| p.merged);
    let mut delivered = BTreeSet::new();
    for (pr, v) in &mut prs {
        let files: Vec<&str> = v["files"].as_array().into_iter().flatten().filter_map(|f| f["path"].as_str()).collect();
        // GitHub lists the first 100 files: past that, nothing says what the PR delivers.
        let cut_files = pr.files.is_some_and(|n| n > files.len() as u64);
        pr.code = cut_files || files.is_empty() || files.iter().any(|f| !f.starts_with("foam/"));
        if pr.code {
            let delay = board.delay(&board.tickets(v, &files), pr.merged, &mut delivered);
            pr.delay = delay.filter(|_| !cut_files);
        }
    }
    let since = (from * 86_400) as i64;
    Ok((prs.into_iter().map(|(p, _)| p).filter(|p| p.merged >= since).collect(), cut))
}

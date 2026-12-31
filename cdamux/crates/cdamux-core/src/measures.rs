//! Weekly factory measures (`cdamux measures`, factory slice 0.3): merged PRs, human
//! interventions, cost, ready-to-merged delay, review rounds and diff size. Merged PRs and
//! their sizes come from `gh`, the card `ready` times from git (ADR-016), the rest from the
//! event log. What the log knows is kept per week in `$CDAMUX_HOME/measures/`, written
//! before retention can prune it. A value nothing recorded is `unknown`, never zero; a sum
//! that may miss entries is `>=`.

use crate::log;
use crate::merge::run_in;
use crate::proj::utc_day;
use crate::usage::{Unit, Usage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const DAY_MS: u64 = 86_400_000;
/// Most merged PRs read per repo; a full answer makes the count a lower bound.
const PR_LIMIT: usize = 500;
/// A card must have been `ready` this long before the merge: a rebase merge dates the PR's
/// own commits at the merge, so a card the PR itself made ready does not count.
const READY_MARGIN_S: i64 = 60;

/// What the event log says about one repo during one week.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    /// Recorded human actions: `say`, a typed answer, a `--no-verdict` order.
    #[serde(default)]
    pub interventions: u64,
    /// Per unit, never converted; `tokens` when no amount was reported.
    #[serde(default)]
    pub cost: BTreeMap<String, f64>,
    /// Agents or runs that reported neither a token nor an amount.
    #[serde(default)]
    pub unreported: u64,
    /// Reviewer verdicts per PR number.
    #[serde(default)]
    pub rounds: BTreeMap<String, u64>,
}

impl Facts {
    fn add(&mut self, o: &Facts) {
        self.interventions += o.interventions;
        self.unreported += o.unreported;
        for (u, a) in &o.cost {
            *self.cost.entry(u.clone()).or_default() += a;
        }
        for (pr, n) in &o.rounds {
            *self.rounds.entry(pr.clone()).or_default() += n;
        }
    }
}

/// `measures/<monday>.json`. Repo keys are main checkout paths; `""` = no repo known.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Week {
    pub v: u32,
    pub week: String,
    /// The log held the whole week when this was computed.
    pub covered: bool,
    pub repos: BTreeMap<String, Facts>,
}

/// Days since 1970-01-01 of `YYYY-MM-DD`.
pub fn parse_day(s: &str) -> Option<u64> {
    let mut p = s.split('-');
    let (y, m, d): (i64, i64, i64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    if p.next().is_some() || !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let yoe = y % 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let day = u64::try_from(y / 400 * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468).ok()?;
    (utc_day(day * DAY_MS) == s).then_some(day)
}

/// The Monday on or before `day` (1970-01-01 was a Thursday).
fn monday(day: u64) -> u64 {
    day.saturating_sub((day + 3) % 7)
}

fn week_name(monday: u64) -> String {
    utc_day(monday * DAY_MS)
}

/// Seconds of a GitHub `2026-12-31T10:20:30Z`.
fn parse_time(s: &str) -> Option<i64> {
    let (date, time) = s.strip_suffix('Z')?.split_once('T')?;
    let mut t = time.split(':').map(|x| x.parse::<i64>().ok());
    let (h, m, sec) = (t.next()??, t.next()??, t.next()??);
    Some(parse_day(date)? as i64 * 86_400 + h * 3600 + m * 60 + sec)
}

/// The main checkout of `path` (a repo, a worktree or a directory inside one), read from the
/// files alone: this runs on the log append path.
pub fn repo_key(path: &Path) -> String {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    for dir in path.ancestors() {
        let git = dir.join(".git");
        if git.is_dir() {
            return dir.display().to_string();
        }
        if let Ok(text) = std::fs::read_to_string(&git) {
            let target = text.trim().strip_prefix("gitdir: ").unwrap_or_default();
            return match target.split_once("/.git/worktrees/") {
                Some((main, _)) => main.to_string(),
                None => dir.display().to_string(),
            };
        }
    }
    path.display().to_string()
}

/// Agent id → repo, from the live and archived records under `home`.
fn agent_repos(home: &Path) -> HashMap<String, String> {
    let read = |p: &Path| std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let mut out = HashMap::new();
    let mut keys: HashMap<String, String> = HashMap::new();
    for dir in [home.join("archive/agents"), home.join("agents")] {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Some(rec) = read(&path) else { continue };
            let Some(id) = rec["id"].as_str().or_else(|| path.file_stem()?.to_str()) else { continue };
            let run_repo = || {
                let run = rec["run"].as_str().filter(|r| crate::state::valid_state_id(r))?;
                read(&home.join("runs").join(format!("{run}.json")))?["repo"].as_str().map(str::to_string)
            };
            let dir = rec["repo"].as_str().or(rec["cwd"].as_str()).map(str::to_string).or_else(run_repo);
            if let Some(dir) = dir.filter(|d| !d.is_empty()) {
                let key = keys.entry(dir.clone()).or_insert_with(|| repo_key(Path::new(&dir))).clone();
                out.insert(id.to_string(), key);
            }
        }
    }
    out
}

/// Every week from the first event to the one holding `now_ms`, oldest first.
pub fn weeks_of(events: &[Value], agents: &HashMap<String, String>, now_ms: u64) -> Vec<Week> {
    let ts = |e: &Value| e["ts"].as_u64().unwrap_or(0);
    let Some(first) = events.first().map(ts) else { return Vec::new() };
    // Retention may keep an old segment alone: only the run of `seq` without a hole counts.
    let mut since = events.last().map_or(first, ts);
    let mut next = None;
    for e in events.iter().rev() {
        let seq = e["seq"].as_u64().unwrap_or(0);
        if next.is_some_and(|n| seq + 1 != n) {
            break;
        }
        (next, since) = (Some(seq), ts(e));
    }
    let mut weeks: BTreeMap<u64, Week> = (monday(first / DAY_MS)..=monday(now_ms / DAY_MS))
        .step_by(7)
        .map(|m| (m, Week { v: 1, week: week_name(m), covered: since <= m * DAY_MS, repos: BTreeMap::new() }))
        .collect();
    let mut keys: HashMap<String, String> = HashMap::new();
    // A spawn marker is cleared by a report of the same agent, role and tier, as in `cost`.
    let who = |e: &Value| {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        (text(&e["actor"]["agent"]), text(&e["data"]["role"]), text(&e["data"]["tier"]))
    };
    let reported: BTreeSet<_> = events
        .iter()
        .filter(|e| e["type"] == "usage")
        .filter(|e| serde_json::from_value::<Usage>(e["data"].clone()).is_ok_and(|u| has_counts(&u)))
        .map(who)
        .collect();
    let mut pending: BTreeSet<_> = BTreeSet::new();
    let mut answers: BTreeSet<&str> = BTreeSet::new();
    for e in events {
        let data = &e["data"];
        let agent = match e["type"].as_str() {
            Some("usage") => e["actor"]["agent"].as_str(),
            Some("human") if data["by_agent"].is_null() => data["agent"].as_str().or(e["actor"]["agent"].as_str()),
            Some("msg.answered") if data["answered_by"]["role"] == "human" => data["to"].as_str(),
            Some("review.verdict") => None,
            _ => continue,
        };
        let repo = match e["repo"].as_str().or(data["repo"].as_str()) {
            Some(r) => keys.entry(r.to_string()).or_insert_with(|| repo_key(Path::new(r))).clone(),
            None => agent.and_then(|a| agents.get(a)).cloned().unwrap_or_default(),
        };
        let Some(week) = weeks.get_mut(&monday(ts(e) / DAY_MS)) else { continue };
        let mut one = Facts::default();
        match e["type"].as_str() {
            Some("usage") => {
                let Ok(u) = serde_json::from_value::<Usage>(data.clone()) else { continue };
                if let (Some(a), false) = (u.amount.filter(|a| *a > 0.0), u.unit == Unit::Tokens) {
                    one.cost.insert(u.unit.as_str().into(), a);
                } else if u.input + u.cached + u.output > 0 {
                    one.cost.insert("tokens".into(), (u.input + u.cached + u.output) as f64);
                } else if data["pending"] != true {
                    one.unreported = 1;
                } else if agent.is_some() && !reported.contains(&who(e)) && pending.insert(who(e)) {
                    one.unreported = 1;
                }
            }
            Some("review.verdict") => {
                // Round 0 and a carried-over verdict ran no reviewer.
                let judged = matches!(data["verdict"].as_str(), Some("approved" | "changes_requested"));
                match data["pr"].as_u64() {
                    Some(pr) if judged && data["round"].as_u64().unwrap_or(0) > 0 => one.rounds.insert(pr.to_string(), 1),
                    _ => continue,
                };
            }
            // One answer that closes several asks is one intervention.
            Some("msg.answered") if data["id"].as_str().is_some_and(|id| !answers.insert(id)) => continue,
            _ => one.interventions = 1,
        }
        week.repos.entry(repo).or_default().add(&one);
    }
    weeks.into_values().collect()
}

fn has_counts(u: &Usage) -> bool {
    u.input + u.cached + u.output > 0 || u.amount.is_some_and(|a| a > 0.0)
}

fn week_path(home: &Path, week: &str) -> PathBuf {
    home.join("measures").join(format!("{week}.json"))
}

/// Keep every ended week that has no file yet. Called by the log when a segment seals,
/// before retention prunes; a written week is never rewritten. Fail-open.
pub(crate) fn snapshot(log_dir: &Path, now_ms: u64) {
    let Some(home) = log_dir.parent() else { return };
    let this_week = monday(now_ms / DAY_MS);
    if week_path(home, &week_name(this_week.saturating_sub(7))).exists() {
        return;
    }
    // A log that starts this week has no ended week to keep.
    if log::first_ts(log_dir).is_none_or(|ts| ts >= this_week * DAY_MS) {
        return;
    }
    let current = week_name(this_week);
    for week in weeks_of(&log::read_since(log_dir, 0), &agent_repos(home), now_ms) {
        let path = week_path(home, &week.week);
        if week.week < current && !path.exists() {
            if let Ok(text) = serde_json::to_string(&week) {
                let _ = crate::state::write_atomic(&path, text.as_bytes());
            }
        }
    }
}

/// Weeks on or after `from` (a Monday name): the kept file, else the live log.
fn load_weeks(home: &Path, from: &str, now_ms: u64) -> BTreeMap<String, Week> {
    let events = log::read_since(&home.join("log"), 0);
    let mut out: BTreeMap<String, Week> =
        weeks_of(&events, &agent_repos(home), now_ms).into_iter().map(|w| (w.week.clone(), w)).collect();
    for path in std::fs::read_dir(home.join("measures")).into_iter().flatten().flatten().map(|e| e.path()) {
        let kept = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Week>(&t).ok());
        if let Some(w) = kept {
            out.insert(w.week.clone(), w);
        }
    }
    out.retain(|name, _| name.as_str() >= from);
    out
}

/// One merged PR.
#[derive(Debug, Clone)]
struct Pr {
    repo: String,
    number: u64,
    merged: i64,
    lines: Option<u64>,
    files: Option<u64>,
    delay: Option<i64>,
}

fn out_line(repo: &Path, args: &[&str]) -> Option<String> {
    let out = run_in(repo, "git", args);
    (out.ok && !out.stdout.trim().is_empty()).then(|| out.stdout.trim().to_string())
}

/// Seconds `card` waited from its first `status: ready` to this merge; `None` unless the
/// card was still waiting (`ready` or `in-progress`) just before it.
fn card_delay(repo: &Path, branch: &str, card: &str, merged: i64) -> Option<i64> {
    let before = format!("--before=@{}", merged - READY_MARGIN_S);
    let at = out_line(repo, &["log", "-1", "--format=%H", &before, branch, "--", card])?;
    let text = out_line(repo, &["show", &format!("{at}:{card}")])?;
    if !text.lines().any(|l| matches!(l.trim_end(), "status: ready" | "status: in-progress")) {
        return None;
    }
    let ready = out_line(repo, &["log", "--reverse", "--format=%ct", "-G^status: ready", branch, "--", card])?;
    let ready: i64 = ready.lines().next()?.parse().ok()?;
    (ready <= merged - READY_MARGIN_S).then(|| merged - ready)
}

/// Merged PRs of `repo` since the Monday `from`, and whether the list was cut. The four
/// weeks before are read too, so a card they delivered is not counted again.
fn merged_prs(repo: &Path, from: u64) -> Result<(Vec<Pr>, bool), String> {
    let (limit, search) = (PR_LIMIT.to_string(), format!("merged:>={}", week_name(from.saturating_sub(28))));
    let out = run_in(repo, "gh", &["pr", "list", "--state", "merged", "--limit", &limit, "--search", &search,
        "--json", "number,mergedAt,additions,deletions,changedFiles,files"]);
    if !out.ok {
        return Err(out.stderr.lines().last().unwrap_or("gh failed").trim().to_string());
    }
    let list: Vec<Value> = serde_json::from_str(&out.stdout).map_err(|e| format!("gh answer unreadable: {e}"))?;
    let cut = list.len() >= PR_LIMIT;
    let branch = if run_in(repo, "git", &["rev-parse", "--verify", "-q", "origin/HEAD"]).ok { "origin/HEAD" } else { "HEAD" };
    let mut prs: Vec<(Pr, Vec<String>)> = list
        .iter()
        .filter_map(|v| {
            let pr = Pr {
                repo: repo_key(repo),
                number: v["number"].as_u64()?,
                merged: parse_time(v["mergedAt"].as_str()?)?,
                lines: v["additions"].as_u64().zip(v["deletions"].as_u64()).map(|(a, d)| a + d),
                files: v["changedFiles"].as_u64(),
                delay: None,
            };
            let files = v["files"].as_array().into_iter().flatten().filter_map(|f| f["path"].as_str().map(str::to_string));
            Some((pr, files.collect()))
        })
        .collect();
    prs.sort_by_key(|(p, _)| p.merged);
    // A card is delivered once, by the first PR that changes something outside `foam/`.
    let mut delivered: BTreeSet<String> = BTreeSet::new();
    for (pr, files) in &mut prs {
        if files.iter().all(|f| f.starts_with("foam/")) {
            continue;
        }
        for card in files.iter().filter(|f| f.starts_with("foam/board/") && f.ends_with(".md")) {
            if delivered.contains(card) {
                continue;
            }
            if let Some(d) = card_delay(repo, branch, card, pr.merged) {
                delivered.insert(card.clone());
                pr.delay = Some(pr.delay.map_or(d, |old| old.max(d)));
            }
        }
    }
    let since = (from * 86_400) as i64;
    Ok((prs.into_iter().map(|(p, _)| p).filter(|p| p.merged >= since).collect(), cut))
}

/// Nearest-rank percentile of a sorted, non-empty slice.
fn percentile(sorted: &[u64], p: usize) -> u64 {
    sorted[(sorted.len() * p).div_ceil(100).max(1) - 1]
}

fn stats(mut values: Vec<u64>) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_unstable();
    json!({"median": percentile(&values, 50), "p90": percentile(&values, 90), "n": values.len()})
}

/// The report over weeks `from..`, one row per week and one `total`. `merged` is `None` when
/// the list of merged PRs could not be read.
fn rows(weeks: &BTreeMap<String, Week>, names: &[String], repos: &[String], prs: Option<&[Pr]>, cut: bool) -> Vec<Value> {
    // Rounds of a PR merged in one week may be recorded in an earlier one.
    let mut rounds: BTreeMap<(&str, u64), u64> = BTreeMap::new();
    for (repo, facts) in weeks.values().flat_map(|w| &w.repos) {
        for (pr, n) in &facts.rounds {
            if let Ok(pr) = pr.parse() {
                *rounds.entry((repo.as_str(), pr)).or_default() += n;
            }
        }
    }
    let row = |label: &str, in_row: &dyn Fn(&str) -> bool| {
        let mine: Vec<&Week> = names.iter().filter(|n| in_row(n)).filter_map(|n| weeks.get(n)).collect();
        let covered = mine.len() == names.iter().filter(|n| in_row(n)).count() && mine.iter().all(|w| w.covered);
        let mut facts = Facts::default();
        mine.iter().flat_map(|w| &w.repos).filter(|(r, _)| repos.contains(r)).for_each(|(_, f)| facts.add(f));
        let merged: Option<Vec<&Pr>> = prs.map(|all| {
            all.iter().filter(|p| in_row(&week_name(monday(p.merged.max(0) as u64 / 86_400)))).collect()
        });
        let count = merged.as_ref().map(Vec::len);
        let merged = merged.unwrap_or_default();
        // Over a cut list the ratio could be too high, not a lower bound: unknown.
        let per_pr = |x: f64| count.filter(|n| *n > 0 && !cut).map(|n| x / n as f64);
        // Spend no repo could be told for may belong to these.
        let stray = mine.iter().filter_map(|w| w.repos.get("")).any(|f| !f.cost.is_empty() || f.unreported > 0);
        let interventions = per_pr(facts.interventions as f64).filter(|_| facts.interventions > 0);
        let cost: BTreeMap<&String, f64> = facts.cost.iter().filter_map(|(u, a)| Some((u, per_pr(*a)?))).collect();
        let reviewed: Vec<u64> = merged.iter().filter_map(|p| rounds.get(&(p.repo.as_str(), p.number)).copied()).collect();
        let mean = (!reviewed.is_empty()).then(|| reviewed.iter().sum::<u64>() as f64 / reviewed.len() as f64);
        json!({
            "week": label,
            "merged_prs": count,
            "merged_prs_lower_bound": cut,
            // Prompts typed in a pane are not recorded: always a lower bound.
            "interventions_per_pr": interventions,
            "cost_per_pr": (!cost.is_empty()).then_some(cost),
            "cost_lower_bound": !covered || facts.unreported > 0 || stray,
            "ready_to_merged_s": stats(merged.iter().filter_map(|p| p.delay).map(|d| d.max(0) as u64).collect()),
            "review_rounds_per_pr": mean,
            "reviewed_prs": reviewed.len(),
            "findings_accepted": Value::Null,
            "findings_rejected": Value::Null,
            "diff_lines": stats(merged.iter().filter_map(|p| p.lines).collect()),
            "diff_files": stats(merged.iter().filter_map(|p| p.files).collect()),
        })
    };
    let mut out: Vec<Value> = names.iter().map(|n| row(n, &|w| w == n.as_str())).collect();
    out.push(row("total", &|w| names.iter().any(|n| n == w)));
    out
}

/// The measures of `repos` from the Monday of `since_day` to now. Writes nothing.
pub fn report(home: &Path, repos: &[PathBuf], since_day: u64, now_ms: u64) -> Value {
    let from = monday(since_day);
    let names: Vec<String> = (from..=monday(now_ms / DAY_MS)).step_by(7).map(week_name).collect();
    let weeks = load_weeks(home, &week_name(from), now_ms);
    let mut keys: Vec<String> = repos.iter().map(|r| repo_key(r)).collect();
    keys.sort();
    keys.dedup();
    let (mut prs, mut cut, mut errors) = (Vec::new(), false, Vec::new());
    for key in &keys {
        match merged_prs(Path::new(key), from) {
            Ok((list, more)) => {
                prs.extend(list);
                cut |= more;
            }
            Err(e) => errors.push(format!("{key}: {e}")),
        }
    }
    let prs = errors.is_empty().then_some(prs.as_slice());
    let mut unattributed = Facts::default();
    weeks.values().filter_map(|w| w.repos.get("")).for_each(|f| unattributed.add(f));
    json!({
        "since": week_name(from),
        "rows": rows(&weeks, &names, &keys, prs, cut),
        "errors": errors,
        "unattributed": {"interventions": unattributed.interventions, "cost": unattributed.cost},
    })
}

fn duration(s: u64) -> String {
    match s {
        s if s >= 86_400 => format!("{:.1}d", s as f64 / 86_400.0),
        s if s >= 3600 => format!("{:.1}h", s as f64 / 3600.0),
        s => format!("{}m", s / 60),
    }
}

/// [`report`] as a Markdown table, ready to commit.
pub fn render(report: &Value) -> String {
    const UNKNOWN: &str = "unknown";
    let bound = |low: bool| if low { ">=" } else { "" };
    let mut out = format!("Weeks start on Monday (UTC). Since {}.\n\n", report["since"].as_str().unwrap_or_default());
    out.push_str("| week | merged PRs | interventions/PR | cost/PR | ready→merged median | p90 | review rounds/PR | findings accepted | rejected | diff lines (median) | files (median) |\n");
    out.push_str(&format!("|{}\n", " --- |".repeat(11)));
    for r in report["rows"].as_array().into_iter().flatten() {
        let merged = r["merged_prs"].as_u64().map_or(UNKNOWN.into(), |n| format!("{}{n}", bound(r["merged_prs_lower_bound"] == true)));
        let interventions = r["interventions_per_pr"].as_f64().map_or(UNKNOWN.into(), |x| format!(">={x:.2}"));
        let cost = r["cost_per_pr"].as_object().map_or(UNKNOWN.into(), |units| {
            let parts: Vec<String> = units.iter().map(|(u, a)| format!("{:.2} {u}", a.as_f64().unwrap_or(0.0))).collect();
            format!("{}{}", bound(r["cost_lower_bound"] == true), parts.join(" + "))
        });
        let delay = |k: &str| r["ready_to_merged_s"][k].as_u64().map_or(UNKNOWN.into(), duration);
        let measured = |v: &Value| v["n"].as_u64().map_or(String::new(), |n| format!(" (n={n})"));
        let rounds = r["review_rounds_per_pr"].as_f64().map_or(UNKNOWN.into(), |x| format!("{x:.1} (n={})", r["reviewed_prs"]));
        let size = |k: &str| r[k]["median"].as_u64().map_or(UNKNOWN.into(), |n| n.to_string());
        out.push_str(&format!(
            "| {} | {merged} | {interventions} | {cost} | {}{} | {} | {rounds} | {UNKNOWN} | {UNKNOWN} | {} | {} |\n",
            r["week"].as_str().unwrap_or_default(), delay("median"), measured(&r["ready_to_merged_s"]), delay("p90"),
            size("diff_lines"), size("diff_files"),
        ));
    }
    let un = &report["unattributed"];
    let cost: Vec<String> = un["cost"].as_object().into_iter().flatten().map(|(u, a)| format!("{:.2} {u}", a.as_f64().unwrap_or(0.0))).collect();
    if un["interventions"].as_u64().unwrap_or(0) > 0 || !cost.is_empty() {
        out.push_str(&format!(
            "\nNot counted above, no repo known: {} intervention(s), cost {}.\n",
            un["interventions"],
            if cost.is_empty() { UNKNOWN.to_string() } else { cost.join(" + ") }
        ));
    }
    for e in report["errors"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push_str(&format!("\nMerged PRs unknown: {e}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> u64 {
        parse_day(s).unwrap()
    }

    fn ev(seq: u64, date: &str, kind: &str, data: Value) -> Value {
        json!({"seq": seq, "ts": day(date) * DAY_MS + 1, "type": kind, "actor": {"agent": "a-w"}, "data": data, "repo": "/nowhere/r"})
    }

    #[test]
    fn dates_round_trip_and_weeks_start_on_monday() {
        assert_eq!(day("1970-01-01"), 0);
        assert_eq!(week_name(monday(day("2026-12-31"))), "2026-12-28");
        assert_eq!(week_name(monday(day("2026-12-28"))), "2026-12-28");
        assert_eq!(week_name(monday(day("2026-12-27"))), "2026-12-21");
        assert!(parse_day("2026-02-30").is_none() && parse_day("yesterday").is_none());
        assert_eq!(parse_time("1970-01-02T01:02:03Z"), Some(86_400 + 3723));
    }

    #[test]
    fn log_facts_count_what_was_recorded_and_nothing_else() {
        let human = |id: &str| json!({"id": id, "to": "a-o", "answered_by": {"id": "human", "role": "human"}});
        let verdict = |v: &str, round: u64| json!({"verdict": v, "round": round, "pr": 7});
        let events = vec![
            ev(1, "2026-12-21", "usage", json!({"unit": "usd", "amount": 2.0, "source": "result"})),
            ev(2, "2026-12-22", "usage", json!({"unit": "tokens", "input": 5, "output": 5, "source": "result"})),
            ev(3, "2026-12-22", "usage", json!({"unit": "tokens", "source": "result"})),
            ev(4, "2026-12-22", "human", json!({"id": "s1", "agent": "a-o"})),
            ev(5, "2026-12-23", "msg.answered", human("m-1")),
            ev(6, "2026-12-23", "msg.answered", human("m-1")),
            ev(7, "2026-12-23", "msg.answered", json!({"id": "m-2", "answered_by": {"role": "orchestrator"}})),
            ev(8, "2026-12-23", "review.verdict", verdict("changes_requested", 1)),
            ev(9, "2026-12-23", "review.verdict", verdict("approved", 2)),
            ev(10, "2026-12-23", "review.verdict", verdict("skipped", 0)),
            ev(11, "2026-12-23", "review.verdict", json!({"verdict": "approved", "pr": 7})),
            ev(12, "2026-12-23", "human", json!({"id": "s9", "agent": "a-o", "by_agent": "a-p"})),
        ];
        let weeks = weeks_of(&events, &HashMap::new(), day("2026-12-29") * DAY_MS);
        assert_eq!(weeks.len(), 2);
        let f = &weeks[0].repos["/nowhere/r"];
        assert_eq!((f.interventions, f.unreported, f.rounds["7"]), (2, 1, 2));
        assert_eq!((f.cost["usd"], f.cost["tokens"]), (2.0, 10.0));
        assert!(!weeks[0].covered, "the log starts after the week did");
        assert!(weeks[1].covered && weeks[1].repos.is_empty());
        // An old segment kept alone does not cover the weeks pruned after it.
        let holed = [events[0].clone(), ev(40, "2026-12-30", "human", json!({"id": "s2"}))];
        let holed = weeks_of(&holed, &HashMap::new(), day("2026-12-30") * DAY_MS);
        assert!(!holed[1].covered);
    }

    #[test]
    fn a_report_shows_unknown_and_lower_bounds_never_zero() {
        let names = vec!["2026-12-21".to_string()];
        let repos = vec!["/r".to_string()];
        let none = rows(&BTreeMap::new(), &names, &repos, None, false);
        let report = json!({"since": "2026-12-21", "rows": none, "errors": ["/r: no gh"], "unattributed": {}});
        let text = render(&report);
        assert!(text.contains("| 2026-12-21 | unknown | unknown | unknown | unknown | unknown |"), "{text}");
        assert!(text.contains("Merged PRs unknown: /r: no gh"));

        let facts = Facts { interventions: 3, cost: [("usd".into(), 4.0)].into(), unreported: 1, rounds: [("1".into(), 2)].into() };
        let weeks = BTreeMap::from([("2026-12-21".to_string(), Week {
            v: 1, week: "2026-12-21".into(), covered: true, repos: [("/r".to_string(), facts)].into(),
        })]);
        let pr = |number, lines, delay| Pr {
            repo: "/r".into(), number, merged: day("2026-12-22") as i64 * 86_400, lines: Some(lines), files: Some(1), delay,
        };
        let prs = [pr(1, 10, Some(3600)), pr(2, 30, None)];
        let got = rows(&weeks, &names, &repos, Some(&prs), false);
        let report = json!({"since": "2026-12-21", "rows": got, "errors": [], "unattributed": {}});
        let text = render(&report);
        let want = "| total | 2 | >=1.50 | >=2.00 usd | 1.0h (n=1) | 1.0h | 2.0 (n=1) | unknown | unknown | 10 | 1 |";
        assert!(text.contains(want), "{text}");
    }

    #[test]
    fn a_seal_keeps_each_ended_week_before_retention_prunes_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("log");
        std::fs::create_dir_all(tmp.path().join("agents")).unwrap();
        let repo = tmp.path().join("proj");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(tmp.path().join("agents/a-w.json"), json!({"id": "a-w", "repo": repo}).to_string()).unwrap();
        // Retention only drops what the projections have folded.
        std::fs::create_dir_all(tmp.path().join("proj")).unwrap();
        std::fs::write(tmp.path().join("proj/snapshot.json"), r#"{"cursor":99}"#).unwrap();
        let usage = |at: &str| {
            let data = json!({"unit": "usd", "amount": 1.5, "source": "result"});
            let ev = log::NewEvent::new("usage", data).actor_agent("a-w");
            log::append_at(&dir, ev, day(at) * DAY_MS + 1, 1 << 20).unwrap();
        };
        usage("2026-01-05");
        usage("2026-01-12");
        // Far past retention: the first segment goes, its week stays.
        usage("2026-03-02");
        usage("2026-03-03");
        let kept = load_weeks(tmp.path(), "2026-01-05", day("2026-03-03") * DAY_MS);
        let key = repo_key(&repo);
        assert_eq!(kept["2026-01-05"].repos[&key].cost["usd"], 1.5);
        assert_eq!(kept["2026-01-12"].repos[&key].cost["usd"], 1.5);
        assert!(!kept["2026-01-05"].covered && kept["2026-01-12"].covered);
        assert!(!log::read_since(&dir, 0).iter().any(|e| e["seq"] == 1), "pruned from the log");
    }

    #[test]
    fn a_worktree_counts_as_its_main_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().canonicalize().unwrap().join("main");
        let wt = main.parent().unwrap().join("wt");
        std::fs::create_dir_all(main.join(".git/worktrees/wt")).unwrap();
        std::fs::create_dir_all(wt.join("sub")).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}/.git/worktrees/wt\n", main.display())).unwrap();
        assert_eq!(repo_key(&wt.join("sub")), main.display().to_string());
    }
}

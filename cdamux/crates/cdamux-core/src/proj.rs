//! Projections folded from the event log (ADR-027). Only `cost` for now: `usage` events
//! summed per (UTC day, agent, task). The cache `proj/cost.json` holds its own cursor and is
//! rebuildable: delete `proj/` and the next read folds the log again. It is not
//! `proj/snapshot.json`, whose cursor lets retention drop segments.

use crate::log;
use crate::usage::Usage;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

const NONE: &str = "-";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// Reported or estimated amount per unit; a tokens-only event adds none.
    pub amounts: BTreeMap<String, f64>,
}

impl Totals {
    fn add(&mut self, o: &Totals) {
        self.input += o.input;
        self.cached += o.cached;
        self.output += o.output;
        for (u, a) in &o.amounts {
            *self.amounts.entry(u.clone()).or_default() += a;
        }
    }
}

/// One cost cell: the fold key is the full triple, so any `--by` and `--since` derives from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostRow {
    pub day: String,
    pub agent: String,
    pub task: String,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct CostState {
    pub cursor: u64,
    pub rows: Vec<CostRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Agent,
    Task,
    Day,
}

impl By {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "agent" => Some(Self::Agent),
            "task" => Some(Self::Task),
            "day" => Some(Self::Day),
            _ => None,
        }
    }
}

/// `YYYY-MM-DD` (UTC) of a unix-millisecond timestamp (Hinnant's civil-from-days).
fn utc_day(ts_ms: u64) -> String {
    let z = (ts_ms / 86_400_000) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

impl CostState {
    /// Fold events (any order of types; only `usage` counts) and advance the cursor.
    pub fn fold(&mut self, events: &[Value]) {
        let mut cells: BTreeMap<(String, String, String), Totals> = std::mem::take(&mut self.rows)
            .into_iter()
            .map(|r| ((r.day, r.agent, r.task), r.totals))
            .collect();
        for ev in events {
            self.cursor = self.cursor.max(ev["seq"].as_u64().unwrap_or(0));
            if ev["type"] != "usage" {
                continue;
            }
            // A payload this version cannot read is ignored, like an unknown type.
            let Ok(u) = serde_json::from_value::<Usage>(ev["data"].clone()) else { continue };
            let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).unwrap_or(NONE).to_string();
            let key = (utc_day(ev["ts"].as_u64().unwrap_or(0)), text(&ev["actor"]["agent"]), text(&ev["task"]));
            let cell = cells.entry(key).or_default();
            cell.input += u.input;
            cell.cached += u.cached;
            cell.output += u.output;
            if let (Some(a), false) = (u.amount, u.unit == crate::usage::Unit::Tokens) {
                *cell.amounts.entry(u.unit.as_str().to_string()).or_default() += a;
            }
        }
        self.rows = cells.into_iter().map(|((day, agent, task), totals)| CostRow { day, agent, task, totals }).collect();
    }

    /// Rows on or after `since` (`YYYY-MM-DD`) summed by `by`, sorted by key.
    pub fn group(&self, since: Option<&str>, by: By) -> Vec<(String, Totals)> {
        let mut out: BTreeMap<&str, Totals> = BTreeMap::new();
        for r in self.rows.iter().filter(|r| since.is_none_or(|s| r.day.as_str() >= s)) {
            let key = match by {
                By::Agent => &r.agent,
                By::Task => &r.task,
                By::Day => &r.day,
            };
            out.entry(key).or_default().add(&r.totals);
        }
        out.into_iter().map(|(k, t)| (k.to_string(), t)).collect()
    }
}

fn cache_path(home: &Path) -> PathBuf {
    home.join("proj/cost.json")
}

/// Fold what the log gained since the cached cursor and rewrite the cache. A missing,
/// unreadable or ahead-of-the-log cache (deleted `proj/`, reset home) folds from scratch.
/// A cache that cannot be written is not an error: the folded state is still returned.
pub fn refresh_cost(home: &Path) -> CostState {
    let dir = home.join("log");
    let cached = std::fs::read_to_string(cache_path(home))
        .ok()
        .and_then(|t| serde_json::from_str::<CostState>(&t).ok())
        .filter(|s| s.cursor <= log::last_seq(&dir));
    let fresh = cached.is_none();
    let mut state = cached.unwrap_or_default();
    let new = log::read_since(&dir, state.cursor);
    if !new.is_empty() || fresh {
        state.fold(&new);
        let _ = serde_json::to_vec(&state).map(|b| crate::state::write_atomic(&cache_path(home), &b));
    }
    state
}

/// One-screen table: key, token counts, amount per unit.
pub fn render(groups: &[(String, Totals)], by: By) -> String {
    let head = match by {
        By::Agent => "agent",
        By::Task => "task",
        By::Day => "day",
    };
    let mut out = format!("{head:<24} {:>12} {:>12} {:>12}  cost\n", "input", "cached", "output");
    let mut total = Totals::default();
    let line = |key: &str, t: &Totals| {
        let cost = if t.amounts.is_empty() {
            NONE.to_string()
        } else {
            t.amounts.iter().map(|(u, a)| format!("{a:.4} {u}")).collect::<Vec<_>>().join(" + ")
        };
        format!("{key:<24} {:>12} {:>12} {:>12}  {cost}\n", t.input, t.cached, t.output)
    };
    for (k, t) in groups {
        out.push_str(&line(k, t));
        total.add(t);
    }
    out.push_str(&line("total", &total));
    out
}

pub fn rows_json(groups: &[(String, Totals)], by: By) -> io::Result<String> {
    let key = match by {
        By::Agent => "agent",
        By::Task => "task",
        By::Day => "day",
    };
    let rows: Vec<Value> = groups
        .iter()
        .map(|(k, t)| {
            let mut v = serde_json::to_value(t).unwrap_or(Value::Null);
            v[key] = k.clone().into();
            v
        })
        .collect();
    serde_json::to_string(&rows).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{append_at, NewEvent};
    use serde_json::json;

    const DAY: u64 = 86_400_000;

    fn usage(log: &Path, ts: u64, agent: &str, task: Option<&str>, data: Value) {
        let mut ev = NewEvent::new("usage", data).actor_agent(agent);
        ev.task = task.map(str::to_string);
        append_at(log, ev, ts, 8 << 20).unwrap();
    }

    fn fixture(home: &Path) {
        let log = home.join("log");
        // 2026-12-18 = day 20805 of the epoch.
        let d1 = 20_805 * DAY + 1_000;
        let d2 = d1 + DAY;
        let paid = |i, o, a: f64| json!({"input": i, "cached": 0, "output": o, "unit": "usd", "amount": a, "source": "result"});
        usage(&log, d1, "a-w1", Some("t1"), paid(100, 10, 0.5));
        usage(&log, d1, "a-w2", Some("t1"), paid(200, 20, 0.25));
        usage(&log, d2, "a-w1", Some("t2"), paid(300, 30, 1.0));
        usage(&log, d2, "a-w1", None, json!({"input": 7, "cached": 3, "output": 1, "unit": "tokens", "source": "hook"}));
        usage(&log, d2, "a-w2", Some("t2"), json!({"input": 5, "unit": "credits", "amount": 12.0, "source": "result"}));
        append_at(&log, NewEvent::new("msg", json!({})), d2, 8 << 20).unwrap();
    }

    #[test]
    fn fold_gives_cost_by_agent_task_and_day() {
        let tmp = tempfile::tempdir().unwrap();
        fixture(tmp.path());
        let s = refresh_cost(tmp.path());
        let by = |b| s.group(None, b);
        let usd = |t: &Totals| t.amounts.get("usd").copied().unwrap_or(0.0);

        let agents = by(By::Agent);
        assert_eq!(agents.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["a-w1", "a-w2"]);
        assert!((usd(&agents[0].1) - 1.5).abs() < 1e-9);
        assert_eq!((agents[0].1.input, agents[0].1.cached, agents[0].1.output), (407, 3, 41));
        assert_eq!(agents[1].1.amounts["credits"], 12.0);

        let tasks = by(By::Task);
        assert_eq!(tasks.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["-", "t1", "t2"]);
        assert!((usd(&tasks[1].1) - 0.75).abs() < 1e-9);
        assert!(tasks[0].1.amounts.is_empty(), "tokens-only event adds tokens, no amount");

        let days = by(By::Day);
        assert_eq!(days.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["2026-12-18", "2026-12-19"]);
        assert!((usd(&days[0].1) - 0.75).abs() < 1e-9);
        assert!((usd(&days[1].1) - 1.0).abs() < 1e-9);
        assert_eq!(s.group(Some("2026-12-19"), By::Agent).len(), 2);
        assert!(s.group(Some("2026-12-20"), By::Agent).is_empty());
    }

    #[test]
    fn deleting_proj_rebuilds_the_same_result_and_an_incremental_fold_matches() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        fixture(home);
        let first = refresh_cost(home);
        assert!(cache_path(home).exists());
        assert_eq!(first.cursor, 6);
        // Cache hit with no new event, then one more event folds incrementally.
        usage(&home.join("log"), 20_806 * DAY, "a-w3", Some("t3"), json!({"input": 1, "unit": "usd", "amount": 2.0, "source": "result"}));
        let incremental = refresh_cost(home);
        std::fs::remove_dir_all(home.join("proj")).unwrap();
        let rebuilt = refresh_cost(home);
        assert_eq!(serde_json::to_value(&incremental).unwrap(), serde_json::to_value(&rebuilt).unwrap());
        assert_eq!(rebuilt.cursor, 7);
        // A cache ahead of a reset log is dropped, not trusted.
        std::fs::remove_dir_all(home.join("log")).unwrap();
        assert!(refresh_cost(home).rows.is_empty());
    }

    #[test]
    fn utc_day_matches_known_dates() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(951_782_400_000), "2000-02-29");
        assert_eq!(utc_day(20_805 * DAY), "2026-12-18");
    }
}

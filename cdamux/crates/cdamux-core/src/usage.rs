//! `usage` event (ADR-030): one per turn, what the client reported. A client that reports
//! tokens only gets an `amount` from the price table (`source: estimate`); a model the
//! table does not know keeps its tokens and gets no amount.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

/// Kit price table (`model<TAB>input<TAB>cached<TAB>output`, USD per million tokens).
const KIT_PRICES: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/prices.tsv"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    Usd,
    /// No money reported: the counts are all there is.
    Tokens,
    Credits,
    Acu,
}

impl Unit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Usd => "usd",
            Self::Tokens => "tokens",
            Self::Credits => "credits",
            Self::Acu => "acu",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Result,
    Hook,
    Estimate,
}

/// `data` of a `usage` event. `input` counts uncached input tokens, `cached` cache reads.
/// The agent is the envelope's `actor.agent`, the task its `task`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// Model id, the key of the price table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub cached: u64,
    #[serde(default)]
    pub output: u64,
    pub unit: Unit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
    pub source: Source,
    /// Who spent it: the role and the tier name it ran at (`pinned` for a fixed model).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
}

/// Say that a finished run of `agent` reported no counts: `cost` shows it as `unknown`
/// instead of leaving it out. Run ids are reused, so no later report clears it. Fail-open.
pub fn record_unreported(agent: &str, client: &str, stamp: &[(&str, &str)]) {
    let mut data = serde_json::json!({ "unit": "tokens", "source": "result" });
    for (k, v) in stamp {
        data[*k] = (*v).into();
    }
    append_marker(agent, client, data);
}

/// Say that `agent` was just spawned and has not reported yet: `unknown` until the same
/// agent, role and tier report (role and tier: from its record). Fail-open.
pub fn record_pending(agent: &str, client: &str) {
    append_marker(agent, client, serde_json::json!({ "unit": "tokens", "source": "result", "pending": true }));
}

fn append_marker(agent: &str, client: &str, data: Value) {
    let _ = crate::log::append(crate::log::NewEvent::new("usage", data).client(client).actor_agent(agent));
}

/// Fill `role` and `tier` of a `usage` event from the record of its agent, when the writer
/// did not say (hook, ACP, `adapter ingest`).
pub fn stamp(data: &mut Value, agent: &str) {
    let Ok(Some(rec)) = crate::state::state_get(crate::state::StateKind::Agents, agent) else { return };
    let Some(data) = data.as_object_mut() else { return };
    for key in ["role", "tier"] {
        if let Some(v) = rec.get(key).and_then(Value::as_str).filter(|v| !v.is_empty()) {
            data.entry(key).or_insert_with(|| v.into());
        }
    }
}

/// Most bytes of a transcript read by one [`record_transcript`] call.
const TRANSCRIPT_CHUNK: u64 = 4 << 20;

/// Turn end of an interactive Claude agent (`cdamux events usage`): a TUI prints no stream,
/// so its tokens come from the transcript the hook names. One `usage` per model for the
/// messages added since the last call; `usage_mark` on the agent record holds how far the
/// transcript was read, so a transcript that lags the hook is caught up at the next turn.
pub fn record_transcript(agent: &str, payload: &Value) -> std::io::Result<()> {
    let Some(path) = payload["transcript_path"].as_str().filter(|p| !p.is_empty()) else { return Ok(()) };
    record_transcript_file(agent, path, std::fs::File::open(path)?)
}

/// [`record_transcript`] on an already open `file`, `path` being its name for the mark.
pub(crate) fn record_transcript_file(agent: &str, path: &str, mut file: std::fs::File) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let kind = crate::state::StateKind::Agents;
    let Some(rec) = crate::state::state_get(kind, agent)? else { return Ok(()) };
    let mark = &rec["usage_mark"];
    let same = mark["path"] == path;
    let from = if same { mark["offset"].as_u64().unwrap_or(0) } else { 0 };
    file.seek(SeekFrom::Start(from))?;
    // Bounded, so the hook's 1 s is enough: a long transcript is caught up turn by turn.
    let mut bytes = Vec::new();
    file.take(TRANSCRIPT_CHUNK).read_to_end(&mut bytes)?;
    // A half-written last line waits for the next call; a line longer than a chunk is skipped.
    let full = bytes.len() as u64 == TRANSCRIPT_CHUNK;
    let end = bytes.iter().rposition(|b| *b == b'\n').map_or(if full { bytes.len() } else { 0 }, |i| i + 1);
    let last = mark["last_id"].as_str().filter(|_| same).unwrap_or_default();
    let (by_model, last_id) = transcript_usage(&String::from_utf8_lossy(&bytes[..end]), last);
    for (model, [input, cached, output]) in by_model {
        let data = serde_json::json!({
            "turn_id": last_id, "model": model, "input": input, "cached": cached, "output": output,
            "unit": "tokens", "source": "hook",
        });
        let mut ev = crate::log::NewEvent::new("usage", data).client("claude").actor_agent(agent);
        ev.idem = Some(format!("usage:{agent}:{last_id}:{model}"));
        crate::log::append(ev)?;
    }
    let mark = serde_json::json!({"path": path, "offset": from + end as u64, "last_id": last_id});
    crate::state::state_append(kind, agent, &serde_json::json!({ "usage_mark": mark }))?;
    Ok(())
}

/// `[input, cached, output]` per model of a Claude JSONL transcript, and the id of its last
/// counted message. A message is written once per content block: the last copy counts.
/// `input` includes the cache writes (they are uncached input).
fn transcript_usage(jsonl: &str, counted: &str) -> (std::collections::BTreeMap<String, [u64; 3]>, String) {
    let mut messages = HashMap::new();
    let mut last_id = counted.to_string();
    for v in jsonl.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let m = &v["message"];
        let (Some(id), Some(model), true) = (m["id"].as_str(), m["model"].as_str(), m["usage"].is_object()) else { continue };
        if id == counted || model == "<synthetic>" {
            continue;
        }
        let n = |k: &str| m["usage"][k].as_u64().unwrap_or(0);
        let counts = [n("input_tokens") + n("cache_creation_input_tokens"), n("cache_read_input_tokens"), n("output_tokens")];
        messages.insert(id.to_string(), (model.to_string(), counts));
        last_id = id.to_string();
    }
    let mut by_model = std::collections::BTreeMap::new();
    for (model, counts) in messages.into_values() {
        let total: &mut [u64; 3] = by_model.entry(model).or_default();
        total.iter_mut().zip(counts).for_each(|(t, c)| *t += c);
    }
    (by_model, last_id)
}

/// Prices per million tokens by lowercase model id.
#[derive(Debug, Default)]
pub struct PriceTable(HashMap<String, [f64; 3]>);

impl PriceTable {
    /// Rows `model<TAB>input<TAB>cached<TAB>output`; comments and malformed rows are skipped.
    /// Later rows replace earlier ones.
    pub fn parse(text: &str) -> Self {
        let mut rows = HashMap::new();
        for l in text.lines().filter(|l| !l.starts_with('#')) {
            let c: Vec<&str> = l.split('\t').map(str::trim).collect();
            let n = |i: usize| c.get(i)?.parse::<f64>().ok();
            if let (false, Some(i), Some(ca), Some(o)) = (c[0].is_empty(), n(1), n(2), n(3)) {
                rows.insert(c[0].to_lowercase(), [i, ca, o]);
            }
        }
        Self(rows)
    }

    /// Kit table, then `user` rows on top (a user row wins per model).
    pub fn layered(user: Option<&str>) -> Self {
        let mut t = Self::parse(KIT_PRICES);
        if let Some(u) = user {
            t.0.extend(Self::parse(u).0);
        }
        t
    }

    /// Kit table plus `$CDAMUX_HOME/prices.tsv`.
    pub fn load() -> Self {
        let user = crate::paths::cdamux_home().and_then(|h| std::fs::read_to_string(h.join("prices.tsv")).ok());
        Self::layered(user.as_deref())
    }

    /// USD for `u`'s tokens, `None` when the model is missing or unknown.
    pub fn price(&self, u: &Usage) -> Option<f64> {
        let [i, c, o] = self.0.get(&u.model.as_ref()?.to_lowercase())?;
        Some((u.input as f64 * i + u.cached as f64 * c + u.output as f64 * o) / 1e6)
    }
}

/// Fill `data` of a `usage` event in place: a tokens-only report with a priced model becomes
/// `unit: usd`, `amount`, `source: estimate`. Anything else (money already reported, unknown
/// model, not a usage payload) is left untouched, so the write never fails on pricing.
pub fn estimate(data: &mut Value, prices: &PriceTable) {
    let Ok(u) = serde_json::from_value::<Usage>(data.clone()) else { return };
    if u.unit != Unit::Tokens || u.amount.is_some() {
        return;
    }
    if let Some(amount) = prices.price(&u) {
        data["unit"] = Unit::Usd.as_str().into();
        data["amount"] = amount.into();
        data["source"] = "estimate".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn token_only_gets_an_estimate_and_an_unknown_model_does_not() {
        let prices = PriceTable::parse("# c\nm1\t2\t0.5\t10\nbad\tx\t1\t1\n");
        let mut d = json!({"model":"M1","input":1_000_000,"cached":2_000_000,"output":100_000,"unit":"tokens","source":"result"});
        estimate(&mut d, &prices);
        assert_eq!((d["unit"].as_str(), d["source"].as_str()), (Some("usd"), Some("estimate")));
        assert!((d["amount"].as_f64().unwrap() - 4.0).abs() < 1e-9);

        let mut unknown = json!({"model":"nope","input":5,"unit":"tokens","source":"result"});
        let before = unknown.clone();
        estimate(&mut unknown, &prices);
        assert_eq!(unknown, before, "tokens kept, no amount, no error");
        assert!(prices.0.get("bad").is_none(), "malformed row skipped");

        let mut reported = json!({"model":"m1","input":5,"unit":"usd","amount":0.01,"source":"result"});
        let before = reported.clone();
        estimate(&mut reported, &prices);
        assert_eq!(reported, before, "a reported amount is never replaced");
    }

    #[test]
    fn kit_table_prices_claude_models_on_every_column() {
        // `parse` skips malformed rows silently, so a lost tab must fail here.
        let rows = KIT_PRICES.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).count();
        let kit = PriceTable::layered(None);
        assert_eq!(kit.0.len(), rows, "a kit row is malformed (lost tab?)");
        for (model, want) in [
            ("claude-fable-5-2", [8.0, 0.2, 40.0]),
            ("claude-opus-5-6", [4.0, 0.2, 20.0]),
            ("claude-sonnet-5-6", [2.0, 0.1, 10.0]),
            ("claude-opus-4-1", [15.0, 1.5, 75.0]),
        ] {
            let got = kit.0.get(model).unwrap_or_else(|| panic!("{model} missing"));
            assert_eq!(got, &want, "{model}");
        }
    }

    #[test]
    fn kit_table_prices_every_model_of_the_tier_table() {
        let kit = PriceTable::layered(None);
        let tiers = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/tiers.tsv"));
        for line in tiers.lines().filter(|l| !l.starts_with('#')) {
            let mut words = line.split_whitespace();
            while let Some(w) = words.next() {
                if w != "--model" && w != "-m" {
                    continue;
                }
                let id = words.next().unwrap_or_default();
                let id = id.rsplit('/').next().unwrap_or(id).split('#').next().unwrap_or(id);
                let id = match id {
                    "sonnet" => "claude-sonnet-5-6",
                    "opus" => "claude-opus-5-6",
                    "fable" => "claude-fable-5-2",
                    id => id,
                };
                assert!(kit.0.contains_key(id), "no price row for {id}");
            }
        }
    }

    #[test]
    fn transcript_turns_are_counted_once_with_the_role_and_tier_of_the_agent() {
        crate::paths::TempHome::with(|home| {
            let kind = crate::state::StateKind::Agents;
            crate::state::state_set(kind, "a-w1", &json!({"id": "a-w1", "role": "worker", "tier": "large"})).unwrap();
            let line = |id: &str, out: u64| {
                format!("{}\n", json!({"message": {"id": id, "model": "claude-opus-5-6", "usage": {
                    "input_tokens": 1, "cache_creation_input_tokens": 2, "cache_read_input_tokens": 10, "output_tokens": out}}}))
            };
            let path = home.join("t.jsonl");
            let hook = json!({ "transcript_path": path });
            // Two copies of one message, then a half-written line.
            std::fs::write(&path, format!("{}{}{{\"mess", line("m1", 1), line("m1", 5))).unwrap();
            record_transcript("a-w1", &hook).unwrap();
            record_transcript("a-w1", &hook).unwrap();
            std::fs::write(&path, format!("{}{}{}", line("m1", 1), line("m1", 5), line("m2", 7))).unwrap();
            record_transcript("a-w1", &hook).unwrap();
            let events = crate::log::read_since(&crate::log::log_dir().unwrap(), 0);
            let got: Vec<&Value> = events.iter().filter(|e| e["type"] == "usage").map(|e| &e["data"]).collect();
            assert_eq!(got.len(), 2, "{got:?}");
            assert_eq!((got[0]["input"].as_u64(), got[0]["cached"].as_u64(), got[0]["output"].as_u64()), (Some(3), Some(10), Some(5)));
            assert_eq!(got[1]["output"].as_u64(), Some(7));
            assert_eq!((got[0]["role"].as_str(), got[0]["tier"].as_str()), (Some("worker"), Some("large")));
            assert_eq!(got[0]["model"], "claude-opus-5-6");
        });
    }

    #[test]
    fn user_rows_override_the_kit_table() {
        let kit = PriceTable::layered(None);
        let mut u = json!({"model":"gpt-5-codex","output":1_000_000,"unit":"tokens","source":"hook"});
        estimate(&mut u, &kit);
        assert!((u["amount"].as_f64().unwrap() - 10.0).abs() < 1e-9);
        let over = PriceTable::layered(Some("gpt-5-codex\t1\t1\t2\n"));
        let mut u = json!({"model":"gpt-5-codex","output":1_000_000,"unit":"tokens","source":"hook"});
        estimate(&mut u, &over);
        assert!((u["amount"].as_f64().unwrap() - 2.0).abs() < 1e-9);
    }
}

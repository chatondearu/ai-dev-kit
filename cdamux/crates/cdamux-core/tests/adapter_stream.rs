use cdamux_core::adapter::{self, stream};
use cdamux_core::log;
use std::io::Cursor;

const FULL: &str = include_str!("fixtures/claude-stream.jsonl");
const UNKNOWN: &str = include_str!("fixtures/claude-stream-unknown.jsonl");

fn kinds(stream: &str) -> Vec<(&'static str, Option<String>)> {
    let claude = adapter::get("claude").unwrap();
    stream::parse_stream(claude, stream)
        .into_iter()
        .map(|p| (p.kind, p.data["decision"].as_str().or(p.data["class"].as_str()).map(String::from)))
        .collect()
}

#[test]
fn fixture_yields_ordered_events_with_usd_usage_and_exit_class() {
    let k = |t, d: Option<&str>| (t, d.map(String::from));
    assert_eq!(
        kinds(FULL),
        vec![
            k("agent.turn", None),
            k("agent.turn", None),
            k("tool.call", Some("allow")),
            k("agent.turn", None),
            k("tool.call", Some("deny")),
            k("usage", None),
            k("agent.exit", Some("ok")),
        ]
    );
    let claude = adapter::get("claude").unwrap();
    let usage = stream::parse_stream(claude, FULL).into_iter().find(|p| p.kind == "usage").unwrap().data;
    assert_eq!((usage["unit"].as_str(), usage["source"].as_str()), (Some("usd"), Some("result")));
    assert_eq!(usage["amount"].as_f64(), Some(0.0123));
    assert_eq!((usage["input"].as_u64(), usage["cached"].as_u64(), usage["output"].as_u64()), (Some(110), Some(500), Some(40)), "input includes the cache writes");
    assert_eq!(usage["model"].as_str(), Some("claude-sonnet-5-5"));
}

#[test]
fn unknown_types_and_missing_usage_parse_without_a_usage_event() {
    let k = kinds(UNKNOWN);
    assert!(k.iter().all(|(t, _)| *t != "usage"));
    assert_eq!(k.last(), Some(&("agent.exit", Some("quality".to_string()))));
    assert_eq!(k.len(), 2, "init turn and exit only");
}

#[test]
fn codex_fixture_yields_events_and_one_estimated_usage() {
    let codex = adapter::get("codex").unwrap();
    let events = stream::parse_stream(codex, include_str!("fixtures/codex-stream.jsonl"));
    let kinds: Vec<_> = events.iter().map(|p| p.kind).collect();
    // Reasoning and the unknown item type give nothing.
    assert_eq!(kinds, ["agent.turn", "tool.call", "tool.call", "agent.turn", "usage", "agent.exit"]);
    let mut usage = events.iter().find(|p| p.kind == "usage").unwrap().data.clone();
    assert_eq!((usage["unit"].as_str(), usage["input"].as_u64(), usage["cached"].as_u64()), (Some("tokens"), Some(315), Some(24448)));
    cdamux_core::usage::estimate(&mut usage, &cdamux_core::usage::PriceTable::layered(None));
    assert_eq!((usage["unit"].as_str(), usage["source"].as_str()), (Some("usd"), Some("estimate")));
    let want = (315.0 * 1.25 + 24448.0 * 0.125 + 122.0 * 10.0) / 1e6;
    assert!((usage["amount"].as_f64().unwrap() - want).abs() < 1e-9);
    assert_eq!(events.last().unwrap().data["class"], "ok");
}

#[test]
fn codex_turn_failed_exits_with_a_failure_class() {
    let codex = adapter::get("codex").unwrap();
    let events = stream::parse_stream(codex, include_str!("fixtures/codex-stream-failed.jsonl"));
    let kinds: Vec<_> = events.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, ["agent.turn", "agent.exit"], "the bare `error` line is ignored");
    assert_eq!(events[1].data["class"], "infra");
    assert_eq!(events[1].data["error"], "stream disconnected");
}

#[test]
fn factory_fixture_yields_events_and_one_credits_usage() {
    let factory = adapter::get("factory").unwrap();
    let events = stream::parse_stream(factory, include_str!("fixtures/factory-stream.jsonl"));
    let decision = |p: &stream::Parsed| p.data["decision"].as_str().or(p.data["class"].as_str()).map(String::from);
    let got: Vec<_> = events.iter().map(|p| (p.kind, decision(p))).collect();
    let k = |t, d: Option<&str>| (t, d.map(String::from));
    assert_eq!(
        got,
        vec![
            k("agent.turn", None),
            k("agent.turn", None),
            k("tool.call", Some("allow")),
            k("tool.call", Some("allow")),
            k("tool.call", Some("error")),
            k("usage", None),
            k("agent.exit", Some("ok")),
        ]
    );
    let usage: Vec<_> = events.iter().filter(|p| p.kind == "usage").collect();
    assert_eq!(usage.len(), 1);
    let u = &usage[0].data;
    assert_eq!((u["unit"].as_str(), u["amount"].as_f64(), u["source"].as_str()), (Some("credits"), Some(1.5), Some("result")));
    assert_eq!((u["input"].as_u64(), u["cached"].as_u64(), u["output"].as_u64()), (Some(12), Some(500), Some(34)));
}

#[test]
fn ingesting_twice_appends_nothing_the_second_time() {
    let home = std::env::temp_dir().join(format!("cdamux-ingest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::env::set_var("CDAMUX_HOME", &home);
    let claude = adapter::get("claude").unwrap();
    let run = || stream::ingest(claude, "a1", Some("T1"), Cursor::new(FULL)).unwrap();
    let first = run();
    assert_eq!((first.appended, first.duplicate, first.failed), (7, 0, 0));
    let before = log::read_since(&log::log_dir().unwrap(), 0).len();
    let second = run();
    assert_eq!((second.appended, second.duplicate), (0, 7));
    assert_eq!(log::read_since(&log::log_dir().unwrap(), 0).len(), before);
    let _ = std::fs::remove_dir_all(&home);
}

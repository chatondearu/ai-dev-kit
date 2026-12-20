use cdamux_core::adapter::{self, stream};
use cdamux_core::log;
use cdamux_core::usage;
use std::io::Cursor;

const STREAM: &str = include_str!("fixtures/gemini-stream.jsonl");
const HOOKS: &str = include_str!("fixtures/gemini-hooks.jsonl");

#[test]
fn stream_fixture_yields_events_and_one_token_usage_with_an_estimate() {
    let gemini = adapter::get("gemini").unwrap();
    let events = stream::parse_stream(gemini, STREAM);
    let kinds: Vec<_> = events.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, ["agent.turn", "agent.turn", "tool.call", "tool.call", "usage", "agent.exit"]);

    let usages: Vec<_> = events.iter().filter(|p| p.kind == "usage").collect();
    assert_eq!(usages.len(), 1);
    let mut data = usages[0].data.clone();
    assert_eq!((data["unit"].as_str(), data["source"].as_str()), (Some("tokens"), Some("result")));
    assert_eq!((data["input"].as_u64(), data["cached"].as_u64(), data["output"].as_u64()), (Some(1000), Some(500), Some(200)));

    // The log's price table turns the token report into an estimated amount.
    usage::estimate(&mut data, &usage::PriceTable::layered(None));
    assert_eq!((data["unit"].as_str(), data["source"].as_str()), (Some("usd"), Some("estimate")));
    let want = (1000.0 * 1.25 + 500.0 * 0.31 + 200.0 * 10.0) / 1e6;
    assert!((data["amount"].as_f64().unwrap() - want).abs() < 1e-9);

    let exit = events.last().unwrap();
    assert_eq!(exit.data["class"], "ok");
}

#[test]
fn hook_payloads_become_tool_calls_with_the_decision_and_status() {
    let gemini = adapter::get("gemini").unwrap();
    let events: Vec<_> = HOOKS.lines().flat_map(|l| gemini.hook(l)).collect();
    let summary: Vec<_> = events
        .iter()
        .map(|p| (p.kind, p.data["decision"].as_str().or(p.data["status"].as_str()).unwrap_or("-")))
        .collect();
    assert_eq!(
        summary,
        [
            ("agent.status", "working"),
            ("tool.call", "allow"),
            ("tool.call", "deny"),
            ("tool.call", "allow"),
            ("agent.status", "idle"),
        ]
    );
    assert_eq!(events[2].data["tool"], "run_shell_command");
}

#[test]
fn ingesting_the_stream_twice_appends_nothing_the_second_time() {
    let home = std::env::temp_dir().join(format!("cdamux-gemini-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::env::set_var("CDAMUX_HOME", &home);
    let gemini = adapter::get("gemini").unwrap();
    let run = || stream::ingest(gemini, "a1", Some("T1"), Cursor::new(STREAM)).unwrap();
    let first = run();
    assert_eq!((first.appended, first.duplicate, first.failed), (6, 0, 0));
    let before = log::read_since(&log::log_dir().unwrap(), 0).len();
    let second = run();
    assert_eq!((second.appended, second.duplicate), (0, 6));
    assert_eq!(log::read_since(&log::log_dir().unwrap(), 0).len(), before);
    let _ = std::fs::remove_dir_all(&home);
}

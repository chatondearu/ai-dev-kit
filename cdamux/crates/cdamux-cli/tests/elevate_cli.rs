//! `elevate` ask kind (#663) through the binary under a temp CDAMUX_HOME: request format,
//! human-only answer, reply format, and the unchanged plain `ask`.

use cdamux_core::hermetic::Command;
use std::process::Output;

#[test]
fn elevate_request_answer_and_human_only() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    // `agent`: the caller's CDAMUX_AGENT_ID; None = a human outside any agent.
    let run = |agent: Option<&str>, args: &[&str]| -> Output {
        let mut c = Command::new(bin);
        c.args(args).env("CDAMUX_HOME", &home).env_remove("CDAMUX_AGENT_ID");
        if let Some(a) = agent {
            c.env("CDAMUX_AGENT_ID", a);
        }
        c.output().expect("spawn cdamux")
    };
    let ok = |agent: Option<&str>, args: &[&str]| {
        let out = run(agent, args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).expect("JSON");

    ok(None, &["state", "set", "agents", "a-eo", r#"{"id":"a-eo","role":"orchestrator","status":"working"}"#]);
    ok(None, &["state", "set", "agents", "a-ew", r#"{"id":"a-ew","role":"worker","parent":"a-eo","status":"working"}"#]);

    // Bad requests: exit 2, nothing delivered.
    for args in [
        vec!["msg", "send", "--to", "a-eo", "--kind", "elevate", "no action"],
        vec!["msg", "send", "--to", "a-eo", "--kind", "elevate", "--action", "Bad Name"],
        vec!["msg", "send", "--to", "a-eo", "--kind", "ask", "--action", "x", "text"],
    ] {
        assert_eq!(run(Some("a-ew"), &args).status.code(), Some(2), "{args:?}");
    }
    // Size limits: 17 args, a 257-byte arg, a 513-byte command, a multi-line command.
    let base = ["msg", "send", "--to", "a-eo", "--kind", "elevate", "--action", "x"];
    let (long_arg, long_cmd) = ("a".repeat(257), "c".repeat(513));
    let mut many = base.to_vec();
    for _ in 0..17 {
        many.extend(["--arg", "v"]);
    }
    for extra in [vec!["--arg", &long_arg], vec!["--command", &long_cmd], vec!["--command", "a\nb"]] {
        assert_eq!(run(Some("a-ew"), &[&base[..], &extra[..]].concat()).status.code(), Some(2), "{extra:?}");
    }
    assert_eq!(run(Some("a-ew"), &many).status.code(), Some(2), "17 args");

    // The request: one JSON document as the line's text; the sender is blocked.
    let sent = ok(
        Some("a-ew"),
        &["msg", "send", "--to", "a-eo", "--kind", "elevate", "--action", "pkg.install", "--arg", "htop", "--arg", "-y", "--command", "sudo apt install -y htop"],
    );
    let id = sent.split_whitespace().next().unwrap().to_string();
    let inbox = ok(None, &["msg", "read", "--agent", "a-eo"]);
    let line = json(inbox.lines().find(|l| l.contains(&id)).unwrap());
    assert_eq!(line["kind"], "elevate");
    assert_eq!(
        json(line["text"].as_str().unwrap()),
        json(r#"{"v":1,"action":"pkg.install","args":["htop","-y"],"command":"sudo apt install -y htop"}"#)
    );
    assert!(ok(None, &["state", "get", "agents", "a-ew"]).contains("blocked"));
    let feed = ok(None, &["events", "--since", "0", "--json"]);
    assert!(feed.lines().map(json).any(|e| e["id"] == id.as_str() && e["needs_human"] == true), "{feed}");

    // No agent answers: not `msg answer` from an agent, not a ref'd `answer` / `relay` send.
    let args = ["msg", "answer", &id, "--from", "orch", "--outcome", "approved"];
    assert_eq!(run(Some("a-eo"), &args).status.code(), Some(2));
    for kind in ["answer", "relay"] {
        let forged = run(Some("a-eo"), &["msg", "send", "--to", "a-ew", "--kind", kind, "--ref", &id, "approved"]);
        assert_eq!(forged.status.code(), Some(2), "{kind}");
    }
    // A plain ask is not answered with --outcome, an elevate ask needs it.
    assert_eq!(run(None, &["msg", "answer", &id, "--from", "alice", "yes"]).status.code(), Some(2));
    assert_eq!(run(None, &["msg", "answer", &id, "--from", "alice", "--outcome", "maybe"]).status.code(), Some(2));

    // The human answers: reply JSON is the whole text, output keeps its last 2 KB.
    let output = format!("{}tail\n", "x".repeat(3000));
    let v = json(&ok(None, &["msg", "answer", &id, "--from", "alice", "--json", "--outcome", "approved", "--exit-code", "3", &output]));
    assert_eq!((v["ask"].as_str(), v["worker"].as_str(), v["relayed"].clone()), (Some(id.as_str()), Some("a-ew"), true.into()));
    let worker_inbox = ok(None, &["msg", "read", "--agent", "a-ew"]);
    let answer = json(worker_inbox.lines().filter(|l| l.contains(r#""kind":"answer""#)).last().unwrap());
    assert_eq!(answer["ref"], id.as_str());
    let reply = json(answer["text"].as_str().unwrap());
    assert_eq!((reply["v"].as_u64(), reply["outcome"].as_str(), reply["exit_code"].as_i64()), (Some(1), Some("approved"), Some(3)));
    let out = reply["output"].as_str().unwrap();
    assert!(out.len() == 2048 && out.ends_with("tail\n"), "{}", out.len());
    // The feed closes the ask in the human's name, without the output (#653).
    let feed = ok(None, &["events", "--since", "0", "--json"]);
    let closed = feed.lines().map(json).find(|e| e.get("answered_by").is_some()).expect("closing line");
    assert_eq!((&closed["ref"], &closed["to"]), (&v["ask"], &"a-eo".into()));
    assert_eq!(closed["answered_by"], json(r#"{"id":"alice","role":"human"}"#));
    assert_eq!(closed["from"], "alice", "the human, not the asked orchestrator");
    assert!(closed.get("text").is_none(), "{closed}");
    // Answered once.
    assert_eq!(run(None, &["msg", "answer", &id, "--from", "alice", "--outcome", "refused"]).status.code(), Some(2));
    assert!(!ok(None, &["state", "get", "agents", "a-ew"]).contains("blocked"));

    // `manual` carries no exit code; a plain ask still answers as before.
    let second = ok(Some("a-ew"), &["msg", "send", "--to", "a-eo", "--kind", "elevate", "--action", "svc.restart"]);
    let id2 = second.split_whitespace().next().unwrap().to_string();
    ok(None, &["msg", "answer", &id2, "--from", "alice", "--outcome", "manual"]);
    // Quote- and newline-heavy output still fits the answer line (escaped twice).
    for (n, ch) in ["\"", "\n"].into_iter().enumerate() {
        let sent = ok(Some("a-ew"), &["msg", "send", "--to", "a-eo", "--kind", "elevate", "--action", &format!("heavy{n}")]);
        let hid = sent.split_whitespace().next().unwrap().to_string();
        let heavy = ch.repeat(2500);
        ok(None, &["msg", "answer", &hid, "--from", "alice", "--outcome", "approved", "--exit-code", "0", &heavy]);
        let inbox = ok(None, &["msg", "read", "--agent", "a-ew"]);
        let line = json(inbox.lines().find(|l| l.contains(&format!(r#""ref":"{hid}""#)) && l.contains(r#""kind":"answer""#)).unwrap());
        assert_eq!(json(line["text"].as_str().unwrap())["output"].as_str().unwrap().len(), 2048, "{ch:?}");
    }
    let ask = ok(Some("a-ew"), &["msg", "send", "--to", "a-eo", "--kind", "ask", "which schema?"]);
    let ask_id = ask.split_whitespace().next().unwrap().to_string();
    // --outcome is for elevate asks only.
    assert_eq!(run(None, &["msg", "answer", &ask_id, "--from", "alice", "--outcome", "approved"]).status.code(), Some(2));
    let label = "human via neomind/phone";
    ok(None, &["msg", "answer", &ask_id, "--from", label, "use v2"]);
    let feed = ok(None, &["events", "--since", "0", "--json"]);
    let closed = feed.lines().map(json).filter(|e| e.get("answered_by").is_some()).last().unwrap();
    assert_eq!((&closed["ref"], &closed["from"]), (&ask_id.as_str().into(), &label.into()));
    assert_eq!((&closed["answered_by"]["id"], &closed["answered_by"]["role"]), (&label.into(), &"human".into()));
    let worker_inbox = ok(None, &["msg", "read", "--agent", "a-ew"]);
    assert!(worker_inbox.contains(r#"{\"v\":1,\"outcome\":\"manual\",\"output\":\"\"}"#), "{worker_inbox}");
    assert!(worker_inbox.contains("[human via neomind/phone] use v2"));
}

//! Parent escalation rule (ADR-024 §7, #977): the tier of the fresh run after a `quality`
//! stop. Only the parent calls it; the run loop never does. Each decision is a
//! `tier.decide` event carrying its reason class, shown by `cdamux digest`.

use crate::log::{self, NewEvent};
use serde_json::{json, Value};
use std::io;

/// Why the run failed; only `capability` raises the tier.
pub const REASON_CLASSES: [&str; 3] = ["spec", "effort", "capability"];

const KIND: &str = "tier.decide";

fn raised(events: &[Value], subject: &str) -> bool {
    events.iter().any(|e| {
        let d = &e["data"];
        e["type"] == KIND && d["subject"] == subject && d["from"] != d["to"]
    })
}

fn refused(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, format!("{why}: ask the maintainer, do not spawn"))
}

/// Tier of the rerun of `subject` (`<repo>#<issue or worker>`) whose run at tier `failed`
/// stopped for `class`. Refused (nothing recorded) after a failure at `large` or above, and
/// on a second raise of the same subject. `xxl` is never returned.
pub fn decide(subject: &str, failed: &str, class: &str, caller: Option<&str>) -> io::Result<&'static str> {
    let invalid = |m: String| io::Error::new(io::ErrorKind::InvalidInput, m);
    if !subject.split_once('#').is_some_and(|(repo, id)| !repo.is_empty() && !id.is_empty()) {
        return Err(invalid(format!("subject '{subject}' is not <repo>#<issue or worker>")));
    }
    if !REASON_CLASSES.contains(&class) {
        return Err(invalid(format!("unknown reason class '{class}' (spec, effort, capability)")));
    }
    let (from, next) = match failed {
        "small" => ("small", "medium"),
        "medium" => ("medium", "large"),
        "large" | "xxl" => return Err(refused(format!("{subject} failed at {failed}"))),
        _ => return Err(invalid(format!("unknown tier '{failed}'"))),
    };
    let to = if class == "capability" { next } else { from };
    let data = json!({"subject": subject, "from": from, "to": to, "class": class});
    let mut ev = NewEvent::new(KIND, data).client("cdamux");
    if let Some(agent) = caller {
        ev = ev.actor_agent(agent);
    }
    // Checked under the append lock, so two parents cannot both raise one subject.
    let once = |dir: &std::path::Path| from == to || !raised(&log::read_since(dir, 0), subject);
    log::append_guarded(ev, &once).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => refused(format!("{subject} was already raised once")),
        _ => e,
    })?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::TempHome;

    #[test]
    fn decision_table() {
        TempHome::with(|_| {
            assert_eq!(decide("kit#1", "medium", "spec", None).unwrap(), "medium");
            assert_eq!(decide("kit#1", "medium", "effort", None).unwrap(), "medium");
            assert_eq!(decide("kit#1", "medium", "capability", Some("a-o")).unwrap(), "large");
            assert_eq!(decide("kit#2", "small", "capability", None).unwrap(), "medium");
            assert!(decide("1", "medium", "capability", None).is_err());
            assert!(decide("kit#3", "medium", "luck", None).is_err());
        });
    }

    #[test]
    fn a_second_failure_is_an_ask_not_a_spawn() {
        TempHome::with(|_| {
            decide("kit#1", "medium", "capability", None).unwrap();
            for (subject, failed) in [("kit#1", "large"), ("kit#1", "medium"), ("kit#2", "large"), ("kit#2", "xxl")] {
                let e = decide(subject, failed, "capability", None).unwrap_err();
                assert!(e.to_string().contains("ask the maintainer"), "{subject} {failed}: {e}");
            }
            let events = log::read_since(&log::log_dir().unwrap(), 0);
            assert_eq!(events.iter().filter(|e| e["type"] == KIND).count(), 1, "a refusal records nothing");
        });
    }
}

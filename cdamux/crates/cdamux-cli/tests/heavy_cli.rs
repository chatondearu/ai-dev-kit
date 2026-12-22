//! Heavy verify slots through `cdamux verify` (PLAN-679 slice 3, ADR-026 kept): the cases of
//! `tests/test_heavy_lock.sh` that exercise the lock end to end, plus the cross-engine pair
//! (a slot held by `lib/heavy-lock.sh` makes `cdamux verify` wait, and the reverse), since
//! both engines share `$CDAMUX_HOME/heavy`.

use cdamux_core::hermetic::Command;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

fn heavy_sh() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skills/core/cda-dev/scripts/lib/heavy-lock.sh")
}

struct Lab {
    home: tempfile::TempDir,
    repo: tempfile::TempDir,
}

impl Lab {
    fn new(agents: &str) -> Self {
        let lab = Lab { home: tempfile::tempdir().unwrap(), repo: tempfile::tempdir().unwrap() };
        std::fs::write(lab.repo.path().join("AGENTS.md"), agents).unwrap();
        lab
    }

    fn verify(&self, level: &str) -> Child {
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(["verify", "--level", level, "--repo"])
            .arg(self.repo.path())
            .env("CDAMUX_HOME", self.home.path())
            .env("ORCH_WORKER_ID", "722")
            .env("ORCH_REPO", self.repo.path())
            .env_remove("ORCH_VERIFY")
            .env_remove("ORCH_VERIFY_TRUST")
            .env_remove("ORCH_RUN_ID")
            .env_remove("ORCH_HEAVY_SLOTS")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn cdamux")
    }

    fn heavy(&self) -> PathBuf {
        self.home.path().join("heavy")
    }

    fn held(&self) -> bool {
        std::fs::read_dir(self.heavy()).is_ok_and(|rd| rd.flatten().any(|e| e.path().join("pid").is_file()))
    }

    fn status(&self) -> String {
        std::fs::read_to_string(self.repo.path().join(".orch/run/722.status")).unwrap_or_default()
    }

    fn locks(&self) -> Vec<Value> {
        std::fs::read_to_string(self.home.path().join("log/events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["type"] == "lock")
            .collect()
    }

    /// A bash process holding a slot until killed, as an `orch.sh` run would.
    fn bash_holder(&self) -> Child {
        let h = Command::new("bash")
            .args(["-c", "source \"$1\"; orch_heavy_acquire; sleep 30"])
            .arg("_")
            .arg(heavy_sh())
            .env("CDAMUX_HOME", self.home.path())
            .env_remove("ORCH_HEAVY_SLOTS")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        assert!(until(|| self.held()), "bash holder wrote its pid");
        h
    }
}

fn until(mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

fn finished(c: &mut Child) -> bool {
    until(|| c.try_wait().unwrap().is_some())
}

fn kill(c: &mut Child) {
    let _ = c.kill();
    let _ = c.wait();
}

fn actions(evs: &[Value]) -> Vec<&str> {
    evs.iter().map(|e| e["data"]["action"].as_str().unwrap()).collect()
}

#[test]
fn gate_takes_a_slot_and_light_does_not() {
    let lab = Lab::new("verify-gate: sleep 1\nverify-slice: sleep 1\n");
    let mut gate = lab.verify("gate");
    assert!(until(|| lab.held()), "the gate holds a slot while it runs");
    assert!(finished(&mut gate));
    assert!(!lab.held(), "the slot is released at exit");
    let evs = lab.locks();
    assert_eq!(actions(&evs), ["acquire", "release"]);
    assert!(evs.iter().all(|e| e["data"]["name"] == "heavy" && e["data"]["holder"].is_u64() && e["data"]["path"].is_string()));

    let mut light = lab.verify("slice");
    std::thread::sleep(Duration::from_millis(400));
    assert!(!lab.held(), "a light command takes no slot");
    assert!(finished(&mut light));
    assert_eq!(lab.locks().len(), 2, "no lock event for a light command");
}

#[test]
fn a_heavy_marker_takes_a_slot() {
    let lab = Lab::new("verify-slice: heavy sleep 1\n");
    let mut c = lab.verify("slice");
    assert!(until(|| lab.held()));
    assert!(finished(&mut c));
}

#[test]
fn a_bash_holder_makes_cdamux_wait_then_dead_pid_is_reaped() {
    let lab = Lab::new("verify-gate: true\n");
    let mut holder = lab.bash_holder();
    let mut c = lab.verify("gate");
    assert!(until(|| lab.status().starts_with("verify-wait|")), "queue shows verify-wait: {}", lab.status());
    std::thread::sleep(Duration::from_millis(300));
    assert!(c.try_wait().unwrap().is_none(), "cdamux waits on the bash slot");
    kill(&mut holder);
    assert!(finished(&mut c), "the dead holder is reaped and the verify runs");
    assert!(lab.status().is_empty(), "the phase is restored after the wait");
    assert_eq!(actions(&lab.locks()), ["wait", "acquire", "release"]);
}

#[test]
fn cdamux_holder_makes_bash_wait() {
    let lab = Lab::new("verify-gate: sleep 1.5\n");
    let mut c = lab.verify("gate");
    assert!(until(|| lab.held()));
    let t0 = Instant::now();
    let out = Command::new("bash")
        .args(["-c", "source \"$1\"; orch_heavy_acquire; orch_heavy_release"])
        .arg("_")
        .arg(heavy_sh())
        .env("CDAMUX_HOME", lab.home.path())
        .env_remove("ORCH_HEAVY_SLOTS")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(t0.elapsed() >= Duration::from_millis(500), "bash waited for the Rust slot");
    assert!(finished(&mut c));
}

#[test]
fn two_slots_let_two_gates_overlap() {
    // Long gate: under load, process start must not eat the overlap window.
    let lab = Lab::new("verify-gate: sleep 3\n");
    let spawn = || {
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(["verify", "--level", "gate", "--repo"])
            .arg(lab.repo.path())
            .env("CDAMUX_HOME", lab.home.path())
            .env("ORCH_HEAVY_SLOTS", "2")
            .env_remove("ORCH_VERIFY")
            // An orch session exports `untrusted`; `sleep 3` is not allowlisted and would be refused.
            .env_remove("ORCH_VERIFY_TRUST")
            .env_remove("ORCH_RUN_ID")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let (mut a, mut b) = (spawn(), spawn());
    let slots = || std::fs::read_dir(lab.heavy()).map_or(0, |rd| rd.flatten().filter(|e| e.path().join("pid").is_file()).count());
    let seen = until(|| slots() == 2);
    let dump = || {
        let ls: Vec<_> = std::fs::read_dir(lab.heavy()).map(|rd| rd.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
        format!("heavy/: {ls:?}\nlock events: {:#?}", lab.locks())
    };
    assert!(seen, "both gates hold a slot at once\n{}", dump());
    assert!(finished(&mut a) && finished(&mut b));
}

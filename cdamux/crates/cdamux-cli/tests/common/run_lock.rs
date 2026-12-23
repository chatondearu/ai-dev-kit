//! A foreign process holding a repo's run lock until killed, in both lock modes: `flock(2)` on
//! `orch.lock` plus `.run`, and the `orch.lock.d` directory used without `flock(1)`.

use cdamux_core::hermetic::Command;
use std::io::BufRead;
use std::path::Path;
use std::process::{Child, Stdio};

const HOLDER: &str = r#"$|=1; my($l,$run)=@ARGV; mkdir "$l.d";
for (["$l.d/pid",$$], ["$l.d/run",$run], ["$l.run",$run]) { open(F,">",$_->[0]) or die; print F "$_->[1]\n"; close F }
open(L,">>",$l) or die; flock(L,LOCK_EX) or die; print "ok\n"; sleep 60;"#;

pub fn hold_run_lock(repo: &Path, run: &str) -> Child {
    std::fs::create_dir_all(repo.join(".orch")).unwrap();
    let mut child = Command::new("perl")
        .args(["-MFcntl=:flock", "-e", HOLDER])
        .arg(repo.join(".orch/orch.lock"))
        .arg(run)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "ok", "run lock holder did not take the lock");
    child
}

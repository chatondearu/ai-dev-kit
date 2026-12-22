//! A throwaway pane must resolve `claude` inside the stub dir (#641), even when
//! the test process inherited the operator's login shell.

#[path = "common/tmux_lab.rs"]
mod tmux_lab;

use cdamux_core::hermetic::Command;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn which(bin: &str) -> Option<String> {
    Command::new("sh")
        .args(["-c", &format!("command -v {bin}")])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn tmux(args: &[&str]) -> String {
    let out = Command::new("tmux").args(args).output().expect("tmux");
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn wait_resolved(path: &Path, dump: &dyn Fn() -> String) -> String {
    let start = Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            if text.contains("END") {
                return text;
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "pane did not resolve claude\n{}",
            dump()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_prompt(target: &str) {
    let start = Instant::now();
    loop {
        let text = tmux(&["capture-pane", "-p", "-J", "-t", target]);
        let ready = text.lines().rev().find(|l| !l.trim().is_empty()).is_some_and(|l| {
            let t = l.trim_end();
            t.ends_with('$') || t.ends_with('#')
        });
        if ready {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "pane had no prompt\n{text}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn assert_inside_stub(text: &str, stub: &Path) {
    let line = text.lines().next().unwrap_or("").trim();
    assert!(
        Path::new(line).starts_with(stub),
        "pane resolved claude outside the stub dir: {line}"
    );
}

#[test]
fn pane_claude_resolves_inside_the_stub_dir() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let outside = which("claude");
    let tmp = tmux_lab::short_tempdir();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let server = tmux_lab::TmuxLab::new(&real_tmux, "hermetic", tmp.path());
    let other = tmux_lab::TmuxLab::new(&real_tmux, "hermetic", tmp.path());
    assert_ne!(
        server.socket, other.socket,
        "parallel runs must not share a socket"
    );
    assert!(server.socket.contains(&std::process::id().to_string()));

    std::fs::write(bin.join("tmux"), server.script("/dev/null")).unwrap();
    std::fs::write(bin.join("claude"), "#!/bin/sh\nprintf 'stub\\n'\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    for name in ["tmux", "claude"] {
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let _env = cdamux_core::env_lock();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    std::env::set_var("PATH", &path);
    std::env::set_var("TMUX_TMPDIR", tmp.path());
    let _env = tmux_lab::hermetic(tmp.path());
    std::env::remove_var("TMUX");
    // Login shells skip NixOS path setup when this is already set, so the pane
    // would keep the parent PATH and the assertion would not see a rebuilt one.
    std::env::remove_var("__NIXOS_SET_ENVIRONMENT_DONE");

    // No command: tmux starts default-shell (a login shell when default-command is empty).
    tmux(&["new-session", "-d", "-s", "def", "-x", "120", "-y", "24"]);
    let shell_opt = tmux(&["show-options", "-gv", "default-shell"]);
    assert_eq!(shell_opt.trim(), "/bin/sh", "default-shell: {shell_opt}");
    wait_prompt("=def:");

    let def_out = tmp.path().join("def.out");
    let via_out = tmp.path().join("via.out");
    let ask = |dest: &Path| {
        format!(
            "command -v claude > '{}'; printf END >> '{}'",
            dest.display(),
            dest.display()
        )
    };
    tmux(&["send-keys", "-t", "=def:", &ask(&def_out), "Enter"]);

    // The spawn path: the pane process is `$SHELL`, then the command is typed.
    let shell = std::env::var("SHELL").unwrap();
    assert_eq!(shell, "/bin/sh");
    tmux(&[
        "new-session",
        "-d",
        "-s",
        "via",
        "-x",
        "120",
        "-y",
        "24",
        &shell,
    ]);
    wait_prompt("=via:");
    tmux(&["send-keys", "-t", "=via:", &ask(&via_out), "Enter"]);

    let dump = || {
        format!(
            "def pane:\n{}\nvia pane:\n{}",
            tmux(&["capture-pane", "-p", "-J", "-t", "=def:"]),
            tmux(&["capture-pane", "-p", "-J", "-t", "=via:"])
        )
    };
    let def_text = wait_resolved(&def_out, &dump);
    let via_text = wait_resolved(&via_out, &dump);
    assert_inside_stub(&def_text, &bin);
    assert_inside_stub(&via_text, &bin);
    if let Some(real) = outside {
        let real = PathBuf::from(real);
        assert_ne!(PathBuf::from(def_text.lines().next().unwrap().trim()), real);
        assert_ne!(PathBuf::from(via_text.lines().next().unwrap().trim()), real);
    }
}

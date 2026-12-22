//! Guard (#969): every test of the workspace spawns through `hermetic::Command`, so a
//! surrounding orch session cannot change its result.

use std::path::{Path, PathBuf};

// Split, so that this file does not match itself.
const NEW: &str = concat!("Command", "::new(");
const STD_NEW: &str = concat!("process::", "Command", "::new(");

/// The test code of a source file: all of it, or its `#[cfg(test)]` items.
fn test_code(text: &str, all: bool) -> Vec<String> {
    if all {
        return vec![text.to_string()];
    }
    let mut regions = vec![];
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if !(line.starts_with("#[cfg(test)]") || line.starts_with("#[cfg(all(test")) {
            continue;
        }
        let mut region = String::new();
        // The item ends at its closing brace, in column 0, or at the `;` of a one-liner.
        for l in lines.by_ref() {
            region.push_str(l);
            region.push('\n');
            if l.starts_with('}') || (!l.starts_with([' ', '#']) && l.ends_with(';')) {
                break;
            }
        }
        regions.push(region);
    }
    regions
}

/// Why a piece of test code can spawn with the session variables, if it can.
fn leak(code: &str) -> Option<&'static str> {
    let word = |l: &str| l.split(|c: char| !c.is_alphanumeric()).any(|w| w == "Command");
    let uses = || code.lines().map(str::trim).filter(|l| l.starts_with("use ") && word(l));
    if code.contains(STD_NEW) {
        return Some("calls std::process::Command directly");
    }
    if uses().any(|l| l.contains("process::")) {
        return Some("imports std::process::Command");
    }
    let imported = uses().any(|l| l.contains("hermetic::"));
    let bare = code.match_indices(NEW).any(|(i, _)| !code[..i].ends_with("hermetic::"));
    (bare && !imported).then_some("spawns without importing hermetic::Command")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn every_test_spawns_through_the_hermetic_command() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let (mut bad, mut spawning) = (vec![], 0);
    for krate in std::fs::read_dir(crates).unwrap().flatten() {
        for (dir, in_tests) in [("tests", true), ("src", false)] {
            let mut files = vec![];
            rust_files(&krate.path().join(dir), &mut files);
            for f in files {
                let text = std::fs::read_to_string(&f).unwrap();
                let all = in_tests || f.to_string_lossy().ends_with("_tests.rs");
                for code in test_code(&text, all) {
                    spawning += usize::from(code.contains(NEW));
                    if let Some(why) = leak(&code) {
                        bad.push(format!("{}: {why}", f.strip_prefix(crates).unwrap().display()));
                    }
                }
            }
        }
    }
    assert!(spawning > 50, "the scan found only {spawning} spawning test files");
    assert!(bad.is_empty(), "use cdamux_core::hermetic::Command in tests:\n{}", bad.join("\n"));
}

#[test]
fn the_guard_sees_each_way_to_spawn() {
    let call = format!("{NEW}\"git\");");
    assert!(leak(&call).is_some(), "inherited through `use super::*`");
    assert!(leak(&format!("std::{STD_NEW}\"git\");")).is_some());
    assert!(leak(&format!("use std::process::{{Command, Stdio}};\n{call}")).is_some());
    assert!(leak(&format!("use cdamux_core::hermetic::Command;\n{call}")).is_none());
    assert!(leak(&format!("crate::hermetic::{call}")).is_none());
    assert!(leak("use std::os::unix::process::CommandExt;\nfn c() -> std::process::Command {").is_none());

    let src = format!("fn a() {{\n    {call}\n}}\n#[cfg(test)]\nmod x;\nfn b() {{\n    {call}\n}}\n#[cfg(test)]\nmod tests {{\n    {call}\n}}\n");
    let regions = test_code(&src, false);
    assert_eq!(regions.iter().filter(|r| r.contains(NEW)).count(), 1, "product code is not scanned: {regions:?}");
}

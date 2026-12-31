//! `cdamux --version` names the commit it was built from.

use cdamux_core::hermetic::Command;

#[test]
fn version_prints_the_release_and_the_commit() {
    let out = Command::new(env!("CARGO_BIN_EXE_cdamux")).arg("--version").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let commit = text
        .trim()
        .strip_prefix(concat!("cdamux ", env!("CARGO_PKG_VERSION"), " (commit "))
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or_else(|| panic!("{text}"));
    let hash = commit.strip_suffix("-dirty").unwrap_or(commit);
    assert!(commit == "unknown" || (hash.len() == 12 && hash.bytes().all(|b| b.is_ascii_hexdigit())), "{text}");
}

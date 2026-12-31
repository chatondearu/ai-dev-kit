//! Secrets stopped before publication (PLAN-factory-throughput slice 1.3, decision D6): the
//! broker (`cdamux worker push|pr-create|note`) and `cdamux merge` refuse a private key or a
//! token of a known form. Only the host config waives one, by fingerprint (`[secrets] waive`);
//! nothing in a repo can. What leaves this module (refusal, event) names the file, the line
//! and the form, never the value.
//!
//! [`scan`] is a short list of forms: a net, not a guarantee. See `docs/secrets.md`.
//!
//! Git content is read as objects (`rev-list`, `cat-file`), never as a patch: no attribute,
//! textconv or external diff of the repo can hide a file.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

/// `[secrets]` of the host config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretsConfig {
    /// `false` turns the check off.
    #[serde(default = "on")]
    pub scan: bool,
    /// Fingerprints of findings the maintainer accepts, as a refusal prints them.
    #[serde(default)]
    pub waive: Vec<String>,
}

fn on() -> bool {
    true
}

impl Default for SecretsConfig {
    fn default() -> Self {
        Self { scan: true, waive: Vec::new() }
    }
}

impl SecretsConfig {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The user's config. One that cannot be read waives nothing and scans.
    pub fn of_host() -> Self {
        crate::load_config().map(|c| c.secrets).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// File (secrets in the name masked), `commit message`, or the name of a text.
    pub path: String,
    /// `0`: the file name itself.
    pub line: usize,
    pub form: &'static str,
    pub fingerprint: String,
    /// First commit that brings it in; empty for a text that is in no commit.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub commit: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Found(Vec<Finding>),
    /// The content could not be read: nothing is published unchecked.
    Unreadable(String),
}

impl Refusal {
    pub fn findings(&self) -> &[Finding] {
        match self {
            Refusal::Found(f) => f,
            Refusal::Unreadable(_) => &[],
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let found = match self {
            Refusal::Unreadable(why) => return write!(out, "secrets: the content could not be checked, refused: {why}"),
            Refusal::Found(found) => found,
        };
        writeln!(out, "secrets: refused, {} finding(s):", found.len())?;
        for f in found {
            let commit = f.commit.get(..10).map(|c| format!("commit {c}, ")).unwrap_or_default();
            writeln!(out, "  {}:{}: {} ({commit}fingerprint {})", f.path, f.line, f.form, f.fingerprint)?;
        }
        write!(
            out,
            "Remove it from every commit that holds it (a later commit is not enough) and replace the secret. \
             A false positive: only the maintainer waives it, adding the fingerprint to [secrets] waive of the host config."
        )
    }
}

// --- the forms ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Chars {
    Alnum,
    AlnumDash,
    Word,
    WordDash,
    UpperDigit,
}

impl Chars {
    fn has(self, b: u8) -> bool {
        match self {
            Chars::Alnum => b.is_ascii_alphanumeric(),
            Chars::AlnumDash => b.is_ascii_alphanumeric() || b == b'-',
            Chars::Word => b.is_ascii_alphanumeric() || b == b'_',
            Chars::WordDash => b.is_ascii_alphanumeric() || b == b'_' || b == b'-',
            Chars::UpperDigit => b.is_ascii_uppercase() || b.is_ascii_digit(),
        }
    }
}

/// (form, prefix, characters after it, their least number, no more than that).
const TOKENS: [(&str, &str, Chars, usize, bool); 18] = [
    ("github-token", "ghp_", Chars::Alnum, 36, false),
    ("github-token", "gho_", Chars::Alnum, 36, false),
    ("github-token", "ghu_", Chars::Alnum, 36, false),
    ("github-token", "ghs_", Chars::Alnum, 36, false),
    ("github-token", "ghr_", Chars::Alnum, 36, false),
    ("github-token", "github_pat_", Chars::Word, 60, false),
    ("anthropic-key", "sk-ant-", Chars::WordDash, 80, false),
    ("openai-key", "sk-proj-", Chars::WordDash, 40, false),
    ("aws-access-key-id", "AKIA", Chars::UpperDigit, 16, true),
    ("slack-token", "xoxa-", Chars::AlnumDash, 20, false),
    ("slack-token", "xoxb-", Chars::AlnumDash, 20, false),
    ("slack-token", "xoxp-", Chars::AlnumDash, 20, false),
    ("google-api-key", "AIza", Chars::WordDash, 35, false),
    ("gitlab-token", "glpat-", Chars::WordDash, 20, false),
    ("npm-token", "npm_", Chars::Alnum, 36, false),
    ("stripe-key", "sk_live_", Chars::Alnum, 24, false),
    ("stripe-key", "rk_live_", Chars::Alnum, 24, false),
    ("slack-token", "xoxs-", Chars::AlnumDash, 20, false),
];

const PEM_BEGIN: &[u8] = b"-----BEGIN ";

struct Hit {
    form: &'static str,
    line: usize,
    start: usize,
    end: usize,
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// A token starts a word; an escaped newline or tab before it (`\n` in a JSON string) too.
fn word_start(data: &[u8], at: usize) -> bool {
    at == 0 || !data[at - 1].is_ascii_alphanumeric() || (at >= 2 && data[at - 2] == b'\\' && b"nrt".contains(&data[at - 1]))
}

/// The token of one of [`TOKENS`] at `at`: its form and end. A run of fewer than five distinct
/// characters is a placeholder (`xxxx…`).
fn token_at(data: &[u8], at: usize) -> Option<(&'static str, usize)> {
    let rest = &data[at..];
    TOKENS.iter().find_map(|&(form, prefix, chars, least, exact)| {
        let body = rest.strip_prefix(prefix.as_bytes())?;
        let run = body.iter().take_while(|&&b| chars.has(b)).count();
        if run < least || (exact && run != least) || body[..run].iter().collect::<HashSet<_>>().len() < 5 {
            return None;
        }
        word_start(data, at).then_some((form, at + prefix.len() + run))
    })
}

/// The end of a private key block at `at`: a `PRIVATE KEY` header followed by a line of
/// base64 (a header alone, as code that looks for one writes it, is not a key).
fn private_key_at(data: &[u8], at: usize) -> Option<usize> {
    let label_at = at + PEM_BEGIN.len();
    let head = &data[label_at..data.len().min(label_at + 64)];
    let label = &head[..find(head, b"-----")?];
    let plain = label.iter().all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ');
    if !plain || !(label.ends_with(b"PRIVATE KEY") || label.ends_with(b"PRIVATE KEY BLOCK")) {
        return None;
    }
    let body_at = label_at + label.len() + 5;
    let window = &data[body_at..data.len().min(body_at + 16 * 1024)];
    let close = find(window, b"-----END");
    let body = String::from_utf8_lossy(&window[..close.unwrap_or(window.len())]).replace("\\r", "").replace("\\n", "\n");
    let base64 = |line: &str| {
        let line = line.trim_matches(|c: char| c.is_whitespace() || "\"'`+>#,\\".contains(c));
        line.len() >= 16 && line.chars().all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
    };
    // A few lines only: armour headers (`Proc-Type:`, `Version:`) come before the key.
    let first = body.lines().take(8).find(|l| base64(l))?;
    Some(match close {
        Some(c) => body_at + c,
        None => find(window, first.trim().as_bytes()).map_or(body_at, |p| body_at + p + first.trim().len()),
    })
}

/// Every secret of a known form in `data`.
fn scan(data: &[u8]) -> Vec<Hit> {
    let mut hits = Vec::new();
    let (mut at, mut line) = (0, 1);
    while at < data.len() {
        let found = match data[at] {
            b'\n' => {
                line += 1;
                None
            }
            b'-' if data[at..].starts_with(PEM_BEGIN) => private_key_at(data, at).map(|end| ("private-key", end)),
            b'g' | b's' | b'r' | b'x' | b'n' | b'A' => token_at(data, at),
            _ => None,
        };
        match found {
            Some((form, end)) => {
                hits.push(Hit { form, line, start: at, end });
                line += data[at..end].iter().filter(|&&b| b == b'\n').count();
                at = end;
            }
            None => at += 1,
        }
    }
    hits
}

/// `name` for a message: secrets in it masked, control characters escaped.
fn shown(name: &str) -> String {
    let mut out = String::new();
    let mut done = 0;
    for h in scan(name.as_bytes()) {
        out.push_str(&String::from_utf8_lossy(&name.as_bytes()[done..h.start]));
        out.push_str("<redacted>");
        done = h.end;
    }
    out.push_str(&String::from_utf8_lossy(&name.as_bytes()[done..]));
    out.chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect()
}

// --- git ---------------------------------------------------------------------------------

/// Makes the `git` command of the repo being checked.
pub type Git<'a> = &'a dyn Fn() -> Command;

/// `git` as the scanner runs it: the real objects and parents, whatever the repo replaces.
fn plumbing(git: Git) -> Command {
    let mut c = git();
    c.env("GIT_NO_REPLACE_OBJECTS", "1").env("GIT_GRAFT_FILE", "/dev/null").args(["-c", "log.showSignature=false"]);
    c
}

/// Stdout of `git args`, with `input` on stdin.
fn output(git: Git, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = plumbing(git)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run git: {e}"))?;
    let mut stdin = child.stdin.take();
    let out = std::thread::scope(|s| {
        s.spawn(move || stdin.take().map(|mut p| p.write_all(input)));
        child.wait_with_output()
    })
    .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let why = String::from_utf8_lossy(&out.stderr);
        Err(format!("git {} failed: {}", args[0], why.trim()))
    }
}

/// Hand the content of each blob of `ids` to `each`, one at a time.
fn blobs(git: Git, ids: &[&str], mut each: impl FnMut(&str, &[u8])) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut child = plumbing(git)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run git: {e}"))?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let read = std::thread::scope(|s| {
        s.spawn(move || stdin.map(|mut p| ids.iter().try_for_each(|id| writeln!(p, "{id}"))));
        let mut out = BufReader::new(stdout.ok_or("no git output")?);
        for id in ids {
            let mut header = String::new();
            out.read_line(&mut header).map_err(|e| e.to_string())?;
            let size = match header.split_whitespace().collect::<Vec<_>>()[..] {
                [_, "blob", size] => size.parse::<usize>().map_err(|e| e.to_string())?,
                _ => return Err(format!("object {id} is not a readable blob")),
            };
            let mut data = vec![0; size + 1];
            out.read_exact(&mut data).map_err(|e| e.to_string())?;
            each(id, &data[..size]);
        }
        Ok::<(), String>(())
    });
    if read.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    read
}

/// The same secret at the same place has the same fingerprint on every host.
fn fingerprint(git: Git, form: &str, path: &str, value: &[u8]) -> Result<String, String> {
    let input = [form.as_bytes(), b"\0", path.as_bytes(), b"\0", value].concat();
    let out = output(git, &["hash-object", "--stdin"], &input)?;
    String::from_utf8_lossy(&out).get(..16).map(String::from).ok_or_else(|| "git hash-object gave no id".into())
}

/// One file a commit changes.
struct Change {
    commit: String,
    path: String,
    old: String,
    new: String,
}

/// The `log --raw -z --format=commit:%H` output.
fn changes(raw: &[u8]) -> Vec<Change> {
    let mut out = Vec::new();
    let mut commit = String::new();
    let mut tokens = raw.split(|&b| b == 0).map(String::from_utf8_lossy);
    while let Some(token) = tokens.next() {
        let token = token.trim_start_matches('\n');
        if let Some(sha) = token.strip_prefix("commit:") {
            commit = sha.trim().to_string();
        } else if let Some(meta) = token.strip_prefix(':') {
            let path = tokens.next().unwrap_or_default().into_owned();
            let f: Vec<&str> = meta.split_whitespace().collect();
            // 160000: a gitlink names a commit of another repo.
            if let [_, mode, old, new, _] = f[..] {
                if mode != "160000" {
                    out.push(Change { commit: commit.clone(), path, old: old.into(), new: new.into() });
                }
            }
        }
    }
    out
}

/// Blob id → the secrets in it (form, line, value).
type Hits = HashMap<String, Vec<(&'static str, usize, Vec<u8>)>>;

/// The findings so far, one per fingerprint.
#[derive(Default)]
struct Found {
    list: Vec<Finding>,
    seen: HashSet<String>,
}

impl Found {
    fn add(&mut self, git: Git, path: &str, line: usize, form: &'static str, value: &[u8], commit: &str) -> Result<(), String> {
        let fingerprint = fingerprint(git, form, path, value)?;
        if self.seen.insert(fingerprint.clone()) {
            self.list.push(Finding { path: shown(path), line, form, fingerprint, commit: commit.into() });
        }
        Ok(())
    }

    fn text(&mut self, git: Git, name: &str, data: &[u8], commit: &str) -> Result<(), String> {
        scan(data).iter().try_for_each(|h| self.add(git, name, h.line, h.form, &data[h.start..h.end], commit))
    }
}

/// What the commits of `revs` (rev-list arguments) bring: file contents and names, and commit
/// messages. A secret a file already held before a commit is not counted again.
fn find_in_range(git: Git, revs: &[&str]) -> Result<Vec<Finding>, String> {
    let checked = |head: &[&str]| {
        let mut args: Vec<&str> = head.to_vec();
        args.extend_from_slice(revs);
        args.push("--");
        output(git, &args, b"")
    };
    let listed = checked(&["rev-list", "--objects"])?;
    let listed = String::from_utf8_lossy(&listed);
    let fresh: HashSet<&str> = listed.lines().filter_map(|l| l.split(' ').next()).collect();
    let mut found = Found::default();

    let messages = checked(&["log", "--reverse", "--format=%x00%H%x00%B"])?;
    let mut parts = messages.split(|&b| b == 0).skip(1);
    while let (Some(sha), Some(body)) = (parts.next(), parts.next()) {
        found.text(git, "commit message", body, &String::from_utf8_lossy(sha))?;
    }

    let raw = checked(&[
        "log", "--reverse", "--topo-order", "--diff-merges=separate", "--root", "--raw", "-z", "--no-renames", "--no-abbrev", "--format=commit:%H",
    ])?;
    let changes = changes(&raw);
    let new: HashSet<&str> = changes.iter().map(|c| c.new.as_str()).filter(|id| fresh.contains(id)).collect();
    let mut hits: Hits = HashMap::new();
    let keep = |hits: &mut Hits, id: &str, data: &[u8]| {
        let found: Vec<_> = scan(data).iter().map(|h| (h.form, h.line, data[h.start..h.end].to_vec())).collect();
        if !found.is_empty() {
            hits.insert(id.to_string(), found);
        }
    };
    blobs(git, &new.iter().copied().collect::<Vec<_>>(), |id, data| keep(&mut hits, id, data))?;
    // What those files held before, when it was not just read.
    let dirty: HashSet<&str> = changes.iter().filter(|c| hits.contains_key(&c.new)).map(|c| c.old.as_str()).collect();
    let before: Vec<&str> = dirty.into_iter().filter(|id| !new.contains(id) && id.bytes().any(|b| b != b'0')).collect();
    blobs(git, &before, |id, data| keep(&mut hits, id, data))?;

    for c in &changes {
        if c.old.bytes().all(|b| b == b'0') {
            for h in scan(c.path.as_bytes()) {
                found.add(git, &c.path, 0, h.form, &c.path.as_bytes()[h.start..h.end], &c.commit)?;
            }
        }
        let Some(now) = hits.get(&c.new).filter(|_| new.contains(c.new.as_str())) else { continue };
        let held = hits.get(&c.old);
        for (form, line, value) in now {
            if !held.is_some_and(|h| h.iter().any(|(f, _, v)| f == form && v == value)) {
                found.add(git, &c.path, *line, form, value, &c.commit)?;
            }
        }
    }
    Ok(found.list)
}

fn verdict(found: Result<Vec<Finding>, String>, cfg: &SecretsConfig) -> Result<(), Refusal> {
    let mut found = found.map_err(Refusal::Unreadable)?;
    found.retain(|f| !cfg.waive.contains(&f.fingerprint));
    if found.is_empty() {
        Ok(())
    } else {
        Err(Refusal::Found(found))
    }
}

/// Refuse when the commits of `revs` bring a secret the host config does not waive.
pub fn check_range(git: Git, revs: &[&str], cfg: &SecretsConfig) -> Result<(), Refusal> {
    if !cfg.scan {
        return Ok(());
    }
    verdict(find_in_range(git, revs), cfg)
}

/// [`check_range`] for texts that are in no commit, each with the name a refusal gives it.
/// `git` only makes fingerprints.
pub fn check_texts(git: Git, texts: &[(&str, &[u8])], cfg: &SecretsConfig) -> Result<(), Refusal> {
    if !cfg.scan {
        return Ok(());
    }
    let mut found = Found::default();
    let read = texts.iter().try_for_each(|(name, data)| found.text(git, name, data, ""));
    verdict(read.map(|()| found.list), cfg)
}

/// The refusal of a broker command as a `tool.call` deny event (ADR-028 decision 5).
pub(crate) fn log_denial(tool: &str, repo: &Path, refusal: &Refusal) {
    let data = serde_json::json!({"tool": tool, "decision": "deny", "rule": "secret", "findings": refusal.findings()});
    let mut ev = crate::log::NewEvent::new("tool.call", data).client("cdamux-broker");
    ev.repo = Some(repo.display().to_string());
    if let Some(agent) = std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty()) {
        ev = ev.actor_agent(&agent);
    }
    crate::log::emit(ev);
}

/// Fake secrets of the tests, built at run time: written out, they would refuse this repo.
#[cfg(test)]
pub(crate) mod fake {
    pub(crate) const BODY: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCfake";

    pub(crate) fn private_key() -> String {
        let dashes = "-".repeat(5);
        format!("{dashes}BEGIN RSA PRIVATE KEY{dashes}\n{BODY}\n{dashes}END RSA PRIVATE KEY{dashes}\n")
    }

    pub(crate) fn github_token() -> String {
        format!("ghp_{}", "a1B2c3D4e5F6".repeat(3))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;

    fn forms(text: &str) -> Vec<(&'static str, usize)> {
        scan(text.as_bytes()).iter().map(|h| (h.form, h.line)).collect()
    }

    #[test]
    fn known_forms_are_found_and_look_alikes_are_not() {
        let key = fake::private_key();
        assert_eq!(forms(&format!("a\n{key}")), [("private-key", 2)]);
        // In a JSON string, on one line.
        assert_eq!(forms(&format!(r#"{{"private_key": "{}"}}"#, key.replace('\n', "\\n"))), [("private-key", 1)]);
        for (prefix, len, form) in [
            ("ghp_", 36, "github-token"),
            ("github_pat_", 60, "github-token"),
            ("sk-ant-", 80, "anthropic-key"),
            ("sk-proj-", 40, "openai-key"),
            ("AKIA", 16, "aws-access-key-id"),
            ("xoxb-", 20, "slack-token"),
            ("AIza", 35, "google-api-key"),
            ("glpat-", 20, "gitlab-token"),
            ("npm_", 36, "npm-token"),
            ("sk_live_", 24, "stripe-key"),
        ] {
            let body: String = "A1B2C3D4E5".chars().cycle().take(len).collect();
            assert_eq!(forms(&format!("x = \"{prefix}{body}\"")), [(form, 1)], "{prefix}");
            assert_eq!(forms(&format!("x\\n{prefix}{body}")), [(form, 1)], "{prefix} after an escaped newline");
            assert!(forms(&format!("x{prefix}{body}")).is_empty(), "{prefix} inside a word");
            assert!(forms(&format!("{prefix}{}", &body[..len - 1])).is_empty(), "{prefix} too short");
            assert!(forms(&format!("{prefix}{}", "X".repeat(len))).is_empty(), "{prefix} placeholder");
        }
        let dashes = "-".repeat(5);
        let header = format!("{dashes}BEGIN PRIVATE KEY{dashes}");
        for harmless in [header.clone(), format!("{header}\n...\n"), format!("if line == \"{header}\" {{\n    refuse_it();\n}}")] {
            assert!(forms(&harmless).is_empty(), "{harmless}");
        }
        assert!(forms(&key.replace("PRIVATE", "PUBLIC")).is_empty());
    }

    fn git_in(dir: &Path) -> impl Fn() -> std::process::Command + '_ {
        move || {
            let mut c = Command::new("git");
            c.current_dir(dir).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null");
            c
        }
    }

    fn run(dir: &Path, args: &[&str]) {
        let ok = git_in(dir)().args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).status().unwrap().success();
        assert!(ok, "git {args:?}");
    }

    fn commit(dir: &Path, file: &str, content: &str, message: &str) {
        std::fs::write(dir.join(file), content).unwrap();
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-qm", message]);
    }

    fn found(dir: &Path, cfg: &SecretsConfig) -> Vec<Finding> {
        match check_range(&git_in(dir), &["HEAD", "--not", "base"], cfg) {
            Ok(()) => Vec::new(),
            Err(Refusal::Found(f)) => f,
            Err(e) => panic!("{e}"),
        }
    }

    fn repo() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        run(t.path(), &["init", "-q", "-b", "main"]);
        commit(t.path(), "a.txt", "a\n", "a");
        run(t.path(), &["branch", "base"]);
        t
    }

    #[test]
    fn a_key_in_an_intermediate_commit_is_found_and_never_printed() {
        let t = repo();
        let d = t.path();
        let key = fake::private_key();
        commit(d, "id.pem", &format!("# key\n{key}"), "add");
        // An attribute that would hide the content from a patch.
        commit(d, ".gitattributes", "* -diff\n", "attributes");
        std::fs::remove_file(d.join("id.pem")).unwrap();
        commit(d, "b.txt", "b\n", "remove");
        let cfg = SecretsConfig::default();
        let f = found(d, &cfg);
        assert_eq!(f.iter().map(|f| (f.path.as_str(), f.line, f.form)).collect::<Vec<_>>(), [("id.pem", 2, "private-key")]);
        let text = Refusal::Found(f.clone()).to_string();
        assert!(text.contains("id.pem:2: private-key (commit "), "{text}");
        assert!(!text.contains(fake::BODY) && !serde_json::to_string(&f).unwrap().contains(fake::BODY), "{text}");

        let waived = SecretsConfig { waive: vec![f[0].fingerprint.clone()], ..Default::default() };
        assert!(found(d, &waived).is_empty());
        assert!(found(d, &SecretsConfig { scan: false, ..Default::default() }).is_empty());
        // The waiver is for that value at that path only.
        commit(d, "other.pem", &key, "copy");
        assert_eq!(found(d, &waived).iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["other.pem"]);
    }

    #[test]
    fn names_messages_and_merges_are_read_and_old_content_is_not_counted_again() {
        let t = repo();
        let d = t.path();
        let token = fake::github_token();
        commit(d, "c.txt", "c\n", &format!("use {token}"));
        commit(d, &format!("{token}.txt"), "n\n", "name");
        let f = found(d, &SecretsConfig::default());
        let at: Vec<_> = f.iter().map(|f| (f.path.clone(), f.line)).collect();
        assert_eq!(at, [("commit message".to_string(), 1), ("<redacted>.txt".to_string(), 0)]);
        assert!(!Refusal::Found(f).to_string().contains(&token));

        // Brought in by the resolution of a merge only.
        let t = repo();
        let d = t.path();
        run(d, &["switch", "-qc", "side"]);
        commit(d, "s.txt", "s\n", "side");
        run(d, &["switch", "-q", "main"]);
        run(d, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
        commit(d, "evil.txt", &token, "merge side");
        assert_eq!(found(d, &SecretsConfig::default()).iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["evil.txt"]);

        // Already on the base: editing the file elsewhere adds nothing.
        let t = repo();
        let d = t.path();
        commit(d, "old.txt", &format!("{token}\n"), "old");
        run(d, &["branch", "-f", "base"]);
        commit(d, "old.txt", &format!("{token}\nmore\n"), "edit");
        assert!(found(d, &SecretsConfig::default()).is_empty());
    }

    #[test]
    fn texts_are_checked_and_an_unreadable_range_refuses() {
        let t = repo();
        let git = git_in(t.path());
        let cfg = SecretsConfig::default();
        let token = fake::github_token();
        let err = check_texts(&git, &[("PR title", b"fine"), ("PR body", format!("a\n{token}").as_bytes())], &cfg).unwrap_err();
        assert!(err.to_string().contains("PR body:2: github-token (fingerprint ") && !err.to_string().contains(&token), "{err}");
        assert!(matches!(check_range(&git, &["no-such-rev"], &cfg), Err(Refusal::Unreadable(_))));
    }

    /// Acceptance of slice 1.3: the forms match nothing that was ever committed here.
    #[test]
    fn the_history_of_this_repository_has_no_finding() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let git = || {
            let mut c = Command::new("git");
            c.current_dir(dir);
            c
        };
        // A source archive (nix build) has no history.
        if !git().args(["rev-parse", "--verify", "--quiet", "HEAD"]).output().is_ok_and(|o| o.status.success()) {
            return;
        }
        if let Err(e) = check_range(&git, &["HEAD"], &SecretsConfig::default()) {
            panic!("{e}");
        }
    }
}

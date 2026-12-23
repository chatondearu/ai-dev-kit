//! Open a foam document in an external app (`[open]`, PRD-1005 slice 2).
//!
//! Paths can come from pane output, so two rules hold: a path is opened only when it
//! resolves inside a known project, and the app gets an argument list, never a shell line.

use crate::worktree::{git_toplevel, list_worktrees};
use crate::{discover_projects, ProjectsConfig};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// How long the opener is watched before it is taken to be a running app.
pub const OPEN_WAIT: Duration = Duration::from_secs(3);

/// `[open]`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenConfig {
    #[serde(default)]
    pub app: OpenApp,
    /// Used when `app = "custom"`: words (quotes group), with `{path}`, `{dir}`, `{heading}`.
    #[serde(default)]
    pub custom_command: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OpenApp {
    #[default]
    Fluffmind,
    System,
    Custom,
}

/// What to open, before any disk or git lookup (those run off the UI thread).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenTargetDoc {
    /// `sub` (`foam`, `foam/board`) of the repository holding `repo`.
    Dir { repo: PathBuf, sub: &'static str },
    /// A path as written in the preview of a row whose cwd is `base`.
    File { base: PathBuf, token: String, heading: String },
}

/// The `.md` path under a `foam/` directory covering byte `at` of `line`, and its
/// `#heading` ("" without one).
pub fn foam_doc_at(line: &str, at: usize) -> Option<(String, String)> {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | '~' | '#');
    if !line.get(at..)?.chars().next().is_some_and(part) {
        return None;
    }
    let start = line[..at].char_indices().rev().take_while(|(_, c)| part(*c)).last().map_or(at, |(i, _)| i);
    let end = line[at..].find(|c| !part(c)).map_or(line.len(), |i| at + i);
    let token = line[start..end].trim_end_matches(['.', '#']);
    let (path, heading) = token.split_once('#').unwrap_or((token, ""));
    // The heading is pane text passed to the app: it must not read as an option.
    (path.ends_with(".md") && path.split('/').any(|c| c == "foam"))
        .then(|| (path.to_string(), heading.trim_start_matches('-').to_string()))
}

/// Canonical `path` when it lies in a discovered project or in one of its git worktrees.
/// Both sides are canonicalized, so `..` and symlinks cannot leave them.
fn confine(projects: &ProjectsConfig, path: &Path) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    let known: Vec<PathBuf> = discover_projects(projects)
        .into_iter()
        .filter_map(|p| p.path.canonicalize().ok())
        .collect();
    let inside = |root: &Path| path.starts_with(root);
    // Worktrees are asked from the project side: a `.git` file in an unknown folder
    // cannot claim to belong to one.
    let ok = known.iter().any(|p| inside(p))
        || known.iter().filter(|p| p.join(".git/worktrees").is_dir()).any(|p| {
            list_worktrees(p).is_ok_and(|trees| {
                trees.iter().filter_map(|t| t.path.canonicalize().ok()).any(|t| inside(&t))
            })
        });
    ok.then_some(path)
}

/// `rel` under `base`, else under the repository root of `base`.
fn locate(base: &Path, rel: &str) -> Option<PathBuf> {
    // A row with no cwd must not resolve against the directory cdamux runs in.
    if !base.is_absolute() {
        return None;
    }
    let rel = match (rel.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(rel),
    };
    let direct = base.join(&rel);
    if direct.exists() {
        return Some(direct);
    }
    git_toplevel(base).map(|top| top.join(&rel)).filter(|p| p.exists())
}

/// Split `custom_command` into words, then fill the placeholders of each word. The split
/// comes first, so a path with spaces or shell characters stays one plain argument.
fn custom_argv(command: &str, path: &str, dir: &str, heading: &str) -> Result<Vec<String>, String> {
    let mut words: Vec<String> = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in command.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    if quote.is_some() {
        return Err("[open] custom_command: unclosed quote".into());
    }
    if words.is_empty() {
        return Err("[open] custom_command is empty".into());
    }
    // One pass: a value that itself holds `{dir}` is not expanded again.
    let fill = |word: String| {
        let (mut out, mut rest) = (String::new(), word.as_str());
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            let hit = [("{path}", path), ("{dir}", dir), ("{heading}", heading)]
                .into_iter()
                .find(|(key, _)| rest.starts_with(key));
            let (value, skip) = hit.map_or(("{", 1), |(key, value)| (value, key.len()));
            out.push_str(value);
            rest = &rest[skip..];
        }
        out + rest
    };
    Ok(words.into_iter().map(fill).collect())
}

/// Resolve `target`, check it, and hand it to the configured app through `run` (an argv).
/// `Ok` is the status line: what was opened, and how when a fallback was used.
pub fn open_doc(
    open: &OpenConfig,
    projects: &ProjectsConfig,
    target: &OpenTargetDoc,
    run: &dyn Fn(&[String]) -> Result<(), String>,
) -> Result<String, String> {
    let (found, wanted, heading) = match target {
        OpenTargetDoc::Dir { repo, sub } => {
            (locate(repo, sub).filter(|p| p.is_dir()), format!("{sub}/ in {}", repo.display()), "")
        }
        OpenTargetDoc::File { base, token, heading } => {
            (locate(base, token).filter(|p| p.is_file()), token.clone(), heading.as_str())
        }
    };
    let found = found.ok_or_else(|| format!("open: no {wanted}"))?;
    let path = confine(projects, &found)
        .ok_or_else(|| format!("open: refused, {} is outside the known projects", found.display()))?;
    // A symlink must not turn a document into something the system would launch.
    let kind_ok = match target {
        OpenTargetDoc::Dir { .. } => path.extension().is_none_or(|e| e != "app"),
        OpenTargetDoc::File { .. } => path.extension().is_some_and(|e| e == "md"),
    };
    if !kind_ok {
        return Err(format!("open: refused, {} links to {}", found.display(), path.display()));
    }
    let dir = if path.is_dir() { path.as_path() } else { path.parent().unwrap_or(&path) };
    let (path_s, dir_s) = (path.to_string_lossy().into_owned(), dir.to_string_lossy().into_owned());
    let shown = found.display();
    let system = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let start = |argv: Vec<String>| run(&argv).map_err(|e| format!("open: {}: {e}", argv[0]));
    match open.app {
        OpenApp::System => {
            start(vec![system.into(), path_s])?;
            Ok(format!("opened {shown} with {system}"))
        }
        OpenApp::Custom => {
            let argv = custom_argv(&open.custom_command, &path_s, &dir_s, heading)?;
            let program = argv[0].clone();
            start(argv)?;
            Ok(format!("opened {shown} with {program}"))
        }
        OpenApp::Fluffmind => {
            if run(&["fluffmind".into(), "open".into(), path_s.clone()]).is_ok() {
                return Ok(format!("opened {shown} in Fluffmind"));
            }
            if cfg!(target_os = "macos") {
                start(vec![system.into(), "-a".into(), "Fluffmind".into()])?;
                Ok(format!("fluffmind open failed: opened the Fluffmind app, {shown} not selected"))
            } else {
                start(vec![system.into(), path_s])?;
                Ok(format!("fluffmind open failed: opened {shown} with {system}"))
            }
        }
    }
}

/// Start `argv` with no terminal and watch it for at most `limit`. An app still running
/// then counts as opened; it is left alone and reaped in the background.
pub fn run_opener(argv: &[String], limit: Duration) -> Result<(), String> {
    let (program, args) = argv.split_first().ok_or("empty command")?;
    let mut command = std::process::Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Its own group: closing the tmux popup does not take the app with it.
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let end = Instant::now() + limit;
    while Instant::now() < end {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => return Err(status.to_string()),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
    use crate::ProjectRoot;
    use std::cell::RefCell;

    /// `<tmp>/root/app` is the only known project; `<tmp>/outside` is not one.
    struct Lab {
        tmp: PathBuf,
        repo: PathBuf,
        projects: ProjectsConfig,
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.tmp);
        }
    }

    fn lab(name: &str) -> Lab {
        let tmp = std::env::temp_dir().join(format!("cdamux-open-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let repo = tmp.join("root/app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("foam/board")).unwrap();
        std::fs::write(repo.join("foam/board/a.md"), "x").unwrap();
        std::fs::create_dir_all(tmp.join("outside/foam")).unwrap();
        std::fs::write(tmp.join("outside/foam/s.md"), "x").unwrap();
        let tmp = tmp.canonicalize().unwrap();
        let repo = tmp.join("root/app");
        let mut projects = ProjectsConfig::default();
        projects.roots = vec![ProjectRoot { path: tmp.join("root"), label: "r".into() }];
        Lab { tmp, repo, projects }
    }

    fn cfg(app: OpenApp, custom: &str) -> OpenConfig {
        OpenConfig { app, custom_command: custom.into() }
    }

    fn file(base: &Path, token: &str) -> OpenTargetDoc {
        OpenTargetDoc::File { base: base.into(), token: token.into(), heading: "Goal".into() }
    }

    /// Run `open_doc` with a stub that fails for the programs in `failing`.
    fn open(
        lab: &Lab,
        cfg: &OpenConfig,
        target: &OpenTargetDoc,
        failing: &[&str],
    ) -> (Result<String, String>, Vec<Vec<String>>) {
        let calls = RefCell::new(Vec::new());
        let out = open_doc(cfg, &lab.projects, target, &|argv| {
            calls.borrow_mut().push(argv.to_vec());
            if failing.contains(&argv[0].as_str()) { Err("boom".into()) } else { Ok(()) }
        });
        (out, calls.into_inner())
    }

    const SYSTEM: &str = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };

    #[test]
    fn each_app_gets_its_argument_list() {
        let lab = lab("apps");
        let path = lab.repo.join("foam/board/a.md").display().to_string();
        let dir = lab.repo.join("foam/board").display().to_string();
        let target = file(&lab.repo, "foam/board/a.md");

        let (out, calls) = open(&lab, &cfg(OpenApp::Fluffmind, ""), &target, &[]);
        assert!(out.unwrap().ends_with("in Fluffmind"));
        assert_eq!(calls, [["fluffmind", "open", &path]]);

        let (out, calls) = open(&lab, &cfg(OpenApp::System, ""), &target, &[]);
        assert!(out.unwrap().ends_with(&format!("with {SYSTEM}")));
        assert_eq!(calls, [[SYSTEM, &path]]);

        let custom = cfg(OpenApp::Custom, "ed -a 'My App' --at={dir} {path}#{heading} {x}");
        let (out, calls) = open(&lab, &custom, &target, &[]);
        assert!(out.unwrap().ends_with("with ed"));
        let want = ["ed", "-a", "My App", &format!("--at={dir}"), &format!("{path}#Goal"), "{x}"];
        assert_eq!(calls, [want]);

        for bad in ["", "ed 'x"] {
            let (out, calls) = open(&lab, &cfg(OpenApp::Custom, bad), &target, &[]);
            assert!(out.unwrap_err().contains("custom_command"));
            assert!(calls.is_empty());
        }
    }

    #[test]
    fn a_failed_fluffmind_open_falls_back() {
        let lab = lab("fallback");
        let target = OpenTargetDoc::Dir { repo: lab.repo.clone(), sub: "foam" };
        let fluffmind = cfg(OpenApp::Fluffmind, "");
        let (out, calls) = open(&lab, &fluffmind, &target, &["fluffmind"]);
        assert!(out.unwrap().starts_with("fluffmind open failed: opened"));
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1][0], SYSTEM);
        let (out, _) = open(&lab, &fluffmind, &target, &["fluffmind", SYSTEM]);
        assert_eq!(out.unwrap_err(), format!("open: {SYSTEM}: boom"));
    }

    #[test]
    fn a_missing_foam_dir_opens_nothing() {
        let lab = lab("missing");
        std::fs::remove_dir_all(lab.repo.join("foam")).unwrap();
        let target = OpenTargetDoc::Dir { repo: lab.repo.clone(), sub: "foam" };
        let (out, calls) = open(&lab, &cfg(OpenApp::System, ""), &target, &[]);
        assert!(out.unwrap_err().starts_with("open: no foam/ in "));
        assert!(calls.is_empty());
    }

    #[test]
    fn paths_that_leave_the_known_projects_are_refused() {
        let lab = lab("refused");
        std::os::unix::fs::symlink(lab.tmp.join("outside/foam"), lab.repo.join("foam/out")).unwrap();
        let outside = lab.tmp.join("outside/foam/s.md").display().to_string();
        for token in [outside.as_str(), "foam/../../../outside/foam/s.md", "foam/out/s.md"] {
            let (out, calls) = open(&lab, &cfg(OpenApp::System, ""), &file(&lab.repo, token), &[]);
            assert!(out.unwrap_err().contains("refused"), "{token}");
            assert!(calls.is_empty(), "{token}");
        }
        // Inside the project, but the document is really something else.
        std::fs::write(lab.repo.join("run.command"), "x").unwrap();
        std::os::unix::fs::symlink(lab.repo.join("run.command"), lab.repo.join("foam/x.md")).unwrap();
        for target in [file(&lab.repo, "foam/x.md"), file(Path::new(""), "foam/board/a.md")] {
            let (out, calls) = open(&lab, &cfg(OpenApp::System, ""), &target, &[]);
            assert!(out.is_err() && calls.is_empty(), "{target:?}");
        }
    }

    #[test]
    fn shell_characters_stay_plain_text() {
        let lab = lab("shell");
        let name = "foam/$(touch pwned); `id` & {dir}.md";
        std::fs::write(lab.repo.join(name), "x").unwrap();
        let path = lab.repo.join(name).display().to_string();
        let custom = cfg(OpenApp::Custom, "ed {path}");
        let (out, calls) = open(&lab, &custom, &file(&lab.repo, name), &[]);
        out.unwrap();
        assert_eq!(calls, [["ed", path.as_str()]]);
    }

    #[test]
    fn a_worktree_of_a_known_project_is_inside_it() {
        let lab = lab("worktree");
        std::fs::remove_dir_all(lab.repo.join(".git")).unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .arg("-C")
                .arg(&lab.repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["add", "foam"]);
        git(&["commit", "-qm", "init"]);
        let tree = lab.tmp.join("elsewhere");
        git(&["worktree", "add", "-q", tree.to_str().unwrap(), "-b", "w"]);
        let (out, _) = open(&lab, &cfg(OpenApp::System, ""), &file(&tree, "foam/board/a.md"), &[]);
        out.unwrap();
    }

    #[test]
    fn an_app_that_stays_up_does_not_hold_the_caller() {
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let started = Instant::now();
        run_opener(&argv(&["sleep", "5"]), Duration::from_millis(100)).unwrap();
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(run_opener(&argv(&["false"]), OPEN_WAIT).is_err());
        assert!(run_opener(&argv(&["cdamux-no-such-opener"]), OPEN_WAIT).is_err());
    }

    #[test]
    fn foam_doc_under_the_pointer() {
        let line = "see foam/a.md, ../foam/board/é-1.md#Goal. src/b.md foam/c.txt";
        let at = |needle: &str| foam_doc_at(line, line.find(needle).unwrap());
        assert_eq!(at("oam/a"), Some(("foam/a.md".into(), String::new())));
        assert_eq!(at("board"), Some(("../foam/board/é-1.md".into(), "Goal".into())));
        for miss in ["see", ", ", "src/b", "foam/c"] {
            assert_eq!(at(miss), None, "{miss}");
        }
        assert_eq!(foam_doc_at(line, line.len()), None);
    }
}

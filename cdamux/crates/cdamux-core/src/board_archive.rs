//! Archive step of `cdamux board reconcile` (#766): a plan whose cards are all `done` moves to
//! `foam/archive/plans/`, its PRD to `foam/archive/prd/` with the last plan that names it, and
//! the links of the tracked Markdown files follow. Nothing is deleted or overwritten.

use crate::board_index::BoardCard;
use crate::merge::run_in;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// `old repo path -> new repo path`.
pub type Moves = BTreeMap<String, String>;

/// The `- **<key>**: …` header line of a plan.
fn header<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("- **{key}**:");
    text.lines().find_map(|l| l.strip_prefix(&prefix))
}

/// Every `#N` of `s`; `#A–#B` is the whole range.
fn issue_refs(s: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let mut prev: Option<(u64, usize)> = None;
    for (at, _) in s.match_indices('#') {
        let digits: String = s[at + 1..].chars().take_while(char::is_ascii_digit).collect();
        let Ok(n) = digits.parse::<u64>() else { continue };
        match prev {
            Some((a, end)) if matches!(&s[end..at], "–" | "-") && n > a && n - a < 100 => out.extend(a + 1..=n),
            _ => out.push(n),
        }
        prev = Some((n, at + 1 + digits.len()));
    }
    out
}

/// The issues a plan names: its `**GitHub**` line and the `Issue` column of `## Slices`.
/// `None` when it names none, or a slice row has no `#N` (that slice has no card yet).
fn plan_issues(text: &str) -> Option<BTreeSet<u64>> {
    let mut issues: BTreeSet<u64> = issue_refs(header(text, "GitHub")?).into_iter().collect();
    if issues.is_empty() {
        return None;
    }
    let (mut in_slices, mut column) = (false, None);
    for line in text.lines() {
        if line.starts_with("## ") {
            in_slices = line.trim_end() == "## Slices";
            column = None;
            continue;
        }
        if !in_slices || !line.starts_with('|') {
            continue;
        }
        let line = line.replace("\\|", " ");
        let cells: Vec<&str> = line.trim().trim_matches('|').split('|').map(str::trim).collect();
        match column {
            None => column = Some(cells.iter().position(|c| *c == "Issue")?),
            Some(_) if cells.iter().all(|c| c.chars().all(|ch| matches!(ch, '-' | ':'))) => {}
            Some(i) => {
                let refs = issue_refs(cells.get(i)?);
                if refs.is_empty() {
                    return None;
                }
                issues.extend(refs);
            }
        }
    }
    Some(issues)
}

/// Every issue has a card, and all its cards are `done`.
fn all_done(issues: &BTreeSet<u64>, cards: &[BoardCard]) -> bool {
    issues.iter().all(|n| {
        let mut of_issue = cards.iter().filter(|c| c.github_issue == Some(*n)).peekable();
        of_issue.peek().is_some() && of_issue.all(|c| c.status == "done")
    })
}

fn finished(text: &str, cards: &[BoardCard]) -> bool {
    plan_issues(text).is_some_and(|issues| all_done(&issues, cards))
}

/// A PRD may outlive its plans: its own `**GitHub**` line (the epic) must be done too.
fn prd_done(text: &str, cards: &[BoardCard]) -> bool {
    let issues: BTreeSet<u64> = header(text, "GitHub").map(issue_refs).unwrap_or_default().into_iter().collect();
    !issues.is_empty() && all_done(&issues, cards)
}

/// The PRD file name (without `.md`) of a plan's `**PRD**` line.
fn prd_of(text: &str) -> Option<&str> {
    let line = header(text, "PRD")?;
    let rest = &line[line.find("PRD-")?..];
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))).unwrap_or(rest.len());
    Some(&rest[..end])
}

fn tracked(root: &Path, spec: &str) -> Vec<String> {
    run_in(root, "git", &["ls-files", "-z", "--", spec])
        .stdout
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

/// The moves of one archive step, from the plans of the work tree at `root`.
pub fn plan_moves(root: &Path, cards: &[BoardCard]) -> Moves {
    let mut moves = Moves::new();
    let mut done_prds = BTreeSet::new();
    let mut live_prds = BTreeSet::new();
    let free = |to: &str| !root.join(to).exists();
    for path in tracked(root, "foam/plans/PLAN-*.md") {
        let Ok(text) = fs::read_to_string(root.join(&path)) else { continue };
        let to = path.replacen("foam/plans/", "foam/archive/plans/", 1);
        let prd = prd_of(&text).map(str::to_string);
        if finished(&text, cards) && free(&to) {
            done_prds.extend(prd);
            moves.insert(path, to);
        } else {
            live_prds.extend(prd);
        }
    }
    for prd in done_prds.difference(&live_prds) {
        let from = format!("foam/prd/{prd}.md");
        let to = format!("foam/archive/prd/{prd}.md");
        let done = fs::read_to_string(root.join(&from)).is_ok_and(|text| prd_done(&text, cards));
        if done && !tracked(root, &from).is_empty() && free(&to) {
            moves.insert(from, to);
        }
    }
    moves
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// `base/target` without `.` and `..`; `None` when it leaves the repo.
fn join(base: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

fn relative(from_dir: &str, to: &str) -> String {
    let from: Vec<&str> = from_dir.split('/').filter(|p| !p.is_empty()).collect();
    let to: Vec<&str> = to.split('/').collect();
    let common = from.iter().zip(&to[..to.len() - 1]).take_while(|(a, b)| a == b).count();
    let mut out = vec![".."; from.len() - common];
    out.extend(&to[common..]);
    out.join("/")
}

/// Byte ranges of the relative link targets of `text` (anchor excluded); the flag marks wiki links.
fn targets(text: &str) -> Vec<(usize, usize, bool)> {
    let mut out = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let mut push = |start: usize, stop: &[char], wiki: bool| {
            let rest = &line[start..];
            let len = rest.find(|c| stop.contains(&c) || c == '\n' || c == '\r').unwrap_or(rest.len());
            let t = &rest[..len];
            // A bare wiki name resolves by file name wherever the file is.
            if !t.is_empty() && !t.starts_with('/') && !t.contains("://") && (!wiki || t.contains('/')) {
                out.push((offset + start, offset + start + len, wiki));
            }
        };
        for (at, _) in line.match_indices("[[") {
            push(at + 2, &[']', '|', '#', '\\'], true);
        }
        for (at, _) in line.match_indices("](") {
            push(at + 2, &[')', ' ', '#'], false);
        }
        if let Some(at) = line.find("]: ").filter(|_| line.starts_with('[') && !line.starts_with("[[")) {
            push(at + 3, &[' ', '#'], false);
        }
        offset += line.len();
    }
    out.sort_unstable();
    out
}

/// The new spelling of link target `t` of the file moving `from -> to`, if it has to change.
fn retarget(t: &str, wiki: bool, from: &str, to: &str, moves: &Moves, exists: &dyn Fn(&str) -> bool) -> Option<String> {
    let bases: &[&str] = if wiki { &[dir_of(from), "foam", ""] } else { &[dir_of(from)] };
    let (old, added) = bases.iter().filter_map(|b| join(b, t)).find_map(|p| {
        if exists(&p) {
            return Some((p, false));
        }
        let md = format!("{p}.md");
        exists(&md).then_some((md, true))
    })?;
    // Neither end moves: the link is none of our business, however it is spelled.
    if from == to && !moves.contains_key(&old) {
        return None;
    }
    let new = moves.get(&old).unwrap_or(&old);
    let ext = if added { ".md" } else { "" };
    if join(dir_of(to), t).map(|p| format!("{p}{ext}")).as_ref() == Some(new) {
        return None;
    }
    let mut rel = relative(dir_of(to), new);
    rel.truncate(rel.len() - ext.len());
    if t.ends_with('/') {
        rel.push('/');
    }
    Some(rel)
}

/// Path mentions in prose: `plans/PLAN-…` and `prd/PRD-…`, with or without `foam/`. A longer
/// path (`../plans/…`, `archive/plans/…`) is left alone.
fn mentions(text: &str, moves: &Moves) -> String {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    let mut out = text.to_string();
    for old in moves.keys() {
        let Some(short) = old.strip_prefix("foam/").and_then(|p| p.strip_suffix(".md")) else { continue };
        let mut next = String::with_capacity(out.len());
        let mut done = 0;
        for (at, found) in out.match_indices(short) {
            let before = &out[..at];
            let longer_path = before.ends_with('/') && !before.ends_with("foam/");
            if longer_path || before.ends_with(word) || out[at + found.len()..].starts_with(word) {
                continue;
            }
            next.push_str(&out[done..at]);
            next.push_str("archive/");
            done = at;
        }
        next.push_str(&out[done..]);
        out = next;
    }
    out
}

/// `text` of the file moving `from -> to` (equal when it stays) with its links and its
/// path mentions pointing at the new places.
fn rewrite(text: &str, from: &str, to: &str, moves: &Moves, exists: &dyn Fn(&str) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (start, end, wiki) in targets(text) {
        if start < done {
            continue;
        }
        // Targets are resolved as links, everything between them as prose.
        out.push_str(&mentions(&text[done..start], moves));
        let target = &text[start..end];
        out.push_str(&retarget(target, wiki, from, to, moves, exists).unwrap_or_else(|| target.to_string()));
        done = end;
    }
    out.push_str(&mentions(&text[done..], moves));
    out
}

/// What a rewrite may not change: the text without the path segments a move adds or drops.
pub fn link_neutral(text: &str) -> String {
    ["../", "./", "archive/", "plans/", "prd/", "foam/"].iter().fold(text.to_string(), |t, seg| t.replace(seg, ""))
}

/// `git mv` the files and rewrite the links of the tracked Markdown files. Returns the paths
/// whose content changed, for the caller to stage.
pub fn apply(root: &Path, moves: &Moves) -> Result<Vec<String>, String> {
    if moves.is_empty() {
        return Ok(Vec::new());
    }
    let exists = |p: &str| root.join(p).exists();
    let mut writes = Vec::new();
    // Read every file before the first move: links are resolved against the old tree.
    for from in tracked(root, "*.md") {
        let path = root.join(&from);
        if path.is_symlink() {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let to = moves.get(&from).cloned().unwrap_or_else(|| from.clone());
        let new = rewrite(&text, &from, &to, moves, &exists);
        if new != text {
            writes.push((to, new));
        }
    }
    for (from, to) in moves {
        let parent = root.join(dir_of(to));
        fs::create_dir_all(&parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        let moved = run_in(root, "git", &["mv", "--", from, to]);
        if !moved.ok {
            return Err(format!("git mv {from}: {}", moved.stderr.trim()));
        }
    }
    for (path, text) in &writes {
        fs::write(root.join(path), text).map_err(|e| format!("cannot write {path}: {e}"))?;
    }
    Ok(writes.into_iter().map(|(p, _)| p).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_names_its_header_range_and_slice_column() {
        let plan = "- **GitHub**: [#682](u) — slices #763–#765\n\n## Slices\n\n| Slice | Issue | Blocked by |\n| --- | --- | --- |\n| 1 | #770 | #1 |\n\n## Tasks\n| 9 | #9 |\n";
        assert_eq!(plan_issues(plan).unwrap().into_iter().collect::<Vec<_>>(), [682, 763, 764, 765, 770]);
        assert_eq!(plan_issues(&plan.replace("#770", "TBD")), None, "a slice without an issue");
        assert_eq!(plan_issues("# no GitHub line\n"), None);
    }

    #[test]
    fn links_follow_the_move_both_ways() {
        let moves: Moves = [("foam/plans/PLAN-1-x.md".into(), "foam/archive/plans/PLAN-1-x.md".into())].into();
        let exists = |p: &str| ["foam/plans/PLAN-1-x.md", "foam/decisions/ADR-1.md", "foam/plans/PLAN-2-y.md", "cdamux"].contains(&p);
        let index = "[[plans/PLAN-1-x\\|P]] [[PLAN-1-x]] `foam/plans/PLAN-1-x.md` [w](https://x.test/plans/a.md)\n";
        assert_eq!(
            rewrite(index, "foam/index.md", "foam/index.md", &moves, &exists),
            "[[archive/plans/PLAN-1-x\\|P]] [[PLAN-1-x]] `foam/archive/plans/PLAN-1-x.md` [w](https://x.test/plans/a.md)\n"
        );
        let plan = "[[../decisions/ADR-1|a]] [s](PLAN-2-y.md#t) [d](../../cdamux/) [n](NOPE.md)\n[r]: ../decisions/ADR-1.md\n";
        let moved = rewrite(plan, "foam/plans/PLAN-1-x.md", "foam/archive/plans/PLAN-1-x.md", &moves, &exists);
        assert_eq!(
            moved,
            "[[../../decisions/ADR-1|a]] [s](../../plans/PLAN-2-y.md#t) [d](../../../cdamux/) [n](NOPE.md)\n[r]: ../../decisions/ADR-1.md\n"
        );
        assert_eq!(link_neutral(&moved), link_neutral(plan), "only link paths changed");
        let dotted = rewrite("[s](./PLAN-2-y.md)", "foam/plans/PLAN-1-x.md", "foam/archive/plans/PLAN-1-x.md", &moves, &exists);
        assert_eq!(dotted, "[s](../../plans/PLAN-2-y.md)");
        assert_eq!(link_neutral(&dotted), link_neutral("[s](./PLAN-2-y.md)"), "a `./` link stays publishable");
        let prose = "`plans/PLAN-1-x.md` foam/plans/PLAN-1-x § plans/PLAN-1-x-more ../plans/PLAN-1-x\n";
        assert_eq!(
            rewrite(prose, "doc/a.md", "doc/a.md", &moves, &exists),
            "`archive/plans/PLAN-1-x.md` foam/archive/plans/PLAN-1-x § plans/PLAN-1-x-more ../plans/PLAN-1-x\n"
        );
        let readme = "[p](plans/PLAN-1-x.md)";
        let fixed = rewrite(readme, "foam/index.md", "foam/index.md", &moves, &exists);
        assert_eq!(fixed, "[p](archive/plans/PLAN-1-x.md)", "a link gets one `archive/`");
        let other = "[[../decisions/ADR-1]] resolved by a fallback base\n";
        assert_eq!(rewrite(other, "skills/t/a.md", "skills/t/a.md", &moves, &exists), other, "no moved end");
    }
}

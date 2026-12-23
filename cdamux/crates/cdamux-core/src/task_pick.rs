//! `cdamux task pick` (ADR-031, slice 4 of #681; the Rust side of #664). Spec resolution of
//! `orch_ready_pickup_one`: PLAN > `## Agent Brief` comment from a trusted author > ready card
//! with `## Acceptance` or `## Done when`, resolved once as `spec_ref` and `lane` (ADR-002,
//! ADR-006). `lib/*.sh` keeps its copy until the shims of epic #682.

use crate::run_prep::layout_find;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Full,
    Fast,
}

impl Lane {
    pub fn as_str(self) -> &'static str {
        match self {
            Lane::Full => "full",
            Lane::Fast => "fast",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Plan,
    Brief,
    Card,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Plan => "plan",
            Source::Brief => "brief",
            Source::Card => "card",
        }
    }
}

/// Where a brief or card is copied in the worktree; also the `spec_ref` of the fast lane.
pub const BRIEF_REF: &str = ".orch/brief.md";

/// One issue comment: GitHub `authorAssociation` and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub assoc: String,
    pub body: String,
}

/// A foam card read from the base ref (ADR-006: only merged text is the contract).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub rel: String,
    pub title: String,
    pub text: String,
}

/// The resolved spec. `text` is what goes to [`BRIEF_REF`] (brief and card; none for a plan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub spec_ref: String,
    pub lane: Lane,
    pub source: Source,
    pub title: Option<String>,
    pub text: Option<String>,
}

/// What each source gave: `Err` carries the piece that is missing and the exact fix.
pub struct Sources {
    pub plan: Result<String, String>,
    pub brief: Result<String, String>,
    pub card: Result<Card, String>,
}

fn trusted(assoc: &str) -> bool {
    matches!(assoc, "OWNER" | "MEMBER" | "COLLABORATOR")
}

/// Latest `## Agent Brief` comment of a trusted author: anyone else could write the contract.
pub fn pick_brief(id: &str, comments: &[Comment]) -> Result<String, String> {
    comments
        .iter()
        .filter(|c| trusted(&c.assoc) && c.body.contains("## Agent Brief"))
        .next_back()
        .map(|c| c.body.clone())
        .ok_or_else(|| {
            format!("no `## Agent Brief` comment from an OWNER/MEMBER/COLLABORATOR on #{id}: post one (cda-triage), or use a ready card")
        })
}

pub(crate) fn fm_get(text: &str, key: &str) -> String {
    let mut bars = 0;
    for line in text.replace('\r', "").lines() {
        if line.trim_end() == "---" {
            bars += 1;
            if bars == 2 {
                break;
            }
        } else if bars == 1 {
            if let Some(v) = line.strip_prefix(key).and_then(|r| r.strip_prefix(':')) {
                return v.trim().trim_matches('"').to_string();
            }
        }
    }
    String::new()
}

pub(crate) fn has_section(text: &str, names: &[&str]) -> bool {
    text.replace('\r', "").lines().any(|l| l.strip_prefix("## ").is_some_and(|h| names.contains(&h.trim_end())))
}

/// A card is a brief when its text on the base ref is `status: ready` with `## Acceptance` or
/// `## Done when`.
pub fn card_brief(card: &Card) -> Result<(), String> {
    let status = fm_get(&card.text, "status");
    if status != "ready" {
        return Err(format!("card {} is `status: {status}` on the base ref, not `ready`: merge it as ready", card.rel));
    }
    if !has_section(&card.text, &["Acceptance", "Done when"]) {
        return Err(format!("card {} has no `## Acceptance` or `## Done when` section: add one", card.rel));
    }
    Ok(())
}

/// The plan a card links, whatever its number: `[[../plans/PLAN-051-x|...]]` or a
/// `foam/plans/PLAN-051-x.md` path, when that file exists in one of `roots`.
pub fn linked_plan(card_text: &str, roots: &[&Path]) -> Option<PathBuf> {
    let mut rest = card_text;
    while let Some(i) = rest.find("plans/PLAN-") {
        let tail = &rest[i + "plans/".len()..];
        let name: String = tail.chars().take_while(|c| !matches!(c, '|' | ']' | ')' | ' ' | '\n' | '"' | '\'' | '#')).collect();
        let name = name.trim_end_matches(".md");
        if let Some(p) = roots.iter().map(|r| r.join("foam/plans").join(format!("{name}.md"))).find(|p| p.is_file()) {
            return Some(p);
        }
        rest = tail;
    }
    None
}

/// Precedence PLAN > brief > card. `Err` lists each missing piece, one fix per line.
pub fn resolve(s: Sources) -> Result<Spec, Vec<String>> {
    if let Ok(p) = s.plan {
        return Ok(Spec { spec_ref: p, lane: Lane::Full, source: Source::Plan, title: None, text: None });
    }
    if let Ok(b) = s.brief {
        let title = s.card.as_ref().ok().map(|c| c.title.clone()).filter(|t| !t.is_empty());
        return Ok(Spec { spec_ref: BRIEF_REF.into(), lane: Lane::Fast, source: Source::Brief, title, text: Some(b) });
    }
    match &s.card {
        Ok(c) if card_brief(c).is_ok() => Ok(Spec {
            spec_ref: BRIEF_REF.into(),
            lane: Lane::Fast,
            source: Source::Card,
            title: Some(c.title.clone()).filter(|t| !t.is_empty()),
            text: Some(c.text.clone()),
        }),
        _ => Err([s.plan.err(), s.brief.err(), Some(s.card.and_then(|c| card_brief(&c).map(|_| c)).err().unwrap_or_default())]
            .into_iter()
            .flatten()
            .collect()),
    }
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(root).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Card file of `id` in the working tree of `root`: exact file name, `github_issue`, or
/// `<id>-` prefix (as `foam-board.sh path`).
pub fn card_file(root: &Path, id: &str) -> Option<PathBuf> {
    let dir = root.join("foam/board");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    files.sort();
    let stem = |p: &PathBuf| p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
    let by_issue = |p: &PathBuf| std::fs::read_to_string(p).is_ok_and(|t| fm_get(&t, "github_issue") == id);
    let numeric = !id.is_empty() && id.chars().all(|c| c.is_ascii_digit());
    files
        .iter()
        .find(|p| stem(p) == id || by_issue(p))
        .or_else(|| files.iter().find(|p| numeric && stem(p).starts_with(&format!("{id}-"))))
        .cloned()
}

/// The card of `id` in `root`, matched as [`card_file`]. Its text comes from `base`, never
/// from the working tree.
pub fn find_card(root: &Path, id: &str, base: &str) -> Result<Card, String> {
    let found = card_file(root, id)
        .ok_or_else(|| format!("no foam/board card for {id}: create `foam/board/{id}-<slug>.md` with `## Acceptance`"))?;
    let stem = found.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let rel = format!("foam/board/{stem}.md");
    let text = git(root, &["show", &format!("{base}:{rel}")])
        .ok_or_else(|| format!("card {rel} is not on {base}: merge it first (only merged text is the contract)"))?;
    let title = fm_get(&text, "title");
    Ok(Card { rel, title, text })
}

/// Comments of issue `id` through `gh` run in `root`; `Err` when gh or the issue is unreachable.
pub fn gh_comments(root: &Path, id: &str) -> Result<Vec<Comment>, String> {
    let out = Command::new("gh")
        .current_dir(root)
        .args(["issue", "view", id, "--json", "comments"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot read comments of #{id}: gh not runnable ({e})"))?;
    if !out.status.success() {
        return Err(format!("cannot read comments of #{id}: gh issue view failed"));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let s = |c: &serde_json::Value, k: &str| c.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    Ok(v["comments"].as_array().into_iter().flatten().map(|c| Comment { assoc: s(c, "authorAssociation"), body: s(c, "body") }).collect())
}

/// Resolve the spec of `id`. `wt` (when the worktree exists) is searched for a plan before
/// `repo`; `comments` is `None` for a non-numeric id (foam-only cards have no GitHub issue).
pub fn pick(repo: &Path, wt: Option<&Path>, id: &str, base: &str, comments: Option<Result<Vec<Comment>, String>>) -> Result<Spec, Vec<String>> {
    let roots: Vec<&Path> = wt.into_iter().chain([repo]).collect();
    let rel = |p: &Path| {
        let from = roots.iter().find(|r| p.starts_with(r)).copied().unwrap_or(repo);
        p.strip_prefix(from).unwrap_or(p).to_string_lossy().into_owned()
    };
    let card = find_card(wt.unwrap_or(repo), id, base);
    let own = layout_find("plans", &format!("PLAN-{id}-"), &roots);
    let linked = card.as_ref().ok().filter(|c| fm_get(&c.text, "status") == "ready").and_then(|c| linked_plan(&c.text, &roots));
    let plan = own.or(linked).map(|p| rel(&p)).ok_or_else(|| {
        format!("no foam/plans/PLAN-{id}-*.md and no plan linked from the card: add one, or link it from the card as [[../plans/PLAN-<n>-<slug>]]")
    });
    let brief = match comments {
        Some(Ok(c)) => pick_brief(id, &c),
        Some(Err(e)) => Err(e),
        None => Err(format!("{id} is not an issue number: no `## Agent Brief` comment to read")),
    };
    resolve(Sources { plan, brief, card })
}

/// Write [`BRIEF_REF`] (brief and card) and `.orch/spec.json` (`spec_ref`, `lane`, `source`) in `wt`.
pub fn write_spec(wt: &Path, spec: &Spec) -> std::io::Result<()> {
    let dir = wt.join(".orch");
    std::fs::create_dir_all(&dir)?;
    if let Some(t) = &spec.text {
        std::fs::write(wt.join(BRIEF_REF), format!("{}\n", t.trim_end()))?;
    }
    let j = serde_json::json!({"spec_ref": spec.spec_ref, "lane": spec.lane.as_str(), "source": spec.source.as_str()});
    std::fs::write(dir.join("spec.json"), format!("{j}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cdamux-task-pick-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn commit_all(d: &Path) {
        for a in [&["add", "-A"][..], &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "x"]] {
            assert!(git(d, a).is_some(), "git {a:?}");
        }
    }

    fn repo(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let d = tmp(name);
        git(&d, &["init", "-q"]).unwrap();
        for (p, t) in files {
            std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
            std::fs::write(d.join(p), t).unwrap();
        }
        std::fs::write(d.join("f"), "x").unwrap();
        commit_all(&d);
        d
    }

    fn card(status: &str, section: &str) -> String {
        format!("---\ntitle: \"T\"\nstatus: {status}\ngithub_issue: 7\n---\n\n## Goal\n\ng\n\n## {section}\n\n- [ ] a\n")
    }

    fn brief(assoc: &str) -> Comment {
        Comment { assoc: assoc.into(), body: "## Agent Brief\n\ndo it".into() }
    }

    fn ok(c: Vec<Comment>) -> Option<Result<Vec<Comment>, String>> {
        Some(Ok(c))
    }

    /// (plan on disk, brief comment, card) → source that wins.
    #[test]
    fn precedence_plan_brief_card_none() {
        let plan = ("foam/plans/PLAN-7-x.md", "p");
        let ready = ("foam/board/7-x.md", card("ready", "Acceptance"));
        let table: [(&str, Vec<(&str, &str)>, Vec<Comment>, Option<Source>); 8] = [
            ("plan only", vec![plan], vec![], Some(Source::Plan)),
            ("brief only", vec![], vec![brief("OWNER")], Some(Source::Brief)),
            ("card only", vec![(ready.0, &ready.1)], vec![], Some(Source::Card)),
            ("plan+brief+card", vec![plan, (ready.0, &ready.1)], vec![brief("MEMBER")], Some(Source::Plan)),
            ("brief+card", vec![(ready.0, &ready.1)], vec![brief("COLLABORATOR")], Some(Source::Brief)),
            ("none", vec![], vec![], None),
            ("untrusted brief only", vec![], vec![brief("NONE"), brief("CONTRIBUTOR")], None),
            ("untrusted brief, card wins", vec![(ready.0, &ready.1)], vec![brief("NONE")], Some(Source::Card)),
        ];
        for (name, files, comments, want) in table {
            let r = repo(&format!("prec-{}", name.replace([' ', '+', ','], "-")), &files);
            let got = pick(&r, None, "7", "HEAD", ok(comments));
            assert_eq!(got.as_ref().ok().map(|s| s.source), want, "{name}: {got:?}");
            if let Ok(s) = got {
                let lane = if s.source == Source::Plan { Lane::Full } else { Lane::Fast };
                assert_eq!(s.lane, lane, "{name}");
                assert_eq!(s.spec_ref == BRIEF_REF, lane == Lane::Fast, "{name}");
            }
        }
    }

    #[test]
    fn latest_trusted_brief_wins_over_an_untrusted_later_one() {
        let c = vec![
            Comment { assoc: "OWNER".into(), body: "## Agent Brief\n\nold".into() },
            Comment { assoc: "OWNER".into(), body: "## Agent Brief\n\nnew".into() },
            Comment { assoc: "NONE".into(), body: "## Agent Brief\n\nforged".into() },
        ];
        assert!(pick_brief("7", &c).unwrap().ends_with("new"));
    }

    #[test]
    fn done_when_card_and_plan_of_another_number_resolve() {
        let text = format!("{}\nPlan: [[../plans/PLAN-051-other|plan]]\n", card("ready", "Done when"));
        let r = repo("donewhen", &[("foam/board/7-x.md", &text), ("foam/plans/PLAN-051-other.md", "p")]);
        let s = pick(&r, None, "7", "HEAD", ok(vec![])).unwrap();
        assert_eq!((s.source, s.lane, s.spec_ref.as_str()), (Source::Plan, Lane::Full, "foam/plans/PLAN-051-other.md"));
        // Without the link the card alone resolves, by its `## Done when`.
        let r = repo("donewhen2", &[("foam/board/7-x.md", &card("ready", "Done when"))]);
        let s = pick(&r, None, "7", "HEAD", ok(vec![])).unwrap();
        assert_eq!((s.source, s.title.as_deref()), (Source::Card, Some("T")));
    }

    #[test]
    fn preflight_lists_each_missing_piece_with_its_fix() {
        let r = repo("miss", &[("foam/board/7-x.md", &card("in-progress", "Acceptance"))]);
        let e = pick(&r, None, "7", "HEAD", Some(Err("cannot read comments of #7: gh issue view failed".into()))).unwrap_err();
        assert_eq!(e.len(), 3, "{e:?}");
        assert!(e[0].contains("PLAN-7-") && e[1].contains("cannot read comments") && e[2].contains("not `ready`"), "{e:?}");
        let r = repo("miss2", &[("foam/board/7-x.md", &card("ready", "Notes"))]);
        let e = pick(&r, None, "7", "HEAD", ok(vec![])).unwrap_err();
        assert!(e[1].contains("Agent Brief") && e[2].contains("`## Done when`"), "{e:?}");
        let r = repo("miss3", &[]);
        let e = pick(&r, None, "foam-only", "HEAD", None).unwrap_err();
        assert!(e[1].contains("not an issue number") && e[2].contains("no foam/board card"), "{e:?}");
    }

    #[test]
    fn card_text_comes_from_the_base_ref_not_the_working_tree() {
        let r = repo("base", &[("foam/board/7-x.md", &card("ready", "Notes"))]);
        // Edited after the merge: the working tree now claims an Acceptance section.
        std::fs::write(r.join("foam/board/7-x.md"), card("ready", "Acceptance")).unwrap();
        assert!(pick(&r, None, "7", "HEAD", ok(vec![])).is_err());
        // Not on the base at all.
        std::fs::write(r.join("foam/board/8-y.md"), card("ready", "Acceptance")).unwrap();
        assert!(find_card(&r, "8", "HEAD").unwrap_err().contains("not on HEAD"));
    }

    #[test]
    fn write_spec_records_ref_lane_and_brief() {
        let wt = tmp("write");
        let s = Spec { spec_ref: BRIEF_REF.into(), lane: Lane::Fast, source: Source::Brief, title: None, text: Some("## Agent Brief\n".into()) };
        write_spec(&wt, &s).unwrap();
        assert_eq!(std::fs::read_to_string(wt.join(BRIEF_REF)).unwrap(), "## Agent Brief\n");
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(wt.join(".orch/spec.json")).unwrap()).unwrap();
        assert_eq!((j["spec_ref"].as_str(), j["lane"].as_str(), j["source"].as_str()), (Some(BRIEF_REF), Some("fast"), Some("brief")));
    }
}

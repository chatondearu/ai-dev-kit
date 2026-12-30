---
title: "chore(host): grant github_read and fluffmind to the wanted projects, then live-test"
status: backlog
priority: P2
updated: 2026-12-30
---

## Goal

The maintainer adds the `github_read` and `fluffmind` worker grants to the host config for the
projects that should have them, switches the host, then checks on a live sandboxed worker that
GitHub reads, project notes and the review verdict work. Deferred maintainer task (2026-12-30):
only the maintainer edits the host config, so this card is never dispatched to a worker.

## Context

- Grants are per project, in the **user** config only, off by default:
  `[worker.projects."<main checkout>"]` with `github_read = true` and
  `fluffmind = { vault = "…", folder = "…" }` (`doc/configuration.md`, "GitHub reads for
  sandboxed workers" and "Project notes (Fluffmind) for sandboxed workers").
- `cda-onboard` (`audit`) prints the lines to add and reports a refused grant; it writes
  nothing when the config is Nix-managed.
- A worker spawned before the grant does not get the commands in its first prompt: spawn a
  fresh worker for each check.
- Risk to accept per project: issue, PR, comment, log and note text is written by others and
  can try to steer the worker.

## Acceptance

- [ ] The host config names each wanted project with `github_read`, `fluffmind`, or both
      (the list of projects stays on the host, not in this card: board privacy).
- [ ] The host is switched and `cdamux config check` exits 0.
- [ ] `cda-onboard` audit reports no refused grant for those projects.
- [ ] GitHub reads, from a fresh sandboxed worker of a granted project:
      `cdamux worker gh-read issue list`, `pr view <n>` and `pr checks <n>` answer; a read of
      another repo and a write are refused.
- [ ] Notes, from a fresh sandboxed worker of a granted project: `cdamux worker note search`
      and `note read` answer; a note id outside the granted `folder` is refused.
- [ ] Review verdict: `cdamux run --mode review --pr <n>` on a PR of a granted project
      records a verdict, and `cdamux merge` then accepts or refuses on it as documented
      (`cdamux/docs/merge.md`).
- [ ] A project without a grant still refuses both command families.
- [ ] Anything that fails becomes its own card or issue with the command and the refusal text.

## Notes

Related: [[1038-merge-verdict-how-to|#1038]] (verdict for every merge),
[[741-boundary-native-flags-live-checks|#741]] (other owner-run live checks),
study [factory review 2026-12-30](../research/factory-review-2026-12-30.html) (recommendation
on grouping owner-run live checks into one session).

---
title: "fix(cdamux): run prompts name commands the run agent cannot execute"
status: in-review
priority: P1
updated: 2026-12-23
github_issue: 1035
---

## Goal

Every command a `cdamux run` prompt gives is one the run agent can execute under the guard it was launched with.

## Evidence

Field report 2026-12-22, checked on main at 6f03eada (read from code). Paths are under `cdamux/crates/cdamux-core/src/`.

1. **Board script without a path.** `run_issue_host.rs` falls back to the bare `foam-board.sh` outside the kit repo. `run_watch.rs` (`board_script`) already resolves the installed skill: reuse it.
2. **The path form was refused** as "not the kit's foam-board.sh" (two issues stopped at the claim step). Not reproduced: the same path runs in a spawned worker. Suspect, not verified: the kit path given to the guard is empty or differs (`kit_root` in `worker.rs`, `is_kit_board` in `cda-hook`'s `push_guard.rs`).
3. **Publishing.** The ship-fix prompt (`run_issue_host.rs`) and the open-PR prompt (`run_issue.rs`) demand `cdamux worker push` and `cdamux worker pr-create`. The text guard, the only one a run can use today, refuses the first. The helpers also need a worker record and a `worker/<run>/<name>` branch. `cda-dev/prompts/worker.md` documents the accepted `git push` form.

No guard change is needed: the prompts can name the form the guard accepts. The helper route under the sandbox stays in [[run-agents-sandbox-support]].

## Acceptance

- [x] Outside the kit repo, the rendered prompt holds an absolute board script path that exists; none found is refused before the run starts.
- [x] The guard gets the same kit path as the prompt, with a test for an installed (symlinked) skill.
- [x] The implement, open-PR and ship-fix prompts name one publishing form, accepted by the active guard (test: the guard judges the exact line of the prompt).
- [x] `bash scripts/verify.sh` green.

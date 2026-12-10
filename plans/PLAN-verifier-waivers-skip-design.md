# PLAN — verifier waivers: conditional skips, missing browser

- **Status**: draft
- **PRD**: [[../prd/PRD-worker-flow-round-2|PRD worker flow round 2]] (5a, 6a)
- **Card**: [[../foam/board/verifier-waivers|verifier-waivers]] (blocked by worker-flow-parity and orch-foam-card-brief: same prompts and `orch.sh`)
- **Date**: 2026-12-11

## Summary

The verifier fails any added `.skip(` and any unrun design loop, and nothing a worker or the
maintainer can write changes that. Narrow the skip rule, give the maintainer a waiver file,
and waive the design loop automatically when the host has no browser.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-006-review-gate-fail-closed-verify\|ADR-006]] | The verifier fails closed; a waiver is explicit and quoted |
| [[../foam/decisions/ADR-019-worker-permission-boundary\|ADR-019]] | The waiver lives outside the worktree, where a worker has no `Edit` rule |

## Scope

### In scope

`prompts/verifier.md`, `prompts/reviewer.md`, `prompts/worker.md` (design loop step),
`lib/graph.sh` (`orch_graph_verifier_pass`), `orch.sh` (PR body line), tests, docs.

### Out of scope

The `TODO`, `FIXME`, `xit(` and deleted-test rules. Providing a browser on any host.

## Technical approach

### `.skip(` (5a)

Applies only to added lines in test files: `*.test.*`, `*.spec.*`, or under `tests/` or
`e2e/`. For each:

| Added line | Verdict |
| ---------- | ------- |
| `test.skip(<cond>, '<reason>')` and a skip with the same `<cond>` exists on `origin/<default>` | pass; cite `file:line` in `verifier-ok` |
| Same form, new condition | needs a waiver |
| Hard skip (`test.skip('name', …)`, `it.skip(`, `describe.skip(`) | needs a waiver |

"Elsewhere in the repo" is read on the default branch, so two skips added by the same diff
do not vouch for each other.

### Waiver file

`$CDAMUX_HOME/waivers/<repo>/<card-or-issue>.md` (`<repo>`: directory name of the main
checkout, assumption A4). `orch_graph_verifier_pass` passes the path to the prompt. The
verifier accepts it only for what it names (the test file, or the acceptance item), and
quotes the line in `verifier-ok`. Written by the maintainer or the orchestrator, never by a
worker; the prompts say so.

### Design loop / Playwright (6a)

- "Missing" = the browser or Playwright cannot start on the host (not installed, missing
  system libraries). A test that starts and fails is **not** missing.
- Worker: puts this line in `.orch/pr-body.md`, and does not report `blocked`:
  `> **Design loop not run:** no browser/Playwright on the worker host (automatic waiver).`
- Verifier and reviewer: never FAIL or request changes for it; the verifier writes
  `design-loop: waived` in `verifier-ok`.
- `orch.sh`: when `verifier-ok` holds that mark and the PR body lacks the line, it appends it
  with `gh pr edit` (the harness, so the line cannot be forgotten).

## Tasks

- [ ] Test (red): the rendered verifier prompt names the waiver path
- [ ] `graph.sh`: waiver path
- [ ] `verifier.md`: skip table, waiver rule, design-loop waiver
- [ ] `reviewer.md`, `worker.md`: design-loop waiver
- [ ] `orch.sh`: append the PR body line; test with a `gh` stub
- [ ] Docs: where to write a waiver, with one example

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| The verifier is an LLM and misjudges "same condition" | It must cite `file:line`; the maintainer sees it |
| A worker script writes its own waiver | Same residual as any code the worker runs (ADR-019); the waiver is quoted in the verdict |
| Design-loop waiver hides a real UI bug | The line is visible in the PR body |

## Test plan

- [ ] Prompt rendering with and without a waiver file
- [ ] PR body: line appended once, never twice
- [ ] Live, orchestrator: a diff with a known conditional skip passes; a hard skip fails,
      then passes with a waiver

## Verification

- [ ] `bash scripts/verify.sh`

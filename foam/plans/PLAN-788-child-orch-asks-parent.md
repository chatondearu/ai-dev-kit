# PLAN-788 — Child project orchestrator asks its parent; digest and peek see it

- **Status**: draft
- **PRD**: none (one-PR slice; the card Acceptance and the issue body are the contract)
- **GitHub**: [#788](https://github.com/chatondearu/ai-dev-kit/issues/788)
- **Card**: [[../board/788-child-orch-asks-parent|788]]
- **Date**: 2026-12-20

## Summary

A child project orchestrator (`cdamux orch new --child`) asked the owner questions in its own pane; no `ask` reached the global orchestrator, which cannot see child orchestrators in `cdamux digest` or `cdamux worker peek`. Cause: the project boot prompt `cdamux/prompts/orch-boot.md:7-8` says "Questions to the maintainer are Fil text", and a child gets that prompt at `orch new --child` and again after `cdamux restart --fresh`. The skill (§ Talking to the maintainer) adds "do not fake one with `cdamux msg send --kind ask`". This slice makes a child send `--kind ask` to its parent and lets the parent see the child.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-015-global-and-nested-orchestrators|ADR-015]] | Depth ≤ 2; a child reports to its parent with `cdamux msg` (`report` / `done` / `ask`). This plan applies that rule to owner questions. |
| [[../decisions/ADR-009-cdamux-session-restore-registry|ADR-009]] (amendment 2026-12-07) | `restart --fresh` first prompt = boot prompt + handoff; the child rule must survive it. |
| [[../decisions/ADR-011-cdamux-unified-state-model|ADR-011]] / [[../decisions/ADR-004-cdamux|ADR-004]] | cdamux owns agent records and messages; no new message kind. |

## Scope

### In scope

1. Skill rule in `skills/core/cda-orchestrator/SKILL.md`.
2. Child boot prompt, rotation preamble and handoff section.
3. `cdamux digest` rows for child orchestrators.
4. `cdamux worker peek` on a child orchestrator.

### Out of scope

- An orch→human ask card for a root orchestrator (no CLI yet; Fil text stays).
- `digest` v2 fields (#677): if #677 lands first, add the child row in its projection instead.
- Splitting the skill (#769).

## Ordering with #769

#769 (skill split, backlog, blocked by #761 and #763) moves § Global into a "global and nested orchestrators" reference. This slice edits the current `SKILL.md` and lands first: card 769 gets `788` in `blocked_by`, and #769 must carry the rule into that reference (comment on #769). If #769 merges first anyway, put the rule in that reference and keep the one-line pointer in the body.

## Technical approach

### 1. Skill rule

- § Global, "If you are that project orchestrator": add the rule as the first bullet: owner questions go to the parent as `cdamux msg send --to <parent id> --kind ask "…"` (one ask per decision, batched); never only in the pane. The parent answers or escalates to the human (its own Fil text round).
- § Talking to the maintainer: "The question round is plain Fil text" applies to an orchestrator **without** a parent; replace "there is no orch→human ask CLI yet — do not fake one with `cdamux msg send --kind ask` to yourself" with "a root orchestrator has no ask CLI to the human; a child sends `--kind ask` to its parent, never to itself".
- § Rotate this conversation: a child's handoff names its parent id and its open asks to the parent.
- How a child knows its parent: the boot prompt names it (step 2); fallback `cdamux state get agents <own id>` field `parent` (check the exact read command at implementation).

### 2. Boot prompt and handoff

- `cdamux-core/src/orch.rs`: `orch_boot_prompt_for(global)` returns a `&'static str`. Add a child variant: for a record with `parent`, the project prompt plus one line, built at run time: `You are a child project orchestrator of <parent id>: questions for the owner go to it as cdamux msg send --to <parent id> --kind ask "…", never only as text in this pane.` The static `orch-boot.md` line becomes "Questions to the maintainer (no parent) are Fil text, never host AskQuestion." so the two never contradict.
- Call sites: `orch new --child` (paste of the boot prompt in `orch.rs`) and `restore.rs::fresh_start` (rotation), both through one helper `orch_boot_prompt_for_agent(id)` that reads `scope` and `parent` from the record.
- `fresh_start` rotation preamble: no change beyond the boot prompt it already prepends (the child line rides in it).
- kiss `ORCH_ROUTING` (`cda-hook/src/kiss.rs:41-44`) says "one question round in Fil text" to every orchestrator, children included (`spawn.rs` sets `CDA_ROLE=orchestrator` for any orchestrator pane). Append "(child orchestrator: `--kind ask` to your parent)" and refresh `tests/fixtures/kiss_golden.json`. Keep the line short (session-start budget).

### 3. `cdamux digest`

- `cdamux-core/src/digest.rs::caller_workers` filters `role == worker && parent == caller`. Accept `role == orchestrator` too, and print it as `orch <name> · <status> · live|dormant · <age> · last <kind> <age>` so the parent tells it apart.
- Due asks: the existing rule (unread ask, or an ask of a current worker not answered in its inbox) covers child asks once the child is in the list.

### 4. `cdamux worker peek`

- `worker.rs::peek_worker` uses `find_worker_doc(key, Some(caller))`, which requires `role == worker`. Give `peek_worker` its own lookup that also accepts `role == orchestrator` with `parent == caller`. Do not widen `find_worker_doc`: kill and other callers keep their rules (`kill_worker` has `--orchestrator`).

## Tasks

- [ ] Skill: rule in § Global, § Talking to the maintainer reconciled, § Rotate child line.
- [ ] `orch-boot.md` line scoped to "no parent"; child line built in `orch.rs`; helper used by `orch new --child` and `fresh_start`.
- [ ] kiss `ORCH_ROUTING` child clause + golden fixture refresh.
- [ ] `digest.rs`: child orchestrator rows and their due asks.
- [ ] `worker.rs`: `peek_worker` accepts a child orchestrator of the caller.
- [ ] Card 769 `blocked_by` gets 788; comment on #769 (done at planning, see below).
- [ ] Update `cdamux/docs` digest/peek line if one lists "workers only".

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| #769 moves the sections being edited | 769 blocked by 788; comment on #769 names the rule to carry. |
| #677 rewrites `digest` | Small diff in `caller_workers`; rebase onto v2 if it lands first. |
| Child line not in the prompt after `restart --fresh` | Test on `fresh_start` with a child record. |
| Widening peek lets an orchestrator read any orchestrator | Lookup keeps `parent == caller`; test the refusal. |

## Test plan

- [ ] `orch.rs`: child prompt contains `--kind ask` and the parent id; root prompt contains `Fil text` and no `--kind ask`.
- [ ] `restore.rs`: `fresh_start` of a child record includes the child line.
- [ ] `digest.rs`: a child orchestrator record under the caller yields an `orch` row; its unanswered ask is listed as due.
- [ ] `worker.rs` / `worker_cli.rs`: `peek` of a child orchestrator by its parent succeeds (or reaches the pane capture), by another caller returns not found.

## Verification

- [ ] `bash scripts/verify.sh` green (includes `cargo test` and kiss golden fixtures).
- [ ] Foam: card 788 → done; ADR-015 note "child owner questions go as `ask` to the parent" if the reviewer asks for it.

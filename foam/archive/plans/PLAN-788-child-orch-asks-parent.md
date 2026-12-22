# PLAN-788 — Child project orchestrator asks its parent; digest and peek see it

- **Status**: draft
- **PRD**: none (one-PR slice; the card Acceptance and the issue body are the contract)
- **GitHub**: [#788](https://github.com/chatondearu/ai-dev-kit/issues/788)
- **Card**: [[../../board/788-child-orch-asks-parent|788]]
- **Date**: 2026-12-20

## Summary

A child project orchestrator (`cdamux orch new --child`) asked the owner questions in its own pane; no `ask` reached the global orchestrator, which cannot see child orchestrators in `cdamux digest` or `cdamux worker peek`. Cause: the project boot prompt `cdamux/prompts/orch-boot.md:7-8` says "Questions to the maintainer are Fil text", and a child gets that prompt at `orch new --child` and again after `cdamux restart --fresh`. The skill (§ Talking to the maintainer) adds "do not fake one with `cdamux msg send --kind ask`". This slice makes a child send `--kind ask` to its parent and lets the parent see the child.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-015-global-and-nested-orchestrators|ADR-015]] | Depth ≤ 2; a child reports to its parent with `cdamux msg` (`report` / `done` / `ask`). This plan applies that rule to owner questions. |
| [[../../decisions/ADR-009-cdamux-session-restore-registry|ADR-009]] (amendment 2026-12-07) | `restart --fresh` first prompt = boot prompt + handoff; the child rule must survive it. |
| [[../../decisions/ADR-023-owner-presence-aware-delivery|ADR-023]] rule 4 | `digest` lists the caller's workers; child orchestrator rows extend it (amendment task below). |
| [[../../decisions/ADR-011-cdamux-unified-state-model|ADR-011]] / [[../../decisions/ADR-004-cdamux|ADR-004]] | cdamux owns agent records and messages; no new message kind. |

## Scope

### In scope

1. Skill rule in `skills/core/cda-orchestrator/SKILL.md`.
2. Child boot prompt, rotation preamble and handoff section.
3. `cdamux digest` rows for child orchestrators.
4. `cdamux worker peek` on a child orchestrator.

### Out of scope

- An orch→human ask card for a root orchestrator (no CLI yet; Fil text stays).
- Splitting the skill (#769).

## Ordering with #769

#769 (skill split, backlog, blocked by #761 and #763) moves § Global into a "global and nested orchestrators" reference. This slice edits the current `SKILL.md` and lands first: card 769 gets `788` in `blocked_by`, and #769 must carry the rule into that reference (comment on #769). If #769 merges first anyway, put the rule in that reference and keep the one-line pointer in the body.

## Technical approach

### 1. Skill rule

Contradictions to remove, each ending as "parent → `--kind ask` to the parent; no parent → Fil text" (without them the Acceptance "no contradicting line left" fails):

- `SKILL.md` 102-105 (§ Global, "If you are that project orchestrator"): already says the parent hears from you via `ask`. Sharpen that bullet: owner questions are those asks, `cdamux msg send --to <parent id> --kind ask "…"`, one per decision, batched, never only in the pane. No new bullet. The parent answers or escalates to the human (its own Fil text round).
- `SKILL.md` 288-290 (§ Asks, step 3): "ask the maintainer in plain Fil text" holds for a root; a child escalates to its parent with `--kind ask`.
- `SKILL.md` 478-483 (§ Talking to the maintainer): scope "The question round is plain Fil text" to an orchestrator **without** a parent; replace "there is no orch→human ask CLI yet — do not fake one with `cdamux msg send --kind ask` to yourself" with "a root orchestrator has no ask CLI to the human; a child sends `--kind ask` to its parent, never to itself".
- `cdamux/prompts/orch-boot.md:7-8` and `cdamux/crates/cda-hook/src/kiss.rs:44` (see § 2).
- § Rotate this conversation: a child's handoff names its parent id and its open asks to the parent.

A child knows its parent from the boot line (§ 2), which names it.

### 2. Boot prompt and handoff

- `cdamux-core/src/orch.rs`: `orch_boot_prompt_for(global)` returns a `&'static str`. Add a child variant: for a record with `parent`, the project prompt plus one line, built at run time: `You are a child project orchestrator of <parent id>: questions for the owner go to it as cdamux msg send --to <parent id> --kind ask "…", never only as text in this pane.` The static `orch-boot.md` line becomes "Questions to the maintainer (no parent) are Fil text, never host AskQuestion." so the two never contradict.
- Call sites differ in where the parent is known, so one helper reading the record cannot serve both. In `orch new --child` (`orch.rs:325-326`) the boot prompt is built and written before spawn (`orch.rs:341`), and the agent id resolves only at `orch.rs:352`: take the parent from `req.parent_agent_id`. In `restore.rs::fresh_start` (`restore.rs:368`) read `parent` from the record by agent id. Both call one pure builder `orch_boot_prompt_child(parent_id) -> String` (project prompt + child line); root and global keep `orch_boot_prompt_for`.
- `fresh_start` rotation preamble: no change beyond the boot prompt it already prepends (the child line rides in it).
- kiss `ORCH_ROUTING` (`cda-hook/src/kiss.rs:41-44`) says "one question round in Fil text" to every orchestrator, children included (`spawn.rs` sets `CDA_ROLE=orchestrator` for any orchestrator pane). Append "(child orchestrator: `--kind ask` to your parent)" and refresh `tests/fixtures/kiss_golden.json`. Keep the line short (session-start budget).

### 3. `cdamux digest`

- `cdamux-core/src/digest.rs::caller_workers` filters `role == worker && parent == caller`. Accept `role == orchestrator` too, and print it as `orch <name> · <status> · live|dormant · <age> · last <kind> <age>` so the parent tells it apart.
- Due asks: the existing rule (unread ask, or an ask of a current worker not answered in its inbox) covers child asks once the child is in the list.

### 4. `cdamux worker peek`

- `worker.rs::find_worker_doc(key, parent)` requires `role == worker`. Add a `role` parameter: existing callers pass `worker` (kill and others keep their rules; `kill_worker` has `--orchestrator`), `peek_worker` also accepts `orchestrator`. `parent == caller` stays. No second lookup in `peek_worker`.

## Tasks

- [ ] Skill: sharpen the § Global bullet (`SKILL.md` 102-105); reconcile § Asks step 3 (288-290) and § Talking to the maintainer (478-483); § Rotate child line.
- [ ] `orch-boot.md` line scoped to "no parent"; child line built in `orch.rs` by `orch_boot_prompt_child(parent_id)`: parent from `req.parent_agent_id` at `orch new --child`, from the record in `fresh_start`.
- [ ] kiss `ORCH_ROUTING` child clause + golden fixture refresh.
- [ ] `digest.rs`: child orchestrator rows and their due asks.
- [ ] `worker.rs`: `find_worker_doc` gets a `role` param; `peek_worker` accepts a child orchestrator of the caller.
- [ ] ADR-023 rule 4: one-line amendment "digest also lists the caller's child orchestrators as `orch` rows".
- [ ] Card 769 `blocked_by` gets 788; comment on #769 (done at planning, see below).
- [ ] Update `cdamux/docs` digest/peek line if one lists "workers only".

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| #769 moves the sections being edited | 769 blocked by 788; comment on #769 names the rule to carry. |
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

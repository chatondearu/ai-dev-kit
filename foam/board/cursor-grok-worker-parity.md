---
title: "fix(cdamux): Cursor and Grok workers report status, push, and receive answers"
status: backlog
priority: P1
updated: 2026-12-14
---

## Goal

A Cursor or Grok cdamux worker shows a real status in `worker ls`, can
`worker fetch` / `worker push`, receives an orchestrator `answer` while idle,
and `--agent grok` resolves when the config has the example section.

## Context

Hit on 2026-12-13/14 with Cursor workers (`--agent cursor --tier large`,
model `grok-4.7-high-fast` from `cdamux/config/tiers.tsv`). Do not rebuild
work that already has a card:

- Turn hooks: [[445-cursor-turn-hooks]] (done). `worker ls` is still `-`.
- Wake after `kind=done`: [[444-wake-live-cursor-after-done]] (done). Item 3
  is a different stall.
- Boundary and `--web`: [[worker-boundary-non-claude]], [[worker-web-non-claude]].
  Item 5 only links them.
- Same "unknown agent" shape, already fixed for Codex: [[cdamux-agent-codex]].

## 1. `worker ls` status stays `-`

**Observed.** `cdamux worker ls` prints `-` for a Cursor/Grok worker for the
whole run. It never becomes `working`, `done` or `idle`. Stuck and silent
alerts that read reported status are wrong or missing.
`worker_ls_line` (`cdamux/crates/cdamux-core/src/worker.rs`) prints `-` when
the agent record has no `status`. `cda-hook status` is the writer
(`cdamux/crates/cda-hook/src/status.rs`: Cursor events should set `working` /
`idle` and `turn`). [[worker-stuck-detector]] keys off `turn: running`.

**Expected.** A live Cursor or Grok turn writes `status` and `turn` the way
that adapter already describes for Cursor, and `worker ls` prints `working`
while the turn runs and `idle` or `done` when it ends. A missing field still
prints `-`.

**Acceptance.**

- [ ] A fixture agent with `status: working` lists `working`, not `-`
- [ ] A Cursor (or Grok-as-cursor) hook event the adapter already maps
      (`beforeSubmitPrompt`, stop, `sessionEnd`) updates the agent record, and
      the next `worker ls` matches it
- [ ] If that CLI emits none of those events, spawn still records an initial
      `status` so a live worker is not `-` for the whole session
- [ ] A record with no `status` and a live session still lists `-`

**Test idea.** Extend `worker_ls_live_by_default_all_on_demand`
(`cdamux/crates/cdamux-cli/tests/worker_cli.rs`) with a `status` field set and
unset. One `cda-hook status` test feeds a Cursor event and asserts the
appended `status` / `turn`.

## 2. `worker fetch` / `worker push` have no git record

**Observed.** Both exit 1. The run reported "no settings git record". The
helper's error is `{host}: no git record from spawn (helpers refused)`
(`worker_git.rs` `resolve_worker_repo`). The file is
`settings/<host>.git.json`, written only from `with_codex_boundary` and
`sandbox_base` (`worker.rs`, both call `worker_git_record`). The unguarded
Cursor arm (`"cursor" if unguarded`) calls `write_cursor_guard` and returns.
Those workers pushed with `git push`, which only works because they were
`--unguarded`.

**Expected.** Cursor and Grok spawn write the same `WorkerGitRecord` Codex
writes, and `cdamux worker fetch`, `worker push` and `pr-create` use it.
Raw `git push` is not the supported path.

**Acceptance.**

- [ ] After spawn of an unguarded Cursor worker and of a Grok worker,
      `load_worker_git_record(host)` is `Some` and `branch` is
      `worker/<run>/<name>`
- [ ] `worker fetch` and `worker push` on that host do not fail with the
      missing-record error
- [ ] A directory that is not a linked worktree still writes nothing, and the
      helper still refuses

**Test idea.** Temp linked worktree: run the Cursor permission wrap (or the
shared helper it should call) and assert `settings/<host>.git.json` exists;
`resolve_worker_repo` returns `Ok`.

## 3. An `answer` stays `scheduled`

**Observed.** `cdamux msg send --kind answer` stayed `scheduled` and never
reached an idle Cursor pane that was waiting on a background watcher. A rebase
request for the consumer project's PR 344 was lost (there is no kit PR
344). [[444-wake-live-cursor-after-done]] covers the
wake after `kind=done`, not this wait. [[402-msg-delivery-ghost-text]] is the
Claude ghost-text stall.

**Expected.** An idle Cursor pane (no typed draft; a background watcher is not
"busy") receives `answer` / `relay` on the ADR-018 wake line. `scheduled` only
while a real turn is in progress. The body is not pasted.

**Acceptance.**

- [ ] Fixture: Cursor agent, turn idle or ended, live pane, quiet, pane tail is
      a watcher wait → `answer` is `woken`, not left `scheduled`
- [ ] A pane with a real in-progress turn stays `scheduled` until the turn ends
      ([[../decisions/ADR-018-message-delivery-wake-line|ADR-018]])
- [ ] Delivery does not call `cdamux send`

**Test idea.** Add a pane fixture to the `wake_plan` / `delivery_tmux` tests
named on card 444: tail looks like a watcher, turn is idle, expect `woken`.

## 4. `--agent grok` is unknown without `[agents.grok]`

**Observed.** `--agent grok` exits with `unknown agent 'grok' (configure
[agents.grok] in config)` (`spawn.rs` `SpawnError::UnknownAgent`).
`cdamux/config/tiers.tsv` has `grok` rows and
`cdamux/config/cdamux.example.toml` has `[agents.grok]`, but `AgentsConfig`
defaults `grok` to `None`. The run used `--agent cursor --tier large` instead
(`grok-4.7-high-fast`).

**Expected.** A config created from the example accepts `--agent grok` past
agent resolution. A config without the section keeps `UnknownAgent` and does
not fall through to `cursor`. Guarded Grok on Linux stays the open follow-up
on [[worker-boundary-non-claude]]; this item does not mark it guarded.

**Acceptance.**

- [ ] `resolve_agent_command` on an example-shaped config returns the grok
      command
- [ ] The same call with `grok: None` is `UnknownAgent` and the message is
      unchanged
- [ ] `--agent cursor --tier large` still selects the cursor large row

**Test idea.** Table test beside the existing `spawn.rs` agent-entry cases:
example section present, section absent.

## 5. No ADR-019 boundary — link, do not rebuild

**Observed.** Every Grok/Cursor worker on this run needed `--unguarded`.
`--web` for `cursor` exists (PR #626) and applies only with `--unguarded`.

**Expected.** Owned elsewhere. A pickup of this card does not open a third
boundary design.

- Boundary, including Grok on Linux: [[worker-boundary-non-claude]] (in review;
  Linux and live-run follow-ups still open).
- `--web`: [[worker-web-non-claude]] (in review; the 2026-12-14 note already
  records the Cursor mapping).

**Acceptance.**

- [x] This card links both, and both link back (filing PR; do not reopen
      the boundary design)
- [x] No new boundary option is specified here

**Test idea.** None. Tests stay on the two linked cards.

## Out of scope

- The Linux Grok sandbox
- Allowlist rows ([[orch-prfix-and-guard-gaps]])

# PLAN-1005 — cdamux TUI redesign

- **Status**: approved (with PRD-1005, 2026-12-23)
- **PRD**: [[../prd/PRD-1005-cdamux-tui-redesign|PRD-1005]]
- **GitHub**: [#1005](https://github.com/chatondearu/ai-dev-kit/issues/1005)
- **Date**: 2026-12-23

## Summary

Eight PRs turn the Fleet TUI into the design the owner validated: fewer tabs, documents in an external app, rows that show who needs attention, and one graph read from the event log. cdamux 0.1.0 is published ([[../../board/cdamux-release-cadence|cdamux-release-cadence]]), so work starts with slice 1.

The issue body of each slice holds its scope and acceptance. This plan holds what they share: order, constraints, design choices and tests.

## What exists (checked in the code, 2026-12-23)

| Research slice | State | Already there | Planned here |
| --- | --- | --- | --- |
| A | missing | the five side tabs, unchanged | slice 1 |
| B | missing | `o` opens a PR or an issue | slice 2 |
| C | partial | PR and issue badges, `?` for a pending ask, `w` filter, answer from the composer | slice 4: ask age, checks, summary line, `a` |
| D | missing | graph of one run; `tasks` projection (#677), incremental snapshot (#719) | slice 5 |
| E | partial | cost projection (#696), stuck detector, watchdog (#727), `working ⚠` mark | slices 6, 7 and 8 |
| Left from #786 | missing | roles, truecolor and 256 colours, `badge()` | slice 3: 16 colours, `ascii_icons`; slice 5: `card()` |

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]] | Accepted today: slice 1 supersedes it with ADR-034 in the same PR that removes the tab |
| [[../../decisions/ADR-021-cdamux-live-board|ADR-021]] | Only the Fleet tab goes; the projection, `cdamux board` and `GET /v1/board` stay |
| [[../../decisions/ADR-022-fleet-tui-two-tabs-agent-availability|ADR-022]] | Top tabs stay Fleet and Settings; ADR-034 amends the list of side tabs |
| [[../../decisions/ADR-004-cdamux|ADR-004]] | Few dependencies; no network on a draw or refresh path |
| [[../../decisions/ADR-014-cdamux-dedicated-navigator-session|ADR-014]] | The navigator never splits or joins a pane of an agent session |
| [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]] / [[../../decisions/ADR-029-task-graph|ADR-029]] | The TUI only reads projections; it adds no store |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Research slices A to E, minus what exists, plus the three items left from #786.

### Out of scope

- The non-goals of the PRD.
- `fluffmind open` itself (Fluffmind repo).

## Technical approach

**Graph source.** Read the `tasks` projection directly. The research proposed to start on `runs/*.json` because the projection did not exist yet; those files are now the fallback for a run with no task in the log. The projection folds the whole log on each load, so slice 5 adds an incremental fold that keeps its position between ticks.

**Agents without a task.** Workers started with `cdamux worker spawn` create no task. The model has two node kinds, task and agent, and links an agent to its parent.

**Session to task.** `cdamux run` creates tasks with a run id but does not claim them, so a task owner is usually absent. The link goes through the run id. A claimed task also matches by owner.

**PR checks.** `cdamux pr watch` and `cdamux merge` write `pr` events with the check state; no projection reads them. Slice 4 adds that fold, keyed by repo and PR number. For PRs nobody watches, the link refresh that already runs `gh` outside the TUI also stores the check state. The newer of the two wins.

**Stuck.** The detector keeps its clocks on disk and marks one alert per episode. Slice 7 exposes that verdict to readers. The threshold stays the detector's own (20 minutes by default), not the 15 minutes of the prototype.

**Keys.** In Fleet, `h j k l`, `f`, `G`, `1` and `2` keep their meaning. Node movement, filter and card size work only in full screen. Card size uses `+` and `-`, because `1` and `2` are the app tabs.

**External open.** The opener is tried with a time limit, so an app that stays in the foreground cannot freeze the TUI. A failed `fluffmind open` falls back at once.

## Slices

One PR each, except slice 5 (two: model and layout, then drawing). Slices 2 and 3 can run in parallel; the others edit the same Fleet files, so keep one in flight.

| Slice | Issue | Blocked by | Tasks |
| ----- | ----- | ---------- | ----- |
| 1 | #1006 | cdamux release | Remove the Foam, Board and Review tabs; clickable strip; ADR-034 |
| 2 | #1007 | #1006 | `[open]` setting, `e` and `E`, clickable foam paths |
| 3 | #1008 | #1006 | 16-colour table, `ascii_icons`, one glyph table |
| 4 | #1009 | #1006, #1008 | Ask age, PR checks, summary line, `a` |
| 5 | #1010 | #1007, #1008 | Graph model, focus graph, `card()` |
| 6 | #1011 | #1010 | Global graph, lanes, filter, `done_hours` |
| 7 | #1012 | #1009, #1010 | Stuck badge, cost, last events |
| 8 | #1013 | #1011 | Wide navigator |

Recommended order: 1, then 2 and 3, then 4, 5, 6, 7, 8.

## Tasks

- [x] Slice 1 (#1006)
- [ ] Slice 2 (#1007)
- [ ] Slice 3 (#1008)
- [ ] Slice 4 (#1009)
- [x] Slice 5 (#1010)
- [x] Slice 6 (#1011)
- [x] Slice 7 (#1012)
- [x] Slice 8 (#1013)

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Slices 5 and 6 are the largest | Split point in 5: model and tests first, drawing second. In 6: lanes first, filter and card size second |
| Snapshot conflicts between slices | One slice in flight, except 2 and 3 |
| Old tasks left unfinished in the log fill the global graph | Slice 6 checks the real log first; if it happens, hide tasks whose run has ended and say so in the PR |
| The log is large and a full fold is slow | Incremental fold; slice 6 gives a measured time on 150 nodes |
| Edges cross cards, as in the first prototypes | The layout tests of slice 5 check ranks, overlaps and edge ends, like the check built into the prototype |
| The Foam tab goes before the exact file can be opened in Fluffmind | The fallback opens the app or the system handler; `app = "system"` opens the exact file today |
| The inventory was read from code, not from a running Fleet | Slice 1 starts with a manual look at the live Fleet |

## Test plan

Seams under test:

- [ ] Rendered screens: golden snapshots at 80x24, 120x40 and 200x50 (slices 1, 3 to 7), and the navigator at 159 and 160 columns (slice 8).
- [ ] Graph model: events and agent records in, nodes and edges out (slices 5 and 6).
- [ ] Layout: graph in, cards and edges out, with the geometric checks above (slices 5 and 6).
- [ ] Opener: stub runner that records the argument list (slice 2).
- [ ] Projections: check state, ask age, stuck verdict and cost from a fixture home (slices 4 and 7).
- [ ] Key map: every new key is in the help, and removed keys are not (all slices).

## Verification

- [ ] `bash scripts/verify.sh` green on every slice
- [ ] Each PR with a visual change names the prototype screenshot it was compared with, or says it was not compared
- [ ] ADR-034 accepted in slice 1; `cdamux/DESIGN.md` updated in slices 3 and 5

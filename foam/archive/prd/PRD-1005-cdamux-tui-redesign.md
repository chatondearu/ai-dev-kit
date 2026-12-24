# PRD-1005 — cdamux TUI redesign

- **Status**: approved (2026-12-23, maintainer)
- **GitHub**: [#1005](https://github.com/chatondearu/ai-dev-kit/issues/1005)
- **Date**: 2026-12-23
- **Tags**: #product #cdamux

## Problem

The Fleet screen spends its side panel on a Foam browser and a Board that the owner reads better in Fluffmind. Meanwhile it does not answer the questions an operator has with several workers running: who is waiting for me and for how long, which PR is red, who is stuck, what it costs, and what blocks what. The graph shows one run at a time.

The event log, the task projection, the cost projection and the stuck detector now exist in the core (#673, #677, #696, #719, #727), but the TUI shows almost none of it.

Source: [cdamux UI review](../../research/cdamux-ui-review-2026-12-19.md) and its [prototype](../../research/cdamux-ui-review-2026-12-19.html).

## Goals

- [ ] The side panel holds two tabs: Preview and Graph.
- [ ] A foam document opens in the owner's app with one key or one click.
- [ ] A Fleet row shows a pending ask with its age, the PR check state, a stuck worker and its cost.
- [ ] One graph shows tasks and agents, either around the Fleet selection or across all projects.
- [ ] The look follows [`cdamux/DESIGN.md`](../../../cdamux/DESIGN.md), and stays readable in 16 colours and without Unicode icons.

## Non-goals

- Matching the prototype pixel for pixel.
- Changing `cdamux board`, `GET /v1/board` or the web dashboard.
- A new API or CLI command for the graph: nothing would use it yet.
- Removing `cdamux sidebar` and the `[notes]` section (research proposal 11), or saving `group_by` (proposal 10).
- Powerline badges, light terminals.
- Building `fluffmind open`: it belongs to the Fluffmind repo.

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Operator with several workers | Opens Fleet, sees `◆ ask 4m` first, presses `a` and answers |
| Operator back after a break | Reads the summary line, then the last events of a worker |
| Operator following an epic | Selects a session and sees what it waits for and what waits for it |
| Operator with several projects | Opens the global graph to see all running work, one lane per project |

## Requirements

### Functional

- [ ] No Foam, Board or Review tab; clickable tab strip; PR state and title in the Preview chrome (#1006).
- [ ] `[open]` setting, keys `e` and `E`, clickable foam paths, with a fallback while `fluffmind open` does not exist (#1007).
- [ ] 16-colour table and `ascii_icons` (#1008).
- [ ] Ask age, PR checks, summary line, `a` to answer (#1009).
- [ ] Focus graph following the Fleet selection, with cards (#1010).
- [ ] Global graph with lanes, filter and `[graph] done_hours`, 6 by default (#1011).
- [ ] Stuck badge, cost per unit, last events (#1012).
- [ ] Wide navigator from 160 columns (#1013).

### Non-functional

- [ ] No network call on the draw or refresh path (ADR-004).
- [ ] The graph reads the log from its last position, and only while it is visible.
- [ ] Never colour alone: a glyph always goes with a status colour.
- [ ] Opening a file never goes through a shell and never leaves the known projects.
- [ ] Text from the log is stripped of control characters before it is drawn.

## Related project memory

- [[../../decisions/ADR-034-fleet-side-tabs-preview-and-graph|ADR-034]] (#1006): supersedes [[../../decisions/ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]], amends [[../../decisions/ADR-021-cdamux-live-board|ADR-021]] (Fleet Board tab only) and [[../../decisions/ADR-022-fleet-tui-two-tabs-agent-availability|ADR-022]] (list of side tabs)
- [[../../decisions/ADR-004-cdamux|ADR-004]], [[../../decisions/ADR-014-cdamux-dedicated-navigator-session|ADR-014]], [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]], [[../../decisions/ADR-029-task-graph|ADR-029]]
- Earlier PRDs: [[PRD-265-cdamux-foam-browser|PRD-265]] (its Foam tab goes away), [[PRD-315-cdamux-orchestration-cockpit|PRD-315]]

## Open questions

None. The owner answered the ones that blocked a slice on 2026-12-23:

1. Review tab: removed; badges on the Fleet row and in the Preview chrome; `Ctrl+R` stays.
2. Graph placement: Graph tab and full-screen `g`; wide layout in `cdamux nav` as the last slice.
3. Fluffmind: an issue there for `fluffmind open`; cdamux does not wait for it.
4. Finished tasks: shown for 6 h, setting `[graph] done_hours`.

Settled from the repo: costs stay per unit, as in `cdamux proj cost`; the board API stays (ADR-021); the golden snapshots are the baseline.

## Success metrics

- An operator finds the oldest pending ask without opening a session.
- No TUI tab repeats what Fluffmind or a CLI command already shows.

## Implementation pointer

[[../plans/PLAN-1005-cdamux-tui-redesign|PLAN-1005]]

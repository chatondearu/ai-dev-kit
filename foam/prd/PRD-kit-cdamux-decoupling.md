# PRD — The kit without cdamux, cdamux with any interface

- **Status**: approved (direction accepted by the maintainer, 2027-01-02)
- **Date**: 2027-01-02
- **Tags**: #product #cdamux

## Problem

The kit and cdamux cannot be taken apart, and the only full interface of cdamux is a
terminal the maintainer finds hard to read.

## Goals

- [ ] The kit installs and its skills run on a host with no cdamux.
- [ ] cdamux finds the kit through a host profile, with ai-dev-kit as the default.
- [ ] A client can follow events and answer over the documented contract, on the host and
      over the tailnet.
- [ ] One readable client exists and can be replaced without touching the core.

## Non-goals

- Forking or integrating T3 Code.
- Removing the TUI.
- Several accounts and a server version: open questions, see ADR-035.
- Moving `cdamux/` to its own repository.
- Answering `elevate` over the network.

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Maintainer, away from the terminal | Reads the asks, workers and PRs in a readable view and answers |
| Someone using the kit with one agent CLI | Installs the skills, never installs cdamux |
| A client author (neomind) | Follows the feed and answers without reading cdamux internals |

## Requirements

### Functional

- [ ] No kit skill requires `CDAMUX_AGENT_ID` or a `cdamux` command to make sense.
- [ ] Kit install works without the `cdamux/` tree for everything but cdamux features.
- [ ] Kit paths, review skill, board script and allowed forms come from the profile.
- [ ] The tailnet API serves the event feed with its cursor, `say` and `msg answer`.

### Non-functional

- [ ] The push guard stays as strict: the profile comes from the host, never a worktree.
- [ ] Feed changes stay additive on `v: 1` ([events.md](../../cdamux/docs/events.md)).
- [ ] Hooks stay local-only, fail-open, fast.

## Related project memory

- ADRs: [[../decisions/ADR-035-kit-decoupled-cdamux-contract-replaceable-ui|ADR-035]]
- Study: [T3 Code or cdamux](../research/t3code-vs-cdamux-2027-01.html)

## Open questions

1. What exactly is unreadable today? The experiment starts by writing it down.
2. Which client comes first?

## Success metrics

- The experiment view covers at least 4 of the 5 listed pain points.
- A test installs the kit with no cdamux and passes.

## Implementation pointer

[[../plans/PLAN-kit-cdamux-decoupling|PLAN]].

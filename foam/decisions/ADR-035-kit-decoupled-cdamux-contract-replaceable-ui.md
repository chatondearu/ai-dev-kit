# ADR-035 — The kit is decoupled from cdamux, and any interface can drive cdamux

- **Status**: accepted (maintainer, 2027-01-02)
- **Date**: 2027-01-02
- **Tags**: #architecture #cdamux #tooling #ux

## Context

The maintainer finds the terminal hard to read and asked whether T3 Code should become
the interface of cdamux. The study
([T3 Code or cdamux](../research/t3code-vs-cdamux-2027-01.html), French, 2027-01-02) found
that T3 Code is a full orchestrator that competes with cdamux, and that the pain is on the
display side. It also found coupling in both directions: the kit does not fully install
without the `cdamux/` tree, and cdamux reads kit paths and skill names that are compiled in.

The maintainer accepted the direction: "decouple the kit from cdamux, and make any
interface able to be used".

## Decision

1. **No fork of T3 Code**, and T3 Code does not become the interface of cdamux.
2. **cdamux is kept** as the control plane: sandbox, merge gate, verify, event log.
3. **The kit works without cdamux.** Its skills and rules run in any agent CLI with no
   cdamux installed. cdamux-specific skills live with cdamux. cdamux reaches the kit
   through one profile that the host configures, never one read from a worktree.
4. **The contract of cdamux is opened**: the event feed with its cursor, plus a few
   commands (`say`, `msg answer`, `spawn`). It is the only thing an interface needs.
5. **The interface is a replaceable client** of that contract. The TUI stays. No client
   gets a private route into the core.

Unchanged: [[ADR-019-worker-permission-boundary|ADR-019]] (escalation, never relay; no
tailnet API without a token), [[ADR-028-effect-based-worker-boundary|ADR-028]] (worker
sandbox), and `elevate` being answered by a human only ([elevate.md](../../cdamux/docs/elevate.md)).

## Not decided here

- Which readable client comes first (neomind, a web page served by `cdamuxd`, another).
  The 3-day experiment informs it.
- Several subscriptions: [study](../research/multi-account-2027-01.md),
  [[../board/decouple-q-multi-account|card]].
- A server version of cdamux: [study](../research/cdamux-server-2027-01.md),
  [[../board/decouple-q-server|card]].
- Moving `cdamux/` to its own repository stays as [[ADR-004-cdamux|ADR-004]] says; item 3
  is a step towards it.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Fork T3 Code with cdamux as backend | Replaces its fastest-moving core; its contribution rules close feature PRs, so the fork is permanent (study, §1) |
| Use T3 Code instead of cdamux | No sandbox, merge gate or public event feed of its own was found in its documentation |
| Keep the coupling and only add a UI | The kit stays unusable without cdamux, and every UI inherits kit assumptions |

## Consequences

- **Positive**: the kit is usable on its own; a UI can be dropped or replaced without
  touching the core.
- **Negative**: the event feed and the commands become a contract to version and keep.
- **Constraint**: a new kit skill does not name a cdamux command; a new cdamux feature
  does not add a compiled-in kit path.

## References

- [[../prd/PRD-kit-cdamux-decoupling|PRD]], [[../plans/PLAN-kit-cdamux-decoupling|plan]]
- [events.md](../../cdamux/docs/events.md), [say.md](../../cdamux/docs/say.md),
  [tailnet-api.md](../../cdamux/docs/tailnet-api.md)

# ADR-034 — Fleet side tabs: Preview and Orch graph only

- **Status**: accepted (2026-12-23: the maintainer ordered the redesign to start and approved PRD-1005)
- **Date**: 2026-12-23
- **Tags**: #architecture #cdamux #ux
- **GitHub**: [#1006](https://github.com/chatondearu/ai-dev-kit/issues/1006) (epic [#1005](https://github.com/chatondearu/ai-dev-kit/issues/1005))
- **Supersedes**: [[ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]] (Fleet Foam browser)
- **Amends**: [[ADR-021-cdamux-live-board|ADR-021]] (Fleet Board tab only), [[ADR-022-fleet-tui-two-tabs-agent-availability|ADR-022]] decision 1 (list of side tabs)

## Context

The Fleet side panel had five tabs. The Foam browser and the Board repeat what the
owner reads better in Fluffmind, and the Review tab showed little more than the PR
and issue of the session ([[../archive/prd/PRD-1005-cdamux-tui-redesign|PRD-1005]]).

## Decision

1. The side tabs are **Preview** and **Orch graph**. `Tab` cycles them; a click on a
   label of the strip selects it.
2. **No Foam browser.** The core browser code goes; only the function that finds a
   `foam/` path in a line of text stays, for #1007 (open in an external app).
3. **No Board tab in Fleet.** `cdamux board`, `GET /v1/board` and the projection of
   ADR-021 do not change. ADR-021 decision 7 no longer applies. No code path emits
   `board.scope` any more; the type stays readable in old journals.
4. **No Review tab** (maintainer decision, 2026-12-23). Its PR and issue badges are on
   the Fleet row and in the Preview chrome box (PR number, state, title, issue, as
   links). `Ctrl+R` still opens the hunk review.

## Consequences

- **Positive**: fewer tabs to cycle; project documents have one reader.
- **Negative**: no document browsing inside the TUI. Until #1007, open `foam/` files
  outside cdamux. A side panel under 11 rows shows no chrome box, so the PR title is
  not visible there (the row badge keeps the PR number).

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Keep the tabs and add the graph | Keeps two readers for the same documents |
| Keep the Review tab | Its content fits in the Preview chrome; `Ctrl+R` needs no tab |

## References

- Plan: [[../archive/plans/PLAN-1005-cdamux-tui-redesign|PLAN-1005]] § Slice 1
- [[ADR-004-cdamux|ADR-004]]

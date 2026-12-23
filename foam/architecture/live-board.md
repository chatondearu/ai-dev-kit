# Live Board

#architecture #cdamux #foam

Read-only projection of [[../decisions/ADR-016-foam-first-kanban|ADR-016]] cards
plus live agent status. Foam git stays the kanban. The TUI shows no board and no
`foam/` browser ([[../decisions/ADR-034-fleet-side-tabs-preview-and-graph|ADR-034]]).

Decision: [[../decisions/ADR-021-cdamux-live-board|ADR-021]].
Product: [[../archive/prd/PRD-482-cdamux-live-board|PRD-482]].
Plan: [[../archive/plans/PLAN-482-cdamux-live-board|PLAN-482]].

The throwaway reducer the owner accepted on 2026-12-06 is not in git:

`$CDAMUX_HOME/global/prototypes/cdamux-live-board.html`

`board-index.json` remains the resume cache ([#407](https://github.com/chatondearu/ai-dev-kit/issues/407)).

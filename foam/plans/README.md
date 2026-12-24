# plans/

Active implementation checklists for **open** Kanban work.

| Plan | Issue |
| ---- | ----- |
| [PLAN-41-cdamux-mission-control-tui.md](PLAN-41-cdamux-mission-control-tui.md) | [#58](https://github.com/chatondearu/ai-dev-kit/issues/58) — cdamux mission control TUI v2 |

Closed issues: checklists live in [`foam/archive/plans/`](../archive/plans/README.md).

A finished plan archives itself: when every card it names (`**GitHub**` line, `Issue`
column of `## Slices`) is `done`, `cdamux board reconcile` moves it to
`foam/archive/plans/` in the reconcile commit, its PRD to `foam/archive/prd/` with the
last plan that names it, and rewrites the links (`--dry-run`, `--no-archive`).
A plan with no `**GitHub**` line (only a `**Card**` line, say) is not seen: archive it
by hand.

New plans: skill **cda-plan** → `plans/PLAN-<issue#>-slug.md` from [`template.md`](template.md).

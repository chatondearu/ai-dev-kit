---
title: "feat(cdamux): design system aligned with the 2026-12-19 UI prototype (DESIGN.md, theme roles, badge)"
status: done
priority: P2
updated: 2026-12-20
github_issue: 786
---

## Goal

`cdamux/DESIGN.md` names the PR #739 prototype and its screenshots as the target look. The ratatui UI takes its colours from one `theme.rs` of named roles set to the prototype tokens, plus a `badge()` helper.

Plan: [[../archive/plans/PLAN-786-cdamux-design-system|PLAN-786]] · source: [cdamux UI review §7](../research/cdamux-ui-review-2026-12-19.md)

## Acceptance

- [ ] `cdamux/DESIGN.md` links the prototype and `after-*` shots as the target and lists the token table and terminal rules. It is linked from `cdamux/AGENTS.md`, `cdamux/docs/architecture.md` and research §7.
- [ ] `theme.rs` roles equal the prototype `:root` hex values (unit test), with an xterm-256 fallback when `COLORTERM` is not truecolor (unit test).
- [ ] No `Color::` outside `theme.rs` in `cdamux-cli/src` (guard test). `badge()` is defined for new widgets; the existing PR/issue link badges stay plain role-coloured text (see PLAN-786 deviation).
- [ ] Golden snapshots unchanged; `bash scripts/verify.sh` green.

---
title: "feat(aitools): render the rtk user config from cda.aitools.rtk"
status: in-progress
priority: P1
updated: 2026-12-13
---

## Goal

The opt-in `cda.aitools.rtk` module (shipped in PR #606) also renders the user's rtk config
(`~/.config/rtk/config.toml`, through home-manager or the pattern `aitools` already uses).

PRD: [[../../prd/PRD-rtk|PRD rtk]] · ADR: [[../decisions/ADR-019-worker-permission-boundary|ADR-019]]
§ "Amendment 2026-12-12 — rtk-wrapped commands"

## Decision (maintainer, 2026-12-13)

From the PR #610 review (finding 3: `pro_hint` is not enforced by the guard). The rendered
file sets:

```toml
[display]
pro_hint = false

[retriever]
mode = "disabled"

[telemetry]
enabled = false
```

The tracking DB path stays at rtk's default unless the guard needs it set.

## Acceptance

- [ ] A nix eval test checks the rendered file
- [ ] Nothing is rendered when `cda.aitools.rtk.enable` is off (test)
- [ ] No `rtk init`, no hooks

---
title: "chore(kit): move opencode tier rows to the current Claude models"
status: in-review
priority: P3
updated: 2026-12-22
github_issue: 923
---

## Goal

The `opencode` tier rows name the current Claude models.

Identical lines 20-23 of `skills/core/cda-dev/config/tiers.tsv` and `cdamux/config/tiers.tsv`:

```
opencode	small	-m anthropic/claude-sonnet-5-5 --variant low
opencode	medium	-m anthropic/claude-sonnet-5-5 --variant medium
opencode	large	-m anthropic/claude-sonnet-5-5 --variant high
opencode	xxl	-m anthropic/claude-opus-5-5 --variant high
```

Context: #920.

## Acceptance

- [ ] Both tables: `claude-sonnet-5-6` (small/medium/large), `claude-opus-5-6` (xxl), variants unchanged
- [ ] Ids confirmed against an official Anthropic source at implementation time
- [ ] `opencode` flags expected in `cdamux/crates/cdamux-core/src/adapter/mod.rs` updated
- [ ] `bash scripts/verify.sh` passes

---
title: "fix(cdamux): Settings save keeps config comments and unknown keys"
status: in-review
priority: P1
updated: 2026-12-07
---

PR: [#501](https://github.com/chatondearu/ai-dev-kit/pull/501)

## Goal

Fleet Settings `S` patches `config.toml` in place (`toml_edit`) instead of
rewriting it with `toml::to_string_pretty`, so comments, ordering and keys
cdamux does not know survive a save.

## Acceptance

- [ ] `save_config_to` patches only the keys whose value changed; comments,
      ordering, whitespace and unknown keys are kept
- [ ] A removed override (e.g. `enabled = false` back to default) deletes just that key
- [ ] A new table (`[agents.<id>]`) is added cleanly next to its parent
- [ ] Missing file: written as before; write is atomic (temp + rename)
- [ ] Settings `group_by` reflects the Fleet `G` view value, marked unsaved (#500 review)

---
title: "docs(rules): card moves go through Fluffmind in mapped repos (K4, kit ADR)"
status: backlog
priority: P2
updated: 2026-12-16
---

## Goal

In a repo with `.fluffmind.toml`, a card move is a direct `fluffmind note patch`,
not a card-file change riding the PR; the PR body links the card's note id instead.

Brief: [fluffmind `agents-kit-brief`](https://github.com/chatondearu/fluffmind/blob/main/foam/board/agents-kit-brief.md)
(K4) · kit [[../decisions/ADR-016-foam-first-kanban|ADR-016]] (card moves ride the
PR today). Slice 1 documented the mapping in `cda-kanban` and `cda-fluffmind` only;
`foam-board.sh` and `orch.sh` still write card files.

## Acceptance

- [ ] Kit ADR (amends ADR-016) accepted by the maintainer: mapped repos move cards
      through Fluffmind; the PR body links the card's note id
- [ ] `rules/` updated, then `./scripts/assemble-claude-md.sh`
- [ ] `foam-board.sh` in a mapped repo: `claim` / `set-status` call `fluffmind note
      patch`, `list-ready` calls `note query`; `reconcile --write|--pr` and `render`
      refused (test with a stub `fluffmind` on `PATH`)
- [ ] orch.sh worker prompt and `meta.sh` reconcile follow the same switch (test)
- [ ] `bash scripts/verify.sh` green

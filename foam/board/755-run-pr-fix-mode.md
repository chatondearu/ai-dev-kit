---
title: "feat(cdamux): cdamux run --mode pr-fix — fork and default-branch refusal, trusted feedback, untrusted verify, never merges"
status: done
priority: P2
updated: 2026-12-20
github_issue: 755
blocked_by: [724, 725, 720]
---

## Goal

pr-fix as a mode of `cdamux run`: refusals, trusted feedback as data, untrusted verify, summary file inside the worktree, never merges. Slice 6 of epic #681 (row 22, risk M).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 6]] · brief: first comment of the issue

## Acceptance

- [ ] Each refusal (fork, default-branch head, merged, diverged) is a table-test case with the bash message.
- [ ] A fixture PR ends with one pushed fix and the summary comment read from `.orch/pr-fix-summary.md`; no merge call in the path.
- [ ] An `AGENTS.md` verify block with comment lines resolves; `bash scripts/verify.sh` green.

---
title: "fix(cdamux): workers run read-only commands unattended (allowlist audit)"
status: ready
priority: P1
updated: 2026-12-11
blocked_by: [534, worker-flow-parity]
---

## Goal

A default worker reads the repo and GitHub state with no denial, edits a PR body by
number, and its prompts tell `gh pr create` to pass `--head <own>`, without letting any
new command write or run another program.

Plan: [[../../plans/PLAN-worker-readonly-allowlist|PLAN]] · PRD: [[../../prd/PRD-worker-readonly-allowlist|PRD]]

## Dependency

PR #542 (card 534) is merged: the guard is the Rust `cda-hook`. Write the rules in
`cdamux/crates/cda-hook/src/push_guard.rs`.

**Round 2 (2026-12-11):** also lands after [[worker-flow-parity]] (same guard, templates and
prompts). That card delivers `Bash(gh run view *)` (drop it from this plan) and, by
maintainer decision, replaces K6: `--body-file` is also accepted under `/tmp` and
`$CDAMUX_HOME`. Pipes and compound reads stay here.

**Comment required:** before coding, post on #534 that this card edits `push_guard.rs` and
its fixtures. The worker allowlist has no `gh issue comment` rule, so the orchestrator or
the maintainer posts it.

## Audit cases from the planning run (2026-12-10)

Both are read-only and were denied to the worker that planned this card. Both must be
allowed by this card.

1. `cat cdamux/config/worker-push-guard.mjs`
   Guard: "a push must be one plain line" (the file name holds the word).
2. `grep -ohiE ".{0,140}(don.t ask mode|dontAsk|guard:|permission denied|was denied|denied:|refusé).{0,160}" <events.1.jsonl> <events.jsonl>`
   Claude Code: "Permission to use Bash has been denied because Claude Code is running in
   don't ask mode". Cause not verified (suspect: the `{0,140}` braces).

The full audit is in the PRD.

## Audit cases from 2026-12-11

Reported by the global orchestrator (its other two cases, `git diff … | grep -E …` and
`git grep -n nix-ld`, are already covered by the plan). Numbers are the report's.

1. `grep -rn <pat> <dir> --include=*.nix`
4. `nix flake metadata github:chatondearu/ai-dev-kit/<rev> --json`
   Remote flake ref, excluded on purpose by `NIX_FORM`: **open question for the maintainer**.
5. `nix eval .#nixosConfigurations.<host>.config.programs.nix-ld.libraries --apply builtins.length`
   `nix eval .#<attr> [--raw|--json]` already runs: only `--apply` is missing.

Denied to the worker that added these cases (the quoted pattern names `nix` or `eval`):

```text
git grep -n -E "Bash\((nix|grep|rg)\b" -- cdamux skills
git grep -n -i -E "nix (eval|flake|build)" -- foam/decisions/ADR-019-worker-permission-boundary.md prd/PRD-worker-readonly-allowlist.md
git grep -n -i "ADR-019 amendment\|^## Amendment\|nix flake" -- foam/decisions/ADR-019-worker-permission-boundary.md
```

## Acceptance

- [ ] Every command classified "allow" in the PRD runs; every "keep refused" case is
      still refused, one test each
- [ ] `gh pr edit <n> --body-file <file>` runs; any other flag with a number is refused
- [ ] Both worker prompts show `gh pr create --head <own branch>`
- [ ] `grep -rn <pat> <dir> --include='<glob>'` runs (glob quoted, `<dir>` in the worktree)
- [ ] `nix flake metadata|show [--json]` runs on the worktree flake (after Q3); any flake
      ref argument is refused unless the maintainer decides otherwise (Q1). Questions:
      [[../../plans/PLAN-worker-readonly-allowlist#Open questions (maintainer)|plan]]
- [ ] `nix eval .#<attr> --apply builtins.length` runs; any `--apply` value outside the
      plan's list, `--impure` and `--expr` are refused
- [ ] The three denied `git grep` lines above run
- [ ] ADR-019 amendment and docs updated; `bash scripts/verify.sh` green

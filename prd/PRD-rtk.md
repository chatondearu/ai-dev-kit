# PRD — rtk: compressed command output for every agent, workers included

- **Status**: draft (maintainer intake decisions 2026-12-12; open questions below)
- **GitHub**: none (foam-only cards, ADR-016)
- **Date**: 2026-12-12
- **Tags**: #product #tokens #security #aitools #cdamux

## Problem

Agents spend a large share of their context on raw command output (`git status`, test
runs, `ls`, `grep`, build logs). [rtk](https://github.com/rtk-ai/rtk) is a Rust CLI proxy
that runs the command and prints a compressed form of its output, and ships an agent hook
that rewrites commands to go through it. The maintainer wants it everywhere, workers
included. But a worker's every Bash line is judged by `cda-hook` (ADR-019): today a line
starting with `rtk` matches no allow rule and is denied, and an agent hook that rewrites
commands sits next to the guard in the same `PreToolUse` slot. Adopting rtk without a
guard design would either block workers or open a bypass.

## Decisions (maintainer, intake 2026-12-12)

- **Q4b** — rtk is used everywhere, workers included. An **ADR-019 amendment comes before
  any trial**: `cda-hook` parses `rtk <cmd …>` and applies the same rules to the wrapped
  command; the order between rtk's own agent hook (command rewrite) and the guard is
  settled; no bypass, proven by tests.
- **Q5b** — the maintainer verified rtk's licence.
- **Q6a** — the token baseline is measured on fluffmind.

## What is known about rtk (and what is not)

The planning worker could not read rtk's README: `gh api repos/rtk-ai/rtk/readme` was
denied (network). Everything below is **unverified** and must be checked against the
release that gets pinned (card `rtk-guard-adr`, first task):

- subcommands that wrap a known tool (`rtk git …`, `rtk ls`, `rtk grep`, `rtk find`,
  `rtk read <file>`), wrappers that take any command (`rtk test <cmd>`, `rtk err <cmd>`,
  `rtk summary <cmd>`, `rtk proxy <cmd>`), and its own commands (`rtk init`, `rtk gain`,
  config);
- `rtk init` installs a Claude Code `PreToolUse` hook that rewrites Bash commands to their
  `rtk` form (`updatedInput`), and may edit `CLAUDE.md`;
- a local tracking database and a "tee" of full output on failure, both written under the
  user's data dir (outside any worktree);
- which other agents (Cursor, opencode, codex, antigravity) it hooks into.

## Goals

- [ ] Interactive sessions and workers run common commands through rtk.
- [ ] A worker cannot run, through rtk, anything it could not run without it (same
      allow/deny result for `rtk <x>` and `<x>`, push rules included).
- [ ] rtk is installed opt-in through `cda.aitools.rtk` (ADR-001, ADR-003), never by
      `install.sh`.
- [ ] Token savings are measured on fluffmind with a stated method, before and after.

## Non-goals

- Packaging rtk outside Nix, or installing it from `install.sh` (ADR-001).
- Letting rtk change worker settings or agent config at run time (`rtk init` in a
  worker).
- Guarded rtk for clients that have no worker boundary yet (Cursor, opencode,
  antigravity stay refused or best-effort as in ADR-019).

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Maintainer, interactive Claude | `git status` is rewritten to `rtk git status`; output shorter; nothing else changes |
| Claude worker (cdamux / orch.sh) | Types `cargo test`; the guard judges `cargo test`, then the command runs as `rtk …`; `rtk git push origin main` is refused exactly like `git push origin main` |
| Codex / Grok worker (sandboxed) | rtk runs inside the sandbox; its writes outside the worktree are off or redirected |
| Maintainer reading results | Opens the baseline record and sees tokens per task with and without rtk |

## Requirements

### Functional

**Guard and ADR** (card [[../foam/board/rtk-guard-adr|rtk-guard-adr]])

- [ ] ADR-019 amendment drafted (proposed) and accepted by the maintainer before code:
      [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] § "Amendment
      (proposed) — rtk-wrapped commands".
- [ ] `cda-hook push-guard` and `codex-guard` map an `rtk` line to the argv it runs and
      judge that argv with the existing rules; an unknown rtk subcommand or flag is
      refused (closed table, fail closed).
- [ ] One `PreToolUse` authority on workers: the rewrite never happens after the guard's
      verdict on a different text.
- [ ] Equivalence tests: every case of `tests/fixtures/guard_cases.jsonl` gives the same
      verdict with an `rtk` prefix (where rtk has a form for it).

**Package and wiring** (card [[../foam/board/rtk-package|rtk-package]])

- [ ] `cda.aitools.rtk.enable` (default `false`) installs a pinned rtk.
- [ ] Per-agent wiring table (claude, cursor, opencode, codex, antigravity, grok): wired,
      not wired, or unsupported, with the reason.
- [ ] Token baseline before / after on fluffmind, method and results recorded.

### Non-functional

- [ ] Guard latency budget unchanged in kind: no network, one extra parse.
- [ ] rtk missing or crashing never lets a command run unjudged (fail closed for workers;
      interactive sessions fall back to the plain command).

## Related project memory

- ADRs: [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] (points 1–3,
  amendments 2026-11-24, 2026-12-01, 2026-12-08, 2026-12-10 (b), 2026-12-11 (b)),
  [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]],
  [[../foam/decisions/ADR-003-cda-aitools|ADR-003]],
  [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]]
- Code: `cdamux/crates/cda-hook/src/push_guard.rs`, `codex_guard.rs`,
  `tests/fixtures/guard_cases.jsonl`, `cdamux/config/worker-settings.json`,
  `skills/core/cda-dev/templates/worker-settings.json`, `aitools/nix/coolify-cli-package.nix`
  (pinned-release model)
- Docs: `cdamux/docs/client-parity.md`

## Open questions

1. **Hook order.** Claude Code runs matching `PreToolUse` hooks in parallel; whether the
   permission rules and other hooks see the original or the rewritten command is not
   known. Proposed: on workers, no rtk hook at all; `cda-hook` judges the typed command and
   itself returns the rtk form (`updatedInput`) only when allowed. Accept?
2. **Push through rtk.** Refuse every `rtk git push` (proposed: pushes stay plain git, the
   whitelist form is unchanged), or accept `rtk git push` in the exact whitelisted form?
3. **rtk's own writes.** Tracking DB and tee files land outside the worktree: disable them
   for workers (config / env, if rtk has it), redirect them to the worker temp dir, or
   accept them for Claude workers (Bash already writes anywhere) and only fix the
   sandboxed clients?
4. **Source of the package.** nixpkgs (if present and recent) vs. an in-kit derivation
   (pinned release binary like `coolify-cli-package.nix`, or `buildRustPackage` from a
   tag)?
5. **Interactive sessions.** Wire rtk's own hook (`rtk init`) for interactive Claude, or
   use the same `cda-hook` rewrite there for one code path?
6. **Where the baseline lives**: `foam/research/rtk-baseline-<date>.md` (proposed)?

## Success metrics

- Median tool-output tokens per worker task on fluffmind down by a measured amount (no
  target until the baseline exists).
- Zero guard verdict differences between `<x>` and `rtk <x>` in the fixture suite.
- No new `ask` from workers caused by rtk.

## Implementation pointer

[[../plans/PLAN-rtk-guard-adr|PLAN-rtk-guard-adr]], [[../plans/PLAN-rtk-package|PLAN-rtk-package]]

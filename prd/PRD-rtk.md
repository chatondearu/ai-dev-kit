# PRD — rtk: compressed command output for every agent, workers included

- **Status**: draft (maintainer decisions 2026-12-12: intake round and review of PR #592)
- **GitHub**: none (foam-only cards, ADR-016)
- **Date**: 2026-12-12
- **Tags**: #product #tokens #security #aitools #cdamux

## Problem

Agents spend a large share of their context on raw command output (`git status`, test
runs, `ls`, `grep`, build logs). [rtk](https://github.com/rtk-ai/rtk) is a Rust CLI proxy
that runs the command and prints a compressed form of its output, and ships agent hooks
that rewrite commands to go through it. The maintainer wants it everywhere, workers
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

## Decisions (maintainer, review of PR #592, 2026-12-12)

1. **Hook order**: no rtk hook on workers. `cda-hook` judges the typed command and
   rewrites it to the rtk form only after allowing it.
2. **`rtk git push`** (any rtk line that mentions a push) is always refused. Pushes stay
   plain git, in the 2026-11-24 whitelist form.
3. **rtk's own writes** (tracking, tee) are redirected under `$CDAMUX_HOME/rtk/`.
4. **Package**: a pinned `buildRustPackage` from an rtk-ai release tag, or nixpkgs if it
   ships the right package.
5. **Interactive Claude** uses the same `cda-hook` rewrite. No `rtk init`.
6. **Baseline record**: `foam/research/rtk-baseline-<date>.md`.

## Decision "rtk a" (maintainer, 2026-12-12) — full edition, pipeline allowlist

Replaces the earlier "OSS edition only" proposal.

- **Edition**: the **full rtk edition** (`rtk-<target>`: Apache-2.0 + BUSL-1.1, with the
  pipeline engine). BUSL-1.1 grants free production use; only resale as a service is
  excluded.
- **Pipeline allowlist** (a pipeline "can rewrite commands and send content to the models
  it declares", so each one is opted in by name):

  | Pipeline | Interactive sessions | Orchestrators | Workers |
  | -------- | -------------------- | ------------- | ------- |
  | Community / shared (`rtk pipeline add github:…`) | forbidden | forbidden | forbidden |
  | Built-in "make the agent write less" | on | on | on |
  | Built-in "compress everything the agent reads" | on | on | **off** (a compressed read can hide the exact line a code-editing worker must change; every worker can edit code) |
  | Built-in "big file reads to a cheaper model" | off | off | off |
  | `rtk-proxy` (provider-API daemon) | off | off | off |

  "Write less" is the kit rule [`rules/04-terse-output.md`](../rules/04-terse-output.md), not
  an rtk pipeline (maintainer, 2026-12-13: rtk's directive needs `rtk init`).

  The last two stay off for now (content goes to another provider, needs an API key);
  revisit after the fluffmind baseline.
- **`[display] pro_hint = false`** in every rtk config the kit renders.

**Enforcement** (details in the ADR draft and the plans):

1. **Config, rendered by the kit, not by rtk.** The Nix module writes the interactive /
   orchestrator rtk config; cdamux and orch.sh render one per worker under
   `$CDAMUX_HOME/rtk/<session>/` (0600) and point rtk at it (env or flag from the pinned
   release). Each lists the allowed built-in pipelines by name and nothing else.
2. **Guard.** `cda-hook` refuses every pipeline-management command typed by an agent
   (`rtk pipeline add|install|enable|…`, any form that changes the pipeline set) and
   `rtk-proxy`.
3. **Rewrite gate.** `cda-hook` rewrites a command to rtk only when the active rtk config
   is byte-identical to the rendered one and rtk lists no pipeline outside the allowlist;
   otherwise the typed command runs unchanged (no rtk), with one warning line. A worker
   that edits its rtk config loses rtk, never gains a pipeline.
4. **Sandboxed workers** (Codex, Grok): the rtk config dir is read-only in the profile.

**Tests**: rendered configs per role (worker: "write less" only; interactive /
orchestrator: "write less" + "compress reads"; never a community, "cheaper model" or proxy
entry, and `pro_hint = false`); guard refuses each pipeline-management form; rewrite gate
off when the config differs or an extra pipeline is listed; Claude worker settings hold no
rtk hook.

## What rtk is (upstream docs, read 2026-12-12)

Source: `github.com/rtk-ai/rtk` README, `docs/usage/{AUDIT_GUIDE,FEATURES,TRACKING}.md`
and `docs/TELEMETRY.md`, read through `gh api` by the orchestrator; repo licence
Apache-2.0. Not checked against a binary. The guard's subcommand table is in ADR-019
§ "Amendment 2026-12-12".

- **Pinned release**: v1.3.0 (2026-11-30), latest stable; `dev-1.4.0-rc.*` are
  pre-releases, not used. Linux assets: `rtk-<target>.tar.gz`, `rtk-oss-<target>.tar.gz`.
- **Telemetry**: off by default, opt-in only (`rtk init` consent or `rtk telemetry
  enable`); when on, a daily HTTPS POST to RTK AI Labs. `RTK_TELEMETRY_DISABLED=1` blocks
  it. **Kit decision: stays disabled** (no `rtk init`, pinned off by config and env,
  tested).
- **Local data**: tracking database `~/.local/share/rtk/history.db` (`FEATURES.md` says
  `tracking.db`), 90 days, `RTK_DB_PATH` or `[tracking] database_path`, under
  `$CDAMUX_HOME/rtk/`. Recall (raw output storage) is **disabled**: `[retriever]
  mode = "disabled"` in every rendered config (maintainer, 2026-12-12).
- **Workers**: `cat`, `head`, `tail` and `git show` are never rewritten to rtk
  (maintainer, 2026-12-12).

- **Agent wiring**: `rtk init -g` installs a Claude Code hook that rewrites
  `git status` → `rtk git status`. Hooks also exist for Copilot, Cursor
  (`--agent cursor`), Gemini, Codex (`--codex`), OpenCode 1.18.29+ (`--opencode`, plugin).
  Windsurf, Cline, Antigravity and Kimi get a rules file only. `--dry-run` exists.
- **Editions** (same binary name `rtk`, cannot coexist):
  - `rtk-<target>`: Apache-2.0 + BUSL-1.1 (hooks, filters and the pipeline engine);
  - `rtk-oss-<target>`: Apache-2.0 only (hooks + filters, no engine); install with
    `RTK_EDITION=oss`;
  - `rtk-proxy`: BUSL-1.1 daemon on provider-API traffic, separate, never bundled.
- **Pipelines** (engine only): "a pipeline can rewrite commands and send content to the
  models it declares"; installed with `rtk pipeline add github:user/repo`.
- **Other commands**: `rtk bypass <cmd>` runs one command unfiltered; `rtk gain [--graph |
  --history | --daily | --all --format json]`, `rtk discover`, `rtk session`: local
  savings tracking (every command is counted on the machine).
- **Config**: rtk `config.toml`, `[display] pro_hint = false` hides the RTK Pro hint
  (RTK Pro is a paid company control layer, not needed).
- **Name clash**: another crate named `rtk` exists on crates.io; `rtk gain` working
  confirms the right binary.

## Goals

- [ ] Interactive sessions and workers run common commands through rtk.
- [ ] A worker cannot run, through rtk, anything it could not run without it (same
      allow/deny result for `rtk <x>` and `<x>`, push rules included).
- [ ] rtk (full edition, pipeline allowlist) is installed opt-in through `cda.aitools.rtk`
      (ADR-001, ADR-003), never by `install.sh`.
- [ ] Only allowlisted built-in pipelines ever run, per role.
- [ ] Token savings are measured on fluffmind with a stated method, before and after.

## Non-goals

- Packaging rtk outside Nix, or installing it from `install.sh` (ADR-001).
- Community / shared pipelines; the "cheaper model" pipeline and `rtk-proxy` (for now);
  RTK Pro.
- `rtk init` anywhere the kit wires rtk (Claude goes through `cda-hook`).
- Guarded rtk for clients that have no worker boundary yet (Cursor, opencode,
  antigravity stay refused or best-effort as in ADR-019).

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Maintainer, interactive Claude | Types `git status`; `cda-hook` rewrites it to `rtk git status`; output shorter; nothing else changes |
| Claude worker (cdamux / orch.sh) | Types `cargo test`; the guard judges `cargo test`, then it runs as `rtk …`; `rtk git push …` is refused |
| Codex / Grok worker (sandboxed) | rtk runs inside the sandbox; its tracking and tee files go under `$CDAMUX_HOME/rtk/` |
| Maintainer reading results | Opens `foam/research/rtk-baseline-<date>.md`: tokens per task with and without rtk |

## Requirements

### Functional

**Guard and ADR** (card [[../foam/board/rtk-guard-adr|rtk-guard-adr]])

- [x] ADR-019 amendment accepted by the maintainer before code (2026-12-12):
      [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] § "Amendment
      2026-12-12 — rtk-wrapped commands".
- [ ] Telemetry disabled by config and env, and `rtk telemetry` refused (tested).
- [ ] `cda-hook push-guard` and `codex-guard` map an `rtk` line to the argv it runs and
      judge that argv with the existing rules; `rtk bypass <cmd>` judged as `<cmd>`;
      `rtk init`, pipeline management (`rtk pipeline add …`), `rtk-proxy`, config writes,
      an unknown subcommand or flag are refused (closed table, fail closed).
- [ ] Rewrite gate: no rewrite unless the active rtk config equals the rendered one and no
      pipeline outside the role's allowlist is listed.
- [ ] `cda-hook` is the only rewriter, on workers and in interactive Claude sessions: it
      rewrites to the rtk form only after allowing, never a push line.
- [ ] Equivalence tests: every case of `tests/fixtures/guard_cases.jsonl` gives the same
      verdict with an `rtk` prefix (where rtk has a form for it).

**Package** (card [[../foam/board/rtk-package|rtk-package]])

- [x] `cda.aitools.rtk.enable` (default `false`) installs a pinned rtk, full edition.

**Wiring** (card [[../foam/board/rtk-guard-adr|rtk-guard-adr]], moved 2026-12-12)

- [ ] The module renders the interactive / orchestrator config (allowlist,
      `pro_hint = false`).
      First step, the user config: card [[../foam/board/rtk-config-nix|rtk-config-nix]]
      (maintainer, 2026-12-13).
- [ ] cdamux and orch.sh render a per-worker rtk config ("write less" only).
- [ ] rtk's writes go under `$CDAMUX_HOME/rtk/` (env or config, from the pinned release).
- [ ] Per-agent wiring table (claude, cursor, opencode, codex, antigravity, grok): wired,
      not wired, or unsupported, with the reason.
- [ ] Token baseline before / after on fluffmind in `foam/research/rtk-baseline-<date>.md`.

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
  (pinned-package model)
- Docs: `cdamux/docs/client-parity.md`

## Open questions

None for the maintainer. To check on v1.3.0 (built-in pipeline names, config env or flag,
full edition from source, project filter files): see ADR-019 § "Amendment 2026-12-12".

## Success metrics

- Median tool-output tokens per worker task on fluffmind down by a measured amount (no
  target until the baseline exists).
- Zero guard verdict differences between `<x>` and `rtk <x>` in the fixture suite.
- No new `ask` from workers caused by rtk.

## Implementation pointer

[[../plans/PLAN-rtk-guard-adr|PLAN-rtk-guard-adr]], [[../plans/PLAN-rtk-package|PLAN-rtk-package]]

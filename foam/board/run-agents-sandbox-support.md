---
title: "feat(cdamux): full sandbox support for cdamux run agents"
status: backlog
priority: P1
updated: 2026-12-23
---

## Goal

`cdamux run` implement, review and verify agents work under the default `--guard=sandbox` (ADR-028), from launch to an open PR. Non-trivial: write a plan first.

Until then, maintainer decision 2026-12-22: run with `ORCH_GUARD=text` (ADR-019 text guard, weaker than the sandbox; not tested on a run). The default guard stays `sandbox`.

## Evidence

2026-12-22, run `r-ipnb8` (`cdamux run --queue`, issue #762): `agent.spawn` with `sandbox: true`, then `agent.exit rc 1` one second later. Agent log: `worker sandbox-run: sandbox-run needs an agent id (CDAMUX_AGENT_ID) and a command`.

Paths are under `cdamux/crates/cdamux-core/src/`.

1. **No agent id (observed).** `run_issue_host.rs:181` and `:323` pass `agent_id: None`; `launch.rs` (`apply_agent_id`) then removes `CDAMUX_AGENT_ID`; `worker_sandbox.rs:354` refuses an empty id. Present since the run loop was wired (b0e1401b, 85a0c7a4, 2026-12-20), exposed when `orch.sh` became a shim over `cdamux run` (4d5f4c11). Run `20261222T185012Z` (#969) still went through the old bash loop (event client `orch.sh`).
2. **No login (read from code).** A sandboxed Claude gets an empty `CLAUDE_CONFIG_DIR` and needs `$CDAMUX_HOME/keys/claude` (`doc/configuration.md`). The host of that run has no `keys/` directory.
3. **No publishing (read from code).** Network git stays outside the sandbox. The broker helpers require a `worker` agent record and a `worker/<run>/<name>` branch (`worker_git.rs`, `resolve_worker_repo`); a run has no record and uses `feat/<n>-issue-<n>`. `skills/core/cda-dev/prompts/worker.md` tells the agent to call git and `gh` directly.
4. **No coverage.** `cdamux-cli/tests/run_cli.rs:160` sets `ORCH_UNGUARDED=1`, so no test launches a guarded run agent.

## Acceptance

- [ ] Every run agent gets its own agent id and starts under the sandbox.
- [ ] The implement agent commits and opens the PR for its `feat/` branch through cdamux, limited to that branch.
- [ ] A missing client key is refused before the run starts, with the fix named.
- [ ] A test covers the guarded launch of a run agent.
- [ ] `bash scripts/verify.sh` green.

Seen again 2026-12-22 (field report): every issue of a run without `ORCH_GUARD=text` failed as `infra: agent exited 127`. The hidden reason is [[1033-run-launch-refusal-reason]]; the prompts that name the worker helpers are [[1035-run-prompt-commands]]. Tracked in #989.

Related: #959 routed pr-fix and headless through `launch::launch`. Until this card, `launch` refuses the sandbox guard for an agent without an id, for issue runs too: remove that refusal in `launch.rs` here.

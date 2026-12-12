# PLAN — `cda-onboard enable <module>`

- **Status**: draft
- **PRD**: [[../prd/PRD-cda-onboard|PRD cda-onboard]]
- **Card**: [[../foam/board/onboard-enable|onboard-enable]] (blocked by onboard-audit)
- **Date**: 2026-12-12

## Summary

Add `enable <module>` to `cda-onboard`: one recipe file per module under
`skills/core/cda-onboard/recipes/`, each idempotent and reversible, run by a small
dispatcher. Modules: graphify, playwright (+ `cda-design-loop`), `cda-prototype`,
`cda-floorplan`, `cda-context7`.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]] | No host tool installed by the kit |
| [[../foam/decisions/ADR-008-graphify-code-graph|ADR-008]] | Graphify is owned by the host / `cda.aitools.graphify`; `CDA_GRAPHIFY=1` opt-in; no cwd-scoped `graphify claude install` hooks |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] | Worker commands a module needs go through the audit's Q2a path; never written from a worker |
| [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] | A project tool (e.g. Playwright browsers) is pinned in `mise.toml` / the project, with the owner's OK |

## Scope

### In scope

- `recipes/<module>.md` × 5, a fixed layout: **Prerequisites** (what must already exist;
  missing → report and exit non-zero), **Changes** (each file, per client from
  `clients.md`), **Undo** (exact steps), **Check** (how a second run knows it is done).
- `scripts/enable.sh <module>`: reads the recipe's machine part (a fenced block of
  plain commands or file edits), applies, updates `.cda/onboard.json` `modules`.
- Tests per recipe on a temp project.

### Out of scope

- Installing graphify, Playwright browsers, or any host binary.
- New modules beyond the five.

## Technical approach

Per recipe (what it changes; to confirm against each skill at implementation):

| Module | Changes | Undo |
| ------ | ------- | ---- |
| graphify | checks `graphify` on PATH (else stop: "enable `cda.aitools.graphify` or install on the host"); adds `graphify-out/` to `.gitignore`; tells the user to set `CDA_GRAPHIFY=1` (host env, not the repo) | remove the `.gitignore` line |
| playwright | Playwright MCP entry in the client's MCP config (per `clients.md`); `DESIGN.md` stub via `cda-design-loop` seed when absent; proposes `pnpm exec playwright` worker entry through the audit | remove the MCP entry; leave `DESIGN.md` (user content) |
| cda-prototype | nothing installed; adds the ignore line for its throwaway dir if the skill uses one | remove the line |
| cda-floorplan | output dir per the skill (`foam/floorplan/` when foam exists) created and noted | remove the dir if empty |
| cda-context7 | none required (no API key for basic use); optional key read from host env only, never written to the repo | nothing |

## Tasks

- [ ] Recipe layout + dispatcher
- [ ] Five recipes, checked against each skill's SKILL.md
- [ ] Idempotence + undo tests
- [ ] `SKILL.md` section for `enable`

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A recipe writes a client file the client does not read | `clients.md` row required; no row → `unsupported` |
| MCP config formats differ per client | One row per client; unverified rows marked and skipped |
| Recipe drifts from the skill it enables | Recipe links the skill and its prerequisites line; review on skill change |

## Test plan

- [ ] Each recipe twice on a temp project → second run no diff
- [ ] Undo restores the tree (git diff empty)
- [ ] graphify absent → non-zero, nothing written

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] `cda-review` on the diff

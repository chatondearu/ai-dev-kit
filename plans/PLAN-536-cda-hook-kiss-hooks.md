# PLAN-536 — refactor(cda-kiss): port kiss hooks to cda-hook; install.sh without node

- **Status**: in review
- **PRD**: [[../prd/PRD-533-node-free-kit-hooks|PRD-533]]
- **GitHub**: [#536](https://github.com/chatondearu/ai-dev-kit/issues/536) (epic #533)
- **Date**: 2026-12-10
- **Blocked by**: #534 (crate `cda-hook`)

## Summary

Port the cda-kiss hooks (`activate`, `subagent`, `mode-tracker`,
`grok-pretool`, shared `lib.js` with `ROUTING` / `ORCH_ROUTING`) to
`cda-hook kiss <name>`. `install.sh` finds or builds `cda-hook` (Q2a) and wires
its absolute path for every client. `kiss.mjs` becomes a thin opencode plugin.
`hooks/with-node.sh` goes away.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| AGENTS.md gotcha | kiss hooks run on every session: local-only, fail-open, fast |
| [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]] | `install.sh` does not install host tools; building the kit's own binary into the kit state dir is kit-owned |
| [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] amendment rule 5 | Kit deps from the kit Nix package or kit build, never the project |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- `cda-hook kiss activate|subagent|mode-tracker|grok-pretool`: same stdin/stdout per client (Claude, Cursor, Grok, Antigravity incl. `injectSteps.systemMessage`), same mode flag file (`.kiss-active`), 10k clip on Grok `additionalContext`
- Rules still read from `skills/quality/cda-kiss/SKILL.md` at runtime (path passed by the wiring), not compiled in
- `ROUTING` / `ORCH_ROUTING` / `buildRouting` move to Rust; update every pointer to `skills/quality/cda-kiss/hooks/lib.js` as lane routing source (`rules/01-project-workflow.md` → re-assemble CLAUDE.md, `AGENTS.md`, `skills/core/cda-agents` template, other skills)
- `install.sh` (Q2a): `cda-hook` from PATH, else `cargo build --release -p cda-hook` once into the kit state dir (`${XDG_STATE_HOME:-~/.local/state}/cda/bin/`), else skip kiss wiring with one warning; Claude, Cursor, Grok, Antigravity commands use the absolute path; `kiss_node()` removed
- `opencode/kiss.mjs` → thin plugin spawning `cda-hook kiss …` (Q3a)
- Port `cda-kiss/hooks/test.sh` and `test-install.sh`; delete the JS hooks and `hooks/with-node.sh` (after #535 moved `cdamux-hooks` checkout mode off it)
- Docs: `skills/quality/cda-kiss/SKILL.md` "Relationship to the rest of the kit", `doc/configuration.md`

### Out of scope

- cdamux hooks (#535), worker guards (#534)
- Changing the KISS ruleset or routing text

## Technical approach

Golden tests: for each client and event, the JS hook's stdout on fixed stdin is
the expected output for `cda-hook kiss`. Routing strings are compared verbatim.
`install.sh` tests run with temp `HOME`, `CLAUDE_CONFIG_DIR`, `CURSOR_HOME`,
`XDG_CONFIG_HOME`, `XDG_STATE_HOME` and a PATH without node; a second case hides
`cargo` too.

## Tasks

- [x] `lib` port (routing, mode state, map/graph pointers) with golden tests
- [x] `activate`, `subagent`, `mode-tracker`, `grok-pretool` ports
- [x] `install.sh` resolve-or-build + wiring; `test-install.sh` cases (PATH, build, none)
- [x] Thin `kiss.mjs`
- [x] Doc pointers to the routing source; re-assemble CLAUDE.md
- [x] Delete JS hooks and `with-node.sh` once unreferenced

## Implementation notes (2026-12-11)

- CLI: `cda-hook kiss <activate|subagent|mode-tracker|grok-pretool|opencode-system> <SKILL.md>`
  and `cda-hook kiss opencode-mode <level>` (the opencode plugin's two calls).
- Every wired command names the stable link `${XDG_STATE_HOME:-~/.local/state}/cda/bin/cda-hook`
  (not the resolved target), so a Nix upgrade of the PATH binary needs no rewire. Resolve
  order: `$CDA_HOOK`, `PATH`, `cargo build --release` into `…/cda/target`, an earlier build.
  A binary without `kiss` (older build) is skipped.
- The strip / unwire matcher is `cda-kiss/` (old node entries, checkout `SKILL.md` path and
  the store package all contain it).
- Golden cases: `cdamux/crates/cda-hook/tests/fixtures/kiss_golden.json`, recorded from the
  node hooks before their removal (stdout per step + state files, PATH without node).
- Latency (one SessionStart with the repo map, this repo): node 49 ms, `cda-hook` 5 ms (release).

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Startup latency on every prompt | Static binary, no network, measured against the node hook in the test |
| A failing build blocks `install.sh` | Build failure → warning + kiss unwired, install continues |
| Routing text drifts between docs and code | Golden test on the exact strings; docs point at the Rust file |

## Test plan

- [x] Golden outputs equal for every client/event
- [x] Installed configs contain no `node` / `with-node.sh`
- [x] No `cda-hook`, no cargo → install exits 0, one warning, kiss unwired
- [x] Hooks run with node absent from PATH

## Verification

- [ ] `cargo test --workspace` (cdamux), `bash scripts/verify.sh`

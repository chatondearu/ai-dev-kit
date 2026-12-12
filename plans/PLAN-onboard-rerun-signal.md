# PLAN — session-start rerun signal for `cda-onboard`

- **Status**: draft
- **PRD**: [[../prd/PRD-cda-onboard|PRD cda-onboard]]
- **Card**: [[../foam/board/onboard-rerun-signal|onboard-rerun-signal]] (blocked by onboard-audit)
- **Date**: 2026-12-12

## Summary

`cda-hook kiss activate` (SessionStart) reads `<cwd repo>/.cda/onboard.json` and, when its
`kit_rev` or `cdamux_version` differs from the installed ones, appends one line to the
session text: `cda-onboard: kit or cdamux changed since <audited_at>; run cda-onboard audit`.
In a git repo with no state file it appends
`cda-onboard: project not onboarded; run cda-onboard audit` (decision, PR #592).

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| Kit AGENTS.md gotcha | kiss hooks run on every session: local-only, fail-open, fast |
| [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]] | No network, no install |

## Scope

### In scope

- `cdamux/crates/cda-hook/src/kiss.rs`: one function `onboard_line(cwd) -> Option<String>`
  called from `session_text` on SessionStart only.
- Unit tests in `kiss.rs`.

### Out of scope

- Any action beyond printing the line.

## Technical approach

- Find the repo root by walking up from `cwd` to the first dir holding `.git` (file or
  dir); read `.cda/onboard.json` there (cap the read, e.g. 64 KiB).
- Installed cdamux version: `env!("CARGO_PKG_VERSION")` of `cda-hook` (cdamux and cda-hook
  ship from one workspace / Nix package); no `cdamux --version` subprocess.
- Installed kit rev: the Nix store path of the kit (the path kiss already resolves to read
  the `cda-kiss` rules, canonicalized); same definition as the audit writer. A non-store
  kit: the audit's fallback value (checkout path + HEAD read from `.git/HEAD` without git).
- Compare: "differs" → line (decided, no ordering). No file in a git repo → the
  "not onboarded" line. Unreadable or malformed → `None`.
- Output: the line joins the existing session text, so each client keeps its shape
  (Claude raw stdout, Cursor / Grok / Antigravity JSON).

## Tasks

- [ ] `onboard_line` + call site
- [ ] Kit rev reader (checkout and store)
- [ ] Tests
- [ ] `doc/configuration.md` note (kiss hooks section)

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Slower session start | No subprocess, bounded read, one walk |
| Crafted `.cda/onboard.json` in a cloned repo | Only fixed text plus the date field is printed; date must match `YYYY-MM-DD` else omitted |
| Noise in every session | One line, only in git repos that are not onboarded or are stale |

## Test plan

- [ ] Same values → no line
- [ ] Different `kit_rev` → one line; different `cdamux_version` → one line
- [ ] Missing file in a git repo → the "not onboarded" line; outside a repo → no line
- [ ] Malformed / huge file → no line, exit 0
- [ ] Bad `audited_at` → line without the date

## Verification

- [ ] `cargo test -p cda-hook`
- [ ] `bash scripts/verify.sh`

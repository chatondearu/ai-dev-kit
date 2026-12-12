# PLAN — session-start rerun signal for `cda-onboard`

- **Status**: draft
- **PRD**: [[../prd/PRD-cda-onboard|PRD cda-onboard]]
- **Card**: [[../foam/board/onboard-rerun-signal|onboard-rerun-signal]] (blocked by onboard-audit)
- **Date**: 2026-12-12

## Summary

`cda-hook kiss activate` (SessionStart) reads `<cwd repo>/.cda/onboard.json` and, when its
`kit_rev` or `cdamux_version` differs from the installed ones, appends one line to the
session text: `cda-onboard: kit or cdamux changed since <audited_at>; run cda-onboard audit`.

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
- A line for repos with no `.cda/onboard.json` (PRD open question 5; default silent).

## Technical approach

- Find the repo root by walking up from `cwd` to the first dir holding `.git` (file or
  dir); read `.cda/onboard.json` there (cap the read, e.g. 64 KiB).
- Installed cdamux version: `env!("CARGO_PKG_VERSION")` of `cda-hook` (cdamux and cda-hook
  ship from one workspace / Nix package); no `cdamux --version` subprocess.
- Installed kit rev: the kit path kiss already resolves to read the `cda-kiss` rules; read
  `<kit>/.git/HEAD` (and the ref file it names, or `packed-refs`) without git; a Nix store
  kit uses its store path hash. Same definition as the audit writer (PRD open question 6).
- Compare: "differs" → line. Missing, unreadable or malformed → `None`.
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
| Noise in every session | Only when the file exists and values differ |

## Test plan

- [ ] Same values → no line
- [ ] Different `kit_rev` → one line; different `cdamux_version` → one line
- [ ] Missing / malformed / huge file → no line, exit 0
- [ ] Bad `audited_at` → line without the date

## Verification

- [ ] `cargo test -p cda-hook`
- [ ] `bash scripts/verify.sh`

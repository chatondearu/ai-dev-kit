# PLAN — design-router: cda-design router

- **Status**: draft
- **PRD**: [[../prd/PRD-skill-routing|PRD-skill-routing]]
- **Card**: `foam/board/design-router.md`
- **Date**: 2026-12-13

## Summary

Replace `cda-design-{bold,taste,md,audit}` with one `cda-design` skill whose
SKILL.md is a short router; mode bodies become reference files loaded on demand.

## Constraints

| Source | Constraint |
| ------ | ---------- |
| `install.sh`, `nix/maid.nix` | Any dir with `SKILL.md` at any depth is installed: mode files must not be named `SKILL.md` |
| `worker.md`, `verify.sh` | `cda-design-loop` keeps its name and path |

## Tasks

- [ ] `git mv` each body to `skills/design/cda-design/modes/{bold,taste,brand,audit}.md` (strip their frontmatter), `brands/` under `cda-design/`; fix relative paths inside `brand.md`
- [ ] Write `cda-design/SKILL.md`: frontmatter `name`, a description covering the four triggers (bold UI, anti-slop landing/redesign, brand DESIGN.md, a11y/UX audit), and a mode table: "read `modes/<x>.md` when …". Under ~40 lines
- [ ] Update refs: AGENTS.md skills table, `skills/core/cda-agents/{SKILL.md,templates/overlays/web.md,templates/AGENTS.base.md}`, `skills/README.md`, `THIRD_PARTY.md`, `docs/recommended.md`, `cda-design-loop` cross-links
- [ ] Check whether `install.sh` prunes stale skill links; if not, note it in the PR (no new pruning code unless trivial)

## Test plan

- [ ] `grep -rE 'cda-design-(bold|taste|md|audit)' . --exclude-dir={.git,.orch,archive}` returns only `foam/archive`
- [ ] `bash scripts/verify.sh` green

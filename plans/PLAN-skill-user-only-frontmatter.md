# PLAN — skill-user-only: deliberate-only skills

- **Status**: draft
- **PRD**: [[../prd/PRD-skill-routing|PRD-skill-routing]]
- **Card**: `foam/board/skill-user-only.md`
- **Date**: 2026-12-13

## Summary

Add `disable-model-invocation: true` to six skills so only the owner's `/` starts them.

## Tasks

- [ ] Frontmatter of cda-floorplan, cda-kiss-audit, cda-standards, cda-explore, cda-standing, cda-unstuck
- [ ] Grep for other skills or prompts that tell the agent to invoke one of these; turn each into a `/<name>` hint for the human

## Test plan

- [ ] `bash scripts/verify.sh` green

---
title: "feat(cdamux): role defaults, reviewer floor large, planner and research start large (tier policy slice 3)"
status: ready
priority: P2
updated: 2026-12-22
github_issue: 976
---

## Goal

Reviewer floor `large`, verifier never below the writer, planner and research guidance at `large`. Part of #973.

Study: [[../research/tier-policy-2026-12|tier policy]] § c.2, § d.5 · brief: issue body

## Acceptance

- [ ] `--dry-run` prints `tier[reviewer]: large`; a run launched at `medium` is reviewed at `large`; the verifier is not below the writer.
- [ ] The bash and Rust tier tests agree.
- [ ] ADR-024 §3–4, ADR-010 §8 and 2026-12-07 bullet, ADR-006 (2026-11-13 and 2026-11-23 amendments), ADR-033 §1–2 amended.
- [ ] Docs and skills state the same reviewer tier.

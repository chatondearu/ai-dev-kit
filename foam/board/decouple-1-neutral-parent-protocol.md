---
title: "refactor(skills): report to the parent without naming cdamux"
status: ready
priority: P0
updated: 2027-01-02
---

## Goal

`cda-dev`, `cda-graph` and `cda-review` say "report to your parent with the command your
preamble gives", so the skills make sense with no cdamux. **This week** (week of
2027-01-02).

Plan: [[../plans/PLAN-kit-cdamux-decoupling|PLAN]] slice 1

## Acceptance

- [ ] The three `SKILL.md` name neither `CDAMUX_AGENT_ID` nor `cdamux msg` in their
      parent rule
- [ ] With no preamble, the person in the chat is the parent
- [ ] A worker preamble still gives the exact commands
      (`cdamux/prompts/worker-preamble.md`)
- [ ] A check keeps the old line from coming back; `bash scripts/verify.sh` green

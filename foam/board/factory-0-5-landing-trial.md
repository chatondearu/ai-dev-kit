---
title: "research(cdamux): trial of how a merge train lands on the default branch"
status: backlog
priority: P1
updated: 2026-12-31
---

## Goal

Choose between a fast-forward of the verified commits and one GitHub rebase merge per PR, on
facts. Host task: it needs a GitHub login and a scratch repository, so it is not dispatched to a
sandboxed worker.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 0.5 (settles D15). It also answers the open
questions of [[1032-signed-commits-on-main]].

## Acceptance

- [ ] Three chained PRs are landed with each method on a scratch repository
- [ ] A note in `foam/research/` gives, per method: commit ids, signatures, PR state, issue
      closing, branch protection, CI triggered on the chain, and a base other than the default
      branch
- [ ] The note recommends one method and says when it cannot be used
- [ ] The scratch repository is deleted

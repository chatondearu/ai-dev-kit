---
title: "research(cdamux): trial of how a merge train lands on the default branch"
status: in-review
priority: P1
updated: 2027-01-01
---

## Goal

Choose between a fast-forward of the verified commits and one GitHub rebase merge per PR, on
facts. Host task: it needs a GitHub login and a scratch repository, so it is not dispatched to a
sandboxed worker.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 0.5 (settles D15). It also answers the open
questions of [[1032-signed-commits-on-main]].

## Acceptance

- [x] Three chained PRs are landed with each method on a scratch repository
- [ ] A note in `foam/research/` gives, per method: commit ids, signatures, PR state, issue
      closing, branch protection, CI triggered on the chain, and a base other than the default
      branch
- [x] The note recommends one method and says when it cannot be used
- [ ] The scratch repository is deleted (by the maintainer, from the web page)

Note: [[../research/factory-landing-trial-2027-01|landing trial]]. Branch protection is missing
from it: a private repository on a free plan refuses it (HTTP 403). Still to do: the protection
cases on a public throwaway repository (needs the maintainer's GO). D15 stays open until then.

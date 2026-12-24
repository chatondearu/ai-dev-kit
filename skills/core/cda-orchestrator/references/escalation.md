# Escalation

The loop never raises the tier; you decide (ADR-024 §7).

**Start-high list** — start the writer at `large`, before any failure, when the
spec is one of:

- a bug with no failing test or reproducer;
- concurrency, locking, sandbox, permission or security code;
- a change across crates, or to the event log or state model;
- fast-lane work whose acceptance is not checkable by a command.

Everything else starts at `medium`.

**After a `quality` stop** (rc 4, or a review `changes_requested` twice) read the
evidence (verify tail, verifier and review findings), then pick one row:

| Evidence | Class | Action |
| -------- | ----- | ------ |
| Acceptance ambiguous, plan wrong, or context missing | `spec` | Fix the brief or plan. Rerun at the **same** tier |
| The agent skipped files, tests or a check it was told to run | `effort` | Rerun at the same tier with the correction |
| The same deterministic failure survived the same-tier retry, or review `changes_requested` twice with proven findings | `capability` | Rerun **one rung up** (`medium` → `large`), once |
| A failure at `large` | — | Stop. `ask` the maintainer; `xxl` only on their word |

Before each rerun, record the class and use the tier it prints:

```bash
cdamux tier decide <repo>#<issue> --failed <tier of the failed run> --class spec|effort|capability
```

Exit 1 = **no spawn and no run**: ask the maintainer. `cdamux digest` lists the
decision for a day. One escalation per task.

A rerun is a **fresh run** from the original spec plus the failure evidence, never
a continuation: a new worker with `--tier`, or `ORCH_TIER_WORKER=<tier>`
(`ORCH_TIER_PR_FIX` for `pr-fix`) on a new `cdamux run`, with the evidence added
to the spec or the trusted `## Agent Brief`. `infra` and host-lab stops never
change the tier and are not recorded.

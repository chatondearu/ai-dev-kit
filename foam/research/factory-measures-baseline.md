# Factory measures baseline

#cdamux #research #measures

Frozen baseline of slice 0.3 of the [[../plans/PLAN-factory-throughput|factory plan]], taken
2026-12-31. Definitions: [`cdamux/docs/measures.md`](../../cdamux/docs/measures.md).

## The four measures

| Measure | Baseline | Why |
| ------- | -------- | --- |
| Merged PRs per week | unknown | Read through `gh`, which the worker that wrote this could not run |
| Human interventions per PR | unknown | In the host's event log, not readable from a worker sandbox |
| Cost per merged PR | unknown | Same; recording was also incomplete before slice 0.2 |
| Ready-to-merged delay, median and p90 | unknown | Needs the merged PR list |

Also unknown: review rounds per PR, diff size, and findings accepted or rejected (nothing
records findings).

## What was measured before

From the [factory review of 2026-12-30](factory-review-2026-12-30.html), by other methods.
Do not compare them with the columns of `cdamux measures`.

- 55 PRs reviewed; 31 (56 %) had at least two review worktrees. Deduced from directory
  names, so not a count of review rounds.

## Filling the gaps

On the host, with a reinstalled cdamux, once, before the end of phase 1:

```bash
cdamux measures --since 2026-12-01 --repo <checkout>
```

Append the table here under a dated heading, without repo paths or error lines, and leave
the rows above as they are. Weeks before the recording was complete stay `>=` or
`unknown`.

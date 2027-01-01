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

## 2027-01-01: host run

Run on the host with a binary at commit `b7988640`, `--since 2026-12-01`, current checkout
only.

Weeks start on Monday (UTC). Since 2026-11-30.

| week | merged PRs | interventions/PR | cost/PR | ready→merged median | p90 | review rounds/PR | findings accepted | rejected | diff lines (median) | files (median) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 2026-11-30 | >=19 | unknown | unknown | 14.5h (n=7/14) | 20.9h | unknown | unknown | unknown | 303 | 7 |
| 2026-12-07 | >=107 | unknown | unknown | 3.6h (n=26/81) | 1.2d | unknown | unknown | unknown | 202 | 6 |
| 2026-12-14 | >=152 | unknown | unknown | 3.2h (n=43/76) | 1.0d | unknown | unknown | unknown | 78 | 4 |
| 2026-12-21 | >=118 | unknown | unknown | 3.3h (n=31/64) | 23.8h | unknown | unknown | unknown | 76 | 5 |
| 2026-12-28 | >=34 | unknown | unknown | 16.0h (n=16/29) | 22.6h | 1.7 (n=18) | unknown | unknown | 454 | 13 |
| total | >=430 | unknown | unknown | 5.6h (n=123/264) | 1.1d | 1.7 (n=18) | unknown | unknown | 138 | 6 |

Still unknown: interventions and cost per PR, findings accepted and rejected, and review rounds
before the week of 2026-12-28; ready-to-merged delays cover only the PRs with a known ready date.
The week of 2026-12-28 already includes phase 0-1 work, so it is not a pure "before".

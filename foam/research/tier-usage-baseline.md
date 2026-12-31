# Tier usage baseline (#974)

#cdamux #research #cost

Baseline for slice 6 of #973. Status 2026-12-31: recording covers sandboxed Claude workers,
`run` modes and marks silent clients `unknown`; **measured table not filled yet** (it needs a
reinstalled cdamux and 10 real slices).

## Fill it

```bash
cdamux proj cost --by role-tier --since <date of the rebuild>
```

Paste the table below, then check the acceptance of
[[../board/974-tier-usage-recording|card 974]]: non-zero input, cached and output per role.

## Measured

Pending.

## Provisional figures

The transcript sample of [[tier-policy-2026-12|the tier policy study]] (ten issue runs,
`claude-sonnet-5-5`), per issue: mean 5.43 M cache read, 243 k cache write, 33.5 k output.

## Reading the numbers

- `input` = uncached input, cache writes included.
- Interactive workers have role `worker` whatever their spec (writer, review, research).
- A tier of `-` means the model was inherited at spawn.
- Not counted: see `cdamux/docs/events.md`, `usage` and cost.

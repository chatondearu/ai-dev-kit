# `cdamux measures`

The weekly factory measures of slice 0.3 of the
[factory plan](../../foam/plans/PLAN-factory-throughput.md). The command reads and writes
nothing, and works for any agent client.

```bash
cdamux measures --since 2026-12-01 --repo ~/code/one --repo ~/code/two
cdamux measures --since 2026-12-01 --json
```

`--repo` is repeatable and defaults to the current directory. Only those repos are counted; a
worktree counts as its main checkout. The report starts on the Monday (UTC) of `--since`,
with one row per week and a `total`. Exit 2: bad `--since`.

## What each column means

| Column | Definition | Source |
| ------ | ---------- | ------ |
| merged PRs | PRs merged that week; `>=` past 500 per repo, and then no per-PR ratio of the log | `gh pr list` |
| interventions/PR | recorded human actions over merged PRs: `say` prompts typed outside an agent, typed answers to an `ask` or `elevate` (one answer counts once), `--no-verdict` orders. Always `>=`: text typed in a pane and merges done on GitHub are not recorded | event log |
| cost/PR | every recorded `usage` of the week over merged PRs, per unit (`usd`, `credits`, `acu`; `tokens` when no amount was reported). Units are never converted or added | event log |
| ready→merged | from the day a ticket became ready to the merge of the first PR that delivers it, see [below](#ready-to-merged); median and 90th percentile (nearest rank), `(n=known/due)` | git, `gh` |
| review rounds/PR | reviewer verdicts (`approved`, `changes_requested` or `simplify`) per merged PR that has one; `n` = how many have | event log |
| findings accepted, rejected | nothing records them today: `unknown` | — |
| diff lines, files | medians of additions + deletions, and of changed files | `gh pr list` |

## `unknown` and `>=`

`unknown`: nothing measured it. It is never shown as zero.

`>=`: the sum may miss entries. Interventions always; cost when an agent reported nothing,
some spend of the week has no known repo, or the log no longer (or not yet) held the whole
week; delays of a Fluffmind repo (below).

Events whose repo cannot be told (an agent with no record) are listed under the table. If
`gh` fails for one repo, merged PRs and every per-PR ratio are `unknown`, and the error is
printed.

## Ready to merged

Every merged PR that changes something outside `foam/` is **due** a delay. One with no known
ready date is `unknown`: it stays in `due` and is never dropped. A PR that changes only
`foam/` is not due one.

A PR delivers these tickets; with several, the longest delay counts, and one without a date
makes the PR `unknown`:

| Ticket | Linked by | Ready since |
| ------ | --------- | ----------- |
| `foam/board` card | the PR changes the card file | the first commit that gave it `status: ready`; the card was `ready` or `in-progress` just before the merge |
| card moved through Fluffmind (repo with `.fluffmind.toml`) | a `Card: foam/board/<id>` line of the PR body; other mentions do not count | the same commit, or, when it also changed `updated`, the end of that day if earlier (the move is committed later); not `done` before the merge |
| card with `github_issue: N` | the PR closes issue `N` of its own repo | as above |
| GitHub issue with no card | the PR closes it | the first `ready…` label put on it (`ready`, `triage:ready-for-agent`, …) |

A ticket is counted once, by the first PR that delivers it. A move that only sets a GitHub
Projects status carries no date this command can read: `unknown`.

Git is read on `origin/HEAD` (else `HEAD`): fetch first. A Fluffmind repo dates a move late
(a commit after it, or an `updated` day bumped again while the card waited), so a row with
such a delay shows it as `>=`. A PR with more than 100 changed files is `unknown`. A PR
landed by a merge commit that changes its card file is `unknown` (rebase and squash merges are
measured). A ticket delivered more than four weeks before `--since` and linked again by a
later PR may be counted twice.

## Weekly snapshots

The event log keeps about 30 days. When a log segment seals (at most once a day), cdamux
writes `$CDAMUX_HOME/measures/<monday>.json` for each ended week that has none, before old
segments are pruned. A file is never rewritten; delete it to have it computed again from
what the log still holds. It holds counts and sums per repo path, so it stays local.

```json
{"v":1,"week":"2026-12-28","covered":true,"repos":{"/path/to/repo":
  {"interventions":3,"cost":{"usd":12.5},"unreported":0,"rounds":{"42":2}}}}
```

`covered`: the log held the whole week. The `""` repo holds what could not be attributed.
Merged PRs, delays and diff sizes are not kept: GitHub and git retain them.

The binary that writes the log must be the one that has this command: reinstall cdamux.

## `--json`

`{since, rows: [...], errors: [...], unattributed: {interventions, cost}}`. A row holds
`week`, `merged_prs`, `merged_prs_lower_bound`, `interventions_per_pr`, `cost_per_pr`
(`{unit: amount}`), `cost_lower_bound`, `ready_to_merged_s` (`{median, p90, n}`),
`ready_to_merged_unknown`, `ready_to_merged_lower_bound`, `review_rounds_per_pr`,
`reviewed_prs`, `findings_accepted`, `findings_rejected`, `diff_lines` and `diff_files`
(`{median, p90, n}`). `null` means unknown.

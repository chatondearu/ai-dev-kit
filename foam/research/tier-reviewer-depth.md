# Reviewer depth at tier `large` (#980)

#cdamux #research #cost

Slice 7 of #973, measured 2026-12-23. Question: do the thin reviews of
[[tier-policy-2026-12|the study]] (median 3.2 k output tokens) persist at `large`?

## Result

**No, not in this sample.** Ten first reviews at `large` wrote a median of 14.4 k output
tokens, 4.5 times the sample's 3.2 k, and the smallest (6.2 k) is about twice that median.
The reviewer prompt is unchanged: the thinness it was to be tuned against did not show.

| | Study sample | This measure |
| --- | --- | --- |
| Sessions | 9 | 10 |
| Model, effort | `claude-sonnet-5-5`, `medium` | `claude-opus-5-6`, `high` |
| Mode | print (`cdamux run`) | interactive review workers |
| Output per session, median | 3.2 k | 14.4 k |
| Output per session, range | 1.4 k to 10.7 k | 6.2 k to 27.7 k |
| Model calls per session | 5 to 17 | 8 to 15 (median 11.5) |

| PR reviewed | Output tokens | Model calls | PR size (added / deleted) |
| --- | --- | --- | --- |
| #1030 | 16 600 | 13 | 676 / 96 |
| #1031 | 12 147 | 9 | 218 / 68 |
| #1043 | 8 738 | 10 | 119 / 23 |
| #1045 | 15 164 | 13 | 877 / 123 |
| #1046 | 13 723 | 14 | 318 / 107 |
| #1048 | 9 103 | 9 | 365 / 37 |
| #1049 | 27 689 | 15 | 768 / 15 |
| #1050 | 6 194 | 8 | 50 / 21 |
| #1055 | 16 389 | 13 | 670 / 18 |
| #1056 | 17 189 | 9 | 228 / 106 |

## Method

- Source: Claude Code transcripts of this repo's review workers, started after the reviewer
  floor merged (#976). Ten first reviews; re-reviews are left out.
- Counted with `grep` on the numeric and id fields: `output_tokens` once per message id.
- PR sizes from `gh pr list`, at their final state (fix commits included).

## Limits

- **Interactive against print mode.** An interactive review worker also writes its report and
  messages to the orchestrator, which adds output. The size of that share was not measured.
- Model, effort, mode and the reviewed diffs all differ from the sample, so the gain cannot
  be given to the tier alone. The sample's diff sizes are not recorded.
- Output tokens measure how much a review wrote, not what it caught: findings, defect rate,
  cache tokens and cost were not compared.
- The #1056 session also ran 7 subagents; their tokens are not counted.
- No print-mode review at `large` was measured. Recheck with `cdamux proj cost --by role-tier`
  once [[tier-usage-baseline|the baseline]] is filled.

## Second review by another model family (study § f 5)

**Decided 2026-12-23:** no second family by default. It stays a manual opt-in
(`ORCH_AGENT_REVIEWER`). Revisit if a defect escapes a review at `large`.

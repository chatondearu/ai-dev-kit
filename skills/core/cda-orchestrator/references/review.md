# PR status and review

## PR status

1. Every PR listing prints `state` (`OPEN` / `MERGED` / `CLOSED`):
   `gh pr list --state all --json number,state,title`. Never chain two
   listings in one command without a header line between them.
2. Before calling a PR stuck, blocked or unmerged, read it on that PR:
   `gh pr view <n> --json state,mergedAt,mergeable`. `mergeable: UNKNOWN` on a
   `MERGED` PR is normal, not a signal.

## From a `cdamux run` worker

Its PR already passed verify, the review gate and
CI. If `cdamux run` already merged it (ADR-016 allowlist), report merged. A merge
failure is an `error`, never `done`. Otherwise list it ready to merge.
A message that says `make board cards` → **Cards** below, before anything else.
`blocked` / `error` → read the `ref`, then
`pr-fix` (SKILL.md Route the work, in the background) or escalate. A `quality` stop →
[escalation](escalation.md) first.

## From a spawned worker, on `done` with a PR

1. `gh pr checks <url>`: pending → wait (`gh pr checks <url> --watch`, in the
   background); red → relay the failure to the worker once; no checks
   configured → say so.
2. Review gate, in the background:

   ```bash
   cdamux run --mode review --repo <repo> --pr <N>
   ```

   It runs a fresh reviewer on a throwaway checkout of the head (a small
   low-risk diff is `skipped`) and records the verdict `cdamux merge` needs.
   The reviewer only reads, so nothing of the PR runs: verify and CI stay the
   merge command's job. Claude only (another CLI: add `--agent claude`). It prints the verdict and the findings file: read the
   findings there. `changes_requested` → Request Changes; `error` → read the
   file, then run it again once. No fix step, no chat with the reviewer, and
   never a reviewer worker: its answer records nothing. A fork is refused
   (the maintainer reviews it), and so is a worker: only the orchestrator or the
   maintainer runs it. A PR retargeted to another base needs a new review.
   **Two review rounds at most**: the first review,
   then one re-review after the fix. What blocks in each round:
   `cda-review` § Rounds. Still Request Changes → escalate to the
   maintainer with the open findings. `simplify` → the same, with what the
   reviewer says to remove; no fix round. Never Cursor/Claude `Task` /
   `generalPurpose` / host sub-agents.
   **Cards**: when the message says `make board cards`, make one backlog card
   per line under `#### Cards` in the named file (`cda-kanban`). An unmet
   acceptance criterion is never a card: it blocks in every round. A line
   there that names one → treat the review as Request Changes.

3. Approved and green: one line per repo to the maintainer, every ready PR in
   it (`R: PRs 41, 42, 43 ready to merge`). Then wait for their order.
4. After the merge, offer to remove the worktree; never remove one with
   unpushed commits.

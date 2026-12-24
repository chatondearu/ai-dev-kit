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
`blocked` / `error` → read the `ref`, then
`pr-fix` (SKILL.md Route the work, in the background) or escalate. A `quality` stop →
[escalation](escalation.md) first.

## From a spawned worker, on `done` with a PR

1. `gh pr checks <url>`: pending → wait (`gh pr checks <url> --watch`, in the
   background); red → relay the failure to the worker once; no checks
   configured → say so.
2. Review gate: `cdamux worker spawn <name>-review --tier large --repo <same repo> --prompt-file`
   whose spec says follow `cda-review` on `gh pr diff` or the **existing** writer
   worktree (never `gh pr checkout`). Reviewer `done` carries Approved / Request
   Changes + findings. **Two review rounds at most**: the first review, then one
   re-review after the fix. Still Request Changes → escalate to the maintainer
   with the open findings. Never a third or fourth review worker. For a tiny PR
   you may read `gh pr diff` yourself (lookup) — never Cursor/Claude `Task` /
   `generalPurpose` / host sub-agents.

   ```markdown
   Goal: independent PR review (ADR-006). Follow skill cda-review on gh pr diff <url>
   or the existing writer worktree <path> (never gh pr checkout).
   Scope: read-only; no edits, commits, push, or merge
   Out of scope: implementing fixes; host Task / Claude Agent / generalPurpose
   Acceptance: done carries Approved or Request Changes plus findings
   Messages: no report; ask, error, one done
   Report: verdict + Critical/Important (ref if long)
   ```

3. Approved and green: one line per repo to the maintainer, every ready PR in
   it (`R: PRs 41, 42, 43 ready to merge`). Then wait for their order.
4. After the merge, offer to remove the worktree; never remove one with
   unpushed commits.

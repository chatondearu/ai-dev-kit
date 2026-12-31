---
name: cda-review
description:
  Use this skill to review code. It supports both local changes (staged or working tree)
  and remote Pull Requests (by ID or URL). It focuses on correctness, maintainability,
  and adherence to project standards.
---

# Code Reviewer

If `CDAMUX_AGENT_ID` is unset, no orchestrator launched this session: the person in this chat is the parent, reply here, and send no `cdamux msg`. If it is set, that orchestrator is the parent: send `done` there, or `error` when blocked.

This skill guides the agent in conducting professional and thorough code reviews for both local development and remote Pull Requests.

When `CDA_GRAPHIFY=1` and `graphify-out/graph.json` exists, read `graphify-out/GRAPH_REPORT.md` (or query the graph) before grepping or reading files.

## Workflow

### 1. Determine Review Target
*   **Remote PR**: If the user provides a PR number or URL (e.g., "Review PR #123"), target that remote PR.
*   **Local Changes**: If no specific PR is mentioned, or if the user asks to "review my changes", target the current local file system states (staged and unstaged changes).

### 2. Preparation

#### For Remote PRs:
1.  **Read the diff** with `gh pr diff <PR_NUMBER>`. An orchestrator session, and any session that must keep its current branch, stops there.
    A sandboxed cdamux worker has no `gh` login: read the PR with the command its preamble names, if any (it gives no diff: review a branch you have locally, else ask your parent).
    A worker whose worktree was created for this PR may `gh pr checkout <PR_NUMBER>` in that worktree. If the branch is already checked out elsewhere, review from the diff or that worktree.
2.  **Preflight**: Execute the project's standard verification suite to catch automated failures early. **Detect the command** rather than assuming one — look for the conventional entrypoint in this order and run the first that applies:
    *   A `Makefile` target such as `make check` / `make test` / `make lint`.
    *   An npm/pnpm/yarn script (`package.json` → `preflight`, `check`, `test`, `lint`).
    *   A language-native runner (`cargo test`, `pytest`, `go test ./...`, etc.).
    *   For project toolchain commands, follow **nix-develop-shell** (host/Mise/direnv bare; `nix develop -c` only after command-not-found, once per batch — never wrap `git`/`gh`/system tools or every command).

    If no verification command is discoverable, skip this step and note it in the review.
3.  **Context**: Read the PR description and any existing comments to understand the goal and history.

#### For Local Changes:
1.  **Identify Changes**:
    *   Check status: `git status`
    *   Read diffs: `git diff` (working tree) and/or `git diff --staged` (staged).
2.  **Preflight (Optional)**: If the changes are substantial, ask the user if they want to run the project's verification suite (detected as in the Remote PR flow above) before reviewing. **Unattended (cda-dev worker):** run the preflight unconditionally, do not prompt to switch branches; ask nothing.

### 3. In-Depth Analysis
Analyze the code changes based on the following pillars:

*   **Correctness**: Does the code achieve its stated purpose without bugs or logical errors?
*   **Maintainability**: Is the code clean, well-structured, and easy to understand and modify in the future? Check: names say what things do, no function does two jobs, existing repo patterns are followed.
*   **Readability**: Is the code well-commented (where necessary) and consistently formatted according to our project's coding style guidelines?
*   **Efficiency**: Are there any obvious performance bottlenecks or resource inefficiencies introduced by the changes?
*   **Security**: Are there any potential security vulnerabilities or insecure coding practices?
*   **Edge Cases and Error Handling**: Are empty, null and boundary inputs and failing calls handled, with no swallowed errors?
*   **Testability**: Does each new or changed branch have a test that fails without it (even if preflight passes)? Suggest additional test cases that would improve coverage or robustness.
*   **Leanness & reuse** (KISS lens): Could this fully work with less code? Does it reinvent a helper, component, service or pattern that already exists in the repo — or something the standard library, the platform, or an already-installed dependency provides? Flag unrequested abstractions, options, wrappers and "for later" code. **Read beyond the diff**: open the code the change touches *and its callers* — the worst finding is often an untouched file that now breaks. State each finding as: what the code does, what goes wrong, the fix, and the cost of skipping it. Never label removing validation, security, accessibility or error handling as "leaner".

#### Blocking points

A Critical or Important finding blocks only if it carries one of:

*   **A failure scenario** (bugs, data loss, security): the input (values, order, timing) traced through every caller to the wrong result, or a loop that goes red on it, the way `cda-diagnose` Phase 1 does (failing test, scratch script, curl; outside the tracked tree or deleted after). One hop is not a trace.
*   **A fix**, only for a point that is not a runtime bug (missing test or doc, leanness, repo standard; a bug with a patch and no traced scenario does not qualify): quote what it breaks (helper, rule, request) and give the change. An unmet acceptance criterion needs only the quoted criterion and the change, runtime bug or not.

Neither → Minor, or a question for the author; it does not block.

### 4. Refute
Before the conclusion, re-check Critical and Important findings (not your reasoning). Who re-checks:

* **Orchestrator** (`role=orchestrator`): skip host Task / Claude `Agent` / `generalPurpose`. Re-check yourself, or `cdamux run --mode review` *is* the refute.
* **cda-dev writer worker**: refute in this same worker (re-open files). Host Task is not the gate.
* **Otherwise**: hand findings to a fresh sub-agent when the host can start one; else re-check yourself, each file re-opened.

Each finding must survive:
*   the line exists, says what you quote, and is new or made worse by the change;
*   the input can occur: no type, schema or caller upstream rules it out, nothing downstream absorbs it;
*   it is not a recorded decision (ADRs, plan, issue, `git log -S '<snippet>'`).

Drop what fails; never downgrade a finding to keep it.

#### Rounds

**Your own diff: review it once.** Fix Critical and Important, re-run verify, do not review it again: the independent reviewer is the second reader. A point you cannot fix is BLOCKED.

**An independent review has rounds.** A round is one review of a new head after changes were asked.

*   Round 1: every blocking point blocks.
*   Round 2 or later: only data loss (work or data destroyed or corrupted), a security hole or an unmet acceptance criterion (of the card, brief or plan under review) blocks. These three are never carded and never approved. Every other blocking point becomes a card: list it under `#### Cards`, one line with file, scenario or fix, and it does not block. Whoever ordered the review creates the cards.
*   From round 2, when the design keeps producing new cases, the reviewer may answer **"simplify?"** and say what to remove. It blocks and goes to the maintainer; no fix round.

### 5. Provide Feedback

#### Structure
*   **Summary**: A high-level overview of the review.
*   **Findings**:
    *   **Critical**: Bugs, security issues, or breaking changes.
    *   **Important**: Maintainability, leanness/reuse, missing tests, performance problems worth fixing before merge.
    *   **Minor**: Formatting or minor style issues (optional).
*   **Cards**: round 2 or later only (§ Rounds).
*   **Refute**: kept n / dropped n.
*   **Conclusion**: Clear recommendation (Approved / Request Changes / Simplify?).

#### Tone
*   Plain and factual: what the code does, what goes wrong, the fix. No filler praise.
*   Explain *why* a change is requested.
*   Make wins visible: one line on what now works.

### 6. Cleanup (Remote PRs only)
*   After the review, ask the user if they want to switch back to the default branch (e.g., `main` or `master`) (skip when running as a cda-dev worker; see Local preflight above).

## Next

Local changes approved or findings fixed → `cda-commit` for anything uncommitted.

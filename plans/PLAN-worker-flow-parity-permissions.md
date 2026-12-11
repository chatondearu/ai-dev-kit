# PLAN — worker flow parity: gh, foam-board, rm, body-file, read fallback

- **Status**: in-review
- **PRD**: [[../prd/PRD-worker-flow-round-2|PRD worker flow round 2]] (1a, 2a, 3a, foam-board)
- **Card**: [[../foam/board/worker-flow-parity|worker-flow-parity]] (blocked by 534, worker-wip-handoff)
- **Date**: 2026-12-11

## Summary

Make `orch.sh` and cdamux workers finish the writer flow: add the missing gh rules, make
`foam-board.sh` runnable from an installed kit, allow two narrow writer gestures, and stop a
denied read from ending a run.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary\|ADR-019]] §3 | Both `worker-settings.json` identical |
| ADR-019 §1 | "A denied command is an escalation, no other tool to the same effect": the read fallback is an exception and needs the amendment |
| ADR-019 amendment 2026-11-24 | No shell parsing; own-branch push form unchanged |
| ADR-019 amendment 2026-12-01 | gh writes only from a literal line, own repo, known flags |
| ADR-019 amendment 2026-12-10 | Not weakened: spawn branch pinned, no `checkout -B`, no `cherry-pick` |

## Order with other work

- PR #542 (card 534) moves the guard to `cdamux/crates/cda-hook/src/push_guard.rs` and
  changes `agents.sh`, both templates and `test_agents.sh`. Start after it merges. If it is
  closed unmerged, change both `worker-push-guard.mjs` copies.
- PR #546 (card worker-wip-handoff) changes `main.rs` and `worker.rs`. Start after it.
- PR #541 changes `cdamux/prompts/worker-preamble.md`: rebase on it.

## Scope

### In scope

Templates, guard, `agents.sh` kit root, `cdamux worker spawn --planner`, worker prompts
(`worker.md`, `pr-fix.md`, `reviewer.md`, `verifier.md`, preamble), the "open missing PR"
prompt in `orch.sh`, ADR-019 amendment, `doc/configuration.md`,
`cdamux/docs/client-parity.md`.

### Out of scope

Pipes / compound reads, `git ls-remote`, numbered `gh pr edit` (card
`worker-readonly-allowlist`). Codex `worker pr-create` body path.

## Technical approach

### Kit root and foam-board.sh

- `orch_agent_settings`: resolve the template directory with `pwd -P` **before** going up to
  the kit root. Test with a temp layout where `<home>/.claude/skills/cda-dev` links into a
  fake kit.
- New placeholder for the skills directory of the Claude config dir, filled by both
  renderers. Allow rules name `foam-board.sh` by the resolved kit path, by
  `~/.claude/skills/cda-kanban/scripts/foam-board.sh` and by that path spelled in full.
- Guard accepts, with or without a leading `bash`, any of those spellings when it resolves
  (symlinks, leading `~/`) to `<kit>/skills/core/cda-kanban/scripts/foam-board.sh`, from
  inside the own repo, with exactly: `list-ready [--json]`, `path <id>`, `reconcile`,
  `claim <id>`, `set-status <id> <status>`.
- `<id>` matches `[A-Za-z0-9][A-Za-z0-9._-]*`. **No slash**: `foam-board.sh` accepts a file
  path as id and would rewrite any file. Refused: `--root`, `--repo`, `--write`, `--pr`.
- Prompts print the full resolved path (a bare `foam-board.sh` is not on `PATH`).

### gh (1a)

- New allow rules: `Bash(gh issue comment *)`, `Bash(gh run view *)`,
  `Bash(gh auth status)`. `pr create|view|checks`, `pr edit --body-file`, `issue view|list`
  already exist. Never `Bash(gh *)`, `Bash(gh api *)`.
- `cdamux worker spawn --planner` (assumption A2): adds `Bash(gh issue create *)` and passes
  `--issue-create` to the guard; without it the guard **refuses** `gh issue create` (today it
  passes, only the missing allow rule stops it). Recorded on the agent doc, kept by restore.

### rm (3a)

- Allow rule `Bash(rm *)`, never alone: the guard refuses every `rm` line except
  `rm [-f] <file>…` as one plain line from the own repo, where each target is a file or
  symlink (not followed) whose parent resolves inside the worktree, is untracked
  (`git ls-files --error-unmatch` fails) and is not under `.git`. No `-r`, `-R`, `-d`, glob.

### --body-file (3a)

- For `--body-file` / `-F` only (not `--attach`, `--recover`): also accept a regular file
  with one hard link whose **resolved** path is under `/tmp` or `$CDAMUX_HOME`, except
  `keys/`, `settings/`, `codex/` and the other agent homes (assumption A1). `$CDAMUX_HOME`
  reaches the guard as a rendered argument, not from the environment.

### Read fallback (2a)

Contract text, in `worker.md`, `pr-fix.md`, `reviewer.md`, `verifier.md` and the preamble
(assumption A3):

> A denied command that only **reads** (`cat`, `grep`, `ls`, `head`, `tail`, `wc`, `find`,
> `sed -n`, `git log|show|diff|status`) is not a blocker: read with the Read, Grep or Glob
> tool, or one plain command per call, and list the denial in your result. Any other denial
> (write, network, push, `gh`) is an escalation: stop.

### Prompts and the open-PR step

- "Open missing PR" prompt: add the exact push form and
  `gh pr create --head <branch> --base <default> --title "…" --body-file .orch/pr-body.md`;
  never an inline `--body`.
- `worker.md`: write `.orch/worker-done` with the Write tool, not `touch`; a fix needed on
  another worker's branch is reported `blocked`, the orchestrator dispatches pr-fix.

## Test cases

Guard (temp repo; kit and `$CDAMUX_HOME` are temp dirs).

### Allowed

```text
gh issue comment 12 --body-file note.md
gh run view 1 --log
gh run view 1 --job 2 --log-failed
gh auth status
gh issue create --title x --body-file body.md          (planner only)
<kit>/skills/core/cda-kanban/scripts/foam-board.sh claim my-card
~/.claude/skills/cda-kanban/scripts/foam-board.sh set-status my-card in-review
bash <home>/.claude/skills/cda-kanban/scripts/foam-board.sh list-ready
rm accept.patch
rm -f .orch/worker-done .orch/worker-result.json
gh pr create --title x --body-file /tmp/body.md
gh pr create --title x --body-file <cdamux home>/reports/body.md
```

### Still refused

```text
gh issue create --title x --body-file body.md          (not a planner)
gh pr merge 1
gh auth status --show-token
gh api -X POST repos/o/r/issues
git checkout -B worker/other/branch
git cherry-pick worker/other/branch
git push origin HEAD:refs/heads/worker/other/branch
<kit>/…/foam-board.sh reconcile --pr
<kit>/…/foam-board.sh set-status /etc/hosts done
<kit>/…/foam-board.sh claim my-card --root /tmp
/tmp/foam-board.sh claim my-card
rm README.md                                           (tracked)
rm -rf build
rm ../outside
rm /etc/hosts
rm *.log
rm .git/config
gh pr create --title x --body-file /etc/passwd
gh pr create --title x --body-file <cdamux home>/keys/grok
gh pr create --title x --body-file /tmp/link-to-ssh-key
gh pr create --title x --attach /tmp/file
```

## Tasks

- [x] Guard tests for both tables (red)
- [x] `agents.sh`: physical kit root; skills-dir placeholder in both renderers
- [x] Guard: `foam-board.sh` forms; `rm` form; `--body-file` roots; `issue create` gate
- [x] Templates: new rules in both copies; settings test asserts present and "never added"
- [x] `cdamux worker spawn --planner`, recorded and restored
- [x] Prompts and preamble: read fallback, full `foam-board.sh` path, no `touch`, pr-fix route
- [x] `orch.sh` open-PR prompt; test that it names `--body-file` and the push form
- [x] ADR-019 amendment: new rules, read exception to point 1, kept refusals, residuals
- [x] Docs listed in scope; `cda-orchestrator` skill mentions `--planner`

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| `Bash(rm *)` wider than the accepted form | Guard refuses every other `rm` line; table above |
| A `/tmp` file holds someone's secret and ends in a PR | Resolved path, one hard link; recorded as residual in the ADR |
| Read fallback read as "any workaround is fine" | Text lists the read commands; writes and network still stop |
| `foam-board.sh claim` posts an issue comment | Already within 1a |

## Test plan

Seams: guard exit code, rendered settings (both renderers), rendered prompts.

- [x] Both tables
- [x] Installed-layout kit root renders the kit, not the home directory
- [x] Planner record survives restore
- [x] Existing guard cases unchanged (except `gh issue create`, now planner-only)

## Verification

- [x] `cargo test --workspace` (cdamux)
- [x] `bash scripts/verify.sh`

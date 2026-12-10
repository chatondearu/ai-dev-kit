# PLAN — worker permissions: writer flow, push guard, project opt-in, --unguarded

- **Status**: draft
- **PRD**: [[../prd/PRD-worker-writer-flow-unattended|PRD worker writer flow]]
- **Card**: [[../foam/board/worker-writer-flow|worker-writer-flow]]
- **Date**: 2026-12-10

## Summary

Make a default cdamux Claude worker able to branch, apply a patch, commit, push its own
branch and open a PR unattended; add a per-project allowlist opt-in; make `--unguarded`
do what its name says.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] §3 | One template, two renderers: both `worker-settings.json` identical, both `worker-push-guard.mjs` identical (`test_agents.sh` checks) |
| ADR-019 amendment 2026-11-24 | The guard parses no shell: a push is one plain line, git state is checked, fail closed. The explicit destination stays (maintainer, 2026-12-10); this plan only adds `push.autoSetupRemote` and the gh credential helper |
| ADR-019 amendment 2026-12-01 | The guard refuses `pnpm exec` and other runners. A text allow rule alone does not open an opted-in prefix: the guard must know it too |
| ADR-019 point 2 | `dontAsk` stays the default. `default` mode only behind `--unguarded`; the amendment records that "Yes, don't ask again" there writes a settings file shared by the repo's workers |
| ADR-019 amendment 2026-12-08 | Codex / sandboxed clients derive their allowlist from the same template: new rules reach them too |

## Coordination with #534

#534 ports the guards to Rust (`cda-hook`). On 2026-12-10 it had no PR, so the target is
the JS guard on `origin/main`. Check again before coding: if the Rust guard has landed,
write the rules there; if it is in flight, write them in both. Either way, comment on
#534 with the new allow / refuse cases so the port keeps them.

## Scope

### In scope

Allowlist rules, push guard (1a), project opt-in (2a), `--unguarded` (3a), ADR-019
amendment, worker prompts (`cdamux` preamble and `cda-dev` worker prompt), docs
(`doc/configuration.md`, `cdamux/docs/client-parity.md`, example config, the
`--unguarded` sentence of `cda-orchestrator`).

### Out of scope

`--from-wip`, `kill --force`, `msg escalated`; `orch.sh` `ORCH_UNGUARDED`; the opt-in for
`orch.sh` workers; pushing any branch but the spawn branch.

## Technical approach

- **Push guard.** The only destination stays `HEAD:refs/heads/<own>`; colon-less and bare
  pushes stay refused (maintainer decision 2026-12-10). Add `push.autosetupremote` and the
  URL-scoped `gh auth setup-git` credential helper to the modeled config.
- **Opt-in.** Each prefix renders two allow rules (exact, and with arguments) and is
  passed to the guard so that exactly these prefixes pass the runner refusal. Push
  detection and deny rules still run first. Reject an entry at spawn when it is empty,
  holds a shell metacharacter or `*`, or is a bare shell, interpreter or runner
  (`bash`, `pnpm`, `pnpm exec`, `pnpm dlx`, `npx`, `env`, `sudo`, `git`, `gh`).
- **`--unguarded`.** For Claude: render without the `PreToolUse` guard hook and launch
  with `--permission-mode default`; allow and deny rules stay. Record it on the agent
  doc so restore keeps it, and print the existing warning.
- **`gh pr create`.** The rule is already in the template. The guard runs gh writes only
  from a literal one-line command, with a body file inside the worktree: reproduce the
  denial, then state the exact form in both worker prompts.

## Tasks

- [x] Guard: accept `git push -u origin HEAD:refs/heads/<own>` with
      `push.autoSetupRemote=true`; test allowed and refused cases
- [x] Guard: keep `git push -u origin <own>` refused, with the accepted form in the
      message
- [x] Guard: accept the `gh auth setup-git` credential helper, refuse any other
- [x] Template: allow `git switch -c`, `git checkout -b`, `git apply`; deny
      `git apply --unsafe-paths`; keep both copies identical
- [x] Config key (assumption A1) with parsing, validation, example, and rendering into
      settings and guard at spawn and restore
- [x] `--unguarded` for Claude (assumption A2), persisted across restore
- [x] Worker prompts: the push form, the exact `gh pr create --title … --body-file …`
      form, "a new local branch cannot be pushed: push the spawn branch"
- [x] ADR-019 amendment (1a, 2a, 3a, new rules, residual risks: an opted-in tool such as
      `dotenvx run` can run any command)
- [x] Docs listed in scope

## Observed denials (planner worker, 2026-12-10)

Read-only commands denied while planning this work. Not part of the maintainer's list:
add a rule only if it stays read-only, otherwise leave them.

| Command | Reason |
| ------- | ------ |
| `git grep -niE "<regex with *>" -- <paths>` | guard: git with globs, even inside quotes |
| `gh issue list --state open --limit 60` | no allow rule (the guard already accepts it) |
| `git ls-remote --heads origin` | no allow rule |
| `grep -nE "<regex naming push>" <guard file>` | guard: any text naming a push must be the push form |

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A credential helper runs an arbitrary command | Only the exact gh form passes; tests for refused values |
| Opt-in entry reopens an arbitrary runner | Entry validation; user config only |
| `--unguarded` used by habit | Per spawn only; warning; orchestrator never passes it on its own |
| This card's own worker cannot push (old guard) | The maintainer pushes its branch once |

## Test plan

Seams: the guard's exit code for a command line in a real temp repo; the rendered
settings and launch command; the config parser.

- [x] Guard table, with a temp system git config holding `push.autoSetupRemote=true`
      (`GIT_CONFIG_SYSTEM`): the explicit form allowed; `git push origin <own>`, bare
      `git push`, `git push origin`, force, default branch, other branch, `+refspec`, `--delete`
      refused
- [x] End to end without an agent: temp repo with a local bare remote; run each writer
      step (switch, apply, add, commit, push) through the guard and rendered rules,
      then for real; assert the bare remote has the commit and its default branch did
      not move
- [x] `gh pr create` literal form shown allowed by the guard and settings test (no
      scratch GitHub repo)
- [x] Opt-in: listed prefix allowed, unlisted `pnpm exec x` refused, invalid entry
      refused at spawn, another project unaffected
- [x] `--unguarded`: command has `--permission-mode default`, settings have no guard
      hook; without the flag the command is byte-identical to today
- [x] Restore: own branch stays the spawn branch; refused when `HEAD` moved or the
      record has none
- [x] Live check (maintainer or orchestrator, since a worker cannot spawn one): temp
      `CDAMUX_HOME`, throwaway tmux server, scratch repo with a local bare remote; a
      fresh `cdamux worker spawn` branches, commits and pushes with no denial

  Live run 2026-12-10 by a fresh default Claude worker on the real repo (not the temp
  setup above): **PASSED** for the card's acceptance (maintainer verdict): `switch -c`,
  commit, push to its own branch and `gh pr create` ran with no denial (PR #544).

  Notes, not failures:

  1. `git switch -` and `git branch -D` are outside the writer allowlist on purpose.
  2. `git diff --output` is refused by ADR-019 on purpose, so `git apply` was not
     exercised live (covered by card worker-wip-handoff, `--from-wip`).
  3. `gh pr create` needs `--head <own>` when the local branch name differs from the
     pushed one.

  | Command | Outcome |
  | ------- | ------- |
  | `git switch -c accept/writer-flow-2026-12-10` | allowed |
  | `git switch -` | denied: "Permission to use Bash has been denied because Claude Code is running in don't ask mode" |
  | `git branch -D accept/writer-flow-2026-12-10` | denied: same don't ask mode message |
  | `git status --short --branch` | allowed (HEAD still on the test branch) |
  | `git diff --output=accept.patch plans/PLAN-worker-writer-flow-permissions.md` | denied by the push guard: "git --output and git format-patch write files anywhere (ADR-019)" |
  | `git apply <patch>` | not run: no patch file |
  | `git add plans/PLAN-worker-writer-flow-permissions.md` | allowed |
  | `git commit -F accept-msg.txt` | allowed (on the test branch) |
  | `git push -u origin HEAD:refs/heads/worker/r-w83ja/accept-wf` | allowed (from the test branch) |
  | `gh pr create --base main --title … --body-file accept-pr.md` | allowed, but gh failed: "you must first push the current branch to a remote, or use the --head flag" (local branch name differs, since `git switch -` was denied) |
  | `gh pr create --base main --head worker/r-w83ja/accept-wf --title … --body-file accept-pr.md` | allowed: PR #544 |

## Verification

- [x] `cargo test --workspace` (cdamux)
- [x] `bash scripts/verify.sh`
- [x] New cases carried to #534 in
      [[PLAN-534-cda-hook-worker-guards|PLAN-534]] § Carried from card worker-writer-flow;
      this replaces the GitHub comment, none is due

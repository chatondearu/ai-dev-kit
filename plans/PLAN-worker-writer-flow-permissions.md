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
| ADR-019 amendment 2026-11-24 | The guard parses no shell: a push is one plain line, git state is checked, fail closed. This plan **amends** it for `origin <own>` and `push.autoSetupRemote` |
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

- **Push guard.** Accept a second destination, the bare own branch name, next to
  `HEAD:refs/heads/<own>`. Add `push.autosetupremote` to the modeled config.
- **Trap in the short form.** `git push origin <own>` has no explicit destination: with
  `push.default=upstream`, git sends it to `branch.<own>.merge`, which can be the default
  branch. Accept the short form only when that cannot happen (`push.default` is not
  `upstream`, or `branch.<own>.merge` is unset or `refs/heads/<own>`), when
  `refs/heads/<own>` exists and no tag has the same name. All existing refusals
  (refmaps, `pushurl`, `insteadOf`, symref) apply to both forms.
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
- [x] Guard: accept `git push -u origin <own>` under the conditions above; test that it
      is refused with `push.default=upstream` tracking the default branch
- [x] Template: allow `git switch -c`, `git checkout -b`, `git apply`; deny
      `git apply --unsafe-paths`; keep both copies identical
- [x] Config key (assumption A1) with parsing, validation, example, and rendering into
      settings and guard at spawn and restore
- [x] `--unguarded` for Claude (assumption A2), persisted across restore
- [x] Worker prompts: both push forms, the exact `gh pr create --title … --body-file …`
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
| Short push form reaches the default branch through upstream config | Conditions above, plus a test with a real bare remote |
| Opt-in entry reopens an arbitrary runner | Entry validation; user config only |
| `--unguarded` used by habit | Per spawn only; warning; orchestrator never passes it on its own |
| This card's own worker cannot push (old guard) | The maintainer pushes its branch once |

## Test plan

Seams: the guard's exit code for a command line in a real temp repo; the rendered
settings and launch command; the config parser.

- [ ] Guard table, with a temp system git config holding `push.autoSetupRemote=true`
      (`GIT_CONFIG_SYSTEM`): both push forms allowed; bare `git push`,
      `git push origin`, force, default branch, other branch, `+refspec`, `--delete`
      refused
- [ ] End to end without an agent: temp repo with a local bare remote; run each writer
      step (switch, apply, add, commit, push) through the guard and rendered rules,
      then for real; assert the bare remote has the commit and its default branch did
      not move
- [ ] `gh pr create` literal form shown allowed by the guard and settings test (no
      scratch GitHub repo)
- [ ] Opt-in: listed prefix allowed, unlisted `pnpm exec x` refused, invalid entry
      refused at spawn, another project unaffected
- [ ] `--unguarded`: command has `--permission-mode default`, settings have no guard
      hook; without the flag the command is byte-identical to today
- [ ] Live check (maintainer or orchestrator, since a worker cannot spawn one): temp
      `CDAMUX_HOME`, throwaway tmux server, scratch repo with a local bare remote; a
      fresh `cdamux worker spawn` branches, commits and pushes with no denial

## Verification

- [ ] `cargo test --workspace` (cdamux)
- [ ] `bash scripts/verify.sh`
- [ ] Comment left on #534

# PLAN-factory-throughput — Act on the 2026-12-30 factory review

- **Status**: in-progress — phases 0 and 1 approved on 2026-12-31; phases 2 to 6 are not
- **PRD**: none; the [factory review](../research/factory-review-2026-12-30.html) stands in
- **GitHub**: none yet; `cdamux board reconcile` will not archive this plan by itself
- **Date**: 2026-12-31
- **Review page** (French, full detail): [PLAN-factory-throughput.html](PLAN-factory-throughput.html)

## Summary

61 slices in 7 phases act on every finding of the review. 33 of them are the core (★):
they target merges, disk and round trips, and depend only on each other.
**The maintainer approved phases 0 and 1, with at most three factory workers. The rest is decided
on measured results at the end of phase 1: do not start a slice of phases 2 to 6.**

Slice 0.7 goes first: `cdamux merge` reads no CI when the PR is already up to date, so a red
PR can land. The review did not see it; ADR-032 requires the check.

The HTML page is the source for scope, acceptance, measure and rollback of each slice, the
security table and the traceability (238 rows: 193 planned, 36 done, 9 rejected).

## Constraints (from ADRs)

No slice that conflicts with an accepted ADR ([index](../decisions/index.md)) starts before
that ADR is amended.

| ADR | Constraint | Slices |
| --- | ---------- | ------ |
| ADR-006 | Verifier and reviewer both stay until measured | 1.13, 2.12 |
| ADR-013 | Workers install no tools; slice 2.6 installs project dependencies only | 2.6 |
| ADR-016 | A merge needs an explicit order; statuses live in git | 4.1, 4.2, 5.2–5.4 |
| ADR-017 | Amended 2026-12-31 (D2); no shared build | 1.8, 4.9 |
| ADR-018, 023 | No transport redesign; one repeat of the wake, never of the message | 1.6, 2.14, 4.4 |
| ADR-027 | Accepted 2026-12-31; the v1 log ends once its outside readers are on v2 | 0.2, 0.3, 4.4, 6.4 |
| ADR-028 | Credentials stay out of the sandbox; the text guard is on its way out | 1.14, 2.2, 2.3, 2.6, 3.7, 3.8, 6.1 |
| ADR-031, 033 | Run agents and review mode are Claude-shaped today | 3.2–3.4 |
| ADR-032 | GitHub performs the merge, after CI is read (0.7 restores this) | 0.7, 2.11, 4.1, 4.2 |

## Scope

### In scope

- `cdamux`, the kit skills and prompts, foam rules, for any agent client. The contract is a
  `cdamux` command, a file or git; client-specific parts are listed on the review page.

### Out of scope

- Hosted CI, new client adapters, a merger agent, a write-shared build cache, removing human
  review.

## Technical approach

Seven lanes, serial inside and parallel across: **V** merge and verify, **B** broker, **S**
spawn and sandbox, **R** run and review, **M** messages and measures, **D** disk, **T** texts.
At most three factory workers at once. New commands live in their own file, so `main.rs`
only takes the declaration. Reinstall `cdamux` at the end of each phase.

## Slices

One PR each; **L** is split again first. Tier follows ADR-024, reviewer always `large`.
`Dn` = maintainer decision below. Phases 0 and 1 have cards: `foam/board/factory-<slice>-*.md`,
except 0.2 ([[../board/974-tier-usage-recording|974]]) and 1.14
([[../board/worker-readonly-allowlist|worker-readonly-allowlist]]). 0.5 and 0.6 are host tasks, not
dispatched to a sandboxed worker. Later phases get cards once approved.

| Slice | Lane, size, tier | Issue | Blocked by | Tasks |
| ----- | ---------------- | ----- | ---------- | ----- |
| 0.1 | T S large | — | round 1 | ★ Record the decisions in the ADRs |
| 0.2 | M M large | — | none | ★ Record usage for sandboxed, pr-fix and headless sessions |
| 0.3 | M M large | — | 0.2 (cost only) | ★ Four weekly measures and a frozen baseline |
| 0.4 | T S medium | — | none | Show when the installed binary is behind |
| 0.5 | V S large, host | — | none | ★ Trial: how a train lands on the default branch |
| 0.6 | D S medium, host | — | none | ★ Real disk inventory, cold and warm build times |
| 0.7 | V S large | — | none | ★ **First**: merge always reads CI; skills and `AGENTS.md` are not "docs" |
| 1.1 | V M large | — | none | ★ Verify after rebase: true cause, command read from the base branch |
| 1.2 | V M large | — | 1.1 | ★ Long merges run in the background |
| 1.3 | B M large | — | D6 | ★ Stop secrets before publication |
| 1.4 | B S large | — | 1.3 | ★ Accept git settings the broker already neutralises |
| 1.5 | R M medium | — | none | ★ pr-fix names what stopped it |
| 1.6 | M M large | — | none | ★ An undelivered message is noticed |
| 1.7 | M S medium | — | 1.6 | ★ Digest and reap tell the truth |
| 1.8 | D M large | — | 0.1, D2 | ★ Collect temp dirs, builds and finished worktrees |
| 1.9 | D S medium | — | 1.8 | Useful disk refusal; host-only prune |
| 1.10 | S M medium | — | none | ★ Preamble built for the actual client and boundary |
| 1.11 | S M medium | — | 1.10 | ★ Spawn irritants, bounded git time |
| 1.12 | T S medium | — | none | ★ Remove contradictory texts, check them in verify |
| 1.13 | T S large | — | 1.12 | ★ Review rules: provable blocks, two rounds, then a card |
| 1.14 | S S large | — | D3 | Fewer false refusals of reads and messages (text guard) |
| 2.1 | S M medium | — | 1.11, D9 | ★ Base branch per repo |
| 2.2 | B S large | — | 1.4, D10 | ★ A worker edits its own PR text |
| 2.3 | B M large | — | 2.2 | ★ Publishing right bound to a recorded branch |
| 2.4 | S M large | — | 2.1, 2.3 | ★ Resume a PR with a fresh worker |
| 2.5 | R S medium | — | 1.5 | pr-fix takes the review findings |
| 2.6 | S M large | — | 1.10, D8 | ★ Install dependencies before the agent starts |
| 2.7 | S S medium | — | 1.10 | Prepare without starting; hand over read-only inputs |
| 2.8 | S M medium | — | 1.10 | Check the spec against what the worker can do |
| 2.9 | M M large | — | 1.6 | ★ cdamux waits for CI and reports once |
| 2.10 | R M medium | — | 1.13 | ★ Typed criteria with attached evidence |
| 2.11 | V M large | — | 1.2, D7 | ★ Gate run in a sandbox, recorded, and required by merge |
| 2.12 | R M large | — | 2.10 | Reviewer dossier; second round on the fix |
| 2.13 | T S medium | — | 1.1 | Verify levels, docs-only, empty tests, waivers |
| 2.14 | M S medium | — | 1.6 | Wait for an answer at no cost |
| 3.1 | R S large | — | 2.3 | ★ Sub-plan: run agents in the sandbox |
| 3.2 | R+S L large | — | 3.1 | ★ Run agents use the sandbox |
| 3.3 | D+R M large | — | 3.2 | One worktree and branch scheme |
| 3.4 | R+S M large | — | 3.2 | ★ Review mode for any client |
| 3.5 | S M large, host | — | 3.2, D12 | ★ Two reference clients checked live |
| 3.6 | T S medium | — | 1.12 | Prompts without tool names |
| 3.7 | S L large | — | 2.6, D13 | UI rendered before merge |
| 3.8 | S M large | — | 2.8, D14 | Profile for real machines |
| 4.1 | V L large | — | 0.5, 2.11, D15 | ★ Merge train |
| 4.2 | V M large | — | 4.1, D16 | Standing merge rule with veto |
| 4.3 | V S medium | — | 2.11, D7 | Gate shown on GitHub; drop `allow-no-checks` |
| 4.4 | M M large | — | 2.9, 1.7 | ★ Code handles the simple events |
| 4.5 | M M large | — | 1.7 | Standing orders in a file |
| 4.6 | M S medium | — | 4.5 | Pause and resume |
| 4.7 | M S medium | — | 4.5, 0.2 | Fresh orchestrator before compaction |
| 4.8 | S+D M large | — | 3.4 | Read-only work without a worktree |
| 4.9 | D L large | — | 0.6, 1.8, 3.3, D18 | Reused writer slots |
| 5.1 | M S medium | — | 2.10 | One QA list per batch |
| 5.2 | R M medium | — | D19 | `done` travels with the code |
| 5.3 | M M large | — | 5.2 | Live states leave git |
| 5.4 | R M large | — | 5.2, D20 | Brief in the code PR, with an approval fingerprint |
| 6.1 | S M large | — | 3.2, 3.4, 3.5 | ★ Remove the text guard |
| 6.2 | M M medium | — | 0.2, D21 | Usage limits visible; queue non-urgent work |
| 6.3 | T M large | — | 0.3 | Harness audit at each model release |
| 6.4 | M+T M large | — | 0.1, D4 | Finish half-done migrations |
| 6.5 | V S large | — | 2.11 | Host checks the writer cannot see |

## Decisions for the maintainer

**Round 1 (D1 to D6): accepted as recommended by the maintainer on 2026-12-31.** Slice 0.1 writes
them in the ADRs. Rounds 2 to 4 are open; "yes" to a round accepts its recommendations.

| Round | Decision | Recommendation |
| ----- | -------- | -------------- |
| 1 | D1 extent of the approval | Phases 0 and 1, three workers at most, then decide on measures |
| 1 | D2 automatic removal | Builds and clean, published worktrees of finished workers, after a week of dry runs |
| 1 | D3 text guard until removal | Fix false refusals of reads and messages only |
| 1 | D4 ADR-027 | Accept; the v1 log ends once its outside readers are on v2 (a condition only, no end date) |
| 1 | D5 who reinstalls cdamux | The maintainer, now and at each phase end |
| 1 | D6 detected secret | Block; only the maintainer waives |
| 2 | D7 gate and its status | Required for code PRs; the GitHub status is informative |
| 2 | D8 dependency install | Separate sandboxed step, registry-only network, no scripts |
| 2 | D9 base branch setting | Host config, not a repo file |
| 2 | D10 new worker writes | Own PR text and one granted branch, off by default |
| 2 | D11 merge verifier into reviewer | Not before measuring what each finds |
| 3 | D12 reference clients | Claude Code and Codex |
| 3 | D13 browser source | Pinned by the project; otherwise a manual check |
| 3 | D14 real-machine profile | Later |
| 4 | D15 how the train lands | Fast-forward of the verified commits, if trial 0.5 confirms it |
| 4 | D16 standing merge rule | No; for small safe PRs after ten clean trains |
| 4 | D17 signing at merge | Keep it postponed here; optional per repo |
| 4 | D18 reused slots | Decide on 0.6 and on refusals after 1.8 |
| 4 | D19 `done` and live states | `done` first |
| 4 | D20 brief in the code PR | Yes for single-PR cards, after 3.2 |
| 4 | D21 usage limit reached | Show and queue; never switch to paid usage alone |

## Tasks

- [x] Maintainer answers round 1 (2026-12-31)
- [x] Cards of phases 0 and 1
- [x] 0.1: D1 to D6 recorded (D2, D3, D4, D6 in ADR-017, 028, 027; D1, D5 here)
- [ ] Maintainer reinstalls `cdamux` now, then at the end of each phase (D5)
- [ ] Repeat the GitHub issue and PR overlap search (not possible from this worker)
- [ ] Finish card 969 before the code slices that follow 0.7: two `paths.rs` tests drop the temp state
      home, so `the_gate_runs_only_a_declared_verify_gate` fails in the sandbox and verify is
      red for a worker that broke nothing
- [ ] End of phase 1: read the measures, then decide on phases 2 to 6

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| The programme becomes the overhead it fights | Stop point per phase; stop when no target measure moved |
| The train is built on a wrong landing method | Trial 0.5 first |
| Cleanup loses work | Clean, published and idle only; dry run first; never prune from a sandbox |
| A local gate result is forged | Written outside the sandbox; treated as a witness, not proof |
| A fix is merged but not installed | 0.4 and D5 |

## Test plan

- [ ] Each guard slice replays the attack it must stop
- [ ] Each phase ends with its exit condition checked on real work

## Verification

- [ ] `bash scripts/verify.sh` per slice
- [ ] ADRs amended before the slices that need them

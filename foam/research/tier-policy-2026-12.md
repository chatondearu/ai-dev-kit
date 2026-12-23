# Tier policy study — which model and effort for which role (2026-12)

#architecture #cdamux #research #cost

Maintainer question (2026-12-22): do our tiers (`small` = Sonnet low, `medium` = Sonnet
medium and the default of every role, `large` = Opus high, `xxl` = Fable high) cost quality
and debugging time, and what do the large agentic coding systems do instead? Study only:
no table, code or ADR was changed. Decisions it feeds:
[[../decisions/ADR-010-worker-cli-inheritance-and-tiers|ADR-010]],
[[../decisions/ADR-024-failure-class-and-tiers|ADR-024]],
[[../decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]],
[[../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]].

## TL;DR

1. **The worry is founded for three roles, not for all of them.** The evidence supports a stronger model for planning, review and hard debugging. It does not show that a well-specified coding slice with a real verify needs more than a mid-tier model.
2. **Our measured default was worse than the table says.** All ten issue runs sampled on 2026-12-22 ran on `claude-sonnet-5-5`, not Sonnet 5.6: the `sonnet` alias only resolves to 5.6 on Claude Code 2.1.354 or later [A1], so the host CLI is probably older (not confirmed: `claude --version` was refused). Anthropic reports Sonnet 5.5 at medium at 15 % on FrontierCode 2.0 against 47 % for Sonnet 5.6 at medium, same token price [A7]. Fixing this costs nothing.
3. **Vendors converged on roles, not on a ladder.** Judgment (plan, ambiguity, final review, hard diagnosis) goes to the frontier model; volume (exploration, implementation, test runs) goes to a cheaper one. Cursor, Cognition, Factory, Google Antigravity, Cline and Claude Code's `opusplan` all ship that split (§ a).
4. **Nobody ships "retry on a stronger model after a failure" as a published rule**, except an old Goose rule. Escalation that works is triggered by an external check, never by the worker's own opinion (§ b.5).
5. **Review is the cheapest place to buy quality and the worst place to save.** In our sample a review is about 12 % of a slice. A reviewer weaker than the author lowered pass rates in one controlled study (91.4 % to 82.8 %) [P4]. ADR-024 §4 moved our reviewer from `large` to `medium` on 2026-12-11.
6. **`xxl` = Fable is not a "better coder" tier today.** On Anthropic's own launch benchmarks Opus 5.6 scores above Fable 5.2 on agentic coding at half the token price [A7]. Fable's documented use is hours-long sessions and deep research [A5].
7. **Recommendation:** keep the four rungs and the writer default; make the reviewer floor `large`; start planner, research and hard debugging at `large`; give the parent one written escalation rule (one rung, once, fresh run, only on a capability failure); fix the alias; refresh the stale non-Claude rows. Modelled cost: **+11 % to +42 % per slice** (§ c.3).
8. **No measured baseline exists.** `cdamux proj cost` returns zero (the installed cdamux predates usage events). Every cost figure in § c is a price-ratio model on stated token assumptions. Recording usage comes first (§ e slice 1, § f question 1).

## Method and limits

- Five web research passes on 2026-12-22 (Claude Code; Codex, Copilot, Google; Cursor, Amp, Devin; Factory, OpenHands, Aider, opencode and others; quality evidence). Every external claim below carries a key into § Sources, which gives the URL and the date (publication date, or "accessed 2026-12-22" for undated docs).
- **Reading caveat.** Pages were read through a fetch tool that returns a model-written extraction and truncates long pages. Quoted strings and numbers are as that tool returned them. Re-open the URL before copying a number into an ADR. Claims the passes could not confirm on a primary page are marked **(unverified)**.
- **Vendor or independent.** `[V]` = published by the company that sells the model or tool. `[I]` = academic or third party; most are 2026 preprints with small samples and single runs.
- Model generations move fast: Opus 5.6 and Sonnet 5.6 shipped on 2026-12-21 [A7]. Most published effort sweeps still describe Opus 5.5, Sonnet 5.5 or Sonnet 5.
- Local state was read from this worktree. Token figures come from Claude Code transcripts of ten issue runs of this repo (issues 905 to 950, all on 2026-12-22), summed with `jq` over assistant records, one per message id.
- Refused during the study (no workaround used): the `claude-api` skill and the Claude platform docs connector (permission mode), `cdamux --help` and `claude --version` (permission mode), one `grep` and one `jq` (text guard false positives on `$` and `type=`). The installed Claude Code version is therefore not confirmed.

## Our state today

| Item | State | Source |
| --- | --- | --- |
| Rungs (Claude) | `small` `--model sonnet --effort low` · `medium` `sonnet` medium · `large` `opus` high · `xxl` `fable` high | `skills/core/cda-dev/config/tiers.tsv`, copy in `cdamux/config/tiers.tsv` |
| Role defaults | `integrator` → `small`; `worker`, `reviewer`, `verifier`, `pr-fix` → `medium` | `cdamux-core/src/tiers.rs` `resolve_tier`, ADR-010 §8, ADR-024 §4 |
| Precedence | `--tier` > `ORCH_TIER` > `--tier-<role>` > `ORCH_TIER_<ROLE>` > default | `tiers.rs`, ADR-031 §7 |
| Interactive spawns | `small` mechanical; `medium` writer, reviewer, research, live operation; `large` and `xxl` only when the maintainer names them | `skills/core/cda-orchestrator/SKILL.md` |
| Planner, research | not roles of `resolve_tier`; spawn-time guidance only | same skill |
| Failures | `infra` stops; `quality` retries once at the same tier, then stops; the loop never climbs; the parent chooses | ADR-024 §1–2, ADR-031 §4 |
| Review | fresh agent, verdict file, one fix hop, one re-review; reviewer `medium` since 2026-12-11 (was `large`); planned: only above 50 changed lines or on risk paths | ADR-006, ADR-024 §4, ADR-033 §2 (proposed) |

Three inconsistencies found while reading:

1. ADR-010 (amendment 2026-12-07) says `large` for "reviewer / research / live operation". The orchestrator skill and ADR-024 §4 say `medium`. `doc/orchestration.md` still says the reviewer runs at `large`.
2. The `sonnet` alias resolved to Sonnet 5.5 in every sampled run (TL;DR 2).
3. Several non-Claude rows name stale or unconfirmed ids (§ c.4).

**Token sample (ten issue runs, 2026-12-22, model `claude-sonnet-5-5`).** Uncached input is negligible (under 200 tokens per session).

| Per issue | Cache read | Cache write | Output |
| --- | --- | --- | --- |
| Mean | 5.43 M | 243 k | 33.5 k |
| Median | 4.79 M | 200 k | 31.3 k |
| Range | 1.09 M to 15.63 M | 86 k to 569 k | 8.6 k to 63.1 k |

| Role | Sessions | Mean per session (cache read · cache write · output) | Share of slice cost |
| --- | --- | --- | --- |
| Writer and fix hops (every other session) | 21 | per issue: 4.68 M · 163 k · 27.4 k | 77 % |
| Reviewer | 9 | 511 k · 44 k · 3.6 k | 12 % |
| Verifier (grounding) | 14 | 211 k · 29 k · 2.05 k | 11 % |

A reviewer session wrote 1.4 k to 10.7 k output tokens (median 3.2 k) in 5 to 17 model calls. That is a thin review for a full diff. It is an observation on nine sessions, not a measured defect rate.

## (a) Comparison: harness × task kind × model × effort

Read "frontier" as the vendor's strongest generally used model at the date of the source.

| Harness | Planning | Coding | Hard debugging | Review | Cheap / mechanical | Sources |
| --- | --- | --- | --- | --- | --- | --- |
| **Claude Code** | Session model; default is Opus 5.6 on Pro, Max, Ultra, Team, API. `opusplan`: Opus in plan mode, Sonnet for execution | Session model. `sonnet` "suits lighter, well-scoped tasks"; `opus` is "the recommended starting point for most coding" | Same model at effort `high` ("fixing a bug in an existing codebase"); Fable only when Opus at `xhigh` or `max` still falls short | `/code-review low…max` in session on the session model; `ultra` is a cloud fleet with independent verification, $5 to $25 per review; managed Code Review picks its own models (Quick, Standard, Deep) | Subagents inherit the parent model; `model: haiku` must be declared; only helper agents default to Haiku | A1 A2 A3 A5 A8 A9 A10 (accessed 2026-12-22) |
| **Codex CLI** | Session model; `plan_mode_reasoning_effort` sets a separate plan effort | `gpt-6.2-sol` "everyday coding"; `gpt-6.3-astra` "demanding work" | `high` effort for "hard reasoning and complex debugging" | `/review` uses the session model unless `review_model` is set; guidance: `high` effort for reviewer and security agents; the GitHub review model is not disclosed | `gpt-6-luna` for narrow, repeatable work, started at `high`; subagents inherit unless `agents.default_subagent_model` | O1 O2 O3 O6 O10 (accessed 2026-12-22) |
| **Cursor (now Grok Build)** | User model. Plan mode has its own build-model picker (staff forum post). Swarm research: "smartest models" as planner | User model or Auto; Composer 2.5 for everyday work; swarm workers on Composer 2.5 | Auto router sends debugging to Fable, planning to Sol, execution-heavy work to Opus, routine work to Grok | Bugbot runs on Composer 2.5 with Low, Default, High effort; Agent Review has Quick and Deep; swarm uses stacked review agents on different models | Explore subagent "uses a faster model" | CU1 CU3 CU13 CU14 (accessed); CU4 2026-08-06; CU5 2026-07-20; CU8 2026-06-10; CU10 2026-08-31 |
| **Devin (Fusion)** | Frontier "lead" plans and interprets ambiguity | Cheap "sidekick" (SWE-2 class or GPT-6 Luna) explores, implements, runs tests | Stays on the lead: serial debugging is a poor fit for delegation | Lead reviews the diff; Devin Review is a separate clean-context agent with Normal and Ultra effort | `swe-grep` retrieval models; Lite mode | D1 2026-06-29; D2 2026-09-11; D3 2026-07-13; D4 2026-04-22; D5 D6 (accessed) |
| **Amp** | Thread model (Staff Pick: Opus 5.5 at medium) since the modes were removed | Same thread model | Dial era (July to November 2026): `high` = GPT at `xhigh`, `ultra` = Fable | Oracle and review are read-only skills on the thread model; in the Dial era the Oracle was the other lab's frontier model | Subagents may use a cheaper model of the same family (Haiku 5.5, GPT-6.1 Terra, Gemini Helium) | AM1 2026-11-12; AM2 2026-07-09; AM3 AM5 (accessed); AM4 2026-09-28 |
| **Factory Droid** | `--use-spec --spec-model <id>`: a planning model different from the coding model. "Frontier models are highly effective at planning and hard diagnosis" | `-m <id> -r <effort>`; efficient models for search and mechanical edits | Frontier model | Validator from a different model family than the implementer; code review default alias `openai-latest-balanced` at Medium | Subagent tiers light, medium, heavy; built-in `explorer` at light; example `repo-explorer` on Haiku 5.5 | F1 F2 F3 F10 (accessed); F4 2026-08-24; F5 2026-04-10 |
| **GitHub Copilot** | Cloud agent: Auto by default, model not published | Same; picker with a reasoning dropdown | none documented | Undisclosed model mix; Lite, Balanced (default), Max, Adaptive; average $0.25, $1.50, $10 per review | Auto "Efficiency" tier | G1 G2 G3 G4 (accessed 2026-12-22) |
| **Google Antigravity** | Orchestrator mode: planner and reviewer on Gemini Neon (default) | Executor on Gemini Helium (default) | Gemini Neon or Carbon for "subtle concurrency bugs" and system design | The planner model "plans and reviews" | Helium or Hydrogen for boilerplate, unit tests, docs | GG5 GG6 (accessed 2026-12-22) |
| **OpenHands** | No tier table. Guidance: stronger model for planning, debugging and review | LLM profiles; lower-cost profiles for routine edits | `oracle` profile: a stateless second opinion from a stronger model | Separate PR review agent with its own `llm-model`; hosted critic model scores the result | `route_task_to_model` classifier tool picks a cheap or strong profile | OH1 OH2 OH3 OH5 OH6 (accessed 2026-12-22) |
| **Aider** | `--architect`: the main model plans | `--editor-model` applies the edits | none | Lint after each change, tests optional, same model | `--weak-model` for commit messages and summaries | AI1 (accessed); AI2 updated 2025-11-20; AI3: last release 2026-02-12 |
| **opencode** | Per-agent `model` (`plan`, `build`). Doc tip goes the other way: "a faster model for planning, a more capable model for implementation" | `build` agent model | none | User-defined reviewer subagent | `small_model` for titles (V1); subagents inherit | OC1 OC2 OC3 OC4 (accessed 2026-12-22) |
| **Others** | Cline: stronger model for Plan, faster for Act. Goose: lead model for the first 3 turns. Kilo `kilo-auto/frontier`: different models for reasoning-heavy work and implementation | | | Cline: multi-model review as a user script | Roo Code was archived on 2026-05-15 | CL1 CL2 K1 GO1 R1 (accessed 2026-12-22) |

**Effort, escalation, verification.**

| Harness | How effort is chosen | Escalation or fallback | Sources |
| --- | --- | --- | --- |
| Claude Code | `--effort low…max`; default `medium` for Opus 5.6, Sonnet 5.6, Haiku 5.5; per-subagent `effort:`. A session effort does not reach a subagent on another model | None on quality. `--fallback-model` covers overload and unavailability only, for one turn. Documented ladder: restore or raise effort, then "the next tier up at its default effort" | A1 A2 A4 A5 A13 |
| Codex CLI | `model_reasoning_effort` `low…ultra`. Catalog default is `low`; the API default is `medium` | None documented at usage limits | O2 O4 O6 O8 |
| Cursor | Effort is a per-model setting (Grok 4.7 default `high`) | Per-turn predictive routing before the work; fallbacks are availability only. The integrator role, then the judge role, were removed from the swarm harness | CU2 CU3 CU4; CU6 2026-01-14; CU7 2026-02-05 |
| Devin | Lead at low to medium in the published runs | The lead takes work back. "Cheap primary calls a smart friend" was tested and failed: the weak model does not know it is at its limit | D3 D4 |
| Amp | Suggested effort per model. Opus 5.5 scored lower above `high` | None; the user switches, and pays an uncached read | AM1 AM4 AM5 |
| Factory | `-r <level>`, default per model | Factory Router (preview): cheap first, moves up when "the selected model struggles"; rules unpublished. Stated conditions: repeated failed fixes; never while progress is steady. Mid-session switching without cache awareness is modelled at 2.12 to 2.37 times the all-frontier cost | F1 F4 F6 F7 |
| Copilot | Reasoning dropdown; review effort tiers | Adaptive review picks the tier from PR complexity and risk, before the review | G1 G3 |
| Antigravity | `--effort low…max`; Orchestrator has a fixed budget | Executor falls back to Hydrogen when Helium is unavailable | GG5 GG6 |
| OpenHands | `reasoning_effort` on the profile | Critic score under 0.6 retries, at most 3 times, on the same model. Fallback on transient API errors only | OH2 OH4 |
| Goose | none | Lead for 3 turns, then worker; 2 consecutive task failures bring the lead back for 2 turns; timeouts, auth and downtime do not count. From an older docs deploy; absent from the current docs **(status unverified)** | GO1 |

What the table shows:

- **Fixed assignment by role is the norm.** Every system that states a position puts planning and hard diagnosis on its strongest model (Claude Code `opusplan`, Cursor, Devin, Factory, Antigravity, OpenHands, Cline, Goose, Kilo), except opencode, whose reverse tip is one line with no data. Codex, Amp and Aider keep one model and vary effort or role prompts.
- **Effort is named explicitly everywhere.** Defaults differ by model and by surface (Codex catalog `low`, Claude Code `medium`, Grok `high`). A tier row that omits effort inherits a moving default.
- **Review runs as a separate agent in a fresh context in every system that documents it.** Only Factory states a model-family rule for it.
- **Quality escalation is rare and mostly proprietary** (Factory Router, Kilo). No vendor publishes a tested numeric rule except Goose.

## (b) What the evidence says about where quality is lost

### b.1 Tier and effort

- `[V]` Anthropic's effort sweep, Opus 5.5 on a SWE-bench Pro subset: `low` 87.4 % at $0.11 per task, `medium` 92.8 % at $0.21, `high` 95.3 % at $0.29, `xhigh` 96.7 % at $0.74 [A4].
- `[V]` Same page: Sonnet 5.5 at `high` 87.6 % at $0.11 per solved task; Sonnet 5.5 at `medium` "about 7 points lower … for about 59 % of the cost"; Fable 5.2 at `high` 96.3 % at $1.39; Opus 5.5 at `xhigh` 96.5 % at $0.75, "level with Fable 5.2 at `high` for a little over half the cost" [A4].
- `[V]` Launch post, FrontierCode 2.0: Opus 5.6 56 % at medium (Opus 5.5: 31 %); Sonnet 5.6 47 % at medium for $0.59 and 42 % at low for $0.48 (Sonnet 5.5: 15 % for $0.37 at medium); Opus 5.6 57.6 % and Sonnet 5.6 52.1 % at `xhigh`; Fable 5.2 50.2 % [A7].
- `[I]` 25 hard SWE-bench Verified tasks: Sonnet 5 solved 12 at `low`, 19 at `high`, 17 at `xhigh`; Opus 5 solved 17, 18, 16. Cost per resolved task: Opus 5 low $0.75, Sonnet 5 high $2.32, Sonnet 5 low $1.76. The authors' rerun shows large run-to-run variance [P1].
- `[I]` Terminal-Bench 2.1, one run per cell: Sonnet 5 at low, medium, high, xhigh = 57.3 %, 64.0 %, 70.8 %, 75.3 %. Above `high`, cost rises 2.4 to 4.5 times and several models lose tasks they solved at lower effort [P2].
- `[V]` Amp: Opus 5.5 "scores lower" at `xhigh` and `max` and costs several times more [AM4]. Anthropic says the same of `max`: "prone to overthinking" [A1].
- `[V]` Anthropic's own noise estimate: leaderboard gaps under 3 points "deserve skepticism" [A17].

Reading: the measured loss sits at the **low end of the mid-tier model** (Sonnet at low or medium on hard work), not in the absence of `xhigh` or `max`. A larger model at low or medium effort is as cheap per solved task as the smaller model at high effort, and better one step up. Our `small` and `medium` rungs are exactly the two weakest points of that ladder, and `medium` is the default of every role.

### b.2 Strong planner, cheaper executor

- `[V]` Cursor, SQLite rebuild: Opus 4.8 planner with Composer 2.5 workers reached 100 % for $1,339; GPT-5.5 in both roles cost $10,565; "every mix produced similar quality". Workers used at least 69 % of tokens, over 90 % in most runs. The harness change moved results more than any model mix [CU5].
- `[V]` Cognition Fusion, FrontierCode 1.1: Fable 5 lead at low effort with a sidekick scored 60.7 at $1.86; Fable 5 alone scored 60.8 at $4.03 [D3]. The Astra pairing lost about 6 points on two benchmarks [D2].
- `[V]` Anthropic harness run: planner $0.46 and three QA rounds about $10 of a $124.70 build [A14]. Opus 5.5 with Sonnet 5.5 subagents cost about a third less than Opus alone and "scored about the same", but delegation only won for work larger than one context window or routine work with a long cost tail [A4].
- `[V]` Anthropic's advisor pattern (cheap executor, strong advisor) is deprecated in Claude Code and turns off on 2027-01-05; late-2026 numbers show about 2.1 times the cost for +1.7 points "at the edge of run-to-run noise" [A11 A4]. ADR-024 already left it out.
- `[I]` Aider's own leaderboard: o3 architect with a GPT-4.1 editor scored 78.2 % at $17.55 against 81.3 % at $21.23 for o3 alone. Old models; the split saved cost and lost 3 points [AI2].

Reading: the plan is where a strong model pays, because it is a small share of tokens and it is what makes cheap workers viable. None of these results isolates planner quality, and none is independently replicated.

### b.3 Review

- `[I]` A reviewer weaker than the author hurts: Codex reviewing Claude drafts lowered the pass rate from 91.4 % to 82.8 %; Claude reviewing Codex drafts raised it from 71.6 % to 89.7 % (116 tasks) [P4].
- `[I]` A top-tier reviewer from another model family scored about the same as the same model in a fresh session. One same-model pass plus one cross-model pass found 56.7 % of planted errors against 42.7 % for two same-model passes. "A lightweight cross-model reviewer scores no higher" [P3].
- `[V]` Greptile: the cross-model edge on high-severity recall is 2 to 3 points; telling the reviewer how many comments to target moved recall as much [P5].
- `[I]` Review quality collapses with diff size: F1 0.657 under 10 lines, 0.043 over 150 lines; Haiku 4.5 was marginally ahead of Sonnet 4.6 at a third of the cost in that study, on old models [P6].
- `[V]` Factory's review benchmark (April 2026, older models): the most expensive model was not the best reviewer; cost per PR ranged from $0.15 to $5.63 at the same effort [F8].
- `[I]` METR: maintainers would merge about 24 points fewer agent PRs than the automated grader passes; with stronger models the rejections move to code quality [P9].

Reading, by strength of support: (1) a fresh-context reviewer, which we have; (2) a reviewer at least as capable as the author, which we lowered on 2026-12-11; (3) small diffs; (4) a second family, weak as a replacement and measurable as an addition. "Tests pass" is not "mergeable", so the review stage carries real weight whatever writes the code.

### b.4 Verification loops

- `[I]` Cheap attempt, external check, one retry at higher effort: +5.6 to +11.3 points on Terminal-Bench 2.1 and lower API cost for four of eight models. It "assumes a reliable external correctness check" [P2].
- `[V]` Anthropic, Opus 5.5: `medium` with failures re-run at `high` gives about 97 % at about $0.24 per task, against 95.3 % at $0.29 for everything at `high`. "A checker that passes bad work lets those failures through" [A4].
- `[I]` A verifier weaker than the implementer hurts: tests written by a weaker model lowered the resolve rate from 61.2 % to 57.3 % [P7].
- `[I]` Redundant self-verification inside the worker cost a median 18 times a clean run [P1].

Reading: ADR-006 and ADR-024 already implement the best-supported loop (deterministic verify, one retry). Two refinements have support: the retry can run at a higher effort on the same model, and the verifier must never sit below the writer.

### b.5 Escalation

- `[V]` Cognition: a weak primary cannot tell when it is at its limit; with two strong models delegation is "a capability router rather than a difficulty escalator" [D4].
- `[V]` Factory: escalate after repeated failed fixes, stay put while progress is steady, and never switch model mid-session without counting the lost cache [F4]. Our runs start cold for every agent call, so a rerun one rung up loses nothing.
- `[I]` A preregistered evidence-triggered escalation rule "did not improve the frontier" on 25 hard tasks [P1]. Letting the model choose its own effort did no better than random [P2].
- `[I]` MAST (2024 and 2025 systems): 44 % of failures are specification and design problems, 23.5 % are verification problems (sums derived from the paper's table) [P8]. A stronger model does not repair a wrong brief.
- `[I]` A 20-task labelled pilot on the user's own workload chose the model better than "always the stronger one", at lower cost (abstract only) [P10].
- `[V]` Anthropic's diagnostic: raise effort when the agent skipped files, tests or checks; switch model when it is "wrong despite full context" [A16].

Reading: ADR-024 is in line with the field. The parent, not the loop, decides, and only on an external signal. What is missing is the written rule the parent applies (§ d).

### b.6 What nobody measured

No dataset reports merge rate or defect rate by model tier or effort for one harness. No controlled study prices rework (tokens to fix, human minutes) by authoring tier. The claim "cheaper models cost more through rework" is consistent with the fragments above and is not demonstrated.

## (c) Proposed role → tier matrix

### c.1 Rungs

Keep the four rungs and their Claude flags. The evidence does not justify a new rung, and ADR-024 rejected per-task tier names. Two notes:

- `xxl` keeps Fable at `high`, the level Anthropic recommends for it [A3], and stays opt-in. Its use becomes "long-horizon or research work the maintainer names", not "the hardest coding". Risk: in `-p` mode Fable can bill usage credits without a prompt, depending on the plan [A1].
- No Haiku rung for now. Haiku 5.5 is 20 times cheaper per token than Sonnet 5.6 for prompts up to 100 k tokens, 4 times above that [A6], but a mechanical session costs cents and the integrator resolves conflicts, which is judgment. Revisit once usage is recorded.

### c.2 Matrix

| Role | Task kind | Today | Proposed start tier | Parent may set |
| --- | --- | --- | --- | --- |
| planner | PRD, plan, issue slicing | `medium` (skill guidance) | **`large`** | `xxl` on the maintainer's word, for an epic whose path is unknown |
| research | study, audit, comparison | `medium` (skill guidance) | **`large`** | `xxl` on the maintainer's word |
| writer (`worker`) | coding from an approved plan, with a deterministic verify | `medium` | `medium` (unchanged) | `large` by the start-high list (§ d.2) |
| writer (`worker`) | hard debugging: no failing test, concurrency, sandbox or security code, cross-crate change | `medium` | **`large`** | none |
| `pr-fix` | red CI, review feedback | `medium` | `medium` | `large` by the escalation rule (§ d.3) |
| `reviewer` | independent review gate | `medium` | **`large`, as a floor** | a second pass by another model family on risk paths (§ f question 5) |
| `verifier` | grounding check | `medium` | the writer's tier, never below it | none |
| `integrator` | merge of task worktrees | `small` | `small` (unchanged) | none |
| mechanical | rebase and push, board sync, closing issues | `small` | `small` (unchanged) | none |

Why the writer default stays: a slice with a plan and a real verify is the "well-scoped task" every vendor gives to the cheaper model, the writer is 77 % of slice cost, and the only way to know whether Opus at medium pays on this repo is to measure it (§ e slice 6).

### c.3 Cost per slice against today (a price-ratio model, not a measurement)

Assumptions, stated in full:

- Tokens per slice: the sample means of § Our state (5.43 M cache read, 243 k cache write, 33.5 k output; 0.9 review and 1.4 verifier passes per slice). Ten issues, one day, one repo, Sonnet 5.5.
- Prices: list prices per million tokens [A6]. Sonnet 5.6: $2 input, $0.10 cache read, $2.50 cache write (5 minutes), $10 output. Opus 5.6 is exactly twice Sonnet on all four. Fable 5.2: $8, $0.20, $10, $40.
- **Low bound:** same token counts, new price. **High bound:** Anthropic's per-task cost ratios for the 5.5 generation [A4]: Opus medium about 3.2 times, Opus high about 4.5 times and Fable high about 21 times Sonnet medium (derived: Sonnet medium is taken as 59 % of $0.11).
- A Max subscription is billed in plan usage, not dollars. Anthropic publishes no per-model weight [A12 A18]; list price is the only available proxy.

| Scenario | Slice cost (model) | Against today |
| --- | --- | --- |
| Today: every role on Sonnet medium | $1.49 (writer $1.15, review $0.18, verifier $0.16) | baseline |
| **Proposed**: reviewer at `large`, rest unchanged | $1.66 to $2.11 | **+11 % to +42 %** |
| Whole run at `large` (hard debugging, or `ORCH_TIER=large`) | $2.98 to $6.70 | +100 % to +350 % |
| One escalation: writer rerun at `large` after a quality block | +$2.30 to +$5.18 on that slice | n/a |
| Writer at `xxl`, writer cost only | $3.66 to about $24 | 3.2 to 21 times the writer cost |

On tokens alone, "start at `medium`, rerun the failures at `large`" stays cheaper than "start everything at `large`" as long as fewer than about 57 % of slices need the rerun (low bound; 89 % at the high bound). Human debugging time is not in this model, and it is the reason for the start-high list.

Planner and research cost is per feature, not per slice, and is not in the sample. In Anthropic's published run the planner was under 1 % of the build cost [A14].

### c.4 Rows to correct for other clients (proposal, nothing changed)

| Client | Problem found | Proposed correction | Sources |
| --- | --- | --- | --- |
| claude | The alias moved five times in 2026; an older CLI silently resolves `sonnet` to 5.5 | Check the resolved model at launch, or pin full ids (§ f question 2) | A1 |
| codex | `gpt-6.1-sol` is "an earlier Sol model"; `gpt-6-astra` is the previous generation and costs more than `gpt-6.3-astra` ($10/$50 against $8/$40). OpenAI says to start Luna at `high`. The Codex catalog default effort is `low` | `gpt-6.2-sol` for medium and large; `gpt-6.3-astra` for xxl; Luna at `high` for small; keep effort explicit | O1 O4 O5 |
| gemini | `gemini-2.5-pro` and `gemini-2.5-flash` are deprecated; API calls are rerouted to `gemini-3.8-flash` and `gemini-3.5-flash-lite`. Gemini CLI is "not tuned for the Gemini 4 series" | Decide whether the `gemini` rows survive; Google's path is `agy` with `gemini-helium`, `gemini-4-neon`, `gemini-4-carbon` | GG1 GG3 GG5 |
| factory | `--auto low\|medium\|high` is the autonomy level only: all four tiers run the same product-default model | Add `-m <id> -r <effort>` per tier; keep autonomy as a separate choice | F1 F7 |
| cursor, grok | `grok-4.7-medium`, `grok-4.7-high-fast`, `grok-4.7-xhigh` are on no primary page; the docs give one id `grok-4.7` with effort as a setting; an invalid slug "silently falls back to the session model" (staff forum post) | Run `cursor-agent --list-models` on the host and log the effective model | CU2 CU11 |
| opencode | V2 documents `--model provider/model#variant`; `--variant` is the V1 form; variant names are per model | Detect the major version or use the `#variant` form | OC3 OC4 |
| prices.tsv | The four GPT and Gemini rows are stale; no row for Haiku 5.5 (priced in two bands by prompt length), GPT-6.x, Gemini 4 or Grok | Replace the rows; decide how to store a two-band price | A6 O5 GG4 CU1 |

## (d) Proposed escalation rule

Compatible with ADR-024: the loop never raises the tier; the parent decides; `xxl` is never automatic.

### d.1 Invariants

1. The loop keeps its two classes. `infra` and `hostlab` never change the tier.
2. The reviewer runs at `large` at least. The verifier runs at the writer's tier at least.
3. A rerun at a higher tier is a **fresh run** from the original spec plus the failure evidence, never a continuation.
4. **One escalation per task.** A failure at `large` stops and goes to the maintainer.
5. Every raise is recorded with its reason class, so the cost projection can show what escalation costs.

### d.2 Start-high list (before any failure)

The parent starts the writer at `large` when the spec is one of:

- a bug with no failing test or reproducer;
- concurrency, locking, sandbox, permission or security code;
- a change across crates, or to the event log or state model;
- fast-lane work whose acceptance is not checkable by a command.

Everything else starts at `medium`.

### d.3 After a `quality` stop (rc 4, "parent decides the next tier")

The parent reads the evidence (verify tail, verifier findings, review findings), then picks one branch:

| Evidence | Class | Action |
| --- | --- | --- |
| The acceptance is ambiguous, the plan is wrong, or context was missing | spec | Fix the brief or the plan. Rerun at the **same** tier. No raise |
| The agent skipped files, tests or a check it was told to run | effort | Rerun at the same tier with the correction (the existing steer or retry prompt) |
| The same deterministic failure survived the same-tier retry; or the review returned `changes_requested` twice with proven findings | capability | Rerun **one rung up** (`medium` to `large`), once |
| A failure at `large` | n/a | Stop. Ask the maintainer; `xxl` only on their word |

The split between "effort" and "capability" follows Anthropic's diagnostic [A16]. The "no raise on spec" branch follows the failure-taxonomy evidence [P8]. The external-signal condition follows Cognition and the laddering results [D4 P2].

### d.4 Optional: raise effort, not model, on the loop's own retry

ADR-024 §2 already retries once at the same tier after a product verify failure. That retry could run one effort level higher on the **same model**. Support: Anthropic's "failures re-run at `high`" result and the laddering preprint [A4 P2]. Against: one negative preregistered result [P1]. It is cheap because it only fires on failures and each agent call starts with a cold cache. It changes "the loop does not raise the tier" into "the loop never changes the model", so it needs the maintainer's decision (§ f question 4).

### d.5 ADRs that would need an amendment

| ADR | What changes |
| --- | --- |
| ADR-024 | §3 "When" column (role and task-kind defaults); §4 (reviewer default `medium` becomes a `large` floor; an `xxl` run is reviewed at `large`); a new point for the parent rule of § d.1 to d.3; §1–2 only if § d.4 is accepted |
| ADR-010 | §8 role defaults (reviewer; `planner` and `research` if they become roles); the 2026-12-07 interactive-spawn bullet; §7 rows of § c.4 |
| ADR-006 | The reviewer-tier sentences of the 2026-11-13 and 2026-11-23 amendments, restored to `large` |
| ADR-033 (proposed) | §1–2: the review task kind carries its tier floor |
| ADR-031 | §7: role list, if `planner` and `research` become roles |
| ADR-030 | Only if the price table schema changes for a two-band price |
| Docs and skills | `doc/orchestration.md` (reviewer tier, alias table), `cda-orchestrator` (tier guidance, review gate spawn line), `cda-dev`, `cda-graph` |

## (e) Draft slices for the migration plan

Titles, scope and acceptance only. Order: 1 and 2 first; 3 and 4 can follow at once; 5 is independent; 6 needs 1.

| # | Title | Scope | Acceptance |
| --- | --- | --- | --- |
| 1 | Record usage per role and tier | After the cdamux rebuild, make sure `usage` events carry role, tier and resolved model for print-mode runs and interactive workers; `cdamux proj cost` groups by role and tier | After 10 real slices, `cdamux proj cost` shows non-zero input, cached and output per role; a short baseline note in `foam/research/` |
| 2 | Resolved-model guard for the Claude rows | At launch, compare the model the CLI resolved with the one the tier expects; warn or refuse on a mismatch (or pin full ids, per the maintainer's answer) | A stub CLI that resolves `sonnet` to an older model makes `--dry-run` print the mismatch; the run records the resolved model id; docs alias table updated |
| 3 | Role defaults: reviewer floor, planner and research at `large` | `resolve_tier` and `orch_tier_for_role` defaults; reviewer floor `large`; verifier not below the writer; skill and doc text; ADR amendments of § d.5 | `--dry-run` prints `tier[reviewer]: large`; a run launched at `medium` is reviewed at `large`; the bash and Rust tier tests agree; the three documents state the same reviewer tier |
| 4 | Parent escalation rule | The rule of § d.1 to d.3 in `cda-orchestrator` and `cda-dev`; a recorded reason class on each raise; the start-high list in the spec template | The skill holds the decision table; a test shows the loop still never climbs; a raise appears in the digest with its class; a second failure at `large` produces an ask, not a spawn |
| 5 | Refresh non-Claude tier rows and the price table | The corrections of § c.4, each row verified on the host or marked unverified with a date | `test_agents.sh` keeps both tables identical; every row has a verified or unverified comment dated; `prices.tsv` has rows for every model named in `tiers.tsv` |
| 6 | Writer pilot on our own workload | 20 Ready slices, alternating writer at `medium` and at `large`; record first-try verify pass, review verdict, fix hops, tokens, wall time | A report in `foam/research/` with the table and a recommendation on the writer default; no default changed by the slice itself |
| 7 | Reviewer depth | Check whether the thin reviews of the sample (median 3.2 k output tokens) persist at `large`; tune the reviewer prompt (what to read, how many findings to target) before any second-family pass | Ten reviews at `large` compared with the sample; a decision on § f question 5 |

## (f) Open questions for the maintainer

1. **Baseline first?** Recommended: yes for the writer default (slice 6 waits for slice 1). The reviewer floor and the alias guard do not need the baseline: they are cheap and the evidence is the strongest of the study.
2. **Aliases or pinned ids in the Claude rows?** Aliases follow new models and fail silently on an old CLI. Pinned ids are reproducible and need an edit per release. Recommended: keep aliases and add the guard of slice 2.
3. **Budget.** Is +11 % to +42 % per slice acceptable on the Max plan? The model cannot say what that is in plan usage, because the per-model weight is not published.
4. **Effort bump on the loop's own retry** (§ d.4): accept, and amend ADR-024 §1–2, or keep the retry identical?
5. **Second review by another model family** on risk paths (for example `ORCH_AGENT_REVIEWER=codex` at an equal tier): the support is one preprint and one vendor rule. Recommended: not by default; decide after slice 7.
   **Decided 2026-12-23** (slice 7, [[tier-reviewer-depth|reviewer depth]]): not by default;
   manual opt-in; revisit if a defect escapes a review at `large`.
6. **Meaning of `xxl`.** Keep Fable at `high` as an opt-in for long-horizon and research work, knowing Opus 5.6 scores above it on the vendor's coding benchmarks and that Fable may bill usage credits in `-p` mode?
7. **`planner` and `research` as real roles** of `resolve_tier` (so a tier can be set per role by env or flag), or spawn-time guidance in the skill only?
8. **Reviewer floor and small diffs.** ADR-033 skips review under 50 changed lines outside risk paths. Does the floor apply only where a review runs (recommended), or should small diffs get a cheap pass?
9. **The orchestrator's own model.** The audit of 2026-12-18 measured $901 in 30 days, $780 of it on Opus, for the global orchestrator. It is outside this study's roles. Include it in the pilot?
   **Decided 2026-12-22** (Q5 in #973): measured only in the pilot; nothing is changed.
10. **Cursor and Grok slugs.** Who runs `cursor-agent --list-models` on the host, so the three `grok-4.7-*` rows can be confirmed or corrected?

## Sources

All URLs were read on 2026-12-22. A date after the title is the publication date; "accessed" means an undated live page.

**Anthropic and Claude Code**

- A1 — Claude Code model configuration, accessed — <https://code.claude.com/docs/en/model-config>
- A2 — Claude Code sub-agents, accessed — <https://code.claude.com/docs/en/sub-agents>
- A3 — Effort, accessed — <https://platform.claude.com/docs/en/build-with-claude/effort>
- A4 — Optimizing for cost and intelligence, accessed (first half of the page only) — <https://platform.claude.com/docs/en/about-claude/models/optimizing-for-cost-and-intelligence>
- A5 — Choosing a model, accessed — <https://platform.claude.com/docs/en/about-claude/models/choosing-a-model>
- A6 — Pricing, accessed — <https://platform.claude.com/docs/en/about-claude/pricing>
- A7 — Introducing Claude Opus 5.6 and Claude Sonnet 5.6, 2026-12-21 — <https://www.anthropic.com/claude-opus-5-6-and-sonnet-5-6>
- A8 — `/code-review`, accessed — <https://code.claude.com/docs/en/code-review-local>
- A9 — Ultrareview, accessed — <https://code.claude.com/docs/en/ultrareview>
- A10 — Code Review (managed), accessed — <https://code.claude.com/docs/en/code-review>
- A11 — Advisor (deprecated), accessed — <https://code.claude.com/docs/en/advisor.md>
- A12 — Costs, accessed — <https://code.claude.com/docs/en/costs>
- A13 — CLI reference, accessed — <https://code.claude.com/docs/en/cli-reference>
- A14 — Harness design for long-running application development, 2026-03-24 — <https://www.anthropic.com/engineering/harness-design-long-running-apps>
- A16 — Choosing a Claude model and effort level in Claude Code, 2026-07-07 — <https://www.claude.com/blog/claude-model-and-effort-level-in-claude-code>
- A17 — Quantifying infrastructure noise in agentic coding evals, accessed — <https://www.anthropic.com/engineering/infrastructure-noise>
- A18 — Plans and pricing, accessed — <https://claude.com/pricing>

**OpenAI, GitHub, Google**

- O1 — Codex models, accessed — <https://learn.chatgpt.com/docs/models>
- O2 — Codex config reference, accessed (read in part) — <https://learn.chatgpt.com/docs/config-file/config-reference>
- O3 — Codex subagents, accessed — <https://learn.chatgpt.com/docs/agent-configuration/subagents>
- O4 — Codex bundled model catalog, accessed (read in part) — <https://raw.githubusercontent.com/openai/codex/main/codex-rs/models-manager/models.json>
- O5 — OpenAI API pricing, accessed — <https://developers.openai.com/api/docs/pricing>
- O6 — OpenAI reasoning guide, accessed — <https://developers.openai.com/api/docs/guides/reasoning>
- O8 — Codex pricing, accessed — <https://learn.chatgpt.com/docs/pricing>
- O10 — Review GitHub pull requests with Codex, accessed — <https://learn.chatgpt.com/docs/third-party/github>
- G1 — Changing the AI model for Copilot cloud agent, accessed — <https://docs.github.com/en/copilot/how-tos/use-copilot-agents/cloud-agent/changing-the-ai-model>
- G2 — Auto model selection, accessed — <https://docs.github.com/en/copilot/concepts/auto-model-selection>
- G3 — Agentic code review, accessed — <https://docs.github.com/en/copilot/concepts/agents/code-review>
- G4 — Models and pricing for GitHub Copilot, accessed — <https://docs.github.com/en/copilot/reference/copilot-billing/models-and-pricing>
- GG1 — Gemini CLI README, accessed — <https://raw.githubusercontent.com/google-gemini/gemini-cli/main/README.md>
- GG3 — Gemini models, accessed — <https://aistudio.google.com/docs/models>
- GG4 — Gemini API pricing, accessed — <https://aistudio.google.com/docs/pricing>
- GG5 — Antigravity: choose a model, accessed — <https://antigravity.google/docs/models>
- GG6 — Antigravity CLI: effort command, accessed — <https://antigravity.google/docs/cli/commands/effort>

**Cursor, Cognition, Amp**

- CU1 — Grok Build models and pricing, accessed — <https://docs.grok.com/build/agents-window/models-and-pricing>
- CU2 — Grok 4.7 model page, accessed — <https://docs.grok.com/build/agents-window/models/grok-4-7>
- CU3 — Subagents, accessed — <https://docs.grok.com/build/agents-window/subagents>
- CU4 — How Cursor Router works, 2026-08-06 — <https://cursor.com/blog/how-cursor-router-works>
- CU5 — Agent swarms and the new model economics, 2026-07-20 — <https://cursor.com/blog/agent-swarm-model-economics>
- CU6 — Scaling long-running autonomous coding, 2026-01-14 — <https://cursor.com/blog/scaling-agents>
- CU7 — Towards self-driving codebases, 2026-02-05 — <https://cursor.com/blog/self-driving-codebases>
- CU8 — Bugbot update, 2026-06-10 — <https://cursor.com/blog/bugbot-updates-june-2026>
- CU10 — Forum, staff reply on the Plan-mode build model, 2026-08-31 — <https://forum.cursor.com/t/cursor-automatically-switches-from-gpt-5-6-to-claude-sonnet-4-6-during-build/169980>
- CU11 — Forum, staff replies on CLI model slugs, 2026-07-12 to 2026-08-11 — <https://forum.cursor.com/t/grok-model-selected-in-cli-usage-shows-gpt-5-6-sol-medium/165522>
- CU13 — Bugbot docs, accessed — <https://docs.grok.com/build/agents-window/bugbot>
- CU14 — Agent Review, accessed — <https://docs.grok.com/build/agents-window/agent/agent-review>
- D1 — Devin Fusion, 2026-06-29 — <https://cognition.com/blog/devin-fusion>
- D2 — Fusion in Devin Desktop and CLI, 2026-09-11 — <https://cognition.com/blog/local-fusion>
- D3 — Making Fable cheaper than Opus, 2026-07-13 — <https://cognition.com/blog/making-fable-cheaper-than-opus>
- D4 — Multi-agents: what's actually working, 2026-04-22 — <https://cognition.com/blog/multi-agents-working>
- D5 — Devin first run (agent modes), accessed — <https://docs.devin.ai/get-started/first-run>
- D6 — Devin Review docs, accessed — <https://docs.devin.ai/work-with-devin/devin-review>
- AM1 — Bye Bye, Dial, 2026-11-12 — <https://ampcode.com/news/bye-bye-dial>
- AM2 — The Dial, 2026-07-09 — <https://ampcode.com/news/the-dial>
- AM3 — Models and subagents, accessed — <https://ampcode.com/docs/models-and-subagents>
- AM4 — Opus 5.5, 2026-09-28 — <https://ampcode.com/news/opus-5.5>
- AM5 — Models, accessed — <https://ampcode.com/models>

**Factory, OpenHands, Aider, opencode, others**

- F1 — Droid Exec overview, accessed — <https://docs.factory.com/cli/droid-exec/overview>
- F2 — Settings, accessed — <https://docs.factory.com/cli/configuration/settings>
- F3 — Custom droids (subagents), accessed — <https://docs.factory.com/harness/subagents.md>
- F4 — Why model routing must be in the harness, 2026-08-24 — <https://factory.com/news/model-routing-belongs-in-the-harness>
- F5 — How Missions work, 2026-04-10 — <https://factory.com/news/missions-architecture>
- F6 — Factory Router docs, accessed — <https://docs.factory.com/model-independence/factory-router.md>
- F7 — Available models, accessed — <https://docs.factory.com/docs/models>
- F8 — Which model reviews code best?, 2026-04-29 — <https://factory.com/news/code-review-benchmark>
- F10 — Automated code review, accessed — <https://docs.factory.com/automations/code-review-ci.md>
- OH1 — Task-based model routing, accessed — <https://docs.openhands.dev/sdk/guides/llm-task-routing.md>
- OH2 — Critic, accessed — <https://docs.openhands.dev/sdk/guides/critic.md>
- OH3 — Ask Oracle, accessed — <https://docs.openhands.dev/sdk/guides/agent-ask-oracle.md>
- OH4 — LLM fallback strategy, accessed — <https://docs.openhands.dev/sdk/guides/llm-fallback.md>
- OH5 — LLM overview, accessed — <https://docs.openhands.dev/openhands/usage/llms/llms.md>
- OH6 — PR review workflow, accessed — <https://docs.openhands.dev/sdk/guides/github-workflows/pr-review.md>
- AI1 — Aider options reference, accessed — <https://aider.chat/docs/config/options.html>
- AI2 — Aider LLM leaderboards, last updated 2025-11-20 — <https://aider.chat/docs/leaderboards/>
- AI3 — aider-chat on PyPI, last release 2026-02-12 — <https://pypi.org/project/aider-chat/>
- OC1 — opencode V1 agents, accessed — <https://opencode.ai/v1/docs/agents>
- OC2 — opencode V1 config, accessed — <https://opencode.ai/v1/docs/config>
- OC3 — opencode models (V2), accessed — <https://opencode.ai/docs/models/>
- OC4 — opencode V1 CLI, accessed — <https://opencode.ai/v1/docs/cli>
- CL1 — Cline Plan and Act, accessed — <https://docs.cline.bot/core-workflows/plan-and-act.md>
- CL2 — Cline model orchestration sample, accessed — <https://docs.cline.bot/cli/samples/model-orchestration.md>
- K1 — Kilo auto model, accessed — <https://kilo.ai/docs/code-with-ai/agents/auto-model>
- GO1 — Goose lead/worker tutorial, older docs deploy, accessed — <https://goose-docs.pages.dev/docs/tutorials/lead-worker>
- R1 — Roo Code repository, archived 2026-05-15 — <https://github.com/RooCodeInc/Roo-Code>

**Studies**

- P1 — Prompt-Induced Waste in Coding Agents, arXiv 2608.01347 v6, 2026-09-10 — <https://arxiv.org/html/2608.01347>
- P2 — What Effort Level Should I Choose?, arXiv 2610.34491, 2026-10-25 — <https://arxiv.org/html/2610.34491>
- P3 — When Does a Second Model Help?, arXiv 2610.01471 v2, 2026-10-06 — <https://arxiv.org/abs/2610.01471>
- P4 — Cross-Model LLM Code Review, arXiv 2607.21656, 2026-07-22 — <https://arxiv.org/abs/2607.21656>
- P5 — Greptile, Models are worse at reviewing their own code, 2026-07-21 — <https://www.greptile.com/blog/model-inversion>
- P6 — Bigger Isn't Always Better, arXiv 2606.15689, 2026-04-09 — <https://arxiv.org/abs/2606.15689>
- P7 — ExecCritic, arXiv 2609.09133, 2026-09-08 — <https://arxiv.org/abs/2609.09133>
- P8 — MAST, Why do multi-agent LLM systems fail?, arXiv 2503.13657 v3, 2025-10-26 — <https://arxiv.org/html/2503.13657v3>
- P9 — METR, Many SWE-bench-passing PRs would not be merged into main, 2026-03-10 — <https://metr.org/notes/2026-03-10-many-swe-bench-passing-prs-would-not-be-merged-into-main/>
- P10 — Which Failure Does an Intervention Repair?, arXiv 2611.29290 v2, 2026-12-02 — <https://arxiv.org/abs/2611.29290>

Local: `skills/core/cda-dev/config/tiers.tsv`, `cdamux/config/tiers.tsv`,
`cdamux/config/prices.tsv`, `cdamux/crates/cdamux-core/src/tiers.rs`, `doc/orchestration.md`,
`skills/core/cda-orchestrator/SKILL.md`, ADR-006, ADR-010, ADR-024, ADR-031, ADR-033,
[[system-audit-2026-12-18|system audit 2026-12-18]] § 2.3 and § 2.4.

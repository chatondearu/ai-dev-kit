# System audit 2026-12-18 — the owner's agentic dev system

Read-only audit of ai-dev-kit (rules, skills, hooks, guards), orchestration (`orch.sh`,
`cda-dev`, `cda-orchestrator`) and cdamux (incl. `crates/cda-hook`), with a ranked redesign
proposal. Evidence: the kit worktree, `$CDAMUX_HOME=/cda/cdamux`, `.orch/run/` of the kit,
fluffmind and neomind checkouts, Claude Code transcripts under `/cda/.claude/projects`, and
web research on the Dec 2026 state of the art. Numbers are from 2026-12-18 ~12:00 CET.

**Exclusions.** Every project dir, transcript, agent record, run, inbox line or event whose
name, cwd, repo or text matched `/orca|beamy-factory/i` was skipped: 187 of 484 transcript
dirs; 0 agents / inbox lines / runs matched; 2 event lines matched (left in per-type counts,
never quoted). `~/.claude/projects` (4 dirs, Oct 2026) was not analysed. No Orca or
beamy-factory data appears below.

**Method caveat (and a finding).** This audit ran as a guarded cdamux worker. The guard
refused `$(…)` in an `ls`, `python3` (not on the allowlist), `awk`, `sed` substitutions,
`git -C`, `cd … &&`, `for` loops, and greps whose *pattern* contained `push` or `nix`; the
collectors fell back to `jq`/`sort`/`uniq` and a Node script under `.orch/run/audit/`
(gitignored). About 30 denials were spent on reads for this audit alone; they are in the
numbers of § 2.1.

## 1. Executive summary

1. The safety layer is the dominant cost of the system, not its risk reduction: ADR-019 is
   116 KB (42 % of all ADR text), 1 516 lines, 20 amendments and 70 commits in 25 days;
   190 of 962 commits since October (20 %) are guard/hook/permission work; `fix(` outnumbers
   `feat(` 266 to 188.
2. The guard is a text classifier over bash, stacked on Claude Code's prefix matcher. It
   produced 1 186 denials in 269 worker sessions (5.8 per 100 Bash calls, 80 % of workers
   hit it, median 3 per session); **23 % of denied commands were pure reads**, and **79 % of
   all worker asks (128/163) exist because a command was refused**.
3. By ADR-019's own words it "is not a sandbox": any script the worker writes runs with full
   user rights and the SSH agent. The same codebase already ships an OS sandbox (Seatbelt
   profile, proxy, broker) for Codex/Grok, but by decision not for Claude, the only client
   actually used (293 of 333 real workers).
4. Every session pays ≈ 39 KB (~9.7k tokens) of rules before the first prompt (CLAUDE.md
   8.6 KB + AGENTS.md 8.2 KB + SessionStart hook 6–7 KB + skill listing); a chat feature
   request loads a further 55–70 KB of skills. The same rule (nix-develop) is written in
   13 files; the lane routing in 5; the worker reads "skip this block if you are a worker".
5. Tracking is write-only: 490 agent records (188 "error" are mostly reaps, not crashes),
   813 runs of which 783 are test fixtures written to the live store, 37 runs "running" since
   November, the board has 1 in-progress card for 25 days and 17 in-review cards stale since
   12-07, features catalog last generated 11-12. Nothing answers "what is happening now" in
   one read; the digest exists but no cost, PR or duration field exists anywhere.
6. The orchestration study of 2026-12-07 already concluded "no v2" and recommended three
   skills (`implement` / `advise` / `research`) and caps; the slices shipped, the skill
   model did not.
7. The state of the art (Claude Code, Codex, Copilot, Cursor, Devin) converged in 2026 on
   **OS sandbox + a short deny list + git/PR gates + a tracker as state machine**; bash
   allowlists exist only as a tier under a sandbox. Anthropic's guidance: CLAUDE.md under
   ~200 lines, "if you find yourself at forty enforced rules, most are preferences".
8. Recommendation, in order: (1) replace the text guard by sandbox + deny list + branch
   ruleset + the existing `cdamux worker push` helper; (2) cut injected rules to one short
   CLAUDE.md and topic skills loaded on demand; (3) make the agent record the single tracking
   row (status, PR, cost, last line) and `cdamux digest` the one read; (4) tier verification
   by diff class (docs / code / infra); (5) retire orch.sh's second orchestration path and the
   fixture pollution. Each slice is one PR; ADR amendments are listed in § 6.

## 2. Evidence

### 2.1 Friction incidents (guard denials, permission denials, asks)

Source: 292 transcript dirs / 494 transcripts after exclusion (269 workers, 1 orchestrator,
22 interactive), 2026-10-20 → 2026-12-18; scratch tables `friction.md`, `stats.md`.

| Measure | Value |
| --- | --- |
| Guard denials (`PreToolUse` push-guard hook error) | **1 186** (workers 1 112, orch.sh roles 69, orchestrator 5); Nov 198 → Dec 988 |
| Worker Bash calls | 19 143 (median 61 per session) → 5.8 denials / 100 calls (8.2 incl. don't-ask) |
| Denials on pure reads (`grep`, `git log/show/diff`, `cat`, `ls`, `sed -n`…) | **277 (23 %)** |
| Workers hitting the guard | 215 / 269 (80 %); 0: 54 · 1–2: 45 · 3–5: 89 · 6–10: 67 · >10: 14 |
| Don't-ask-mode denials (no allow rule, no dialog) | **488** (Bash 458, Write 13, Monitor 6, WebSearch 3, Read 2) |
| `cd X && …` typed by workers | 2 641 commands, 73 denied; the orchestrator itself asked "shell cwd resets … `cd && git` is denied" |
| `git -C` denied | 21 of 75 uses (28 %); `git -c` 19 of 30 (63 %) |
| `spawn --here` refusals | 0 in transcripts (12 uses); refused by design on the default branch (ADR-019 §4) |
| Asks sent to the parent | 163 (transcripts) / 112 (inbox); **128 / 163 (79 %) mention denied / guard / permission / allowlist** |
| Asks answered with `kind=answer` | 76 / 112 (68 %); 22 of 93 askers never got one; p50 48 s, p90 12 min |
| `cdamux msg send` lines themselves denied by the guard | 168 (the ask text contained `push`, `$`, parentheses…) |
| `refused` (exit 2) | 5; not logged anywhere structured |

Top denial reasons (count): "run repo tooling as one plain line, no pipe/redirect/$/quotes"
340 · "$ and backticks run only on a literal read line" 144 · "a push must be one plain line"
120 (fires on `grep "push guard"`, file names containing `push`) · "sed can run commands;
only `sed -n Np`" 94 · "git with $, backticks, globs, xargs or eval" 93 (fires on
`grep git-foo src/*.rs`) · "name a file of the worktree by relative path" 52 · "`gh pr edit`
only edits this branch's PR" 38 · "git global options (`-c`, `-C`)" 37 · nix form 37.
Top denied patterns: `cdamux msg` 168, `gh pr` 126, `grep -n` 100, `grep -rn` 56,
`git grep` 54, `sed -n` 42, `mise exec` 30, `cd &&` 29, `node -e` 29, `sed -i` 26,
`nix develop` 23, `git -C` 21, `python3` 15. `Grep` tool: 0 permission denials (the
"Grep denied" reports are Bash `grep` lines). `Write` denials: all 13 are paths outside the
worktree (`/tmp/commit-N.txt`, `$CDAMUX_HOME/reports/…`) that the prompts themselves ask
for (`git commit -F <file>`, `--body-file`), because the only edit rule is
`Edit(//<worktree>/**)` (`cdamux/config/worker-settings.json`).

Correlation: workers with denials sent `done` more often (59 % vs 41 %) and ran longer
(median 87 vs 59 turns). Denials cost turns and asks; they do not stop good workers, they
slow them and pull the owner in.

### 2.2 Token cost of injected rules, hooks and skills

Source: `layers.md`; byte counts from the worktree; transcript attachment sizes from
`friction.md` § 6.

| Layer | Bytes | ~tokens | When |
| --- | --- | --- | --- |
| `/cda/.claude/CLAUDE.md` (6 rule files) | 8 570 | 2.1k | every session, every subagent |
| `AGENTS.md` (kit) | 8 199 | 2.0k | every session in the kit; `cdamux/AGENTS.md` +4.3 KB on first tool call there |
| SessionStart hook (`cda-hook kiss activate`: ROUTING 580 B + KISS ruleset ≈4.9 KB + repo map ≤2 KB) | 6 100–7 500 | 1.5–1.9k | every session, resume, `/compact` (46 re-injections observed) |
| UserPromptSubmit addition | ≈600 | 150 | every prompt |
| Skill listing in the system prompt | ≈11 000 (kit) / 63 600 observed median on this host | 2.7k / 16k | every session |
| cdamux worker preamble | 3 890 | 1k | every worker (+ the lane block it is told to skip) |
| `cda-orchestrator` SKILL | 25 875 | 6.5k | every orchestrator session |
| Chat feature chain (`cda-dev` + intake + `cda-foam` + `cda-prd` + `cda-plan` + `cda-kanban` + `cda-review` + `cda-commit`) | 55 000 (70 000 with grill/worker/reviewer) | 13.8k–17.4k | per feature request |
| Every subagent (Agent/Explore) | ≈22 000 | 5.5k | before its brief |

Per plain kit session ≈ 39 KB / 9.7k tokens before the first prompt; per worker ≈ 27 KB;
per orchestrator ≈ 35 KB. Observed transcript attachments: `instructions` median 26.8 KB
(max 160 KB), `hook_additional_context` median 13 KB (p90 28 KB, max 70 KB), MCP tool
injections median 127 KB (n=665). Three legacy ccmux hook scripts in `/cda/.claude/hooks`
(Oct 20) still run on every SessionStart/End/Notification (`layers.md` § 1).

### 2.3 Worker outcomes (cdamux agents, inbox, runs, events)

Source: `/cda/cdamux/agents` (491 records), `inbox` (2 296 messages), `runs` (813),
`events.jsonl` (7 398 lines), `hooks.log`; `stats.md`.

| Measure | Value |
| --- | --- |
| Agent records | 491: worker 488, orchestrator 1; client claude 293, unknown 153 (orch.sh), stub-agent 22, cursor 21 |
| **Test fixtures in the live store** | **158 agents, 783 of 813 runs** (cargo tests of 11-13/14 wrote to `$CDAMUX_HOME`) |
| Real workers by project | neomind 117 · fluffmind 87 · ai-dev-kit 52 · nix-config 34 |
| Status | done 239 · error 188 · blocked 39 · working 17 · idle 4 · needs_input 1 |
| Done-rate | claude 46 % (135/292), cursor 81 % (17/21); fluffmind 59 %, neomind 48 %, kit 42 %; tier large 0/11 |
| What "error" is | transitions idle→error 141, blocked→error 12, working→error 2 (vs working→done 204): **error = reaped after idle**, not a crash; 35 set during the 12-18 10:00 reap of 285 agents |
| Stale records | all 17 working, 39 blocked, 4 idle are leftovers from 11-13..12-09 |
| Duration spawn→done/error (n=228) | p25 9.5 min · p50 26 min · p75 52 min · p90 3.5 h · max 22.8 d |
| Real inbox errors | 13 "fast-lane needs agent brief", 4 "tier ceiling large reached: verify failed"; 231 of 250 are fixture-day orch.sh lines |
| Asks by cause (112) | **guard denial 45, permission/dontAsk 32**, spec/decision 17, network 7, verify 3, rebase 2, stuck 2, tool missing 1, other 3 → 77 (69 %) exist because a command was refused |
| Messages by kind | report 677 · done 561 · answer 420 · relay 276 · error 250 · ask 112; 45 % are fixture traffic; p50 2 per worker |
| `done` texts | ≈50 "checks none" (repos without CI), 6 "PR none", 4 "checks red" |
| hooks.log | 4 242 entries, 12-09 → 12-18 only (rotated); carries a 12-hex `sig`, **never the deny decision** (`cda-hook/src/ledger.rs:137`), so denials by rule cannot be computed from cdamux state |
| Stuck / cleanup | `stuck-tails.json` = `{}`; worker-clean: 242 passes, 130 freed nothing, 278 "no PR / not merged" keeps dominated by 3 worktrees (up to 6.4 GiB each) |
| Kills | 533 kill events for 230 spawns; 243 of 289 killed agents killed 2–3 times; 290 kills on 12-18 |

### 2.4 Orchestration visibility

Source: `orch-B-artifacts.md`, `orch.md`, global orchestrator transcripts
(`-cda-cdamux-global`, 45.5 MB main file, 30 days).

| Owner's question | Where the answer lives today | Gap |
| --- | --- | --- |
| What is each worker doing now | tmux pane, `cdamux fleet`, `worker ls` (status + age) | status is idle/working from pane activity; no "last line of intent"; 17 "working" records are stale |
| Who is blocked and why | inbox `ask`/`error` lines, `blocked_alert` stamp | `ask` ↔ `answer` has no `reply_to`; 24 % of askers never got a `kind=answer` (some answered by pane typing); no "awaiting me" list |
| What did worker X conclude | `--ref` file in its worktree, `done` line ≤2 KB | `global/reports/` empty after 11-23; refs vanish with the worktree (worker-clean) |
| Open PRs and check state | `gh`, `done` text "checks none/green" | not on the agent record; run json has no PR/branch field |
| Cost / time of a run | nothing | no token, cost, duration-per-phase field anywhere; `claude -p --output-format json` gives `total_cost_usd` and `permission_denials` for free |
| What happened while away | wake lines (690 in 30 days, 2.0 per human turn), `cdamux digest` (≤1 KB) | digest counts kinds; no timeline; `.orch/run/*.log` is agents' prose concatenated, no timestamps or phase headers |
| Is the orchestrator stuck | `turn_kind`, presence hold | the orchestrator killed 285 dead workers in one batch after `reap` reported "0 of 0 live": the registry does not prune |
| Stale worktrees/sessions | worker-clean log | 30 orphan `agent_id` stubs in `.orch/run/`, 37 runs "running" since Nov |

Orchestrator transcript (3 368 user records, 2026-11-17 → 12-17): 66 % tool results, 20 %
wake lines, 10 % human. Of ≈1 800 tool calls, **51 % are cdamux bookkeeping** (299 `msg
send`, 176 `worker kill`, 153 `msg read`, 109 pane `send`, 75 `spawn`, 2 `digest`), 18 %
in-process `Agent` subagents and 15 `AskUserQuestion` (both forbidden by the skill); ≈60 %
of bytes are bookkeeping, ≈15 % owner-facing prose. **Cost of the global orchestrator alone:
$901 in 30 days** (opus $780, 1.86 G cache-read tokens), +$417 on a 6-day branch; no other
cost signal exists. Rotation: 10 auto-compactions, 0 `restart --fresh` despite 13 mentions
in the skill; today's fresh session rebuilt state with `worker ls --all` + `jq` over 804
files. Two orchestration engines coexist (orch.sh: 13 stages, 3–7 fresh `claude -p`
processes per issue, ≈40 state artefacts in 3 stores, 104 `ORCH_*` identifiers, previous
run logs deleted at setup so only 5 runs ever kept a log; cdamux interactive workers with
agent records) plus a third control channel (`.steer`, ADR-024). Real usage: 75 interactive
`worker spawn` vs 2 orch.sh runs under the global orchestrator; merge rule, review gate,
steering, stuck detection and worker identity are each implemented twice. Messaging:
`error` carries three meanings (failure / blocked / stuck), `report` is 29 % of traffic yet
never wakes, is not journaled and is forbidden to workers; three staleness timers (15 min
reminder, 900 s silent graph, stuck detector) with different outputs; the waker dies after
6 h and never restarts after reboot (`cdamux-cli/src/msg.rs:35`).

### 2.5 Overlaps, contradictions, dead parts

- **nix-develop rule in 13 files** (rule, AGENTS.md ×3, skill, ADR-013, `cdamux/AGENTS.md`,
  worker preamble, `worker.md`, `cda-review`, `cda-plan`, `doc/configuration.md`, 2 overlays),
  wording differs ("once per batch" / "one retry" / 6-step ladder). Foam protocol ×6; lane
  routing + "one file and about 20 lines" ×5; reply ending ×3; "never merge yourself" ×10.
- **orch.sh vs cdamux**: CLAUDE.md:68 and `kiss.rs` ROUTING route pickup "via `orch.sh`";
  AGENTS.md:98 says "`cdamux orch new` (not `orch.sh`)"; AGENTS.md:148 keeps orch.sh as
  the merger.
- **ADR-016 "proposed"** (file, index, ADR-002) while 82 references enforce it; PHILOSOPHY.md
  still says "never auto-merge", "GitHub Kanban". ADR-005 still describes
  `.orch/graph/current.json` removed by #252. ADR-002 (orch-auto systemd) vs ADR-015 (global
  orchestrator): two AFK dispatchers. ADR-011 "unified state" vs 13 state dirs + `.orch/run`
  + `.steer`. ADR-019 §2 "no bypass flag anywhere" vs 12-10 `--unguarded`.
- Worker preamble "one plain command, no pipe/`$`/`cd &&`" vs skills that print exactly
  those forms (`cda-foam:56`, `cda-dev:135`, `cda-orchestrator:65`, `nix-develop-shell:46`).
- Dead: ≈20 of 52 skills (≈95 KB) referenced nowhere (9 productivity skills, `cda-standards`,
  `cda-wizard`, `cda-retro`, `cda-writing`, `cda-kiss-audit`, `cda-floorplan`…);
  `gh-board.sh`, `import-kanban.sh`, `headless.sh`, `hitl-loop.template.sh`; `archive/`,
  `codex/`, `vscode/` placeholders; `agy_hook.rs` (no `~/.gemini`); ≈¼ of cda-hook's 5 009
  lines serve hosts not used; 24 dangling skill symlinks in `/cda/.claude/skills`, 3 kit
  skills never linked; 583 flag files in `/cda/.claude/kiss-modes`; legacy
  `worker-push-guard.mjs` and `*.guard.json` in `$CDAMUX_HOME/settings`.
- Foam load: 44 PRD, 98 active plans (45 with open boxes, 53 finished but not archived),
  26 ADR, 108 cards; 21 PRDs "approved" of which ~16 shipped and never flipped; 387 of 962
  commits (40 %) touch `foam/`; foam commits per month 20 → 122 → 245.

### 2.6 Maintenance surface

Bash harness ≈ 15.4k lines (orch.sh 1 176, lib 4 802, tests 8 768); Rust 56 847 lines
(cdamux-core 34 158, cdamux-cli 15 610, cda-hook 6 668), ≈647 tests; `push_guard.rs`
1 462 lines, ~60 refusal strings, 704 fixture cases, two-way coupled with `codex_guard.rs`,
plus `js.rs` re-implementing JavaScript `\b`/`split`/`path.resolve` to stay byte-equivalent
with the retired JS guard. Verify = 2 cargo builds + ≈20 bash suites + workspace `cargo test`
on every PR, docs-only included.

## 3. Root causes

1. **Protection by spelling, not by effect.** The guard and the prefix matcher judge command
   *text*. Every false positive became a new closed grammar (20 amendments), every new
   grammar a new false positive. ADR-019 states the real guard is branch protection and
   that the worker's own scripts run unchecked; the text layer therefore buys little
   security at a high friction price.
2. **Uniform treatment of unequal risk.** Reads, docs edits, Rust changes, nix bumps and
   pushes run under the same allowlist, the same verifier/reviewer pipeline (≥3 agent runs
   and 2–3 verifies per PR, 6 + 5 with one review round) and the same foam ceremony.
3. **Rules written as prose in many places, injected everywhere.** Six rule sources, three
   injection points, no single owner; subagents and workers receive text meant for the
   owner's interactive session.
4. **State is appended, never reconciled.** Agents, runs, inbox, events, board, PRD status,
   features catalog are each written once; nothing prunes (fixtures, stale "running",
   duplicate kills) and nothing joins (ask↔answer, card↔worker, run↔PR↔cost).
5. **Two orchestration engines and two memories** (orch.sh/`.orch` vs cdamux; GitHub issues
   vs foam board) kept alive by ADRs that were amended instead of retired.
6. **Safety work displaced product work**: 20 % of commits, 1.4 fixes per feature, one ADR
   every 2.2 days.

## 4. Per-layer verdict

| Layer | Verdict | Why / what |
| --- | --- | --- |
| Rules (`rules/*.md` → CLAUDE.md) | **simplify** | Keep 00 (language, commits) and a 10-line workflow; move ADHD shape + terse into one ≤40-line rule; drop 03 (graphify) to a skill; nix rule → one sentence + skill. Target CLAUDE.md ≤ 3 KB. |
| AGENTS.md (kit) | **simplify** | Project facts only (verify command, gotchas ≤10 lines); no repeat of CLAUDE.md, no skill table (the skill listing already exists). |
| SessionStart / UserPromptSubmit KISS hook | **simplify** | Keep the ≤600 B routing + level line; stop injecting the 4.9 KB ruleset every session and after every compact; the kiss skill loads on `/kiss` or by routing. Remove the 3 legacy ccmux hooks. |
| Skills (52) | **simplify / remove** | Keep ~12 topic skills (dev intake, foam, plan, review, commit, orchestrator, graph, kanban, diagnose, tdd, design, docs); archive the ≈20 unreferenced ones; cut `cda-orchestrator` to ≤8 KB with the rest in `references/`. |
| Guards (ADR-019 text guard, `push_guard.rs`, `codex_guard.rs`, `js.rs`, `rtk.rs`) | **replace** | OS sandbox for Claude (Claude Code `--sandbox` or the in-tree Seatbelt profile already used for Grok), Claude Code `deny` rules for the ~15 real risks (force push, default branch, `gh pr merge`, sudo, global installs, secret paths), GitHub ruleset on `main` and `worker/*`, `cdamux worker push|pr-create` helpers as the only network git. Delete the text grammar; keep one small push check on the helper. |
| dontAsk allowlist | **simplify** | `--permission-mode dontAsk` stays, allow list becomes ≈15 prefixes incl. `cd`, `cp`, `python3`, `awk`, `sed`, pipes; reads never need a rule under a sandbox. |
| orch.sh (+ lib, 15k lines) | **remove (phase out)** | One engine: cdamux spawns workers; verify/review/merge become small `cdamux` subcommands or worker steps. Keep `merge-lock.sh` semantics inside cdamux. |
| cdamux messaging (ask/done/error/report/relay) | **keep, simplify** | Keep ask/done/error; `report` and `relay` become agent-record fields / pane typing; add `reply_to`; log `refused` and deny decisions in hooks.log (ids only). |
| `cdamux digest` / fleet / live board | **keep, extend** | One row per worker: status, age, last intent line, PR + checks, cost, awaiting-owner flag; `digest` is the only read the orchestrator makes. Board side tab stays a projection (ADR-021). |
| Review gate (ADR-006 verifier + reviewer, verify slice/pr/gate) | **simplify (tier)** | docs/foam: none; code: verify + one review; infra/nix/security: verify + review + owner gate. Reviewer only when diff > ~50 lines or touches risk paths. |
| Foam (PRD / plan / ADR / board / features) | **simplify** | Card with `## Acceptance` is the contract (ADR-002 12-11 already allows it); PRD/plan only for multi-PR work; archive finished plans automatically; drop `features/` + `import-kanban.sh`; one ADR per decision, amendments capped (supersede at 3). |
| Fixtures in `$CDAMUX_HOME` | **remove** | Tests must use a temp `CDAMUX_HOME` (ADR-011 already says so); purge the 158 agents / 783 runs. |
| Non-Claude hosts (agy, grok, opencode, cursor hooks) | **remove from default build** | Opt-in feature flags; the owner runs Claude. |

## 5. Target architecture

**Risk-tiered protections (effect-based).**

| Tier | Example | Protection |
| --- | --- | --- |
| T0 read / docs / foam | audits, ADR text, board moves | sandbox (read-only outside worktree), no review, auto-merge on green verify of docs lint |
| T1 code in one repo | feature, fix, tests | sandbox (write = worktree + caches), deny list, verify, one reviewer if diff > 50 lines or touches `cdamux/crates`, `scripts/`, `.github` |
| T2 infra / secrets / release | nix bumps, hooks, guards, release, anything under `~/.config` | T1 + owner gate before merge; `--web` never; helpers only for push |

Mechanics: one worker settings template with ~15 allow prefixes and ~15 deny patterns;
`cdamux worker spawn --tier t0|t1|t2` renders sandbox profile + settings; GitHub rulesets
on `main` (no force, PR required) and `worker/*` (creator-only push); network git only via
`cdamux worker push|fetch|pr-create` (exists). Deny decisions logged as ids.

**Topic-routed skills.** The SessionStart line names the lane; the lane names the skill:
`implement` (intake-lite: 3 questions max, card with Acceptance, worktree, PR), `advise`
(no code, ≤1 call per run), `research` (`--web`, report file), `explore` (read-only map),
`review`, `release`. Each skill ≤ 6 KB body + `references/`. No skill repeats a rule.

**Pre-CI checks only when useful.** Verify is chosen by the diff classifier (paths + size),
not by the pipeline: docs → markdown lint only; Rust → `cargo test -p <touched crates>`;
whole-workspace build only at the gate before merge; heavy verify lock (ADR-026) stays.

**Tracking model.** One row per worker on the agent record: `status`, `tier`, `intent`
(last `cdamux msg status "…"` line, ≤120 chars, replaces `report`), `pr`, `checks`,
`cost_usd`/`turns` (from `claude -p --output-format json` or the status hook), `awaiting`
(owner|parent|none), `ask_id`/`reply_to`. `cdamux digest` renders it; `fleet` tab shows it;
the board card links it by `issue`/`card`. Runs, events and `.orch/run` disappear as
separate truths; events stay as the audit log with a 30-day rotation. Reap prunes.

## 6. Ranked roadmap (impact vs effort, one PR each)

| # | Slice | Impact | Effort | ADRs |
| --- | --- | --- | --- | --- |
| 1 | **Claude workers under the OS sandbox + deny list; text guard off by default** (`--guard=text` opt-in for one release) | removes ~80 % of denials and 70 % of asks | M (profile + settings exist for Grok; wire for Claude, 1 test suite) | supersede ADR-019 by a ≤3-page ADR-027 "effect-based worker boundary"; amend ADR-024 |
| 2 | **Purge fixtures and stale state; tests use temp `CDAMUX_HOME`**; reap prunes; log deny/refused ids | tracking becomes readable; stats become true | S | amend ADR-011 (GC) |
| 3 | **Rules diet**: CLAUDE.md ≤3 KB, AGENTS.md ≤2 KB, KISS ruleset no longer injected at SessionStart, remove ccmux hooks, drop lane block from worker prompts | −6k tokens per session, −5k per subagent | S | amend ADR-013 §5 (one sentence), note in `cda-kiss` |
| 4 | **Agent record as tracking row + `cdamux digest` v2** (intent, PR, checks, cost, awaiting, reply_to) | answers "what is happening" in one read | M | amend ADR-018/023 (report → status field), ADR-021 |
| 5 | **Tiered verify/review by diff class**; docs PRs skip verifier/reviewer | −50 % agent runs per PR | S | amend ADR-006 |
| 6 | **Skill triage**: archive ≈20 unreferenced skills, split `cda-orchestrator`, fix dangling links, one skill per topic lane | less listing noise, fewer contradictions | S | ADR-001 note |
| 7 | **Foam diet**: card = contract, auto-archive finished plans, flip PRD statuses from PRs, drop `features/` and `import-kanban.sh` | −25 % bookkeeping commits | S | amend ADR-016 (accept it), ADR-025 |
| 8 | **Retire orch.sh**: cdamux owns pickup/verify/review/merge; keep `merge-lock` semantics | one engine, −15k bash lines | L (phased: pickup first, graph last) | supersede ADR-002, ADR-005, ADR-020; amend ADR-015 |
| 9 | **Non-Claude hosts behind feature flags** (agy, grok, opencode, cursor hooks) | −25 % cda-hook surface | S | amend ADR-019 successor |
| 10 | Cost/duration capture per worker (`--output-format json`, status hook) and a daily one-screen digest; orchestrator rotates by `restart --fresh` at a token budget instead of compaction | visibility of spend; −$300/month estimated on the orchestrator alone | S | ADR-023 note, ADR-009 |

Slices 1–3 alone address the three stated pains (speed, noise, cost). 1 and 2 are
independent; 4 depends on 2; 8 depends on 1 and 4.

## 7. Open decisions for the owner

1. **Sandbox vector for Claude**: Claude Code's own `--sandbox` (simplest, maintained by
   Anthropic) or the in-tree Seatbelt profile + proxy + broker (already written for Grok,
   fully owned)? Recommendation: Claude Code's sandbox first; the in-tree one stays for
   clients without one.
2. **Residual accepted risk**: with the text guard gone, a worker could run `curl` with the
   user's gh token unless `gh` and credentials are outside the sandbox. Accept (branch
   ruleset is the backstop, as ADR-019 already says) or add the Codex-style helpers as the
   only `gh` path for Claude too?
3. **One engine**: retire orch.sh entirely (slice 8) or keep it for AFK batch pickup only?
4. **Foam ceremony floor**: card-only for ≤1 PR work, PRD only for multi-PR? And accept
   ADR-016 formally.
5. **Review threshold**: 50 changed lines / risk paths, or always one cheap `/code-review`
   pass and the independent reviewer only for T2?
6. **Non-Claude hosts**: keep Grok/Codex/Cursor support compiled in, or opt-in flags?
7. **Rule languages**: keep the ADHD reply shape and KISS as always-on, or make them `/kiss`
   and `/adhd` on demand (they are the largest always-injected prose)?

## Sources

Scratch tables (not committed): `stats.md`, `friction.md`, `layers.md`, `guards.md`,
`orch*.md`, `foam.md`, `sota.md` under the session scratchpad. Key files:
`foam/decisions/ADR-019-worker-permission-boundary.md`, `cdamux/crates/cda-hook/src/push_guard.rs`,
`cdamux/config/worker-settings.json`, `cdamux/crates/cda-hook/src/kiss.rs`,
`cdamux/crates/cda-hook/src/ledger.rs:137`, `foam/research/orchestration-v2.md`,
`foam/board/orch-v2-decision.md`, `skills/core/cda-dev/scripts/orch.sh`. State of the art
(Dec 2026): Claude Code permissions/sandbox/hooks docs and `claude agents --json`; Codex
sandbox/approval docs; Copilot coding agent, Cursor cloud agents, Devin docs; OpenAI
Symphony; Anthropic guidance on CLAUDE.md size and rules vs preferences (URLs in `sota.md`).

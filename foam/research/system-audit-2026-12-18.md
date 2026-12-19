# System audit 2026-12-18 — the owner's agentic dev system (pass 2)

Read-only audit of ai-dev-kit (rules, skills, hooks, guards), orchestration (`orch.sh`,
`cda-dev`, `cda-orchestrator`) and cdamux (incl. `crates/cda-hook`), with a redesign
proposal. Pass 2 (same day) revises pass 1 (PR #671) with the owner's three decisions:
**any agent CLI is first-class**, **one task graph + one append-only event log as the single
source of truth**, **orch.sh is ported into a Rust `cdamux run` engine, not dropped**.
Evidence: the kit worktree, `$CDAMUX_HOME=/cda/cdamux`, `.orch/run/` of the kit, fluffmind
and neomind checkouts, Claude Code transcripts under `/cda/.claude/projects`, four code
inventories of pass 2 (orch.sh, cdamux state, skill references, web state of the art).
Numbers are from 2026-12-18 ~12:00 CET.

**Exclusions.** Every project dir, transcript, agent record, run, inbox line or event whose
name, cwd, repo or text matched `/orca|beamy-factory/i` was skipped: 187 of 484 transcript
dirs; 0 agents / inbox lines / runs matched; 2 event lines matched (left in per-type counts,
never quoted). `~/.claude/projects` (4 dirs, Oct 2026) was not analysed. No Orca or
beamy-factory data appears below.

**Method caveat (and a finding).** This audit ran as a guarded cdamux worker. The guard
refused `$(…)` in an `ls`, `python3` (not on the allowlist), `awk`, `sed` substitutions and
`sed -n` chains with `;`, `git -C`, `cd … &&`, `for` loops, and greps whose *pattern* contained
`push` or `nix`; the collectors fell back to `jq`/`sort`/`uniq`, a Node script under
`.orch/run/audit/` (gitignored) and read-only subagents. About 30 denials were spent on reads
for this audit alone; they are in the numbers of § 2.1.

## 1. Executive summary

1. The safety layer is the dominant cost of the system: ADR-019 is 116 KB (42 % of ADR text), 20 amendments, 70 commits in 25 days; 20 % of all commits since October are guard/hook/permission work.
2. The text guard produced 1 186 denials in 269 worker sessions; **23 % of denied commands were pure reads** and **79 % of worker asks exist because a command was refused**. By ADR-019's own words it "is not a sandbox".
3. Every session pays ≈ 39 KB (~9.7k tokens) of rules before the first prompt; the nix-develop rule is written in 13 files, the lane routing in 5.
4. State is written in 13 places and reconciled nowhere: 783 of 813 runs and 158 agents are test fixtures, 37 runs "running" since November, no PR, cost or duration field exists; the global orchestrator alone cost $901 in 30 days, 51 % of its tool calls are bookkeeping.
5. Two orchestration engines coexist (orch.sh: 11 stages, ≈15k bash lines, ≈40 state artefacts; cdamux interactive workers) plus a third control channel (`.steer`); merge rule, review gate, steering, stuck detection and worker identity are each implemented twice.
6. cdamux already has an append-only journal (`events.jsonl`, flock, cursors, 2 MiB rotation) but it is a **notification feed**: worker inboxes, `report`, turns, links and cost are not in it and no projection reads it (§ 5.1).
7. Owner decision 1: orchestration must work with any agent CLI. Today only Claude runs guarded in orch.sh, Codex and Grok have a sandbox, Cursor/opencode/Antigravity need `--unguarded`; the state of the art (Claude, Codex, Factory, Gemini, Goose, opencode, Copilot) converged on **OS sandbox + approval policy + JSON event streams + ACP/JSON-RPC session protocols**, so a client-agnostic boundary and one adapter per client is the standard shape, not an exception (§ 5.3, § 6).
8. Owner decision 2: the target is **one task graph + one event log** under `$CDAMUX_HOME` as the single source of truth; agents, runs, inbox, cards, graph become projections and every UI (digest, Fleet, a global board across cdamux and neomind) a reader. OpenHands (V0 EventStream, V1 `EventLog` + state snapshot), Codex rollouts and Claude transcripts are the precedents; an explicit DAG on top is a differentiator no surveyed system ships (§ 6).
9. Owner decision 3: `orch.sh` goes **full cdamux**. Its graph model (fan-out, integrator, verifier), run lock + job queue, tiers, merge gate (merge-lock semantics) and steer files are ported into `cdamux run` behind the event log; path: log → orch.sh writes to it → parity → shim → removal (§ 7).
10. Roadmap: **event log first** (slice 1); sandbox for every client, state purge and rules diet run in parallel (slices 2–4); then task graph + projections, adapter trait, `cdamux run`, `cdamux merge`, parity, shim, removal (§ 9). Each slice is one PR; ADRs to supersede or amend are listed per slice.
11. Three ADRs change nature: ADR-011 §2 ("event log only: rejected") is superseded, ADR-019 (text guard) is superseded by an effect-based boundary, ADR-005/020/024 (graph file, liveness, steer file) fold into the `cdamux run` ADR; ADR-016 is finally accepted.
12. Open decisions left for the owner are in § 10 (eight); "one engine", "Claude-only sandbox" and "non-Claude hosts opt-in" are no longer open.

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
| Asks sent to the parent | 163 (transcripts) / 112 (inbox); **128 / 163 (79 %) mention denied / guard / permission / allowlist** |
| Asks answered with `kind=answer` | 76 / 112 (68 %); 22 of 93 askers never got one; p50 48 s, p90 12 min |
| `cdamux msg send` lines themselves denied by the guard | 168 (the ask text contained `push`, `$`, parentheses…) |
| `refused` (exit 2) | 5; logged only in `hooks.log` as ids |

Top denial reasons (count): "run repo tooling as one plain line, no pipe/redirect/$/quotes"
340 · "$ and backticks run only on a literal read line" 144 · "a push must be one plain line"
120 (fires on `grep "push guard"`, file names containing `push`) · "sed can run commands;
only `sed -n Np`" 94 · "git with $, backticks, globs, xargs or eval" 93 (fires on
`grep git-foo src/*.rs`) · "name a file of the worktree by relative path" 52 · "`gh pr edit`
only edits this branch's PR" 38 · "git global options (`-c`, `-C`)" 37 · nix form 37.
`Write` denials: all 13 are paths outside the worktree (`/tmp/commit-N.txt`,
`$CDAMUX_HOME/reports/…`) that the prompts themselves ask for, because the only edit rule is
`Edit(//<worktree>/**)` (`cdamux/config/worker-settings.json`).

Correlation: workers with denials sent `done` more often (59 % vs 41 %) and ran longer
(median 87 vs 59 turns). Denials cost turns and asks; they slow good workers and pull the
owner in.

### 2.2 Token cost of injected rules, hooks and skills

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
per orchestrator ≈ 35 KB. Three legacy ccmux hook scripts in `/cda/.claude/hooks` (Oct 20)
still run on every SessionStart/End/Notification.

### 2.3 Worker outcomes (cdamux agents, inbox, runs, events)

Source: `/cda/cdamux/agents` (491 records), `inbox` (2 296 messages), `runs` (813),
`events.jsonl` (1 583 live lines + `events.1.jsonl`), `hooks.log`; `stats.md`.

| Measure | Value |
| --- | --- |
| Agent records | 491: worker 488, orchestrator 1; client claude 293, unknown 153 (orch.sh), stub-agent 22, cursor 21 |
| **Test fixtures in the live store** | **158 agents, 783 of 813 runs** (cargo tests of 11-13/14 wrote to `$CDAMUX_HOME`); 8 private copies of `with_temp_home` exist, 5 tmux test files set no `CDAMUX_HOME` at all |
| Real workers by project | neomind 117 · fluffmind 87 · ai-dev-kit 52 · nix-config 34 |
| Status | done 239 · error 188 · blocked 39 · working 17 · idle 4 · needs_input 1 |
| Done-rate | claude 46 % (135/292), cursor 81 % (17/21); fluffmind 59 %, neomind 48 %, kit 42 %; tier large 0/11 |
| What "error" is | transitions idle→error 141, blocked→error 12, working→error 2 (vs working→done 204): **error = reaped after idle**, not a crash |
| Duration spawn→done/error (n=228) | p25 9.5 min · p50 26 min · p75 52 min · p90 3.5 h · max 22.8 d |
| Asks by cause (112) | **guard denial 45, permission/dontAsk 32**, spec/decision 17, network 7, verify 3, rebase 2, stuck 2, tool missing 1, other 3 → 69 % exist because a command was refused |
| Messages by kind | report 677 · done 561 · answer 420 · relay 276 · error 250 · ask 112; 45 % are fixture traffic |
| Live journal by type | status 866 · lifecycle 440 · reply 188 · msg 62 · board.card 27 — no `report`, no worker `done`, no tool, no cost |
| hooks.log | 4 242 entries, 12-09 → 12-18 only (rotated); `tool` lines carry a 12-hex `sig`, **never the deny decision** (`cda-hook/src/ledger.rs`) |
| Kills | 533 kill events for 230 spawns; 243 of 289 killed agents killed 2–3 times; 290 kills on 12-18 |

### 2.4 Orchestration visibility

| Owner's question | Where the answer lives today | Gap |
| --- | --- | --- |
| What is each worker doing now | tmux pane, `cdamux fleet`, `worker ls` | status from pane activity; no "last line of intent"; 17 stale "working" |
| Who is blocked and why | inbox `ask`/`error`, `blocked_alert` stamp | `ask` ↔ `answer` has no `reply_to`; 24 % of askers never got a `kind=answer` |
| What did worker X conclude | `--ref` file in its worktree, `done` line ≤2 KB | refs vanish with the worktree |
| Open PRs and check state | `gh`, `done` text | on the agent record only via `cdamux link`; run json has no PR field |
| Cost / time of a run | nothing | no token, cost or duration-per-phase field; every surveyed CLI emits usage in its result event (§ 6) |
| What happened while away | wake lines (690 in 30 days), `cdamux digest` (≤1 KB) | digest counts kinds; no timeline; `.orch/run/*.log` is prose without timestamps |
| Is the orchestrator stuck | `turn_kind`, presence hold | 285 dead workers killed in one batch after `reap` reported "0 of 0 live" |

Orchestrator transcript (3 368 user records, 11-17 → 12-17): 66 % tool results, 20 % wake
lines, 10 % human; **51 % of ≈1 800 tool calls are cdamux bookkeeping**; **$901 in 30
days** (opus $780). Real usage under the global orchestrator: 75 interactive `worker spawn`
vs 2 orch.sh runs. Messaging: `error` carries three meanings, `report` is 29 % of traffic
yet never journaled; three staleness timers with different outputs; the waker dies after
6 h (`cdamux-cli/src/msg.rs:35`).

### 2.5 Overlaps, contradictions, dead parts

- **nix-develop rule in 13 files**; foam protocol ×6; lane routing ×5; "never merge
  yourself" ×10.
- **orch.sh vs cdamux**: CLAUDE.md:68 and `kiss.rs` ROUTING route pickup "via `orch.sh`";
  AGENTS.md:98 says "`cdamux orch new` (not `orch.sh`)"; AGENTS.md:148 keeps orch.sh as
  the merger; `cdamux/docs/architecture.md:668` says "execution stays in orch.sh".
- **ADR-016 "proposed"** while 82 references enforce it. ADR-005 still describes
  `.orch/graph/current.json` removed by #252. ADR-002 (orch-auto) vs ADR-015 (global
  orchestrator): two AFK dispatchers. ADR-011 "unified state" vs 13 state dirs + `.orch/run`
  + `.steer`. ADR-019 §2 "no bypass flag anywhere" vs `--unguarded`.
- **Doc drift found by the inventories**: `doc/orchestration.md:101` says a silent graph
  sends `kind=report`, the code sends `kind=error`; `cda-dev/SKILL.md:108` says
  `ORCH_GRAPH_VERIFY=1` enables the verifier, the default is already 1; orch.sh has no
  `--tier` flag (env only) and no "tier ceiling" message exists.
- Dead: ≈20 of 52 skills referenced nowhere; `gh-board.sh`, `import-kanban.sh`,
  `headless.sh`, `hitl-loop.template.sh`; 24 dangling skill symlinks; 583 flag files in
  `/cda/.claude/kiss-modes`; legacy `worker-push-guard.mjs` in `$CDAMUX_HOME/settings`.
- Foam load: 44 PRD, 98 active plans (53 finished but not archived), 26 ADR, 108 cards;
  40 % of commits touch `foam/`.

### 2.6 Maintenance surface

Bash harness ≈ 15.4k lines (orch.sh 1 176, lib 4 802, tests 8 768); Rust 56 847 lines
(cdamux-core 34 158, cdamux-cli 15 610, cda-hook 6 668), ≈647 tests; `push_guard.rs`
1 462 lines, ~60 refusal strings, 704 fixture cases, coupled with `codex_guard.rs` and a
`js.rs` re-implementing JavaScript semantics. Client dispatch is a `match` on a string
repeated in six places (`spawn.rs`, `worker.rs` ×3, `restore.rs`, `GUARDED_CLIENTS`); there
is no client enum, no adapter type, no cost capture, no output-stream parsing.

## 3. Root causes

1. **Protection by spelling, not by effect.** The guard judges command text; every false
   positive became a new closed grammar. The real guard (branch ruleset, helpers) already
   exists and is client-independent.
2. **Uniform treatment of unequal risk.** Reads, docs edits, Rust changes and nix bumps run
   under the same allowlist and the same verifier/reviewer pipeline.
3. **Rules as prose in many places, injected everywhere.**
4. **State is appended, never reconciled, and the journal is a side channel.** Thirteen
   stores, each written once; the only append-only log is filtered on purpose
   (`msg.rs:884-890`) and read by nobody but `cdamux events`.
5. **Two engines and two memories** kept alive by ADRs amended instead of retired; the Rust
   side was told "execution stays in bash" (ADR-005 §4), so 25 orch.sh features never got
   a Rust twin (§ 7).
6. **Client support grew by exception**: Claude got the text guard, Codex its own sandbox,
   Grok the cdamux sandbox, the rest `--unguarded`. Nothing forced one boundary for all.

## 4. Per-layer verdict

| Layer | Verdict | Why / what |
| --- | --- | --- |
| Rules (`rules/*.md` → CLAUDE.md) | **simplify** | Keep language, commits and a 10-line workflow; ADHD shape + terse in one ≤40-line rule; graphify to a skill; nix rule → one sentence + skill. CLAUDE.md ≤ 3 KB. |
| AGENTS.md (kit) | **simplify** | Project facts only (verify command, gotchas ≤10 lines); no repeat of CLAUDE.md. |
| SessionStart / UserPromptSubmit KISS hook | **simplify** | Keep the ≤600 B routing + level line; stop injecting the ruleset every session; remove the 3 legacy ccmux hooks. |
| Skills (52) | **simplify / remove** | Keep ~12 topic skills; archive the ≈20 unreferenced ones; `cda-orchestrator` ≤8 KB + `references/`. |
| Guards (ADR-019 text guard, `push_guard.rs`, `codex_guard.rs`, `js.rs`) | **replace** | One **client-agnostic effect boundary**: cdamux-owned OS sandbox (Seatbelt / bubblewrap + proxy + broker, already built for Grok) applied to every client, native sandbox when the client has one, network git only through `cdamux worker push/fetch/pr-create`, GitHub rulesets on `main` and `worker/*`, ~15 deny patterns for the clients that take deny rules. Delete the text grammar. |
| dontAsk allowlist | **simplify** | ≈15 prefixes incl. `cd`, `cp`, `python3`, `awk`, `sed`, pipes; reads never need a rule under a sandbox. |
| orch.sh (+ lib) | **port, then remove** | Feature-by-feature parity in `cdamux run` / `cdamux merge` (§ 7); orch.sh first writes to the log, then becomes a flag-mapping shim, then is deleted with its 8.8k lines of tests. |
| cdamux state (agents / runs / inbox / events / hooks.log / stamps) | **replace by log + projections** | One append path, one journal `v: 2` (§ 5.1); `agents/`, `runs/`, `inbox/`, `board-index.json` become rebuildable projection caches. |
| cdamux messaging (ask/done/error/report/relay) | **keep kinds, journal all** | Every `msg` and `msg.ack` is an event (incl. `report`, worker `done`, worker inboxes); `reply_to` on `answer`; wake policy unchanged, computed from the projection. |
| `cdamux digest` / Fleet / web / board | **readers only** | One row per worker (status, age, intent, PR + checks, cost, awaiting, task); all computed from projections; the global board across cdamux and neomind reads the same feed. |
| Client support (claude, codex, grok, cursor, opencode, antigravity + gemini, factory, amp, goose, copilot) | **keep all, one adapter each** | `AgentAdapter` trait (§ 5.3); ACP adapter as the generic fallback; `--unguarded` disappears because the boundary no longer depends on the client. |
| Review gate (ADR-006) | **simplify (tier)** | docs/foam: none; code: verify + one review; infra/nix/security: + owner gate. Ported as task kinds, not a stage list. |
| Foam (PRD / plan / ADR / board / features) | **simplify** | Card with `## Acceptance` is the contract; PRD/plan for multi-PR work; archive finished plans; drop `features/`. The board stays a git-synced projection of card status (ADR-016/021). |
| Fixtures in `$CDAMUX_HOME` | **remove** | One shared temp-home test helper; purge 158 agents / 783 runs. |

## 5. Target architecture

### 5.1 One event log, one task graph, projections everywhere

**Today.** `$CDAMUX_HOME/events.jsonl` exists: `flock` on `events.jsonl.lock` around
"read last cursor + append", `v: 1`, sequence cursors that survive rotation, two segments of
2 MiB, torn lines skipped, writers fail-open, `cdamux events --follow` with exit 3 on an
expired cursor (`cdamux/docs/events.md`). What is missing is coverage (no worker inbox, no
`report`, no turn/tool/usage, no task) and consumers (every projection reads `agents/`,
`inbox/` and tmux). ADR-011 §2 rejected "event log only" for "costly reads, retention to
design"; the snapshot below answers both.

**Principle.** A fact enters the system once, as one line appended to the log through one
code path (`cdamux log append`). Everything else is derived: a projection is a pure
function `fold(snapshot, events[cursor..])`. Files under `agents/`, `runs/`, `inbox/`,
`proj/` are caches; deleting them loses nothing. UIs, neomind, a global board, `digest`,
Fleet and the orchestrator itself are readers.

#### Event schema v1 (journal `v: 2`)

Envelope, one JSON object per line, ≤ 16 KiB:

| Field | Type | Meaning |
| --- | --- | --- |
| `v` | 2 | Journal version. Additive fields never bump; a removed or retyped field bumps. |
| `seq` | u64 | Assigned under the append lock; strictly increasing across segments; the cursor. |
| `id` | ULID | Writer-assigned; globally unique; sortable. |
| `ts` | unix ms | Writer clock. |
| `type` | string | Dotted, see table. Unknown types are ignored by readers. |
| `actor` | `{agent?, client?, role?, pid?}` | Who appended (an agent id, `orch.sh`, `cdamux`, `hook`, `human`). |
| `task?` / `run?` / `repo?` | string | Scope keys; every event that concerns a task carries `task`. |
| `cause?` | ULID | The event this one answers (ask → answer, verify.start → verify.end, tool.call → tool.result). |
| `idem?` | string | Idempotency key (see below). |
| `data` | object | Type-specific payload. |

Event types (payload fields in `data`):

| Type | Payload | Replaces today |
| --- | --- | --- |
| `task.create` | `id, kind (issue\|card\|pr-fix\|subtask\|review\|verify\|integrate\|research\|ops), title, repo, parent?, deps[], paths[], tier?, lane (fast\|full), spec_ref?, github_issue?, card?` | foam card claim, `--graph-plan` tasks, `runs/*.json` nodes |
| `task.edge` | `from, to, kind (depends\|aggregates\|step)` | run json `edges`, `Blocked by:` frontier |
| `task.update` | `status (pending\|ready\|claimed\|running\|blocked\|review\|done\|failed\|cancelled), reason?, fields{}` | node `phase/status/message`, card `status:` |
| `task.claim` / `task.release` | `agent, lease_s` | `foam-board.sh claim`, `.orch/run/<wid>.agent_id` |
| `task.steer` | `text (≤ 2 KB), consumed_by?` | `.orch/run/<wid>.steer` (ADR-024 §6) |
| `agent.spawn` | `agent, client, role, parent?, host?, cwd, branch?, tier, model?, sandbox (native\|cdamux\|none), launch_flags[]` | `lifecycle: spawn` + record fields |
| `agent.status` | `status, prev, source (hook\|cli\|pane\|reap)` | `status` item, `agents/*.json.status` |
| `agent.turn` | `turn_id, phase (start\|end), kind (wake\|say\|human\|auto), tool_only?, reply_ref?` | `turn`, `turn_kind`, `reply` item |
| `agent.exit` | `rc, class (ok\|infra\|quality\|steered\|silent\|killed)` | loop rc 1–7, `agent-ok`, `lifecycle: finalize/kill` |
| `agent.archive` | `reason` | `lifecycle: archive` |
| `msg` | `id, from, to, kind (ask\|answer\|done\|error\|report\|relay), text, ref?, reply_to?` | every inbox line, **including `report` and worker inboxes** |
| `msg.ack` | `id, by` | `inbox/<id>.cursor` |
| `msg.refused` | `kind, from, why` | `hooks.log refused` |
| `tool.call` | `sig, tool, decision (allow\|deny\|ask), rule?` | `hooks.log tool` (adds the decision; still ids only) |
| `usage` | `turn_id?, input, cached, output, unit (usd\|tokens\|credits\|acu), amount?, source (result\|hook\|estimate)` | nothing today |
| `verify.start` / `verify.end` | `level (slice\|pr\|gate), heavy, cmd_ref, rc?, class? (ok\|product\|hostlab\|infra), log_ref?` | `verify.log`, `verify-wait` phase, ADR-020/024 classes |
| `review.verdict` | `round, verdict (approved\|changes_requested\|skipped), sha (PR head judged), ref` | `orch-review.*/verdict` |
| `pr` | `action (open\|update\|checks\|mergeable\|merge\|close), number, head?, checks? (green\|red\|none\|timeout), mergeable?, allowlist?` | `done` text, `cdamux link`, `worker-result.json` |
| `lock` | `name (run\|merge\|heavy\|queue), action (acquire\|release\|wait\|refuse), path, holder` | `.orch/orch.lock`, `merge.lock`, `$CDAMUX_HOME/heavy/` |
| `queue` | `action (enqueue\|claim\|drop\|drain), job{id, mode, issues[], pr?, requester}` | `.orch/queue/` |
| `run.start` / `run.end` | `run, mode, parent?, issues[], status?` | `runs/*.json` status, heartbeat |
| `human` / `delivered` | unchanged | unchanged |
| `board.card` | unchanged (observed foam change) | unchanged |

**File layout.**

```
$CDAMUX_HOME/
├── log/
│   ├── events.jsonl              live segment, O_APPEND, one write(2) per line
│   ├── events.000000123.jsonl    sealed segments, named by first seq
│   ├── events.lock               flock held by the appender only
│   └── idem.jsonl                idempotency keys of the retention window (rebuildable)
├── proj/
│   ├── snapshot.json             {cursor, agents{}, tasks{}, edges[], inbox{}, locks{}, usage{}}
│   ├── agents/<id>.json          cache, same shape as today (compat for hooks and tests)
│   ├── runs/<id>.json            cache, same shape as today (compat for Fleet graph)
│   └── inbox/<id>.jsonl          cache, same shape as today (compat for the waker)
└── (agents/ runs/ inbox/ events.jsonl): symlinks into proj/ and log/ for two releases
```

**Rotation.** A segment seals at 8 MiB or at the first append of a new UTC day. Retention
is by time (default 30 days) **and** by coverage: a segment is never deleted while the
snapshot's cursor is older than its last `seq` or while it holds the `task.create` of a
task that is not terminal. `cdamux events --since` keeps its contract (expired cursor →
exit 3). Feed `v: 1` readers (neomind) get a compatibility view (`cdamux events --v1`)
that maps `agent.status` → `status`, `msg` of orchestrators → `msg`, etc., for two releases.

**Concurrency and locking.** One appender function; the CLI `cdamux log append --type T
--data @file|'json'` is the only entry for hooks and shell writers (fail-open, 500 ms
budget, exit 0 on failure, stderr note). Under `flock(events.lock)`: read the last `seq`
(cached in the lock file), assign `seq`, check `idem`, `write(2)` once, release. Readers
never lock: they `fstat` + read the tail (today's `EventTail`). A torn line (crash
mid-write) is skipped; the next writer starts on its own line. No daemon is required; the
optional `cdamuxd` only serves the same files over the tailnet.

**Idempotency.** A writer that may retry sets `idem`: `msg:<msg-id>`,
`status:<agent>:<turn_id>:<status>`, `pr.merge:<repo>#<n>:<sha>`, `task.update:<task>:<nonce>`
from orch.sh. The appender keeps the keys of the retention window in `idem.jsonl` (one key
per line, rebuilt from the segments when missing) and returns the existing `seq` for a
duplicate instead of appending. Projections are idempotent by construction (fold).

**Projections.** `cdamux proj <name> [--since]` loads `proj/snapshot.json`, folds the tail,
and (if more than N events were folded) writes a new snapshot under the same lock.
Writers call the fold opportunistically after an append (`--snapshot`), so a reader's tail
is short. Projections and their consumers:

| Projection | Folds | Consumers |
| --- | --- | --- |
| `agents` | spawn, status, turn, exit, archive, usage, pr, task.claim | `worker ls`, Fleet tree, reap, stuck detector, `agents/*.json` cache |
| `tasks` (the graph) | task.*, pr, verify, review, run | Fleet graph tab, `cdamux run` scheduler, global board, `runs/*.json` cache |
| `inbox` | msg, msg.ack | waker, `msg read`, Stop-hook hand-over, `inbox/*.jsonl` cache |
| `digest` | agents + tasks + inbox | the orchestrator's one read |
| `board` | tasks + board.card | Fleet board tab, `GET /v1/board`, neomind, a global board across cdamux and neomind |
| `cost` | usage by agent / task / day | digest, a daily one-screen report |
| `locks` | lock, queue | `cdamux run` scheduler, `orch-lock-retry` parity |

**What stays outside the log.** Git (branches, PRs, foam cards) is the cross-machine truth
for *content*; the log records what the system observed about it (`pr`, `board.card`).
Transcripts stay in each client's own store; the log holds `reply_ref` and `log_ref`
pointers, never bodies above 2 KB.

### 5.2 Risk-tiered, client-agnostic boundary (effect-based)

| Tier | Example | Protection (same for every client) |
| --- | --- | --- |
| T0 read / docs / foam | audits, ADR text, board moves | sandbox read-only outside the worktree, no network except the broker; no review; auto-merge on green docs lint |
| T1 code in one repo | feature, fix, tests | sandbox write = worktree + build caches, network allowlist via proxy; verify; one reviewer if diff > 50 lines or touches `cdamux/crates`, `scripts/`, `.github` |
| T2 infra / secrets / release | nix bumps, hooks, release, `~/.config` | T1 + owner gate before merge; helpers only for push |

Mechanics: `cdamux worker spawn --tier … --boundary t0|t1|t2` renders **one** sandbox plan
(cdamux Seatbelt profile on macOS, bubblewrap on Linux, proxy + broker as built for Grok in
`worker_sandbox.rs`) and hands the client its native flags when it has an equivalent
(`codex --sandbox workspace-write`, Claude `sandbox.enabled` settings, Factory
`sandbox.mode`, Gemini `--sandbox`); native + cdamux sandbox stack, they do not replace each
other. Network git only via `cdamux worker push|fetch|pr-create` through the broker (exists
for Codex and Grok; becomes the rule for all). GitHub rulesets on `main` (PR required, no
force) and `worker/*` (creator-only push) are the backstop. The text guard, `codex_guard.rs`,
`agy_hook.rs` guard logic and `--unguarded` are deleted; deny decisions become `tool.call`
events.

### 5.3 Agent adapter interface

One Rust trait, one implementation per client, selected by `client` (today's string, kept
as the product names of ADR-011 §1 plus `gemini`, `factory`, `amp`, `goose`, `copilot`,
`acp`):

```rust
trait AgentAdapter {
    fn name(&self) -> Client;
    fn detect(&self) -> Option<Version>;                     // binary on PATH, version
    fn capabilities(&self) -> Caps;                          // wake, resume, fork, structured_output,
                                                             // budget_flag, hooks, native_sandbox, usage_unit
    fn spawn(&self, spec: &SpawnSpec) -> Command;            // interactive (tmux) and print mode
    fn resume(&self, id: &str) -> Command;
    fn tier_flags(&self, tier: Tier) -> Vec<String>;         // tiers.tsv row (ADR-024 §3, unchanged)
    fn hooks(&self, home: &Path, agent: &AgentId) -> HookPlan; // files to render, env, events it can emit
    fn sandbox(&self, plan: &BoundaryPlan) -> SandboxArgs;   // native flags to stack on the cdamux sandbox
    fn parse(&self, stream: impl BufRead) -> impl Iterator<Item = Event>; // print-mode output → log events
    fn usage(&self, result: &Value) -> Option<Usage>;        // tokens + usd | credits | acu
    fn git_policy(&self) -> GitPolicy;                       // helpers-only (default) | direct under ruleset
}
```

Per-client notes (documented facts from the vendors' docs, Dec 2026; see § Sources):

| Client | Spawn / resume | Hooks → events | Sandbox | Output parse | Usage / cost | Notes |
| --- | --- | --- | --- | --- | --- | --- |
| claude | `claude -p --output-format stream-json`; `--resume`, `--fork-session`, `--session-id` | 35 hook events incl. `PreToolUse`, `PermissionRequest`, `SubagentStart/Stop`, `TaskCreated/Completed`, `PreCompact` | native `sandbox.enabled` (Seatbelt / bubblewrap), "not a security boundary" → stack cdamux sandbox | `system/init`, `assistant`, `user`, `result{subtype, num_turns, duration_ms, total_cost_usd, usage, modelUsage, permission_denials[]}` | **usd** in `result`; `--max-budget-usd` | `claude agents --json` state format unstable; agent teams keep tasks/inboxes as files under `~/.claude/{tasks,teams}` |
| codex | `codex exec --json`, app-server JSON-RPC (`thread/*`, `turn/*`, `item/*`); `exec resume`, `fork` | app-server notifications (`item/*/requestApproval`) | native Seatbelt / bwrap + seccomp, `--sandbox read-only\|workspace-write`, `-a never` | `thread.started`, `item.*`, `turn.completed{usage}`, `turn.failed` | **tokens only** (`token_count`); usd derived from a price table | `codex mcp-server` removed 2026-09; app-server is the surface |
| grok (Cursor CLI) | `grok … --permission-mode dontAsk`; `grok agent stdio` (ACP) | rendered hooks → broker (exists) | **cdamux** Seatbelt + proxy + broker (exists) | `--output-format streaming-json` (schema undocumented) → prefer ACP | tokens | keep the existing cdamux path as the reference implementation |
| cursor (agent) | `agent -p --trust`; `--resume=` | `sessionStart`, `beforeSubmitPrompt`, `stop`, `postToolUse`, pre-exec (exists) | none native → cdamux sandbox | transcript reply (exists) | none | drop `--unguarded`: the sandbox applies |
| opencode | `opencode run --format json`; SSE `/api/event`, durable `/session/{id}/log` | plugin (exists) | none native → cdamux sandbox | `session.*`, `permission.asked/replied` | tokens | SQLite primary store since 1.2 |
| antigravity / gemini | `agy -p` / `gemini --acp`; A2A server experimental | `PreInvocation`/`Stop` (agy, exists); `BeforeTool/AfterTool`, `SessionStart/End` (gemini) | gemini `--sandbox docker\|podman\|seatbelt`; agy none → cdamux | gemini stream-json `init, message, tool_use, tool_result, result` | tokens (OTel `gen_ai.*`) | agy Stop must answer `decision: allow` (exists) |
| factory (droid) | `droid exec -o stream-json\|stream-jsonrpc`; `-s` resume, `--fork`, `-w` worktree | same 9 hook names and stdin fields as Claude | native Seatbelt / bwrap + seccomp, `--auto low\|medium\|high` | `system, message, tool_call, tool_result, completion`; `result{usage.factory_credits}` | **credits** | Workstreams = lead session + child sessions returning PRs |
| amp | `amp -x --stream-json` | — | none native → cdamux | Claude-compatible NDJSON | none | threads are server-side |
| goose / copilot | `goose run --output-format stream-json`, `goose acp`; `copilot --output-format json`, `--acp` | — | none native → cdamux | ACP | copilot `usage{ai_credits}` | both SQLite primary |
| **acp** (generic) | `session/new\|load\|prompt`, `claude-agent-acp`, `codex-acp`, gemini, opencode, goose, copilot, grok all speak it | `session/request_permission` | — (cdamux sandbox) | `session/update`: `tool_call{pending\|in_progress\|completed\|failed}`, `plan`, `subagent_update`, `usage_update`, `compaction_update` | `usage_update` | the fallback adapter for any new CLI; a native adapter only adds cost, hooks or sandbox flags |

Event vocabulary mapping (what `parse` emits): `agent.turn` ← `turn.*` / `result`;
`tool.call` ← `PreToolUse` / `item.commandExecution` / ACP `tool_call`; `tool.call.decision`
← `PermissionRequest` / `requestApproval` / `request_permission`; `usage` ← `result.usage`
/ `turn.completed.usage` / `tokenUsage` / `usage_update`; `agent.exit` ← `result.subtype`
/ `turn.failed` / `completion`. Pane heuristics (`(y/n)`, trailing `?`) stay the last resort
for clients with neither hooks nor a stream.

### 5.4 Topic-routed skills and tiered verify (unchanged from pass 1)

`implement` (intake-lite), `advise`, `research`, `explore`, `review`, `release`; each ≤ 6 KB
body + `references/`. Verify chosen by the diff classifier (paths + size): docs → lint;
Rust → `cargo test -p <touched>`; whole-workspace build only at the gate; heavy slots
(ADR-026) stay.

## 6. How the leading systems model it (web, Dec 2026)

| System | Source of truth | Task model | Cost | Adapter / protocol | What we take |
| --- | --- | --- | --- | --- | --- |
| OpenHands V0 | `EventStream`: one JSON per event (`id, timestamp, source, cause, action\|observation, llm_metrics`), `State` pickled as checkpoint, history rebuilt from events, trajectory replay | delegation = child controller on the same stream | `Metrics.accumulated_cost` per event, budget flag | REST to an action server (docker / remote / local) | `cause`, per-event `llm_metrics`, replay |
| OpenHands V1 SDK | `events/event-NNNNN-<id>.json` + `base_state.json` ("the single source of truth" for status), deterministic replay; the V0 pub/sub bus was dropped as "confusing" | `TaskToolSet` sub-conversations resumable by `task_id` | `ConversationStats` | agent-server WS `/sockets/events/{id}` (`resend_mode all\|since`) | snapshot + log, synchronous fold, no bus |
| Codex | rollouts `rollout-*.jsonl` (`session_meta`, `turn_context`, `response_item`, `event_msg`, `compacted`) + SQLite index as projection; format internal | `parentThreadId`/`ancestorThreadId`, roles worker/explorer, no host spawn API | tokens; rate limits in credits/usd at account level | app-server JSON-RPC; `exec --json` | JSONL + index as projection; approval items as events |
| Claude Code | transcript JSONL per session + `subagents/agent-*.jsonl`; agent teams: `tasks/{team}/` (file-locked claims, `blocked` by deps), `inboxes/{agent}.json`, `jobs/<id>/state.json`; all declared internal | flat task list with dependencies | `total_cost_usd`, `--max-budget-usd` | hooks (de facto standard schema), stream-json, Agent SDK | hook schema, `result` fields, `--fork-session` rule |
| Factory | sessions JSONL (third-party doc); Sessions API `parent_session_id`, `factoryCredits` incl. subagents | Workstreams: lead + child sessions → PRs, "Waiting on you" | credits per result and session | `stream-jsonrpc` (48 `droid.*`), hooks = Claude names | escalation tab = our `awaiting` flag |
| Devin | sessions API v3, `status` + `status_detail`, `parent_session_id`/`child_session_ids`; SDK events replay only the latest status | managed Devins (parent spawns children) | ACUs, daily consumption API | MCP tools `devin_session_*` | nothing new: a session tree, no graph |
| Copilot / Cursor cloud / Gemini / opencode / Goose / Amp | SQLite or server-side; SSE/NDJSON streams; `usage` tokens or credits | flat runs / sessions | mixed | ACP everywhere (Gemini, opencode, Goose, Copilot, Grok, adapters for Claude and Codex) | ACP as the generic adapter |
| Standards | OTel GenAI spans (no cost attr), AG-UI (`RUN_*`, `STEP_*`, `STATE_DELTA`), A2A `Task{status, artifacts, history}` (`INPUT_REQUIRED`), MCP tasks (`working → input_required\|completed\|failed`) | A2A/MCP task states | — | — | task status names, `input_required` ≈ our `blocked`+`ask` |

Synthesis. (1) Append-only JSONL as the replay source is universal (OpenHands, Codex,
Claude); the systems that tried a pub/sub bus with mutable shared state (OpenHands V0)
moved to log + single snapshot (V1) — the design in § 5.1. (2) No surveyed system ships a
DAG with dependency edges as a first-class object; they ship flat task lists or session
trees. Our `task.edge` + frontier gating is a differentiator and must stay small. (3) Cost
is captured in the terminal event by Claude (usd), OpenHands (usd per event), Factory
(credits), Devin (ACU), Copilot (credits); Codex, Cursor, Gemini, Amp give tokens only: the
`usage` event stores the raw unit and the `cost` projection converts with a price table.
(4) Two wire families exist: Claude-style NDJSON (Amp copies it, Factory and Gemini are
near) and JSON-RPC session protocols (ACP, Codex app-server, Factory stream-jsonrpc). ACP
is the only cross-vendor one with adapters for Claude Code and Codex, which makes it the
natural generic adapter; a native adapter is worth writing only where it adds cost, hooks
or sandbox flags.

## 7. orch.sh → cdamux parity matrix

Inventory of what only bash does today (`skills/core/cda-dev/scripts/{orch.sh,lib/*.sh,
merge-lock.sh,orch-lock-retry.sh,orch-auto.sh}`) against the Rust crates, with the target
command, port order and risk. "Rust today" cites `cdamux-core/src`.

| # | Feature (bash location) | Rust today | Target in cdamux | Order | Risk |
| --- | --- | --- | --- | --- | --- |
| 1 | Run JSON + nodes/edges (`lib/graph.sh:54-237`, `runs/<id>.json`) | read-only `orch_graph.rs`, `state set` | `task.*` events; `runs/` becomes a projection cache | 1 | L: same JSON shape kept as cache |
| 2 | Worker Agent record per worker (`lib/cdamux_state.sh:133-212`) | `update_locked` + status event | `agent.spawn/status/exit` events through `cdamux log append` | 1 | L |
| 3 | Parent messages: `done`/`error` per worker, run-end `report`, heartbeat 300 s (`lib/cdamux_state.sh:215-429`) | `msg.rs` | `msg` events (all kinds journaled); heartbeat → `run.start` + periodic `task.update` | 1 | L: wake policy unchanged |
| 4 | Graph-plan fan-out, disjoint-path check, per-task tier, `ORCH_GRAPH_PLAN_PARALLEL` (`lib/graph.sh:839-1138`) | `tiers.rs` only | `cdamux task plan <file>` → `task.create` ×N + `task.edge aggregates`; scheduler enforces `paths[]` | 2 | M: path enforcement moves from rc check to sandbox write set |
| 5 | Worker loop: implement → verify-slice (+pr) → grounding verifier → fix, `ORCH_MAX_ITER`, retry policy (`lib/graph.sh:466-732`) | none | `cdamux run` state machine driven by `verify.end.class` and `review.verdict` | 3 | H: the core; port with the bash test suite as fixtures |
| 6 | Verify resolution: `ORCH_VERIFY` > AGENTS.md levels > `.cda/verify.toml` > heuristics > fail closed; untrusted allowlist (`lib/verify.sh`) | none | `cdamux verify --level slice\|pr\|gate [--trust untrusted]` emitting `verify.*` | 3 | M: 5-step precedence must be byte-compatible |
| 7 | Failure class infra/quality/hostlab (ADR-020/024, `lib/graph.sh:457-462,560-688`) | none | `agent.exit.class`, `verify.end.class`; parent decides tier | 3 | L |
| 8 | Heavy verify slots (ADR-026, `lib/heavy-lock.sh`) | none | `lock{name: heavy}` events + the same `$CDAMUX_HOME/heavy/` slot files | 3 | L: keep files, add events |
| 9 | Steer file (`.orch/run/<wid>.steer`, ADR-024 §6, `lib/graph.sh:416-430,532-556`) | none | `cdamux task steer <task> "text"` → `task.steer`; the loop consumes it at the same point (kill, `## Correction`, same tier, once) | 3 | L: shim keeps the file path by watching it and emitting the event |
| 10 | Silent-graph watchdog 900 s on log + pane bytes (`lib/graph.sh:243-452`) | `stuck.rs` (5 calls / 20 min, interactive) | one detector over `tool.call` + pane bytes with per-phase thresholds | 3 | M: two timers become one; thresholds configurable |
| 11 | Tier resolution `ORCH_TIER` > `ORCH_TIER_<ROLE>` > default (integrator small) (`lib/agents.sh:61-138`) | `tiers.rs`, `--tier` | same table, `--tier` and `--tier-<role>` on `cdamux run` | 3 | L |
| 12 | Agent launch per CLI, `ORCH_AGENT_<ROLE>` precedence, tmux replay runner (`lib/agents.sh:7-28,239-280,462-578`) | `spawn.rs`, `worker.rs` matches | `AgentAdapter` (§ 5.3); `--client-<role>` | 2 | M: six `match` sites collapse into the trait |
| 13 | Review gate: reviewer agent, verdict file, 2 rounds, 1 fix (`orch.sh:343-388`, `lib/loop.sh:96-114`) | none | `task.create kind=review` child task; `review.verdict` event; tiered by diff class | 4 | M |
| 14 | Grounding verifier (`lib/graph.sh:690-732`, `prompts/verifier.md`) | none | `task.create kind=verify` child task, fail-closed on missing template | 4 | L |
| 15 | Integrator for ≥2 issues and plan tasks (`lib/graph.sh:734-819`) | none | `task.create kind=integrate` with `aggregates` edges; throwaway worktree | 4 | L |
| 16 | Frontier gating on `Blocked by:` across repos (`orch.sh:933-964`, `lib/frontier.sh`) | none | `task.edge depends` + scheduler; `Blocked by:` parsed once at `task.create` | 4 | M: cross-repo refs |
| 17 | Fast-lane brief / card `## Acceptance` / PLAN lookup (`orch.sh:453-486`) | none | `cdamux task pick <issue\|card>` builds `spec_ref`; same precedence | 4 | L |
| 18 | PR open step, CI watch (grace 60 s, poll 5 s, 1800 s), mergeable polling (`orch.sh:548-688`, `lib/ci.sh`) | `links.rs` (PR link) | `pr` events from `cdamux pr watch <n>`; same timeouts | 5 | L |
| 19 | Run lock per repo, exit 75, pid takeover (`lib/lock.sh:50-86`) | none | `lock{name: run}`; `cdamux run` exits 75 identically | 5 | L |
| 20 | Job queue + claim + drain waiter 14 400 s + requester messages (`lib/queue.sh`, `orch-lock-retry.sh`) | none | `queue` events; `cdamux run --queue` and `cdamux run drain`; `orch-lock-retry.sh` becomes `cdamux run` default behaviour | 5 | M: the drain waiter is a detached process today; becomes a `cdamux run drain` invoked by the scheduler, no daemon |
| 21 | Merge gate: ADR-016 allowlist on PR files **and** worktree diff, rebase when behind, gate verify, lease push, `--match-head-commit`, `rebaseMergeAllowed` (`lib/meta.sh:11-186`) | deny-rule assertion only | `cdamux merge <repo> <n> [--allow-paths]` emitting `pr` + `lock{merge}`; `merge-lock.sh` semantics (refuse when behind, exit 0/1/2/75) as `cdamux merge --no-rebase` | 6 | H: the only path that writes `main`; port with its 704-case equivalent tests first |
| 22 | pr-fix: fork/default-branch refusal, trusted feedback harvest, untrusted verify, never merges (`orch.sh:742-882`) | none | `cdamux run --mode pr-fix` | 6 | M |
| 23 | gate-batch: integration branch, one gate, prefix bisect (`lib/sprint-gate.sh`) | none | `cdamux run gate-batch` | 7 | L |
| 24 | orch-auto poller + systemd templates (ADR-002) | `orch new --global` (ADR-015) | `cdamux run --watch` under the global orchestrator; systemd template points at it | 7 | L: ADR-002 superseded by ADR-015 + this |
| 25 | Board reconcile, disk guard 40 GiB, progress dashboard, `.orch/run/*.{rc,status,json,log}` (`lib/meta.sh`, `lib/worktree.sh`, `lib/progress.sh`) | `board refresh`, `worker clean`, Fleet | reconcile = `board` projection + one git commit; disk guard exists in spawn; dashboard = Fleet; `.orch/run` keeps logs only | 7 | L |

**Path.** Phase A (slice 1): orch.sh gets a 40-line `lib/log.sh` that calls `cdamux log
append` wherever it calls `cdamux state`/`msg` today (rows 1–3), so every run is already in
the log. Phase B (slices 5–8): `cdamux run` grows rows 4–22 in that order; each row ships
with the bash test of the same feature translated to Rust. Phase C: `orch.sh` becomes a
shim (`exec cdamux run` with a flag map: `--mode`, `--issue`, `--pr`, `--graph-plan`,
`--dry-run`, `--gate-batch`, `ORCH_*` → flags) kept for one release; `orch-lock-retry.sh`
and `merge-lock.sh` become two-line shims. Phase D: delete the scripts, their tests and the
docs sweep of § 8. Contract kept through B and C so docs change once: `ORCH_*` env names,
`.orch/run/<wid>.steer` (watched by the shim), `.orch/merge.lock`, exit 75, the
`orch: allow-no-checks` marker, `tiers.tsv`.

## 8. Impact on skills and docs

Every file that embeds an orch.sh / merge-lock.sh command or names it in a rule (inventory
of pass 2; counts are matching lines):

| File | Lines | What changes, and when |
| --- | --- | --- |
| `skills/core/cda-orchestrator/SKILL.md` | 31 | Dispatch `orch-lock-retry.sh --mode ready-pickup --repo … --issue …` (:115, :132, :159) → `cdamux run --repo … --issue …`; pr-fix (:133, :396) → `cdamux run --mode pr-fix --pr N`; drain (:175-181) → `cdamux run drain`; steer path (:187-189, :256) → `cdamux task steer`; merge (:26, :329-330, :381) → `cdamux merge --repo R N`. Also: read state through `cdamux digest` / `proj`, never `worker ls --all` + `jq`. Phase C. |
| `skills/core/cda-dev/SKILL.md` | 23 | Command blocks :136-143, :160-161, :175-176; merge text :66-74, :201; `ORCH_AGENT*` :124-131 → `--client[-<role>]`; description :6. Phase C. |
| `skills/core/cda-dev/conventions.md` | 9 | :124 manual merge; env table :220-259 (`ORCH_ALLOW_NO_CHECKS`, `ORCH_BOARD_RECONCILE`, `--graph-plan`). Phase C. |
| `skills/core/cda-dev/prompts/{intake,worker}.md` | 2 | :50 dispatch command; worker.md:167 "orch.sh merges" → "cdamux merges". Phase C. |
| `skills/core/cda-graph/SKILL.md` + templates | 14 | Description and every command :38-82, :109-110; `graph-plan.schema.json` gains `deps[]` (today no dependency field exists); the run JSON section becomes the `tasks` projection. Phase B (row 4). |
| `skills/core/cda-kanban/SKILL.md`, `scripts/foam-board.sh` | 4 | :103 reconcile after merge → `cdamux merge` does it; :130 orch-auto → `cdamux run --watch`; `foam-board.sh:396` exports `ORCH_ALLOW_NO_CHECKS=1` (keep the name). Phase C. |
| `cdamux/crates/cda-hook/src/kiss.rs` | 3 | `ROUTING` :35 "via `orch.sh`" → "via `cdamux run`"; comment :31; `ORCH_RUN_ID` check :147 stays if the env name is kept. Phase C. |
| `rules/01-project-workflow.md:13`, `claude/CLAUDE.md:68`, `AGENTS.md` (:98, :139-154) | 12 | Routing and gotchas; AGENTS.md:148-154 merge paragraph → one sentence on `cdamux merge`. Phase C (rules diet slice can pre-shorten them). |
| `cdamux/prompts/{orch-boot,orch-boot-global,next-agent}.md` | 4 | Literal commands. Phase C. |
| `doc/orchestration.md` (40), `doc/configuration.md` (28), `doc/graph-orchestration.md` (10), `doc/orca-mapping.md` (12), `doc/architecture.md` (6), `docs/recommended.md` (8) | 104 | Rewrite around `cdamux run` / `merge` / `task` / `log`; env table maps `ORCH_*` → flags. Phase D, one PR. |
| `cdamux/docs/architecture.md:668` ("execution stays in orch.sh"), `client-parity.md:123-125` (Claude-only boundary), `events.md` | 15 | Reverse both statements; `events.md` documents journal `v: 2` and the `--v1` view. Slice 1 and slice 6. |
| ADR-001 :22-23, ADR-002, ADR-005, ADR-010, ADR-011 §5, ADR-016 :189-202, ADR-019, ADR-020, ADR-024 §6 | — | See § 9 per slice. |
| Cosmetic: `cda-onboard` (SKILL :52, `audit.sh:272`), `cda-floorplan` (:31, `agent.mjs`), `epic-breakdown.md:27`, `tiers.tsv:4`, `cda-foam/scripts/layout.sh:5`, `cda-kiss/hooks/test.sh:41` | 8 | Rename in the Phase D sweep. |

Skills that gain a capability: `cda-orchestrator` reads `cdamux digest` (cost, awaiting,
PR) instead of three calls; `cda-graph` can express `deps[]`; `cda-kanban` claims through
`task.claim` (git card stays the cross-machine mirror); `cda-dev` intake writes
`task.create` so a chat request and a Ready card are the same object.

## 9. Re-ranked roadmap (one PR per slice)

| # | Slice | Depends on | Effort | ADRs |
| --- | --- | --- | --- | --- |
| 1 | **Event log v2 + single append path**: `cdamux log append`, segments, idempotency, `proj/snapshot.json`, `cdamux proj agents\|inbox\|tasks`, `events --v1` compat; orch.sh `lib/log.sh` writes rows 1–3 of § 7; every Rust writer (`update_locked`, `append_message`, lifecycle, links) emits through the one path | — | M | **ADR-027 "event log is the source of truth"** supersedes ADR-011 §2 (format, "event log only: rejected") and §4 (inbox as store); amends ADR-018/023 (wake computed from the projection, `report` journaled) |
| 2 | **Client-agnostic boundary**: cdamux sandbox (Seatbelt / bwrap + proxy + broker from the Grok path) for every client, helpers-only git, ~15 deny patterns, text guard off by default (`--guard=text` one release), `--unguarded` removed; `tool.call` events with decisions | — (parallel with 1) | M | **ADR-028 "effect-based worker boundary"** supersedes ADR-019; amends ADR-010 (no CLI refusal), ADR-017 (sandbox write set) |
| 3 | **State purge + hermetic tests**: one `TempHome` helper, the 5 tmux test files set it, purge 158 agents / 783 runs, reap prunes, `refused`/deny logged | — (parallel) | S | amend ADR-011 (GC) |
| 4 | **Rules diet**: CLAUDE.md ≤ 3 KB, AGENTS.md ≤ 2 KB, KISS ruleset not injected at SessionStart, remove ccmux hooks, lane block out of worker prompts | — (parallel) | S | amend ADR-013 §5 |
| 5 | **Task graph + projections**: `cdamux task create\|update\|edge\|claim\|steer\|plan`, `tasks` and `board` projections, `digest` v2 (intent, PR, checks, cost, awaiting, `reply_to`), Fleet graph tab reads the projection, `runs/` as cache | 1 | M | **ADR-029 "task graph"** supersedes ADR-005 §2/§4 (graph file, "execution stays in bash"); amends ADR-021 (board = projection of tasks) |
| 6 | **AgentAdapter trait + ACP adapter + usage capture**: collapse the six `match` sites, `parse`/`usage` for claude, codex, factory, gemini, ACP; `usage` events + `cost` projection + price table; pane heuristics as the last resort | 1, 2 | M | ADR-030 "agent adapters" amends ADR-010 §1 and ADR-011 §1 (client list), ADR-024 §3 (table unchanged, consumed by the trait) |
| 7 | **`cdamux run` core**: rows 5–12 of § 7 (worker loop, verify runner with levels and heavy slots, failure class, steer as event, one watchdog, tiers, launch through adapters); `cdamux run --repo R --issue N` runs one issue end to end without review/merge | 5, 6 | L | ADR-031 "cdamux run" supersedes ADR-020 and ADR-024 §6 (steer channel) and ADR-002 run lock; keeps ADR-026 |
| 8 | **`cdamux merge` + locks + queue**: rows 19–21 (run lock exit 75, queue + drain, merge gate with merge-lock semantics) | 7 | M | **accept ADR-016** with `cdamux merge` as the merger; ADR-002 superseded (queue) |
| 9 | **Parity rows 13–18, 22–25** (review/verifier/integrator tasks, frontier, fast lane, PR watch, pr-fix, gate-batch, `--watch`, reconcile); then `orch.sh`, `orch-lock-retry.sh`, `merge-lock.sh` become shims (Phase C) | 8 | L | ADR-006 amended (review as task kind, tiered by diff class); ADR-015 amended (`--watch` replaces orch-auto) |
| 10 | **Removal + docs sweep**: delete the bash harness and its tests, § 8 doc rewrite, skill triage (archive ≈20 skills, split `cda-orchestrator`), foam diet (card = contract, auto-archive plans, drop `features/`) | 9 | M | ADR-001 note (orchestration = cdamux), ADR-025 amended; ADR-016/021 final wording |

Parallelism: 1 ∥ 2 ∥ 3 ∥ 4 can be four workers at once (disjoint paths: `cdamux-core/src/{events,state,msg}.rs` · `worker_sandbox.rs` + `cda-hook` · tests · `rules/`+`AGENTS.md`). 5 and 6 follow 1 (6 also needs 2 for the sandbox flags). 7 is the long slice; it can be split by row if a PR grows past ~1 500 lines. Estimated wall time with two workers in parallel: slices 1–4 in a week, 5–6 the next, 7–8 two weeks, 9–10 one week.

## 10. Decisions for the owner — decided 2026-12-18

**Status: all eight decided; every "recommended" option below was accepted by the owner on
2026-12-18.** Recorded in [[../decisions/ADR-027-event-log-source-of-truth|ADR-027]]
(3, 4, 5), [[../decisions/ADR-028-effect-based-worker-boundary|ADR-028]] (1, 2),
[[../decisions/ADR-029-task-graph|ADR-029]] (5), the ADR-030 adapters epic (6, #678),
`cdamux run` (7, #679) and the rules diet #676 (8). Tracking:
[[../prd/PRD-cdamux-single-source-of-truth|PRD]]; issues #673–#682.

1. **Sandbox stacking**: when a client has a native sandbox (Claude settings, Codex, Factory, Gemini), run it *inside* the cdamux sandbox (recommended: one write set and one network policy for all) or trust the native one alone and skip the cdamux layer for that client?
2. **Residual risk with the text guard gone**: `gh` and the user's token inside or outside the sandbox? Recommendation: outside; the broker's `worker push|fetch|pr-create` is the only network git and the GitHub ruleset is the backstop (as ADR-019 already states).
3. **Inbox as projection**: keep `inbox/<id>.jsonl` as a cache rebuilt from `msg`/`msg.ack` (recommended: the waker and hooks keep working unchanged) or make the waker read the log directly and delete the inbox files one release earlier?
4. **Log retention**: 30 days + coverage of open tasks (recommended) or size-bounded only? Snapshot cadence: after every 500 folded events or on each writer (recommended: both, cheap).
5. **Task identity**: the task id is a ULID with `github_issue` / `card` as attributes (recommended, works without GitHub and across neomind), or the foam card slug?
6. **ACP-first**: write the ACP adapter before the native codex/factory ones (recommended: covers seven clients at once; native adapters then only add cost and hooks) or native-first for the clients used today?
7. **Review threshold**: 50 changed lines / risk paths, or always one cheap `/code-review` pass and the independent reviewer only for T2?
8. **Rule languages**: keep the ADHD reply shape and KISS always-on, or make them `/kiss` and `/adhd` on demand (the largest always-injected prose)?

Decided and removed from this list: one engine (full cdamux, § 7); sandbox vector for
Claude (client-agnostic, § 5.2); non-Claude hosts (first-class, one adapter each, § 5.3);
foam ceremony floor and ADR-016 (accepted in slice 8, card = contract in slice 10).

## Sources

Scratch tables (not committed): `stats.md`, `friction.md`, `layers.md`, `guards.md`,
`orch*.md`, `foam.md`, `sota.md`, `notes.md` under the session scratchpads of passes 1–2.
Key files: `foam/decisions/ADR-011-cdamux-unified-state-model.md` (§2 alternatives, "event
log only"), `ADR-019-worker-permission-boundary.md`, `ADR-024-failure-class-and-tiers.md`
§6 (steer), `ADR-026-heavy-verify-lock.md`, `cdamux/docs/events.md`,
`cdamux/crates/cdamux-core/src/{events,state,msg,spawn,worker,worker_sandbox,orch_graph,tiers}.rs`,
`cdamux/crates/cda-hook/src/{push_guard,ledger,status,kiss}.rs`,
`skills/core/cda-dev/scripts/{orch.sh,orch-lock-retry.sh,merge-lock.sh}`,
`skills/core/cda-dev/scripts/lib/{graph,verify,meta,lock,queue,heavy-lock,agents,cdamux_state}.sh`,
`skills/core/cda-graph/templates/graph-plan.schema.json`, `foam/research/orchestration-v2.md`.
State of the art (Dec 2026, read from primary docs): Claude Code sub-agents, agent teams,
sessions, hooks, headless, sandboxing, permission modes, Agent SDK (code.claude.com/docs);
Codex app-server README and non-interactive mode, "Inside the Codex sandbox"
(learn.chatgpt.com, github.com/openai/codex, openai.com); Factory `droid exec`,
stream-jsonrpc, hooks, workstreams, sessions API, sandbox (docs.factory.com); Devin API v3,
SDK events, managed Devins (docs.devin.ai); OpenHands V0 `events/stream.py`, `state.py`,
`metrics.py`, V1 SDK persistence / event API / agent-server, "The path to OpenHands V1"
(github.com/OpenHands, docs.openhands.dev); GitHub agent tasks API, Cursor/Grok cloud agent
API, Gemini CLI hooks and telemetry, opencode server and permissions, Amp streaming JSON,
Goose sessions, Agent Client Protocol spec, OpenTelemetry GenAI agent spans, AG-UI events,
A2A v1.0, MCP tasks 2025-11-25. Formats declared unstable by their vendors: Claude
transcripts and `claude agents --json`, Codex rollouts, Copilot and Cursor NDJSON.

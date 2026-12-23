# Philosophy

What this kit is for, and where its ideas come from.

## Ideology

**Project-first, memory-backed.** Every repo runs on a portable contract
(`AGENTS.md`), a versioned memory graph (`foam/` — ADRs, PRDs, plans) and a
GitHub Kanban board. Before any feature or product/architecture/design decision,
an agent reads the memory, searches open issues/PRs, and **confronts the proposal
against recorded decisions** instead of re-deciding from scratch. The pipeline is
explicit: **explore (clear the fog) → PRD → plan → orchestrate (workers in
worktrees, verify loops, CI-green PRs, never auto-merge) → review / test / docs →
write it back to memory.** Clear bugs may take a **fast-lane** (triage agent
brief → Ready → orch, no PRD/plan). AFK pickup is opt-in (`cdamux run --watch` / systemd),
not default. Headless stays a local one-prompt loop without Kanban/PR. Operator
guide: [`doc/orchestration.md`](doc/orchestration.md). One dependency language (`Blocked by:`), one
out-of-scope register, one behavioral-brief contract run across the whole pipeline
so a decision keeps its meaning from intake to implementation.

**KISS as an always-on code attitude.** The best code is the code you never
wrote. Smallest change that fully solves the task, reuse before writing, and a
reply a busy human reads in one pass — **never** at the cost of validation,
security, accessibility or error handling. This attitude is injected into every
session and every subagent via hooks, not left to memory.

**Quality is enforced, not hoped for.** Reviews carry explicit lenses (standards,
spec-conformance, leanness/reuse, security); risky logic ships with a test; docs
and decision records are gated so they can't silently drift; a whole-repo audit
ranks what to fix first.

**Tool-agnostic and portable.** One canonical `SKILL.md` tree, symlinked into
Cursor / Claude Code / opencode by `install.sh`. Kit-owned workflow skills carry
the `cda-` prefix; adapted third-party skills keep a clear lineage.

**Steal the idea, re-author it, credit the source.** When an external project has
a sharp idea, we take the idea — re-written to fit this kit — and deliberately
leave the bloat behind (marketing, packaging, 20-tool matrices, i18n). Sources are
credited below and in [`THIRD_PARTY.md`](THIRD_PARTY.md).

## Inspirations

### [mattpocock/skills](https://github.com/mattpocock/skills) — *skills for real engineers* (MIT)

The engineering-practice backbone. Directly adapted into the kit:

- **Practices** → `cda-tdd`, `cda-diagnose`, `cda-grill`, `cda-prototype`, `cda-retro`,
  `cda-writing`, `cda-codebase`, `cda-architecture`; archived: `cda-wizard` and
  `cda-standards` (the two-axis Standards ∥ Spec review).
- **Pipeline ideas folded into `cda-*`**: tracer-bullet tickets with first-class
  **blocking edges / frontier** dispatch (`cda-dev`), durable **agent-ready
  behavioral briefs** (`cda-dev`, `cda-triage`), the **out-of-scope register**
  (`cda-foam`), `wayfinder` → **`cda-explore`**, and `triage` → **`cda-triage`**.

We skipped its tracker-coupling (`setup-matt-pocock-skills`) and anything specific
to its own stack.

### [DietrichGebert/ponytail](https://github.com/DietrichGebert/ponytail) — *the laziest senior dev* (MIT)

The KISS code-attitude layer. Re-authored into the kit:

- **`cda-kiss`** — the ruleset (smallest complete change, reuse-first ladder, never
  cut the essentials) delivered **always-on via lifecycle hooks**: session +
  subagent injection, a `git ls-files` repo map, `/kiss lite|full|ultra|off`
  toggle, and a statusline badge.
- **`cda-kiss-audit`** — whole-repo ranked quality audit (must-fix / should-fix /
  nice-to-have).
- The **leanness & reuse lens** grafted into `cda-review` and the `cda-dev`
  reviewer.

We took the attitude + the hook engine and left the product shell: marketplace/npm
packaging, auto-update, the ~20-agent matrix, i18n, benchmarks and the marketing
site. We audited its hooks before re-authoring — local-only, no network, fail-open.

### ADHD-friendly layer — [i-have-adhd](https://github.com/ayghri/i-have-adhd), [Citability](https://github.com/Citability/claude-code-adhd-skills), [nadja](https://github.com/onion-42/nadja-public-claude-skills) (all MIT)

The maintainer has ADHD, so the kit shapes its own output for that reader:
`rules/02-adhd-output.md` (next action first, numbered steps, state restated,
wins made visible — always-on via `CLAUDE.md` (Claude Code) or pasted into Cursor Rules for AI, no hook),
`cda-goal` (pin the task, catch drift), an anti-loop rule in `cda-kiss`, and
personal-use helpers adapted from [pm-claude-skills](https://github.com/mohitagw15856/pm-claude-skills)
and nadja (`cda-where`, `cda-overwhelm`, `cda-hyperfocus`, `cda-body-double`,
`cda-reflect`, `cda-nopanic`) — rebuilt to read the user's own evidence
(transcripts, git, notes) instead of asking them to remember. Archived under
[`archive/skills/`](archive/skills/README.md): `cda-standing` and `cda-unstuck`.
None of these upstreams ships automation; we kept it that way — they plug into
existing routines instead of adding cron jobs.

---

All upstreams are MIT. This kit's adaptations are re-written, not vendored
verbatim; see each skill's `SKILL.md` for inline credit where applicable.

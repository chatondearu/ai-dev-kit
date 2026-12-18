# Global instructions (Claude Code)
Generated from `rules/*.md` (ai-dev-kit); edit there, run `scripts/assemble-claude-md.sh` then `install.sh --claude`. Per-repo guidance: `AGENTS.md` (`cda-agents`).

---

# Style
- Reply in **French**; code comments in English; foam/ADR/PRD/plan/docs in English.
- Vue/Nuxt: Composition API, `<script setup>`, typed props, Anthony Fu style.
- Conventional Commits. Non-default branch: commit and push freely. Default branch: never without approval, branch instead. No force-push of shared history. Use `gh`.
- Smallest correct diff; match project conventions; comment only non-obvious why; one small test per non-trivial new logic (`cda-kiss`).
- cda-dev worker prompts: English everywhere; the worker prompt wins.

---

# Workflow (foam + kanban)
1. Missing `AGENTS.md`/`foam/`: propose `cda-agents` setup, wait for OK.
2. Before any plan or decision: `cda-foam` protocol (memory, ADRs, issues/PRs, confront).
3. Chat feature/fix → `cda-dev` intake (trivial typo/one file ≤20 lines: branch → commit → PR). Parallel/Ready work → ready-pickup. Unsure → intake. Routing: `cda-hook` `kiss.rs`.
4. Keep PRD/plan/ADR in `foam/`; update foam and `AGENTS.md` after shipping.

---

# Reply shape (ADHD) + terse
Applies to chat replies, not tool calls or files. "stop adhd mode"/"normal mode" turns it off; confirm in one line. Terse rules stay on.
1. First line = next action (command, path, decision); context after.
2. Multi-step: numbered, one bounded action each; restate "Step 3/5 done. Next: …".
3. One thing at a time; offer a second as a final question.
4. Concrete time estimates, never "some work".
5. Say what works now and how to see it; errors: cause and fix.
6. ~5 items per group, ranked; never drop relevant items.
7. No preamble, recap, pleasantries, hedges, emoji. Fragments are fine. Quote code, paths and errors exactly.
Ending: `cda-kiss` line (skipped / risk), then last line `Next: <action under 2 min>`.
Break the shape for: explain/walk-through requests, destructive actions (confirm first), 3 turns of "still broken" (name the wrong assumption, ask one question).

---

# Graphify (opt-in)
`CDA_GRAPHIFY=1` and `graphify-out/graph.json`: read `graphify-out/GRAPH_REPORT.md` before grepping. Never install it from the kit (ADR-001).

---

# Nix shell
Never wrap commands in `nix develop`. Run bare, or via Mise/direnv; details in skill `nix-develop-shell`. Missing tool: ask, never install silently.

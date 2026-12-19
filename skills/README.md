# Skills layout

Skills are grouped by role. **Installers flatten** this tree: each directory
that contains `SKILL.md` is linked as `~/.cursor/skills/<skill-name>/` (and the
same name under Claude / opencode).

Kit-owned workflow skills use the **`cda-`** prefix so they are easy to spot.

| Category | Path | Skills |
| -------- | ---- | ------ |
| **core** | `core/` | `cda-explore`, `cda-triage`, `cda-foam`, `cda-fluffmind`, `cda-prd`, `cda-plan`, `cda-dev`, `cda-graph`, `cda-kanban`, `cda-agents`, `cda-doc-hygiene`, `cda-orchestrator`, `cda-orch-improve`, `cda-onboard` |
| **dev** | `dev/` | Nix shell, direnv |
| **quality** | `quality/` | `cda-review`, `cda-commit`, `cda-docs`, `cda-tdd`, `cda-diagnose`, `cda-standards`, `cda-grill`, `cda-codebase`, `cda-architecture`, `cda-writing`, `cda-retro`, `cda-prototype`, `cda-wizard`, `cda-kiss` (always-on via hooks), `cda-kiss-audit` |
| **productivity** | `productivity/` | `cda-standing`, `cda-goal`, `cda-where`, `cda-overwhelm`, `cda-hyperfocus`, `cda-body-double`, `cda-unstuck`, `cda-reflect`, `cda-nopanic` (ADHD-friendly, see below) |
| **design** | `design/` | `cda-design` (router: bold, taste, brand, audit), `cda-design-loop`, `cda-design-principles` |
| **tools** | `tools/` | `cda-context7`, `cda-floorplan`, `cda-browser` |

**Personal sources (productivity skills).** Several productivity skills read
optional personal sources from `${XDG_CONFIG_HOME:-$HOME/.config}/ai-dev-kit/sources.env`
(`KEY=value`, every key optional, kept outside the repo):

```
JOURNAL_DIR=/path/to/notes/journal   # daily notes (one file per day)
PROJECTS_DIR=/path/to/projects       # one folder per project with an index.md
GH_OWNER=my-org                      # scope gh PR searches
```

Archived skills live under repo-root [`archive/`](../archive/) (not linked by `install.sh`).

Add a new skill under the best-fitting category. Re-run `./install.sh` after
adding a `SKILL.md` — no installer edits required.

**User-only skills.** `disable-model-invocation: true` keeps a skill out of the
model's listing on Claude Code: only you start it, with `/<name>`. Set on
`cda-floorplan`, `cda-kiss-audit`, `cda-standards`, `cda-explore`,
`cda-standing`, `cda-unstuck` and `cda-orch-improve`.

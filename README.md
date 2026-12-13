# ai-dev-kit

Shareable, version-controlled **AI / dev configuration** — agent skills, rules,
subagents and local plugins — installable on any machine and **reusable across
agents** (Cursor, Claude Code, opencode…) via a portable `install.sh` **or**
declaratively with **Nix (nix-maid)**.

This repo is the **single source of truth**. Each agent's config dir links back
to it, so edits are versioned and shared everywhere at once.

**Ideology & sources of inspiration:** [`PHILOSOPHY.md`](PHILOSOPHY.md) —
project-first + memory-backed pipeline, KISS code attitude, and credit to the
upstreams we adapted ([mattpocock/skills](https://github.com/mattpocock/skills),
[DietrichGebert/ponytail](https://github.com/DietrichGebert/ponytail)).

Full documentation: [`doc/README.md`](doc/README.md) (architecture, orch /
orch-auto / headless, configuration).

## Why it works across agents

| Asset | Cursor | Claude Code | opencode | Portable |
| ----- | ------ | ----------- | -------- | -------- |
| **Skills** (`SKILL.md`) | `~/.cursor/skills/` | `~/.claude/skills/` | `~/.config/opencode/skills/` | Yes |
| **Rules** (`rules/*.md`) | paste into Cursor Settings → Rules for AI (not installed) | `~/.claude/CLAUDE.md` (assembled) | — | Partial |
| **AGENTS.md** | per repo | per repo | per repo | Yes |
| **Subagents** | `~/.cursor/agents/` | — | — | Cursor only |
| **Plugins** | `~/.cursor/plugins/local/` | — | — | Cursor only |

Skills use the common **`SKILL.md`** format. Installers **flatten** nested folders
under `skills/` (e.g. `skills/core/cda-foam/` → `~/.cursor/skills/cda-foam/`).

Kit-owned workflow skills use the **`cda-`** prefix (chatondearu). Third-party
vendored skills keep their upstream names.

Each tool's install root can be overridden via its native env var (the default
is used otherwise): `CURSOR_HOME`, `CLAUDE_CONFIG_DIR`, `XDG_CONFIG_HOME`
(opencode), `AGENTS_HOME`.

## Layout

```
ai-dev-kit/
├── skills/                      # Agent-agnostic skills (index: skills/README.md)
│   ├── core/                    # cda-* project workflow
│   ├── dev/                     # dev environment
│   ├── quality/                 # code quality & review
│   ├── productivity/            # focus & progress (cda-standing, cda-goal)
│   ├── design/                  # UI / design
│   └── tools/                   # external tools
├── rules/                       # Global user rules → Cursor + Claude (assembled)
├── scripts/assemble-claude-md.sh
├── claude/                      # CLAUDE.header.md + generated CLAUDE.md
├── agents/                      # Cursor subagents
├── cursor/plugins/local/        # Cursor local plugins
├── doc/                         # Operator docs (orch, headless, AFK auto)
├── docs/recommended.md          # External tools (ECC, Superdesign, …)
├── foam/decisions/              # ADRs (e.g. headless vs orch, orch-auto)
├── nix/maid.nix
└── install.sh
```

## Install — portable (any OS, no Nix)

```bash
./install.sh --dry-run     # preview
./install.sh               # link into every detected agent
./install.sh --force       # overwrite conflicts instead of backing up
./install.sh --claude      # include ~/.claude/CLAUDE.md from rules/
```

## Install — Nix (NixOS, via nix-maid)

```nix
aiDevKit = {
  enable = true;
  user = "chaton";
  tools = [ "cursor" "claude" "opencode" ];
  repoPath = "{{home}}/dev/chatondearu/ai-dev-kit";
};
```

Run `./scripts/assemble-claude-md.sh` before Nix eval if you changed `rules/`.

The Nix path links skills only: the always-on `cda-kiss` hooks (Claude
`settings.json` / Cursor `hooks.json`) need one `./install.sh` run.

### Playwright browsers on NixOS (opt-in)

The browsers Playwright downloads need system libraries NixOS does not expose.
This standalone module provides them through `nix-ld` (it does not need
`nixosModules.default`):

```nix
imports = [ inputs.ai-dev-kit.nixosModules.browserQA ];
aiDevKit.browserQA.enable = true;
# aiDevKit.browserQA.browsers = [ "chromium" ]; # default: chromium, firefox, webkit
```

Your own `programs.nix-ld.libraries` still merge. The module also sets
`PLAYWRIGHT_HOST_PLATFORM_OVERRIDE=ubuntu24.04-<arch>` (otherwise Playwright
downloads Ubuntu 20.04 builds) and `PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS=1`
(its check runs `ldd`, which does not see `nix-ld` libraries). With `webkit`,
the first switch compiles libvpx 1.14. Log out and back in after the switch.

Then, in a project (Node from Mise):

```bash
# --force replaces builds downloaded before the platform override
pnpm exec playwright install --force chromium firefox webkit
pnpm exec playwright test
```

```ts
// playwright.config.ts
import { defineConfig, devices } from '@playwright/test'

export default defineConfig({
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'] } },
    { name: 'firefox', use: { ...devices['Desktop Firefox'] } },
    { name: 'webkit', use: { ...devices['Desktop Safari'] } },
  ],
})
```

Playwright cannot drive a stock Firefox or Zen: it needs its own patched build.
Zen stays the browser for human review (skill `cda-browser`).

## Included skills

Full index: [`skills/README.md`](skills/README.md).

Archived (not installed): see [`archive/`](archive/).

Optional external tools (not vendored): [`docs/recommended.md`](docs/recommended.md).

Check host CLIs (never installs packages):

```bash
./scripts/doctor.sh
```

Orchestration (Ready → PR, AFK poller, headless): see
[`doc/orchestration.md`](doc/orchestration.md). Decisions:
[ADR-001](foam/decisions/ADR-001-host-tools-vs-kit.md),
[ADR-002](foam/decisions/ADR-002-orch-auto-and-fast-lane.md).

Third-party attributions: [`THIRD_PARTY.md`](THIRD_PARTY.md).

## Default project workflow (foam + kanban)

Every repository should use:

1. **`AGENTS.md`** — portable agent contract (`cda-agents`)
2. **`foam/`** — ADRs, PRDs, plans (`cda-foam`)
3. **GitHub Kanban** — issues and board (`cda-kanban`)

Before any feature or technical/product/design decision, agents must read foam,
search open GitHub issues and PRs, and confront new proposals with existing
decisions.

### Bootstrap a new repo

```bash
bash ~/.cursor/skills/cda-agents/scripts/setup-agents.sh \
  --type auto --init-foam

# Feature pipeline (issue #42 example):
bash ~/.cursor/skills/cda-prd/scripts/new-prd.sh 42
bash ~/.cursor/skills/cda-plan/scripts/new-plan.sh 42

bash ~/.cursor/skills/cda-foam/scripts/import-kanban.sh
```

Multi-subject chat batches (intake → epic PRD → N child plans → parallel PRs):
use skill **`cda-dev`**.

### Refresh agent instructions after kit changes

```bash
./scripts/assemble-claude-md.sh && ./install.sh
bash ~/.cursor/skills/cda-agents/scripts/setup-agents.sh --type auto --force
```

## Global rules (Cursor + Claude)

| File | Topic |
| ---- | ----- |
| `rules/00-communication.md` | French replies, Vue/Nuxt, commits |
| `rules/01-project-workflow.md` | Mandatory foam + kanban on every project |
| `rules/02-adhd-output.md` | ADHD-friendly reply shape |
| `rules/03-graphify.md` | Graphify code graph (opt-in) |
| `rules/04-terse-output.md` | Terse agent prose ("write less") |
| `rules/nix-develop-shell.md` | Nix develop wrapper |

Claude receives the same content in `claude/CLAUDE.md` (assembled).

## Adding a new asset

1. Add `skills/<category>/<name>/SKILL.md`, or a file under `rules/`, `agents/`,
   or `cursor/plugins/local/<name>/`.
2. Re-run `./install.sh` (and `assemble-claude-md.sh` if rules changed).

## Requirements

- **Portable path**: `bash`, `coreutils`. Kanban and foam skills need `gh` and `jq`.
- **orch-auto**: `flock` optional (mkdir lock fallback; see [`doc/configuration.md`](doc/configuration.md)).
- **Nix path**: flakes enabled; `nix-maid` as flake input.

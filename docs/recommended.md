# Recommended external tools (not vendored)

These are useful alongside ai-dev-kit but are **not** copied into this repo.
Install them separately when you need them. The kit does **not** package or
update host apps — run `./scripts/doctor.sh` to see what is on your `PATH`.

## Ops CLIs over MCP

For deployment / infra ops (Coolify, etc.), prefer a **CLI on `PATH`** over an MCP
server. Coolify: kit package `nix build .#coolify-cli` or
`cda.aitools.coolify.enable` — see `aitools/README.md` and
`cursor/plugins/local/coolify-ops/`.

## Host agent CLIs (for `cdamux run`)

Install via each product’s official channel (or your NixOS / home-manager).
`cdamux run` uses the CLI of the session that launched it, else the first one on
`PATH` (override with `--agent`, `ORCH_AGENT` or per role with `ORCH_AGENT_<ROLE>`;
see `doc/configuration.md`). Flags and exit codes:
[`cdamux/docs/run.md`](../cdamux/docs/run.md).

| CLI | Notes |
| --- | ----- |
| Cursor Agent (`agent`, `cursor-agent`, `grok`) | Cursor / Grok Build; headless often needs trust/auto-approve flags |
| Claude Code (`claude`) | Anthropic subscription / CLI. The one client of a guarded run today (`ORCH_GUARD=text`) |
| OpenCode (`opencode`) | Alternative coding CLI |
| Codex (`codex`) | Name the CLI only (`codex`, not `codex exec`) |
| `gh`, `git` | Required for the issue, PR and CI steps |
| `jq` (and optional `flock`) | Required for `foam-board.sh`; without `flock` the run and merge locks fall back to a mkdir lock |

Optional: `bwrap` (Linux) for `--guard=sandbox` workers, `llama-swap` for local
models (point `ORCH_AGENT` at a harness that talks to your local endpoint).

## Optional Mise (Node / Rust pins)

- Site: https://mise.jdx.dev/
- Repo root `mise.toml` / `mise.lock` pin Node and Rust alongside the Nix
  flake ([ADR-013](../foam/decisions/ADR-013-mise-alongside-nix-devshell.md)).
- Install Mise from upstream; then `mise install`, prefer `mise activate` (or
  direnv+mise), or one outer `mise run verify`. Do **not** use shim-primary
  PATH for agents. Operator detail: [`doc/configuration.md`](../doc/configuration.md).

## AFK Ready pickup (systemd, opt-in)

`cdamux run --watch` claims Ready cards and runs them without you sitting in the
IDE. Templates live in `skills/core/cda-dev/templates/systemd/` (`cda-watch.*`,
not enabled by `install.sh`); install steps are in the operator guide,
[`doc/orchestration.md`](../doc/orchestration.md#systemd-opt-in).

Prefer a **dedicated host** (repo clone + `gh auth` + agent CLI) when you want
the laptop free for other work. Fast lane (brief without PRD/plan): foam ADR-002;
`--mode headless` stays a separate one-prompt tool
([ADR-001](../foam/decisions/ADR-001-host-tools-vs-kit.md)).

## ECC — agent harness OS

- Repo: https://github.com/affaan-m/ECC  
- Site: https://ecc.tools  

Full multi-harness agent OS (skills, hooks, security, research workflows). Too
large and overlapping with this kit's foam + kanban + `cda-dev` path to vendor
here. Install from official channels only (see their README warning).

## Superdesign — image to code

- https://superdesign.dev/image-to-code  

SaaS / product workflow for turning designs into code. Keep it as an external
tool. For a local skill-oriented alternative, Taste Skill upstream also ships
`image-to-code-skill` (not vendored in this kit by default).

## awesome-design-md (full catalogue)

- https://github.com/VoltAgent/awesome-design-md  

This kit vendors a **small curated subset** under skill `cda-design` (brand mode). Browse
upstream when you need additional brand `DESIGN.md` files, then copy them into
`skills/design/cda-design/brands/` and update `THIRD_PARTY.md`.

## Vercel Web Interface Guidelines (canonical page)

- https://vercel.com/design/guidelines  

The checklist is also available as skill `web-design-guidelines` in this kit
(vendored from vercel-labs/agent-skills). Prefer the skill for agent reviews;
use the live page for human reading / updates.

## Eyes for design agents (screenshots)

Agents need to **see** rendered pages for `cda-design-loop`. Prefer, in order:

1. Playwright MCP or Cursor browser tools already available in the session
2. Project script `scripts/cda-design-shot.sh` (from `seed-design.sh`) if Playwright is already installed locally
3. Otherwise the loop reports `SKIP_VISUAL` and still runs textual checks

Do not auto-install Playwright from the kit. Superdesign remains optional for image→code (see above).

## Graphify — local code graph (opt-in)

- Upstream: https://github.com/Graphify-Labs/graphify  
- PyPI package: **`graphifyy`** (CLI command: `graphify`), Apache-2.0

Not installed by `./install.sh` ([ADR-001](../foam/decisions/ADR-001-host-tools-vs-kit.md)).
Prefer the Nix companion ([ADR-008](../foam/decisions/ADR-008-graphify-code-graph.md)):

```nix
cda.aitools.graphify.enable = true;           # exports CDA_GRAPHIFY=1
cda.aitools.graphify.installMethod = "auto";  # nix package, else uv
```

Manual: `uv tool install graphifyy` then `graphify install`.
`./scripts/doctor.sh` reports `graphify` on `PATH` and `CDA_GRAPHIFY`.

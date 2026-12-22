# Third-party skills and assets

Vendored into this kit for offline install via `install.sh`. Re-sync from upstream
when updating. Pins recorded on 2026-10-07.

| Asset | Upstream | License | Pinned commit |
| ----- | -------- | ------- | ------------- |
| `skills/design/cda-design/modes/taste.md` | [Leonxlnx/taste-skill](https://github.com/Leonxlnx/taste-skill) (`skills/taste-skill`) | See upstream repo | `e3c92037548e3e49bea8e6b906c99a8549654e71` |
| `skills/design/cda-design/modes/audit.md` | [vercel-labs/agent-skills](https://github.com/vercel-labs/agent-skills) (`skills/web-design-guidelines`) | See upstream repo | `063bee94c3f4df8453406c830b0a7df0f2860278` |
| `skills/design/cda-design/brands/*` | [VoltAgent/awesome-design-md](https://github.com/VoltAgent/awesome-design-md) (`design-md/…`) | See upstream repo | `13be5c05c63be24b57581162364167028020f043` |
| `skills/tools/cda-floorplan/` | [haydenschmitty/floorplan](https://github.com/haydenschmitty/floorplan) (`skills/floorplan/`, tag `floorplan--v0.3.0`) | MIT | `2287cc1a2bb4260ec7b8fd8dde45f40599e596b4` |

Vendored bodies are mode files of the `cda-design` router skill. On
re-vendor: copy upstream content into `modes/taste.md` / `modes/audit.md` and
drop the upstream frontmatter (only `cda-design/SKILL.md` carries one).
Kit-authored modes: `modes/brand.md`, `modes/bold.md`.

## Adapted / inspired (re-authored, not vendored verbatim)

These skills were re-written to fit the kit; the ideas and some wording come from
the upstreams below (MIT unless the table says otherwise). See [`PHILOSOPHY.md`](PHILOSOPHY.md) for what each
contributed. Some are archived ([`archive/skills/`](archive/skills/README.md)); the credit stays.

| Upstream | License | Adapted into |
| -------- | ------- | ------------ |
| [mattpocock/skills](https://github.com/mattpocock/skills) | MIT | `cda-tdd`, `cda-diagnose`, `cda-grill`, `cda-prototype`, `cda-retro`, `cda-wizard`, `cda-writing`, `cda-codebase`, `cda-architecture`, `cda-standards`; pipeline ideas in `cda-explore`, `cda-triage`, `cda-dev`, `cda-foam` |
| [DietrichGebert/ponytail](https://github.com/DietrichGebert/ponytail) | MIT | `cda-kiss` (+ hooks), `cda-kiss-audit` (+ shortcut debt ledger from `ponytail-debt`), and the leanness lens in `cda-review` / `cda-dev`. Base v5.2.0 (`2961b52`); later ports: `5c5ad8a` (map name filter), `f7bfbb9` (map buffer), `ebd8654` (UTF-8 stdin), `67a1601` (Cursor `additional_context` evidence) |
| [ayghri/i-have-adhd](https://github.com/ayghri/i-have-adhd) | MIT | `rules/02-adhd-output.md` (reply shape, always-on via `CLAUDE.md` or pasted into Cursor Rules for AI) |
| [rtk-ai/rtk](https://github.com/rtk-ai/rtk) | Apache-2.0 (the part used) | `rules/04-terse-output.md` (idea of the terse-output directive; own wording) |
| [Citability/claude-code-adhd-skills](https://github.com/Citability/claude-code-adhd-skills) | MIT | `cda-standing` (extended to every project) |
| [onion-42/nadja-public-claude-skills](https://github.com/onion-42/nadja-public-claude-skills) | MIT | `cda-goal`, `cda-reflect`, `cda-nopanic`; the anti-loop rule in `cda-kiss` (from `step-back`) |
| [mohitagw15856/pm-claude-skills](https://github.com/mohitagw15856/pm-claude-skills) | MIT | `cda-where`, `cda-overwhelm`, `cda-hyperfocus`, `cda-body-double`, `cda-unstuck` (made evidence-first) |

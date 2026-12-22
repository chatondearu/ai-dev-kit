# Archived skills

Moved out of `skills/` on 2026-12-22 (#763): no kept skill, rule, agent, prompt, hook, script
or operator doc referenced them. `install.sh` does not link them and removes the links an
earlier run left. Credits stay in [`THIRD_PARTY.md`](../../THIRD_PARTY.md).

| Skill | From | Only referenced by |
| ----- | ---- | ------------------ |
| `cda-standards` | `quality/` | nothing |
| `cda-wizard` | `quality/` | nothing |
| `cda-nopanic` | `productivity/` | nothing |
| `cda-hyperfocus` | `productivity/` | nothing |
| `cda-where` | `productivity/` | `cda-hyperfocus` (archived) |
| `cda-goal` | `productivity/` | `cda-where` (archived) |
| `cda-standing` | `productivity/` | `cda-unstuck` (archived) |
| `cda-unstuck` | `productivity/` | `cda-standing` (archived) |
| `cda-overwhelm` | `productivity/` | `cda-unstuck` (archived) |
| `cda-body-double` | `productivity/` | `cda-overwhelm` (archived) |

Restore one: `git mv archive/skills/<name> skills/<category>/<name>`, add it to
[`skills/README.md`](../../skills/README.md), drop its row here, re-run `./install.sh`.

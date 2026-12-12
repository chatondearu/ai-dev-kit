# Per-client files

What `cda-onboard` may read or write for each agent CLI. Source: `install.sh`
(`skill_dir_for`) and `cdamux/docs/client-parity.md` § Kit. A client without a row is
reported `unsupported`: never guess its files.

`audit` only reads the skills directory (is `cda-dev` linked?). The other columns are for
`enable` recipes.

| Client | Skills directory | Rules | Settings / MCP |
| ------ | ---------------- | ----- | -------------- |
| claude | `${CLAUDE_CONFIG_DIR:-~/.claude}/skills` | `CLAUDE.md` (kit: `rules/`), project `AGENTS.md` | `settings.json`, project `.claude/settings.json`, `.mcp.json` |
| cursor | `${CURSOR_HOME:-~/.cursor}/skills` | Settings → Rules (manual paste), project `.cursor/rules/` | `hooks.json`, `.cursor/mcp.json` |
| opencode | `${XDG_CONFIG_HOME:-~/.config}/opencode/skills` | project `AGENTS.md` | `opencode.json` |
| codex | none (`install.sh` links no skills for it) | project `AGENTS.md` | `${CODEX_HOME:-~/.codex}/config.toml` |
| antigravity | `${GEMINI_HOME:-~/.gemini}/config/skills` | project `AGENTS.md` | `config/hooks.json` |

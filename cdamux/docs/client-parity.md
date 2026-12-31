# Client parity — cdamux and the kit per agent CLI

What each supported client gets from cdamux and the kit, with the code that implements
it and the client mechanism used. Audit of 2026-12-07 (owner: "no functional gap between
the CLIs"), reorganised per adapter by ADR-030 (#705). Clients: `claude` (Claude Code),
`cursor` (`cursor-agent`, `agent`), `grok` (Grok Build), `opencode`, `codex` (OpenAI Codex
CLI), `antigravity` (`agy`), `factory` (Factory `droid`), `gemini` (Gemini CLI), `acp` (any
Agent Client Protocol CLI), `pi` (configured slot only). Product names:
`crates/cdamux-core/src/client_name.rs`.

## Adapters at a glance (ADR-030)

One row per adapter: `crates/cdamux-core/src/adapter/<client>.rs`, registered in `ADAPTERS`
(`adapter/mod.rs`), looked up with `adapter::get(<product name>)`. Cells name what the
adapter itself provides; the sections below detail each client.

| Adapter | Spawn (first prompt) | Resume | Hooks | Stream (`parse`, print mode) | Native sandbox flag | Usage unit |
| ------- | -------------------- | ------ | ----- | ---------------------------- | ------------------- | ---------- |
| `claude` | positional, pre-assigned `--session-id` | `--resume {id}` | `cdamux-hooks wire claude` (`SessionStart`, `Stop`, `PreToolUse`, …) | `-p --output-format stream-json` | `sandbox.enabled` (rendered, not written: #741) | `usd`, `source: result` |
| `cursor` | positional | `--resume={id}` | `cdamux-hooks wire cursor` | none | none | none |
| `grok` | positional | `--resume {id}` | rendered `home/hooks/cdamux.json` | none | none (`--sandbox off`, cdamux sandbox only) | none |
| `opencode` | `--prompt` | `--session {id}` | plugin `opencode-subagent.js` + guard plugin | none | none | none |
| `codex` | positional | `resume {id}` | `cdamux-hooks wire codex` | `exec --json` | `--sandbox workspace-write` (rendered, not on the line: #741) | `tokens` → `usd`, `source: estimate` |
| `antigravity` | `-i` | `--conversation {id}` | named hook `cdamux` | none | none | none |
| `factory` | `droid exec -o stream-json --auto <tier>` | `droid -s {id}` | not rendered yet | `-o stream-json` | `sandbox.mode` (not typed: #741) | `credits`, `source: result` |
| `gemini` | `-i` | `--resume {id}` | `SessionStart`, `BeforeTool`, `AfterTool`, `SessionEnd` (rendered, not written: #741) | `-p … --output-format stream-json` | `--sandbox` (on the line under `--guard=sandbox`) | `tokens` → `usd`, `source: estimate` |
| `acp` | `cdamux acp run` bridge (`session/prompt`) | not in v1 | none (stream only) | `session/update` | none (generic plan) | `usd` or `tokens`, `source: result` |
| `pi` | none | none | none | none | none | none |

The trait (`AgentAdapter`) is: `name`, `config` (the `[agents.<name>]` slot), `capabilities`
(`Caps`), `model_opt`, `session_id_arg`, `prompt_arg`, `resume`, `spawn`, `parse` (one
print-mode line → events), `hook` (one hook payload → events), `detect` (version / key
check: why a worker cannot run now), `sandbox` (launch command under the cdamux sandbox
with native flags stacked inside), `tier_flags` and `print_cmd`. Every method but `name`
and `config` has a neutral default, so an adapter only fills in what its client has. The
`match` sites on a client name and the per-client guard list are gone (ADR-030 decision 1, #697).
`usage` has no method of its own: `parse` returns the `usage` event with the rest of the
turn (`docs/events.md`, `usage` and cost).

### Add a client

1. **Name.** Add the product name to `client_name.rs` (`normalize`, the known list, aliases);
   it is persisted, so an existing name never changes (ADR-011 §1).
2. **Slot.** Add `pub <name>: Option<AgentEntry>` to `AgentsConfig` (`lib.rs`) and its default.
   A client with no fixed name needs none: use `client = "acp"` in a free `[agents.<name>]`
   block (see `acp` below).
3. **Adapter.** Create `adapter/<name>.rs` with `pub struct <Name>;` and `impl AgentAdapter`:
   `name`, `config` and, as the client allows, `prompt_arg`, `resume`, `print_cmd`, `parse`,
   `hook`, `detect`, `sandbox`. Register it in `ADAPTERS` (and its `mod`) in `adapter/mod.rs`.
4. **Tiers.** Add `<client><TAB><tier><TAB><flags>` rows (`small`, `medium`, `large`, `xxl`)
   to `skills/core/cda-dev/config/tiers.tsv`; mark unverified rows as such.
5. **Tests.** A golden test of `spawn`, `resume` and `tier_flags`, and a fixture stream
   through `parse` giving the expected `agent.turn`, `tool.call`, `usage`, `agent.exit`
   (unknown lines must give no event).
6. **Docs.** One row in the table above and a section below; a client that reports tokens
   only gets its model into `prices.tsv` (`docs/events.md`).

A client that speaks ACP needs none of this: write `[agents.<name>] client = "acp"`,
`command = "<cli> <acp args>"`.

Legend: **yes** supported · **partial** works with a documented limit · **no** missing ·
n/a the client has no such mechanism.

Client mechanisms checked against the official docs on 2026-12-07: Codex
`learn.chatgpt.com/docs/hooks.md`, Antigravity `antigravity.google/docs/hooks.md` and
`/permissions.md`, opencode v1 plugin docs (repo `docs/v1/content/plugins.mdx`; the live
site documents v2). cursor.com docs now redirect to docs.grok.com: the Cursor rows rest
on the payloads seen live (#445) more than on docs.

## Hooks (`cda-hook`, wired by `cdamux-hooks wire`)

| Feature | claude | cursor | opencode | codex | antigravity |
| ------- | ------ | ------ | -------- | ----- | ----------- |
| Session start: id capture (ADR-009) + idle | yes `SessionStart` → `cda-hook session-start` | yes `sessionStart` | yes plugin `session.created` (main session) | yes `SessionStart` (`session_id`) | yes `SessionStart` (`conversationId`) |
| Prompt submit → working / `turn: running` | yes `UserPromptSubmit` | partial `beforeSubmitPrompt` (print mode may skip it; pre-exec hooks also mark running) | partial plugin `session.status` busy → working, no `turn` | yes `UserPromptSubmit` | yes `PreInvocation` |
| Turn end → idle / `turn: ended` | yes `Stop` | yes `stop` | partial `session.idle` → idle, no `turn` | yes `Stop` | yes `Stop` (+ `PostInvocation` idle) |
| Session end → `turn: exited` | yes `SessionEnd` | yes `sessionEnd` | no (`session.deleted` only ends children) | yes `SessionEnd` (client caps its timeout at 3 s) | n/a (no end event) |
| Permission prompt → `needs_input` | yes `PermissionRequest`, `Notification` permission_prompt | n/a (no permission hook; pane heuristic) | no | yes `PermissionRequest` | no |
| Pre-tool hook → stuck detector `tool` line (ADR-023 6b) | yes `PreToolUse` | yes `postToolUse` | **yes (this change)** plugin `tool.execute.before` | **yes (this change)** `PreToolUse` | no — see card `agy-stuck-feed` |
| Sub-agent ledger (`docs/subagents.md`) | yes `SubagentStart/Stop` → `cda-hook subagent claude` | yes `subagentStart/Stop` → `cda-hook subagent cursor` | yes child sessions: plugin `opencode-subagent.js` → `cda-hook subagent opencode` | no (client has `SubagentStart/Stop`) | n/a |

Code: `cdamux-hooks` `wire_claude`, `wire_cursor`, `wire_antigravity`, `wire_codex`,
opencode plugin link (`OC_PLUGIN`); event map `cdamux/crates/cda-hook/src/status.rs`
`mapped`; tool line `ledger.rs` `log_tool_call` (shared by `status` and
`subagent opencode`).

Both Claude and Codex `PreToolUse` run behind a shell test (`[ -z "$CDAMUX_AGENT_ID" ] ||
…`): no hook process per tool call of a session cdamux did not spawn. Codex asks the user
to trust a new or changed hook in `/hooks` before it runs (hash-bound), so after
`cdamux-hooks wire codex` the operator approves the hooks once in Codex.

## Delivery (inbox, wake, say)

| Feature | claude | cursor | opencode | codex | antigravity |
| ------- | ------ | ------ | -------- | ----- | ----------- |
| Wake line typed only at rest (`msg.rs` `wake_plan`, ADR-018) | yes (`turn` reliable) | yes (`turn` written) | partial (no `turn`: status + pane quiet) | yes (`turn` written) | yes (`turn` written) |
| Presence hold (#493) | yes (per pane, client-agnostic) | yes | yes | yes | yes |
| Turn-end hand-over of bodies (Stop block) | yes `decision: block` | partial `followup_message` digest, agent runs `msg read --ack` | no | partial digest as `additionalContext` on `Stop` (unverified for Codex `Stop`) | no |
| Prompt-submit injection | yes bodies (worker / wake turn), digest line otherwise | no (Cursor cannot inject on `beforeSubmitPrompt`) | no | partial unacked digest | no |
| Orchestrator `turn_kind` gating (#494, ADR-023 rules 2–3) | yes | n/a (Claude-only by design) | n/a | n/a | n/a |
| `say` drain at turn end (`docs/say.md`) | yes `Stop` | partial `stop` (not while a followup runs) | **yes (this change)** `session.idle` | yes `Stop` | yes `Stop` |
| Events feed reply of an orchestrator (`recordReply` → `cdamux events reply`) | yes | yes | no | yes (Claude-shaped `Stop`) | partial (`Stop` payload is camelCase: `transcriptPath` not read) |

Gaps: card `inbox-handover-non-claude`.

### Idle worker detection

The unread repeat and alert are the same for every client. Idle detection
([architecture.md](architecture.md)) reads the record's `status` and `turn` and tmux's pane
idle time, so what it sees depends on the hooks:

| Client | What idle detection sees |
| ------ | ------------------------ |
| claude, codex, antigravity, grok | Turn end (`turn: ended`, status `idle`) then a quiet pane. An interrupted turn fires no turn-end hook: `turn` stays `running`, left to the stuck detector |
| cursor | Same, as far as its hooks fire (print mode may skip the prompt hook) |
| opencode | Status `idle`, no `turn`. A `working` status on a silent pane is reported too |
| acp, factory, gemini, any client with no turn hook | The quiet pane only: status is absent or stale, so a long silent tool call is reported as idle |
| all | Not the client's own background tasks, and not a permission dialog while `turn` is `running` |

Headless `cdamux run` agents are not workers: the run's silence watchdog covers them.

## Worker boundary (ADR-028), launch flags

Every client runs under one cdamux sandbox: `cdamux worker spawn --guard=sandbox`, the
default since #688 (ADR-028 supersedes ADR-019). No client is refused for lack of a guard
and `--unguarded` is gone. `--guard=text` keeps the ADR-019 text guard for one release,
for Claude only. The rows below describe the per-client rendering; the text-guard cells
(`cda-hook codex-guard`, `agy-hook`, the Cursor hook guard) are the history of what the
sandbox replaced and are deleted from the code.

| Feature | claude | cursor | opencode | codex | antigravity |
| ------- | ------ | ------ | -------- | ----- | ----------- |
| Worker spawn (default `--guard=sandbox`, `worker.rs`) | sandboxed | sandboxed | sandboxed | sandboxed | sandboxed |
| Allowlist rendered per worker | yes `--permission-mode dontAsk --settings <host>.json` (`worker.rs` `with_worker_permissions`) | no | no | yes: own `CODEX_HOME` (`with_codex_boundary`): `-a never`, `PreToolUse` `cda-hook codex-guard` (Claude allow/deny rules, literal lines, `onFailure: "block"`) + sandbox profile `cdamux_worker` | no |
| Push guard (own branch only) | yes `PreToolUse` guard in the rendered settings | opt-in only, **best effort, not a boundary**: `cda-hook status` judges shell commands with the push guard in-process (arguments in `settings/<host>.guard.json`), `deny` + exit 2; also denies MCP, secret-dir reads; the worker can disarm it | no | yes: git / gh never leave the sandbox; `cdamux worker push|fetch|pr-create` (`worker_git.rs`) run a hardened git on `worker/<run>+<name>/<name>` (or an earlier spawn's `worker/<run>/<name>`) only | no |
| Writes confined to the worktree | `Edit` rule only (Bash can write anywhere) | no | no (no OS sandbox in opencode; tool-level `edit` / `external_directory` only) | yes: OS sandbox (`:workspace`, own temp dir, own gitdir / objects / branch ref) + apply_patch paths checked by the guard | no |
| Secret reads denied | `Read` denies (Bash not filtered) | best effort | no | yes: profile `filesystem` `deny` (Seatbelt) + guard word check | no |
| `--web` | yes adds `WebSearch` / `WebFetch` to `allow` | per process: `GROK_WEB_FETCH=1` and `--allow WebFetch(*)` / `--allow WebSearch` (not written to `~/.grok` or `cli-config.json`), and the sandbox proxy opens to any host. Without it: `--disable-web-search`, `GROK_WEB_FETCH=0` | **refused** | yes: `web_search = "live"` + sandbox network on (default: disabled, off) | **refused** |
| `--planner` (`gh issue create`) | yes: `Bash(gh issue create *)` + `--issue-create` to the guard (amendment 2026-12-11 (b)) | **refused** | **refused** | **refused** | **refused** |
| Writer forms: `foam-board.sh` by kit / skills path, `rm` of untracked worktree files, scratch `--body-file` under `/tmp` / `$CDAMUX_HOME` (amendment 2026-12-11 (b)) | yes: allow rules + `cda-hook push-guard` forms (`--cdamux-home=`) | no | no | partly: `codex-guard` shares those forms and reads the Claude allowlist (kit path only, no `--cdamux-home`) | no |
| `--unguarded` / `[agents.<id>] unguarded = true` | **gone** (ADR-028, #688): the flag no longer exists; an old `unguarded` key in `config.toml` or on an agent record is ignored. Run in the sandbox (`--guard=sandbox`, the default) | gone | gone | gone | gone |
| `[worker.projects."<path>"] allow` (command prefix opt-in, `worker_optin.rs`) | yes: two allow rules per prefix + `--allow=` to the guard | no | no | no | no |
| `[worker.projects."<path>"] flake_refs` (remote refs for `nix flake metadata\|show`) | `--guard=text` only: `--flake-ref=` to the guard | not needed: no text guard (ADR-028) | same | same | same |
| Read forms of the text guard (ADR-019 amendment 2026-12-31 (b)) | guard and allow rules | the Cursor status guard shares the guard code, not the allow rules | not needed: sandbox | not needed: sandbox | not needed: sandbox |
| `--account <label>` / `[agents.claude.accounts]` (`account.rs`, PRD-513) | yes `env CLAUDE_CONFIG_DIR=<dir>` in front of the launch command, after the boundary is rendered; recorded as `account` on the agent doc, kept by restore | refused | refused | yes links the account home's `auth.json` into the worker's own `CODEX_HOME` (`[agents.codex.accounts]`); no file login: refused | refused |
| rtk (ADR-019 rtk amendment; Grok: as codex) | yes: the push guard (`--settings=`) judges an `rtk` line as the argv it runs, against the worker rules, and rewrites a covered command to `rtk …` | not wired (refused worker client) | not wired (refused worker client) | not wired: `codex-guard` refuses `rtk` | not wired (refused worker client) |
| `--tier` / `--model` (`tiers.rs` :46) | yes `--model` (+ effort) | yes `--model` | yes `-m` (rows unverified) | yes `-m` (rows unverified) | yes `--model` (slug carries the effort; unverified) |
| Restore keeps the boundary (`restore.rs` `guarded`); spawn branch pinned on the agent doc (`branch`): refused when the record has none (spawn a new worker) or `HEAD` is on another branch (switch it back). Also applies to `grok` | yes, pinned | same refusal rule (opted in: `--trust` + guard file), pinned | same refusal rule | yes (re-renders `CODEX_HOME`, `codex resume {id}`), pinned | same refusal rule |

### `--guard=sandbox` on Linux (bubblewrap, ADR-028, #686)

Same `BoundaryPlan` as Seatbelt, rendered by `BoundaryPlan::bwrap()`: `--die-with-parent
--unshare-all` (no `--share-net`), the read set `--ro-bind-try`, the write set `--bind-try`, the
broker socket through the bound run dir. The CONNECT proxy and the local credential service are
loopback TCP ports, empty in the new namespace: the supervisor relays each to a Unix socket
(`run/fwd/<port>.sock`) and `cdamux worker sandbox-fwd` listens on `127.0.0.1:<port>` inside
before starting the client (fails closed). Spawn probes `bwrap --unshare-user --ro-bind / / true`
and refuses with the fix (`kernel.apparmor_restrict_unprivileged_userns=0` on Ubuntu 24.04) when
it fails. Known gap vs Seatbelt: a read-only path that does not exist yet (e.g. `.claude/` in the
worktree) can still be created by the client; bwrap cannot deny the creation of a missing path.
Native client flags: #687. Live check: owner command in the PR.

What is bound follows how the host resolves its `PATH` (`exec_view.rs`), with no
need for a distro-specific rule: the system roots (`/usr`, `/bin`, `/sbin`, `/lib*`, `/etc`, `/nix`,
`/run/current-system` when present), the toolchain dirs, the install roots of the client and the build tools (npm prefix,
`~/.local/share`, `/opt`), and Homebrew's `Cellar`, `opt` and `lib`. Symlinks on the way that
the namespace lacks (`~/.nix-profile`, `~/.local/bin` links) are recreated with
`--symlink`, only toward targets already bound; missing paths are skipped. A root holding a
Every root derived from `PATH` or a link must pass `exec_view::Policy`: never `$HOME`, a
secret or private dir, `$CDAMUX_HOME`, `/run`, `/tmp`, `/var/tmp`, `$XDG_RUNTIME_DIR`, their
ancestors or (`$HOME` apart) their content, nor anything resolved through the write set.
Spawn refuses a client found on `PATH` whose binary would stay unreadable.

The root is read-only. `cursor`, `factory`, `gemini` and `acp` set no config dir, so they get
an empty in-memory `$HOME`: their writes there succeed and never reach the host (not
live-checked with those clients).

### `claude` under `--guard=sandbox`: hosts and login

Without `--web` the proxy opens `api.anthropic.com`, `platform.claude.com` (first-run
connectivity check, OAuth token exchange and refresh), `console.anthropic.com` and
`statsig.anthropic.com`. The worker's `CLAUDE_CONFIG_DIR` is its own sandbox `home/`, and
`~/.claude` is unreadable there: the maintainer's login does not carry over. Give the
worker one of these (one line each; without either the client stops at its login screen):

- **Subscription** (Pro, Max, Team or Enterprise): run these yourself, outside any worker.
  `claude setup-token` prints a one-year token and stores nothing; copy it into the file.

  ```sh
  claude setup-token
  install -d -m 700 "${CDAMUX_HOME:-${XDG_STATE_HOME:-$HOME/.local/state}/cdamux}/keys"
  install -m 600 /dev/null "${CDAMUX_HOME:-${XDG_STATE_HOME:-$HOME/.local/state}/cdamux}/keys/claude-oauth"
  ${EDITOR:-vi} "${CDAMUX_HOME:-${XDG_STATE_HOME:-$HOME/.local/state}/cdamux}/keys/claude-oauth"
  ```

  It reaches the client as `CLAUDE_CODE_OAUTH_TOKEN`. A file readable by group or others
  is refused. **The sandboxed worker can read the token** (its environment), an accepted
  risk (ADR-028 amendment 2026-12-23). `--account` is refused under `--guard=sandbox`.
- **API key**: `$CDAMUX_HOME/keys/claude`, passed as `ANTHROPIC_API_KEY`. Ignored when
  `keys/claude-oauth` exists (the key would take precedence inside the client).

Only Claude workers get either. A token exported in the pane is not passed.

Before the client starts, the supervisor seeds the worker's config dir so no first-run
screen is shown: `hasCompletedOnboarding` (theme, login), folder trust of the worktree and
the main checkout, approval of the API key, and `theme` in the rendered settings. Folder
trust (`projects.<path>.hasTrustDialogAccepted`) is documented by Claude Code. The
onboarding key (`hasCompletedOnboarding`) and the key-approval key
(`customApiKeyResponses`) are **not documented by Claude**: a release can change them and
bring the screens back. Checked live on neo-nix on 2026-12-23 with a subscription token (a
sandboxed worker started unattended with `keys/claude-oauth`). API key only, and restore
with a token, are not live-checked.

### `grok` (Grok Build) — cdamux OS sandbox (ADR-019 amendment 2026-12-08 (c))

A new agent id. `cursor` runs inside the same sandbox with `--trust` and, unless `--web`,
`--disable-web-search`. `grok` workers run under Seatbelt (macOS) or bubblewrap (Linux,
`--guard=sandbox`).

| Feature | grok |
| ------- | ---- |
| Spawn / restore | `<cdamux> worker sandbox-run <host> -- grok --sandbox off --permission-mode dontAsk --no-auto-update [--disable-web-search] [prompt]`; resume `grok --resume {id}`; version gate ≥ 2.0.13; refused without `$CDAMUX_HOME/keys/grok` |
| Allowlist | Grok `dontAsk` + the Claude template's `Bash(…)` rules (`home/config.toml`), PreToolUse guard (`cda-hook codex-guard`, `failClosed`) |
| Own branch only | git has no network; `cdamux worker push|fetch|pr-create` through the broker |
| Writes | Seatbelt (`sandbox_profile.rs`): worktree, own `GROK_HOME`, own temp dir, own git entries; config / hooks / trust / project agent dirs read-only |
| Secrets | unreadable: the Codex list + `~/.grok`, `~/.cursor`, `~/.claude`, `~/.config/cursor`, cdamux records / keys / other sandboxes, SSH agent socket, keychain; the dedicated `XAI_API_KEY` is readable |
| `--web` | proxy allows any host name; web search / fetch on (default: Grok domains only, both off) |
| Status hooks | rendered `home/hooks/cdamux.json` → broker → `cda-hook status` / `session-start` (`sessionId`); plain sessions: `cdamux-hooks wire grok` (`$GROK_HOME/hooks/cdamux.json`) |
| Not verified live | `--disable-web-search` help text checked on grok 2.0.15 (drops search and fetch). A live sandboxed `grok` fetching a page was not run |

### `acp` — any Agent Client Protocol CLI (ADR-030)

| Feature | acp |
| ------- | --- |
| Config | free `[agents.<name>] client = "acp"`, `command = "<cli> <acp args>"`, optional `domains` |
| Spawn | `<cdamux> acp run --prompt-file <file> -- <cdamux> worker sandbox-run <host> -- <command>` (`adapter/acp.rs`, `acp_run.rs`); the bridge is outside the sandbox, the CLI inside |
| Delivery | a wake line (ADR-018) typed into the pane is read by the bridge and sent as one `session/prompt` turn; no hook hand-over |
| Boundary | the generic `--guard=sandbox` plan, no native flags; network: `domains`, else any host; no dedicated key file |
| Permission requests | allowed inside the worktree, denied elsewhere or without a path (`docs/events.md`) |
| Events | `tool.call`, `usage`, `agent.turn` per turn; `agent.exit` when the agent ends |
| Capabilities | `loadSession`, `fork`, `resume`, `image` of the `initialize` response, stored as `acp` on the agent record |
| Restore, `--tier`, `--account` | not in v1 |
| Live check | see the PR of #701 |

### `opencode` (v2) — cdamux OS sandbox (ADR-019 amendment 2026-12-08 (d), ADR-028)

`with_opencode_boundary` (reached through `AgentAdapter::sandbox`; its version and key
check is `AgentAdapter::detect`) renders the worker; under `--guard=sandbox` it runs like
every other client. The owner's live check
(`cargo test -p cdamux-core opencode_live_check -- --ignored --nocapture`) is still the
way to verify a new opencode version.

| Feature | opencode (rendered) |
| ------- | ------------------- |
| Spawn | `<cdamux> worker sandbox-run <host> -- opencode --standalone [--prompt …]`; version gate ≥ 2.4.6 and `$CDAMUX_HOME/keys/opencode` (`ANTHROPIC_API_KEY`) once guarded |
| Allowlist | guard plugin `guard/opencode-plugin/` (`execute.before`: shell → `cda-hook codex-guard`, web only with `--web`, unknown tools rejected); config `permissions` `*` = deny first, `policies` deny `external_directory` / web |
| Own branch only | as `grok`: no network git; `cdamux worker push|fetch|pr-create` through the broker |
| Writes / secrets | the `grok` Seatbelt profile; `guard/` (config, plugin) and `home/config` extension dirs read-only; `~/.config/opencode`, `~/.local/{share,state}/opencode`, `~/.cache/opencode` unreadable |
| `--web` | proxy any host; webfetch / websearch allowed (default: `api.anthropic.com` only) |
| Status hooks | the plugin maps `session.created` / `session.status` busy / `session.idle` / `permission.asked` to `cda-hook session-start` / `status` through the broker |
| UNVERIFIED | `--version` format, v2 log / cache paths, `permissions` order, `policies` in a config file, plugin shape and throw-rejects, standalone loopback bind, TUI `-m` |

### `antigravity` (`agy`) — cdamux OS sandbox (ADR-019 amendment 2026-12-08 (e), ADR-028)

`with_antigravity_boundary` (reached through `AgentAdapter::sandbox`; its version and key
check is `AgentAdapter::detect`) renders the worker; under `--guard=sandbox` it runs like
every other client. The owner's live check
(`cargo test -p cdamux-core antigravity_live_check -- --ignored --nocapture`) is still the
way to verify a new `agy` version.

| Feature | antigravity (rendered) |
| ------- | ---------------------- |
| Spawn | `<cdamux> worker sandbox-run <host> -- agy [-i …]` with `HOME` = the sandbox `home/`; version gate ≥ 1.5.16 and `$CDAMUX_HOME/keys/antigravity` (`GEMINI_API_KEY`) once guarded |
| Allowlist | `PreToolUse` `.*` → `cda-hook agy-hook` (run_command → `cda-hook codex-guard`, unknown tools denied); `settings.json` `strict` + the Claude `Bash(…)` rules as `command(…)`, `mcp(*)` denied |
| Own branch only | as `grok`: no network git; `cdamux worker push|fetch|pr-create` through the broker |
| Writes / secrets | the `grok` Seatbelt profile; `~/.gemini/config`, settings, `~/.agents`, the worktree's `.agents` / `.gemini` read-only; the user's `~/.gemini` unreadable |
| `--web` | proxy any host; `read_url(*)` allowed, hook allows web tools (default: Gemini API + client services hosts only) |
| Status hooks | named `cdamux` hook → broker → `cda-hook session-start` / `status` (SessionStart, Pre/PostInvocation, Stop) |
| UNVERIFIED | `--version` format, `HTTPS_PROXY`, API host, hook failure behaviour, tool arg names, `.agents` / `trustedWorkspaces`, keyring, `HOME` writes, `strict` prompting |

### `factory` (Factory `droid`) — adapter, #703 (ADR-030)

New persisted client name `factory` (alias `droid`), additive to ADR-011 §1. Fixture-tested;
no live run: `droid` is not on the maintainer host, so the live acceptance (one worker turn
under the sandbox) is an `ask` to the maintainer.

| Feature | factory |
| ------- | ------- |
| Spawn / resume | `droid exec -o stream-json --auto <tier> "$(cat <prompt file>)"` (tier flags go after `exec` when a prompt file is given; otherwise and on resume they stay where typed); resume `droid -s {id}`; no `-w` (cdamux owns the worktree) |
| Tiers | `--auto`, `-m` and `--reasoning-effort` per tier (`tiers.tsv`); unverified |
| Stream | `system` → `agent.turn`, `message` → `agent.turn`, `tool_call` → `tool.call`, `tool_result` with `isError` → `tool.call` (`decision: error`), `completion` → `usage` + `agent.exit` |
| Usage | `usage.factory_credits` (also under `result.usage`) → `unit: credits`, `source: result` |
| Sandbox | `--guard=sandbox` only; native `sandbox.mode` is not typed until #741; dedicated key in `$CDAMUX_HOME/keys/factory` (`FACTORY_API_KEY`); domains `*.factory.ai`, `api.workos.com` (inferred) |
| Hooks | not rendered yet: reuse of the Claude renderer needs a live `droid` to confirm its settings path |

### `gemini` (Gemini CLI) — adapter, #704 (ADR-030)

New persisted client name `gemini` (alias `gemini-cli`), additive to ADR-011 §1; Antigravity
keeps its own slot. Fixture-tested; the live run (one worker turn, the stacked sandbox) is
owned by #741 and needs `gemini` on the host. ACP stays the fallback for a Gemini CLI too old
for the hooks or `stream-json`.

| Feature | gemini |
| ------- | ------ |
| Spawn / resume | `gemini -i "$(cat <prompt file>)"`; resume `gemini --resume {id}` |
| Tiers | deprecated rows (use `antigravity`): `-m gemini-2.5-flash` (small, medium), `-m gemini-2.5-pro` (large, xxl); unverified |
| Print mode | `gemini -p "$(cat f)" --output-format stream-json <tier flags>` |
| Stream | `init` → `agent.turn` (start), assistant `message` → `agent.turn` (end), `tool_use` → `tool.call`, `tool_result` → `tool.call` (`phase: result`), `result` → `usage` + `agent.exit` |
| Hooks | `SessionStart` → `agent.status` working, `SessionEnd` → idle, `BeforeTool` / `AfterTool` → `tool.call` with the broker's `decision`; settings block rendered and tested, not written into Gemini's settings until the live check (#741) |
| Usage | `result.stats` tokens (`input_tokens` minus `cached`) → `unit: tokens`, `source: result`; the log prices it as `usd`, `source: estimate` when the model is in `prices.tsv` |
| Sandbox | `--guard=sandbox`: the cdamux sandbox with ` -- gemini --sandbox` and `GEMINI_SANDBOX=docker\|podman\|sandbox-exec` from `CDAMUX_GEMINI_SANDBOX` (default `docker`) |

### Native client sandbox flags — `--guard=sandbox`, rendered only (#687)

`crates/cdamux-core/src/client_sandbox.rs`: pure renderers, stacked inside the cdamux
sandbox (ADR-028, the default since #688). Whether a native sandbox nests inside the
cdamux one is **not** claimed: every result is a live check owned by #741.

| Client | Native flag | Rendered form | Date | Result |
| ------ | ----------- | ------------- | ---- | ------ |
| codex | `--sandbox workspace-write` | `codex_flags()` → `--sandbox workspace-write`; not on the launch line (it stays `--sandbox danger-full-access` under the outer profile) | 2026-12-19 | live check pending (#741) |
| claude | `sandbox.enabled` | `claude_settings()` → `{"sandbox":{"enabled":true}}` in the settings file; not written yet | 2026-12-19 | live check pending (#741) |
| factory (droid) | `sandbox.mode` (audit §5.2; value unverified) | `factory_settings()` → `{"sandbox":{"mode":"workspace-write"}}`; spawn path since #703, flag not typed | 2026-12-19 | live check pending (#741) |
| gemini | `--sandbox` | `gemini_flags()` → `--sandbox`; on the launch line under `--guard=sandbox` (`gemini_sandbox`, #704): ` -- gemini --sandbox` with `GEMINI_SANDBOX=docker\|podman\|sandbox-exec` from `CDAMUX_GEMINI_SANDBOX=docker\|podman\|seatbelt` (default `docker`) | 2026-12-20 | live check pending (#741, and `gemini` on the host) |

Wired for Claude under `--guard=sandbox` (`with_sandbox_guard`): 15 extra `deny` patterns
(`DENY_PATTERNS`: network tools, remote shells, wide `rm` / `chmod`, raw disks, `gh api`,
`gh auth`, `gh repo delete`) and `Write` allows for the report and the commit message in the
sandbox's own temp dir (`<sandbox>/tmp/report.md`, `commit-msg.txt`, inside the write set;
the 13 `Write` denials of the audit were these files outside the worktree).
The same settings file carries the status hooks (`<cdamux> worker broker-hook
status|session-start`, through the broker; no guard hook). Without them a sandboxed Claude worker
never wrote `turn`, so `msg send` stayed `scheduled` and no wake line was typed (#1091). A nested
`claude -p` gets no `--settings`, hence no hooks. Workers spawned before this need a respawn.

On Linux, a worker under the cdamux sandbox on a `worker/<run>+<name>/<name>` branch can write
that ref and reflog dir, its own alone, so that `git commit` works (ADR-019 amendment
2026-12-25). A `worker/<run>/<name>` worktree of an earlier spawn keeps its old mounts and
still cannot commit there: spawn a new worker.

`cdamux run --issue` agents get the same boundary as `worker spawn` (`--guard=sandbox`,
ADR-028), so no client is refused for lack of a text guard; the Claude-only rule of ADR-019
amendment 2026-12-07 (b) applies to `--guard=text` alone. A client whose sandbox cannot be
rendered is refused unless `ORCH_UNGUARDED=1`. The agents of `--mode pr-fix` and
`--mode headless` take the same path (#959). Run agents have no agent id yet, so
`--guard=sandbox` is refused for them: use `ORCH_GUARD=text` ([`run.md`](run.md)). Codex limits (amendment 2026-12-08 residuals): not run
live (Codex not installed on the build host); spawn / restore refuse `codex --version`
below `codex-cli 0.173.0` (hook `onFailure`); permission profiles are Beta; keyring logins
are not shared with the worker's `CODEX_HOME`; sandboxed tooling has no network or cache
dirs outside the worktree without `--web`, and its temp dir is `<CODEX_HOME>.tmp`; git
runs only inside the sandbox (network: `<cdamux> worker push [--force-with-lease]`,
`<cdamux> worker fetch`, `<cdamux> worker pr-create --title … --body-file …`, cdamux typed
by its absolute path; no `gh pr view|checks`); the helpers pin `GIT_DIR` /
`GIT_COMMON_DIR` to the spawn record, read the PR body through a no-follow descriptor
chain, and refuse a nested `.git`, a gitlink, a repo config key outside their allowlist or
an origin with several URLs / a pushurl; the sandbox env has no SSH / GPG agent socket and
cannot read `~/.git-credentials`, `~/.netrc`, `~/.config/git/credentials`; `--here` Codex
workers cannot commit; the TUI shows its restricted trust screen, where Enter never saves
trust. `cda-hook status` answers Cursor pre-exec events with no output
+ exit 1 ("hook failed, action proceeds" in the docs) unless it denies: never `allow`.
Why Cursor's hook guard is not a boundary: the worker can rewrite its agent record, the
guard file or `~/.cursor/hooks.json`, and the guard is no allowlist. Why the others have
none: opencode (v2.4.6 and v1.19.6, checked 2026-12-08) has no OS-level sandbox, only
tool-level `permissions` / `policies`, a fail-open plugin hook and best-effort shell path
inference, so writes outside the worktree (c), a guard the worker cannot disarm (d) and
secret reads (f) cannot hold: refused (ADR-019 amendment 2026-12-08 (b)); the cdamux OS
sandbox around it is rendered, not yet enabled (amendment (d), section above); Antigravity has only a global
`~/.gemini/antigravity-cli/settings.json` (rendered under a per-worker `HOME`, not yet
enabled: amendment (e), section above).

## Spawn, restore, Fleet

| Feature | claude | cursor | opencode | codex | antigravity |
| ------- | ------ | ------ | -------- | ----- | ----------- |
| `[agents.<id>]` slot (`lib.rs` `AgentsConfig`, `spawn.rs` `agent_entry`) | yes | yes | yes | yes (amendment 2026-12-08) | yes |
| First prompt on the command line (`worker.rs` `with_first_prompt`) | positional | positional | `--prompt` | positional | `-i` |
| Resume command (`restore.rs` `resume_command`) | `--resume {id}` (+ pre-assigned `--session-id`) | `--resume={id}` | `--session {id}` | `resume {id}` | `--conversation {id}` |
| Fleet Settings agent row (#498, `settings_form.rs` `agent_slot`) | yes | yes | yes | yes | yes |
| `cdamux doctor` PATH verdict (`main.rs`) | yes | yes | yes | yes | yes |
| Print mode (`launch.rs`, `AgentAdapter::print_cmd`) | `-p`, prompt on stdin | `-p --trust "$(cat f)"` | `run`, prompt on stdin | `exec --sandbox workspace-write … -`, stdin | `-p "$(cat f)"` then the tier flags |

`launch::launch` (ADR-031, slice 4 of #679) runs one agent for a role: client by
`--client-<role>` > `ORCH_AGENT_<ROLE>` > `ORCH_AGENT` > the parent session's client > the first
CLI on `PATH` (`resolve_client`, same order as `orch_resolve_agent`), tier flags from the
adapter, the boundary of `--guard` (`sandbox` by default; `ORCH_UNGUARDED=1` runs without one,
said on stderr), the trust preflight, an `agent.spawn` event, then the agent: the adapter's
`spawn` line in a tmux session through the replay runner (`Mode::Interactive`, the line
`worker spawn` types), or the print-mode line inline (`Mode::Print`) or in a pane
(`Mode::PrintInPane`).
`cdamux run` ([`run.md`](run.md)) is the caller: it launches each hop through the adapter of
the resolved client, so the rows above are the clients it can drive.

Card `cdamux-agent-codex`: slot, resume default, Settings row and doctor landed with the
Codex boundary (amendment 2026-12-08); the session id still comes from the `SessionStart`
hook of the user's wired hooks, copied into the worker's `CODEX_HOME`.

## Kit (install, rules, skills)

| Feature | claude | cursor | opencode | codex | antigravity |
| ------- | ------ | ------ | -------- | ----- | ----------- |
| Skills linked by `install.sh` (`skill_dir_for`) | `~/.claude/skills` | `~/.cursor/skills` | `~/.config/opencode/skills` | no (`~/.agents/skills` is opt-in, not wired for codex) | `~/.gemini/config/skills` |
| Skills via Nix (`flake.nix` `aiDevKit.tools` enum) | yes | yes | yes | no | yes |
| Global rules (`rules/*.md`) | yes `CLAUDE.md` assembled + linked | partial manual paste | no | no | no |
| kiss hooks (`install.sh --hooks`) | yes `SessionStart`, `SubagentStart`, `UserPromptSubmit` | yes `sessionStart`, `beforeSubmitPrompt` | yes `kiss.mjs` plugin (v1 API) | no | yes named hook `kiss` |
| `install.sh --cdamux-hooks` | yes | yes | yes | **yes (this change**: was skipped though the header named it) | yes |
| Nix `cdamux-hooks` activation | yes (`claudeConfigDir` passed) | yes | yes | yes, default `~/.codex` only (no `CODEX_HOME`) | yes, default `~/.gemini` only |

Skills that need Claude-only features without a fallback: `cda-where` and
`cda-hyperfocus` (read `~/.claude/projects` transcripts); `cda-architecture`,
`cda-grill`, `cda-explore`, `cda-codebase`, `cda-retro` (sub-agents / Skill tool). With a
fallback: `cda-review`, `cda-floorplan`, `cda-orchestrator`, `cda-body-double`. Card
`kit-codex-first-class`.

opencode v2 (2.4.x) replaced the plugin API (`Plugin.define`, `ctx.tool.hook`) and the
permission format; `opencode-subagent.js` and `kiss.mjs` are v1-shaped. Card
`opencode-v2-plugin`.

## Cards from this audit

| Card | Priority | Kind |
| ---- | -------- | ---- |
| [[foam/board/worker-boundary-non-claude]] | P1 | security |
| [[foam/board/worker-web-non-claude]] | P1 | security |
| [[foam/board/cdamux-agent-codex]] | P2 | feature |
| [[foam/board/inbox-handover-non-claude]] | P2 | feature |
| [[foam/board/agy-stuck-feed]] | P2 | feature |
| [[foam/board/codex-subagent-ledger]] | P3 | feature |
| [[foam/board/opencode-v2-plugin]] | P2 | compat |
| [[foam/board/kit-codex-first-class]] | P2 | kit |

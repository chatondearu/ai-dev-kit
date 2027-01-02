# Several subscriptions at once (open question, 2027-01-02)

Not a decision. Card: [[../board/decouple-q-multi-account|decide: several subscriptions]].
Read from the code and from public pages; nothing was run, no credential file was read.

## Answer

**Partly, and not for sandboxed workers.** Different vendors run side by side, one
credential each. Two Claude accounts run side by side only in plain `cdamux spawn`
sessions and `--guard=text` workers.

## What the code does

Paths are under `cdamux/crates/`.

- An account is a label for a config dir (`[agents.claude.accounts]`,
  `[agents.codex.accounts]`). A session gets `CLAUDE_CONFIG_DIR=<dir>`; order: `--account`,
  the caller's, `default_account` (`cdamux-core/src/account.rs:70-124`).
- **The default guard refuses every account**, flag, inherited or default: "the account dir
  is unreadable there" (`cdamux-core/src/worker.rs:379-386`, `2046-2057`). So a configured
  `default_account` makes every sandboxed spawn fail.
- **Credential of a sandboxed Claude worker**: `$CDAMUX_HOME/keys/claude-oauth` (a
  `claude setup-token` token), else `keys/claude` (API key), passed as one environment
  variable (`worker.rs:1173-1186`, `worker_sandbox.rs` `client_env`). One file per
  `CDAMUX_HOME`: all sandboxed Claude workers share one subscription.
- **Config dir of a sandboxed worker**: its own `home/` under
  `$CDAMUX_HOME/sandbox/<host>/`, not an account dir (`worker.rs` `claude_sandbox`).
- **Codex accounts have no working path for workers today**: the sandbox refuses the
  account, the text guard refuses Codex (`worker.rs:372-378`), and plain `cdamux spawn`
  refuses a Codex account (`cdamux-cli/src/main.rs:5612-5618`). A Codex worker links the
  user's own `auth.json` (`worker.rs:893-898`).
- **Other vendors**: each client has its own key file `keys/<client>` or login, so Claude,
  Codex, Cursor and others can work at the same time (`worker.rs:1173-1177`).
- `--guard=text` is kept for one release only (ADR-028), so the one worker route for
  accounts goes away.
- `cdamux orch new` has no `--account` (`cdamux-core/src/orch.rs`, `OrchNewRequest`); no
  account selection was found in the `cdamux run` code.
- **Usage limits**: a search of the crates found no detection of a rate or usage limit.
  `usage` events record tokens and cost, with no account field
  ([events.md](../../cdamux/docs/events.md)).

[[../prd/PRD-513-cdamux-agent-accounts|PRD-513]] listed automatic failover as a non-goal.

## What is missing

1. An account for a sandboxed worker: one token file per label (Claude), the right
   `auth.json` (Codex), without making an account dir readable.
2. The account on `orch new` and `cdamux run`.
3. The account in `usage` events, and a visible "limit reached" state per account.

## Vendor terms (pages read on 2027-01-02)

Read through a fetch tool that may summarise; check the source before acting on a quote.

- Anthropic documents staying signed in to several accounts, one config dir each
  ([authentication](https://code.claude.com/docs/en/authentication)), and `setup-token`
  for scripts.
- Anthropic: advertised limits "assume ordinary, individual usage"; third-party developers
  may not offer Claude.ai login, route requests through plan credentials for users, or
  store their session tokens
  ([legal and compliance](https://code.claude.com/docs/en/legal-and-compliance)).
- Anthropic Consumer Terms: no sharing of credentials, no bypass of protective measures,
  no automated access except by API key or where explicitly permitted
  ([terms](https://www.anthropic.com/legal/consumer-terms)). The Usage Policy bans using
  several accounts to avoid detection, get around guardrails or evade a ban
  ([policy](https://www.anthropic.com/legal/aup)).
- OpenAI: no sharing of credentials, and no "circumvent any rate limits or restrictions"
  ([terms](https://openai.com/policies/row-terms-of-use/)).
- Cursor: no clause on usage limits was found in its
  [terms](https://cursor.com/terms-of-service); the policies it links were not read.
- Not checked: Google, xAI.

**Reading:** no page read names automatic rotation between one person's own paid accounts,
as allowed or forbidden. Switching account to get past a limit is a real risk under both
Anthropic and OpenAI wording. Rotation is therefore not suggested here.

## Options

| Option | What | Cost and risk |
| ------ | ---- | ------------- |
| A. Leave it | One account per client for sandboxed workers | Nothing to build; no work / personal split |
| B. Human-picked account in the sandbox | `--account` picks a per-label token; no switching on its own | Each worker can read its account's token (same accepted risk as ADR-028) |
| C. B plus visibility | Usage and limit state per account; the human picks | More work; needs limit detection per client |
| D. API key for overflow or unattended work | Billed by use, through the existing `keys/<client>` | Money instead of plan limits; one key per client today |

Automatic rotation is not listed as an option: ask the vendor first.

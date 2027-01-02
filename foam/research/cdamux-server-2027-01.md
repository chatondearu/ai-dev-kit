# A server cdamux, with neomind as possible master (open question, 2027-01-02)

Not a decision. Card: [[../board/decouple-q-server|decide: server version]].
Read from this repo only; nothing was run, and the neomind repository was not read.

## What exists

| Piece | Gives | Limit |
| ----- | ----- | ----- |
| `cdamuxd` [tailnet API](../../cdamux/docs/tailnet-api.md) | health, board, sessions, pane, orchestration graph and runs, `send` (incl. answering an ask); token required | No event feed, no `say`, no spawn or kill, no `elevate`; one token with no scopes; HTTP bound to the tailnet address only |
| [Event feed](../../cdamux/docs/events.md) | cursor, resume, asks, replies | Local CLI only |
| [`say` and `msg answer`](../../cdamux/docs/say.md) | Safe prompt and answer for a chat bridge | Same machine, no authentication |
| `cdamux spawn --json` | Start a session (documented for a "neomind Fleet") | Same machine |
| [`elevate`](../../cdamux/docs/elevate.md) | neomind asks the human, runs the action with its own helper, answers | Transport rule, not authentication |
| NixOS user unit `cdamuxd` (`aitools/nix/linux-services.nix`) | Starts with the user session | No setting for running with nobody logged in was found there |

So the public contract for neomind, as written here, is a **bridge on the same machine**.

## What is missing for a server

1. Events, `say` and `answer` over the network (plan slices 5 and 6).
2. Spawn, stop and status of orchestrators over the network. `worker spawn` needs a parent
   agent with a tmux host, so a master starts an orchestrator, not workers
   (`cdamux-core/src/worker.rs`, `spawn_worker`).
3. One identity per client, with scopes, before anything stronger than reading and
   answering is exposed.
4. A master that drives several hosts: nothing addresses more than one.
5. A headless lifecycle: running with nobody logged in, restore after reboot.

## Sandbox (ADR-019, ADR-028)

Workers stay sandboxed in a server: nobody watches them there. ADR-019 still holds for
escalation (a remote master never relays an approval) and for the token on the API.

**Finding on `neomind.service`** (given by the maintainer): under
`ProtectKernelTunables=` / `ProtectKernelLogs=`, bwrap cannot mount `/proc`.

- The worker sandbox passes `--proc /proc` (`cdamux-core/src/boundary.rs`).
- Both directives hide or lock parts of `/proc`
  ([systemd.exec](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html)).
  The likely cause, not checked here: the kernel refuses a fresh `/proc` to a user
  namespace when the existing one is partly masked.
- The start-up probe does not mount `/proc` (`cdamux-core/src/sandbox_bwrap.rs`,
  `PROBE_ARGS`), so it would pass and the worker would fail at launch.
- Inference, to check: panes live in the namespace of whatever started the tmux server. If
  the unit starts it, every later pane inherits the restriction.

## Options

| Option | What | Sandbox | Cost and risk |
| ------ | ---- | ------- | ------------- |
| S1. `cdamuxd` becomes the server | Finish the API; neomind and any UI are network clients; `cdamuxd` and tmux run in their own unit without the two directives | Workers sandboxed | Most work; a network surface that can start agents |
| S2. neomind stays a local bridge | CLI as today; cdamux and tmux started outside the hardened unit | Workers sandboxed | Least work; one host only |
| S3. The whole server in a VM or container | Outer boundary around everything; per-worker sandbox kept if it can nest | Sandboxed if nesting works; else not | Nesting unproven; without it one worker reaches the others, against ADR-028 |

Dropping the two directives from `neomind.service` would also let the sandbox start, at
the price of the hardening of neomind itself. Running workers unsandboxed is not offered:
it would supersede ADR-028.

A server for other people is a different case: each must sign in with their own
credential ([[multi-account-2027-01|vendor terms]]).

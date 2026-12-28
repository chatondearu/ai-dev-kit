# `elevate` ask kind

An agent (worker or orchestrator) asks for **one admin action** and gets its result,
without ever holding sudo rights. Issue [#663](https://github.com/chatondearu/ai-dev-kit/issues/663);
consumer: neomind ADR-030 (it asks the human, runs the action through its own privileged
helper, then answers).

cdamux **only transports** two JSON documents. It never runs the action, never handles a
password or an approval proof, and never executes `command`.

## Request (agent → asked agent)

```bash
cdamux msg send --to <parent> --kind elevate --action pkg.install \
  --arg htop --arg -y --command "sudo apt install -y htop"
```

Prints `<msg-id> woken|scheduled|turn-end|inbox`, as any send. `--action` is required;
`--arg` repeats; `--command` is optional; no positional text. The inbox line is a normal
message (`kind":"elevate"`) whose `text` is this JSON, one line:

```json
{"v":1,"action":"pkg.install","args":["htop","-y"],"command":"sudo apt install -y htop"}
```

| Field | Rule |
| ----- | ---- |
| `v` | `1` |
| `action` | `[a-z0-9][a-z0-9._-]{0,63}`; the consumer maps it to its allowlist |
| `args` | at most 16 strings, 256 bytes each, no control characters; may be omitted |
| `command` | optional, 1..512 bytes, one line: the agent's suggestion, shown to the human for a `manual` result; **data only** |

A worker may send it to its parent (the sandbox broker allows `--kind elevate`). Like an
`ask`: delivered at once, sets the sender `blocked` (`?` in Fleet), never capped by the
per-sender bound, escalable with `msg escalated`. The sender stays blocked until answered.

The orchestrator inbox event (`cdamux events --json`, `type":"msg"`) carries
`"kind":"elevate"` and `"needs_human":true`: surface it to the human, do not answer it.

## Answer (human → sender)

```bash
cdamux msg answer <ask-id> --from <label> --outcome approved --exit-code 0 "<output>"
printf %s "$OUT" | cdamux msg answer <ask-id> --from <label> --outcome approved --exit-code 1 -
```

`--outcome` is required for an elevate ask: `approved` | `refused` | `not_allowed` |
`manual`. `--exit-code` is optional. The text is the action's output (none is fine). It
keeps the **last 2048 bytes** (control characters other than newline and tab are dropped).
`--json` prints the usual `{"v":1,"id","ask","worker","outcome":"answered","relayed"}`.

The sender receives an `answer` line (`ref` = the ask id) whose `text` is this JSON:

```json
{"v":1,"outcome":"approved","exit_code":0,"output":"..."}
```

`exit_code` is omitted when not given. Outcomes: `approved` = the human approved and the
action ran (`exit_code` / `output` describe the run); `refused` = the human said no;
`not_allowed` = the action is not on the consumer's allowlist; `manual` = nothing ran,
the human does it by hand (from the suggested `command`). The asked agent's inbox gets a
`relay` naming the outcome and exit code, never the output.

The reply JSON is a string inside the stored line, so it is escaped twice (a quote or backslash
costs 4 bytes, a newline 3): 2 KB of the worst output makes a line of about 8.5 KB. An answer
line may therefore be up to 9216 bytes, which always holds the full 2048-byte tail; every other
line stays under 2 KB. Tested with quote- and newline-heavy output.

## Human only

An `elevate` ask is answerable only on behalf of a human:

- `msg answer` for an elevate ask is refused (exit 2) when `$CDAMUX_AGENT_ID` is set, i.e.
  from inside an agent. A worker cannot call `msg answer` at all (broker).
- `msg send --kind answer|relay --ref <elevate-ask-id>` is refused for every sender.
- An `answer` without that ref, or a `relay`, does not count as an answer to an elevate ask
  (it stays pending, the sender stays blocked).

This is a transport rule, not authentication: an agent that can unset its environment or
write the inbox file can forge a line. The real authority is the consumer's helper, which
runs nothing without a human approval; a forged answer only misleads the agent. The feed
closes an answered elevate ask like any other: see
[Closed asks](events.md#closed-asks-answered_by-653).

## Follow-ups (out of scope here)

- `cdamux digest`, the hooks' digest line and the ledger count `ask` only: an elevate ask is
  an unread line but not in the `<k> ask (<ids>)` count nor in the due-ask lines.
- A ref-less `answer` (TUI / tailnet reply) still lifts the sender's `blocked` to `idle`
  without answering the elevate ask.

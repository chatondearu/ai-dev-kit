# Changelog

One section per release, newest first. How to cut one:
[release step](https://github.com/chatondearu/ai-dev-kit/blob/cdamux-v0.1.0/cdamux/docs/release.md).

## Unreleased

- **Changed:** `cdamux worker reap` now handles dormant workers too, and `error` ones at rest
  whose PRs are all merged or closed. A blocked worker is listed with its open ask and never
  killed. The total reads `of <m> worker(s)`, no longer `live worker(s)`.
- `cdamux digest` lists live workers first, with the age of their oldest unread message, and
  compacts their lines instead of cutting one off. Read, unanswered asks of dormant workers
  now come after the live lines.
- Fix: `cdamux worker ls --all` no longer prints blank rows for killed workers.
- **Review rules:** the reviewer is told its round (`{{ROUND}}` in `reviewer.md`). From the second
  round only data loss, a security hole or an unmet acceptance criterion blocks; the other points
  are listed for board cards and the end message names the log. New `review.verdict` value `simplify`: blocked, no fix hop,
  refused by `merge`.
- **On by default:** an inbox unread 10 min after it became due gets one more wake, then after
  10 min more one `error` to the recipient's parent (`[orchestrator].unread_delay_mins`). A
  worker idle without `done` for 15 min is reported to its parent once
  (`idle_delay_mins`). `0` turns either off. A background `cdamux state watch` keeps them
  running while agents are quiet.
- `msg answer` run by the asked orchestrator no longer sends it a `relay` copy.
- `cdamux merge --background` returns at once and sends the caller one `done` or `error` message
  from `merge-pr<N>` when the merge ends, also when it is signalled or killed. The blocking call is
  unchanged.
- Fix: `run --mode pr-fix` no longer goes on to verify when the agent left uncommitted files or
  a stopped rebase; it fails and names the paths. An agent that gives up says why in
  `.orch/pr-fix-blocked.md`, an empty prompt is refused, and a run that did nothing quotes the
  agent's last output.
- **Breaking:** the verify that `cdamux merge` runs after a rebase is read on the base branch and
  never guessed from prose. A refusal now says which it was: verify failed, time limit reached
  (`ORCH_MERGE_VERIFY_TIMEOUT`, 1800 s), no command declared, or not runnable. Its log is
  `.orch/merge-verify-pr<N>.log`.
- `cdamux verify`, `run`, `pr-fix` and `merge`: a **Verify** section of `AGENTS.md` now ends at the
  next heading of the same or a higher level (one opened by a bold line: at any heading or bold
  line, so a `**Note:**` before the fence hides the block). `#` lines in an earlier code fence are
  not headings.
- `cdamux merge` stops on INT, TERM, HUP or QUIT while it waits for the merge lock, and does not
  merge after one.
- Deprecated: a command only detected from a repo's files still runs at merge, with a warning. The
  next release refuses it: add `verify: <command>` to `AGENTS.md`.
- Fix: `cdamux merge` did not read CI for a PR already up to date with its base. Red or
  pending checks, or no checks without `orch: allow-no-checks`, are now refused. Skipped and
  neutral checks block nothing.
- Fix: `board reconcile --pr` read a PR without checks as `Pending` forever; with
  `orch: allow-no-checks` it now merges, after `ORCH_CI_NO_CHECKS_GRACE` (60 s).
- Fix: under `ORCH_GUARD=text` the reviewer of `run --issue` and `--mode pr-fix` could not write
  its verdict file, so each review ended in `error`.
- Fix: the grounding verifier no longer fails a diff for an iterator's `.skip(`, and it and the
  integrator are told to write their markers with the Write tool.
- `[worker.projects."<main checkout>"] github_read = true` (host config, off by default) lets
  sandboxed workers read their own repo's issues, PRs, checks and failing CI logs with
  `cdamux worker gh-read`. No token enters the sandbox.
- `[worker.projects."<main checkout>"] fluffmind = { vault = "…", folder = "…" }` (host
  config, off by default) lets sandboxed workers read and edit that vault folder with
  `cdamux worker note`.
- **Breaking:** no sandboxed worker reads Fluffmind's credentials, outbox or data dir any
  more, so `fluffmind` itself no longer works inside a sandbox.
- The bash harness is removed (#767): use `cdamux run` and `cdamux merge`.
- `foam-board.sh reconcile` now needs `cdamux` and also archives finished plans.
- `cda-graph`'s `graph-node.sh` and `graph-plan-validate.sh` are removed. The validator's
  disjoint-paths check is lost; `cdamux run --graph-plan FILE --dry-run` validates the rest.

## 0.1.0

First tagged release. Earlier builds all reported `0.0.1`.

### Before upgrading

- The worker guard is `sandbox` by default. A Claude worker needs a login of its own:
  `$CDAMUX_HOME/keys/claude-oauth` (subscription token) or `$CDAMUX_HOME/keys/claude`
  (API key). Without one the client stops at its login screen
  ([client parity](https://github.com/chatondearu/ai-dev-kit/blob/cdamux-v0.1.0/cdamux/docs/client-parity.md#claude-under---guardsandbox-hosts-and-login)).
- `--account` is refused under the `sandbox` default.
- Login checks: the subscription token was checked live on neo-nix on 2026-12-23 (a
  sandboxed worker started unattended with `keys/claude-oauth`). API key only, and restore
  with a token, are not live-checked.
- `cdamux run` needs `ORCH_GUARD=text` for Claude; the default guard is refused there.
  Another client needs `ORCH_UNGUARDED=1`, which means no boundary
  ([run](https://github.com/chatondearu/ai-dev-kit/blob/cdamux-v0.1.0/cdamux/docs/run.md#agents-of-a-run)).
- The bash harness scripts are shims over `cdamux` (#760), kept for this release only. #767
  then deletes the bash harness.

### Known limits

- Linux only, not tested: `.claude`, `.codex`, `.cursor`, `.grok` and `.agents` may be
  creatable in the worktree when they are absent at start.
- Not tested: `~/.config/fluffmind/credentials.toml`, if present, would be readable in the
  sandbox.
- The parity acceptance test has not been run on macOS
  ([card](https://github.com/chatondearu/ai-dev-kit/blob/cdamux-v0.1.0/foam/board/macos-parity-run.md)).
- With the text guard (`cdamux run`), the hook judges Bash only: an agent editing
  `.git/config`, or the worktree's `.git` file, with its file tools can still rewrite
  remotes or the git dir. Branch protection and review remain the guard there
  ([ADR-019](https://github.com/chatondearu/ai-dev-kit/blob/cdamux-v0.1.0/foam/decisions/ADR-019-worker-permission-boundary.md)).

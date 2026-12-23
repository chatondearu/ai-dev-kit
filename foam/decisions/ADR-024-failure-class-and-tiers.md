# ADR-024 — Failure class decides the next tier; the parent chooses

- **Status**: accepted
- **Date**: 2026-12-11
- **Tags**: #architecture #tooling #autonomy #cost
- **Amends**: [[ADR-010-worker-cli-inheritance-and-tiers|ADR-010]] § Escalation (#209) and the 2026-11-25 cursor model ids

## Context

On 2026-12-11 a Max 5x window (50 000 credits, 13:20–18:20 Paris) was empty at
15:49. The worker loop raised the model after a failure (`orch_tier_escalate`
exported `ORCH_TIER`). One issue then spent about 210 calls on Opus. An agent
crash, a missing tool, and a red test took the same path. That spends the plan
on the wrong signal.

[[ADR-020-orch-run-liveness|ADR-020]] already stops a host-lab verify failure
from entering a fix hop. Product failures and agent crashes still climbed.

The owner asked for two changes: classify the failure and let the parent choose
the next tier, and add a fourth tier so the daily tier is not already the
expensive one.

## Decision

1. **The loop does not raise the tier** (amended 2026-12-23, #977, maintainer
   decision Q1 on #973: the loop never changes the tier or the model; its own
   quality retry raises the **effort** one step, point 2). `orch_graph_worker`
   no longer calls `orch_tier_escalate`. A parent sets `ORCH_TIER` (or `ORCH_TIER_<ROLE>`) for
   the next run. `orch_tier_escalate` stays available for a parent script.
2. **Two classes.**
   - `infra` — the agent process exited non-zero and did not leave
     `.orch/agent-ok`. Stop at once. Reason `infra: agent exited <rc>`, loop
     rc 4. Do not retry on a stronger model.
   - `quality` — verify failed as a product failure, or the grounding verifier
     failed. One retry at the **same** tier, with the existing retry prompt.
     A second miss stops. Reason `quality: <fail>; parent decides the next tier`,
     loop rc 4.
   **Effort bump** (amended 2026-12-23, #977): that retry, and the fix hop
   after a grounding miss, run the same tier and model with the effort one step
   up (`low` → `medium` → `high` → `xhigh` → `max`). It changes `--effort`,
   `--variant`, `--reasoning-effort`, opencode's `#variant` and
   `model_reasoning_effort`; rows whose model slug carries the effort (`agy`), rows
   without one (cursor, grok) and pinned commands are unchanged.
   Review fix rounds are not bumped. It applies to `cdamux run`; the retired
   bash loop (`lib/graph.sh`) keeps the identical retry.
   Host-lab verify classes stay on the ADR-020 path (rc 5) and never reach this.
3. **Four tiers**, low to high: `small`, `medium`, `large`, `xxl`.
   `ORCH_TIER_MAX` accepts `xxl`. The loop does not climb toward it.

   | Tier | Claude | Cursor / Grok | When |
   | --- | --- | --- | --- |
   | small | sonnet, effort low | composer-2.5 | integrator, mechanical |
   | medium | sonnet, effort medium | grok-4.7 | default writer and pr-fix |
   | large | opus, effort high | grok-4.7 | reviewer floor; planner and research start here; parent asks for a harder pass |
   | xxl | fable, effort high | grok-4.7 | parent asks, explicitly, on the maintainer's word |

   Amended 2026-12-23 (#978): the Cursor / Grok column lost its effort suffixes, which
   no vendor page or model list names; `tiers.tsv` is the source for every row.

   Amended 2026-12-23 (#976): the "When" column above. The verifier has no row
   of its own: it runs at the writer's tier or above (point 4).

   Amended 2026-12-11, same day: Claude `large` is Opus at effort high, because
   effort does not change the Opus credit rate and Max (3.5×) is not used.
   Claude `xxl` is the `fable` alias at effort high (resolves to the current
   Fable, 5.2 on this account). Other CLI rows are unchanged.

   opencode, codex, and antigravity shift the same way in `tiers.tsv`
   (opencode and codex rows stay unverified). Antigravity `xxl` is
   `gemini-4-neon-xhigh` (#978; it was effort `max`).
   The cdamux copy of the table stays identical.
4. **The reviewer runs at `large` at least** (amended 2026-12-23, #976; it was
   `medium`, following `ORCH_TIER`). `ORCH_TIER` is the writer's tier and does
   not set the reviewer's: a run launched at `medium` or `xxl` is reviewed at
   `large`. Only a reviewer-specific choice (`--tier`, `--tier-reviewer`,
   `ORCH_TIER_REVIEWER`) can raise it, and none can lower it. The floor applies
   only where a review runs. **The verifier is never below the writer's tier**,
   graph-plan task tiers included. **`planner` and `research` are roles**
   (`ORCH_TIER_PLANNER`, `ORCH_TIER_RESEARCH`, `--tier-<role>`) that default to
   `large`.
5. **Same rule for every CLI** the table knows: claude, cursor, grok, opencode,
   codex, antigravity. The class is a harness string. The tier name is what
   crosses CLIs. Flags stay in the table.
6. *superseded by ADR-031 (channel only, §5 there): the steer is a `task.steer`
   event (`cdamux task steer`) and `.orch/run/<worker-id>.steer` stays a watched
   shim. The one-steer limit, the `## Correction` effect, the window and rc 4
   below are kept; `cdamux run` never exits 7. Points 2 and 3 (classes, tier
   table) are kept by ADR-031 §4.*
   **The parent steers a live print-mode run.** This is a new parent→worker
   control contract. It reverses the earlier rule in `cda-orchestrator` that a
   print-mode `orch.sh` worker reads no messages.
   - **Channel:** a non-empty file `<repo>/.orch/run/<worker-id>.steer`
     (`<worker-id>` is the issue number, `task-<id>` for a graph-plan task, and
     `worker` for every pr-fix run, so pr-fix runs of one repo share a file).
     The parent writes a temp file and `mv`s it into place.
   - **Effect:** while an implement or fix agent runs, the loop reads the file,
     removes it, kills that attempt, appends the text to the prompt as
     `## Correction`, and reruns at the **same** tier. Loop rc 7 marks the kill.
   - **Limit:** one steer per run and per loop. A second one stops with
     `steered twice; parent decides`, rc 4. A steer does not use an iteration.
   - **Lifetime:** `orch_graph_worker` deletes a stale file for its worker id
     at start. A file written during verify, grounding, or review stays on disk
     until the next fix attempt in the same loop consumes it, or the next loop
     start drops it.
   - **Not infra:** a kill caused by a steer is not an agent crash. rc 7 counts
     only when the loop consumed steer text; an agent that exits 7 on its own is
     `infra` (point 2).
   - **Trust:** `$ORCH_REPO/.orch` was already writable by workers, so the file
     adds no new reach.

7. **The parent's escalation rule** (amended 2026-12-23, #977; points 1 and 2
   keep the classes and the single retry). Source: [[../research/tier-policy-2026-12|tier policy]] § d.1–d.3.
   - **Invariants:** `infra` and host-lab never change the tier. A rerun is a
     fresh run from the original spec plus the failure evidence. One escalation
     per task. `xxl` is never automatic.
   - **Start high** (writer at `large` before any failure): a bug with no
     reproducer; concurrency, locking, sandbox, permission or security code; a
     change across crates or to the event log or state model; fast-lane work with
     no command to check it.
   - **After a `quality` stop:** `spec` (brief or plan wrong) and `effort` (the
     agent skipped something) rerun at the same tier; `capability` (same
     deterministic failure after the retry, or `changes_requested` twice with
     proven findings) goes one rung up, once; a failure at `large` goes to the
     maintainer.
   - **Record:** `cdamux tier decide <repo>#<id> --failed <tier> --class <class>`
     appends a `tier.decide` event, prints the rerun tier and refuses (exit 1) a
     failure at `large` or a second raise. `cdamux digest` lists the caller's
     decisions of the last day. The log keeps them 30 days.
   - **Limit:** the refusal binds a parent that records first; the command does
     not gate `worker spawn` or `cdamux run`.

## Alternatives considered

| Alternative | Why rejected |
| --- | --- |
| `ORCH_TIER_MAX=medium` as the fix | Deletes the quality retry the parent may still want. Does not classify. |
| Keep climbing, but only on quality | A full Opus session is still the retry. The parent was not in the decision. |
| Many tiers named by task (research, implement, reflect) | One row per CLI per name. Task class can select `small`/`medium`/`large`/`xxl` later without new columns. |

## Consequences

- A red test no longer opens an Opus session by itself.
- An infra failure no longer spends a second iteration.
- `xxl` costs a credit premium only when a parent sets it.
- Interactive `cdamux worker spawn --tier` accepts `xxl` because it reads the table.
- The advisor pattern (a short call to a stronger model, worker stays put) is
  not this change. The parent can still launch the next run at a higher tier.

## References

- [[ADR-010-worker-cli-inheritance-and-tiers|ADR-010]], [[ADR-020-orch-run-liveness|ADR-020]]
- `skills/core/cda-dev/config/tiers.tsv`
- `skills/core/cda-dev/scripts/lib/graph.sh` (`orch_loop_failure_kind`)
- Research pages: `foam/research/agent-orchestration-systems.html`,
  `foam/research/orchestration-big-players.html`

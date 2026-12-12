# PLAN — `cda.aitools.rtk`: package, per-agent wiring, token baseline

- **Status**: draft
- **PRD**: [[../prd/PRD-rtk|PRD rtk]]
- **Card**: [[../foam/board/rtk-package|rtk-package]] (not blocked; `rtk-guard-adr` waits for it)
- **Date**: 2026-12-12

## Summary

Package a pinned rtk as a flake output and an opt-in `cda.aitools.rtk` option, document
the wiring per agent, and measure tokens on fluffmind with rtk off then on.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]] | `install.sh` never installs rtk |
| [[../foam/decisions/ADR-003-cda-aitools|ADR-003]] | Opt-in module, off by default; NixOS and nix-darwin share the core |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] (rtk amendment, once accepted) | Workers reach rtk only through `cda-hook`; no rtk hook in worker settings |

## Scope

> 2026-12-12 (maintainer): the `rtk-package` card ships the package and the module option
> only. Rendered configs, per-agent wiring and the baseline below moved to the
> [[../foam/board/rtk-guard-adr|rtk-guard-adr]] card.

### In scope

- Telemetry off: `[telemetry] enabled = false`, `RTK_TELEMETRY_DISABLED=1`, no
  `RTK_TELEMETRY_URL` at build time; no `rtk init` (tested).
- Recall off: `[retriever] mode = "disabled"` in every rendered config (tested).
- `aitools/nix/rtk-package.nix`: pinned `buildRustPackage` from the rtk-ai tag v1.3.0,
  full edition (Apache-2.0 + BUSL-1.1, with the pipeline engine; decision "rtk a") — or
  nixpkgs if it ships that package (decided, PR #592). Not the unrelated `rtk` crate of
  crates.io.
- `packages.rtk` flake output; `cda.aitools.rtk.enable` (+ `installMethod` like coolify);
  data dir under `$CDAMUX_HOME/rtk/`.
- Rendered rtk configs (the pipeline allowlist, `[display] pro_hint = false`):
  - interactive / orchestrator: written by the module; built-ins "write less" +
    "compress reads";
  - worker: written by `cdamux worker spawn` / `restore` (`worker.rs`) and orch.sh
    (`agents.sh`) under `$CDAMUX_HOME/rtk/<session>/` (0600); built-in "write less" only;
  - never a community pipeline, "cheaper model" or `rtk-proxy`.
- Per-agent wiring table in `aitools/README.md` and `cdamux/docs/client-parity.md`.
- Baseline method and results.

### Out of scope

- Guard changes and the Claude rewrite (card `rtk-guard-adr`).
- `install.sh` changes; `rtk init` (decided: not used by the kit); community pipelines,
  "cheaper model", `rtk-proxy` (off; revisit after the baseline).

## Technical approach

**Wiring per agent** (rtk hook support from its README, 2026-12-12):

| Client | rtk's own support | Interactive (kit) | Worker |
| ------ | ----------------- | ----------------- | ------ |
| claude | hook (`rtk init -g`) | `cda-hook` rewrite, no `rtk init` (decided) | `cda-hook` rewrite only (amendment) |
| codex | hook (`rtk init --codex`) | not wired by the kit (user may run `rtk init --codex`; to decide at implementation) | `codex-guard` maps `rtk` lines; rendered `CODEX_HOME` keeps no user hook; binary outside sandbox-writable dirs; writes under `$CDAMUX_HOME/rtk/` |
| grok | not listed | not wired | as codex (cdamux OS sandbox) |
| cursor | hook (`--agent cursor`) | not wired by the kit | refused worker client (ADR-019 (b)); no change |
| opencode | plugin (1.18.29+, `--opencode`) | not wired by the kit | refused worker client; no change |
| antigravity | rules file only | not wired | refused worker client; no change |

**Baseline method** (fluffmind):

1. Fix one fluffmind commit and a task set of 3–5 worker specs that read and test
   (e.g. "run the parity tests and summarize failures", "list changed files and explain").
2. Run each spec as a cdamux worker twice: rtk off, rtk on; same model and tier.
3. Sum `usage` (input, cache read, cache creation, output tokens) from each session
   transcript JSONL; also record tool-result bytes and `rtk gain` output.
4. Record per task: tokens off / on, delta, task success (same result?).
5. Results: `foam/research/rtk-baseline-<date>.md` (decided).

## Tasks

- [ ] Package + flake output + module option
- [ ] Wiring table filled from the pinned release
- [ ] Sandboxed client check (binary path, rtk writes)
- [ ] Baseline runs and record

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Upstream release churn | Pin version + hashes; bump like coolify |
| rtk self-update fights the store binary | Disable or document, like `coolify update` |
| Baseline noise (model variance) | Same commit, same specs, ≥2 runs per side if budget allows; report the spread |

## Test plan

- [ ] `nix build .#rtk`, `rtk --version` and `rtk gain` (right binary)
- [ ] Rendered configs per role: worker = "write less" only; interactive / orchestrator =
      "write less" + "compress reads"; none names a community pipeline, "cheaper model" or
      `rtk-proxy`; all set `pro_hint = false`; worker file mode 0600
- [ ] With a rendered worker config, rtk's active pipeline list matches the allowlist
      (live check once on the pinned release)
- [ ] Module eval with `rtk.enable = true` on NixOS and darwin configs (eval only)
- [ ] `install.sh` dry run lists no rtk step

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] `cda-review` on the diff

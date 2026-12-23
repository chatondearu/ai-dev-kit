---
title: "feat(cdamux): an accepted browser route for UI workers"
status: backlog
priority: P2
updated: 2026-12-23
github_issue: 1039
---

**Maintainer decision needed (security)** before this card is `ready`.

## Goal

A UI worker can take screenshots and run an accessibility script without an owner approval each time, by a route the maintainer accepted.

## Evidence

Field report 2026-12-22/23, checked on main at 6f03eada (read from settings and code).

- No browser on the worker's PATH. `cdamux/config/worker-settings.json` denies `nix shell` and `nix run` on purpose.
- `[worker.projects] allow` can open `pnpm exec playwright` ([[onboard-audit]]) for text-guard Claude workers. It allows the command, it does not provide a browser.
- Under `--guard=sandbox`, the Playwright browser cache in the home directory is not readable.
- Not checked: a browser from the project's own dev shell or `mise.toml`.

## Options (not chosen)

- **A. The project provides it.** Browser pinned in the project's dev shell or `mise.toml` (ADR-013), command opened with `[worker.projects] allow`. No kit boundary change; depends on [[1036-sandbox-project-toolchain]] under the sandbox.
- **B. The host provides one pinned browser**, readable by workers, network limited to loopback. One route for all projects; page code still runs as the worker.
- **C. A helper outside the worker** takes a screenshot of a loopback URL and returns a file. Smallest worker surface, most code; the helper renders pages the worker controls.
- **D. Allow a pinned `nix shell nixpkgs#<browser>`.** Easiest for workers; it opens a denied form that fetches and runs a package.
- **E. Keep it refused.** Workers skip the visual pass and say so once (waiver: [[verifier-waivers]]).

## Acceptance

- [ ] The maintainer's choice is recorded (ADR amendment if a boundary changes).
- [ ] The accepted route is documented for the text guard and the sandbox, and named in `cda-design-loop`.
- [ ] A UI worker takes one screenshot of a local page by that route with no approval prompt (not needed for E).
- [ ] Without a browser, the worker reports it once and goes on.

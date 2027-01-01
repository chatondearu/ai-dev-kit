# Factory disk inventory and build times (2027-01-01)

Slice 0.6 of [[../plans/PLAN-factory-throughput|the factory plan]]; input to D18. Read-only:
nothing was removed.

## Answer

- **Builds are the disk**: 208.5 of 278.1 GiB measured (75%), almost all Rust `target/`
  (200.6 GiB).
- **Worktrees without a build are cheap**: 577 worktree folders hold 16.9 GiB of sources,
  about 30 MiB each.
- **Few worktrees hold the build weight**: 43 of them have more than 50 MiB of builds (median
  of those 1.1 to 1.3 GiB, largest 16 GiB). All worktree builds together are 90.3 GiB; the rest of
  the `.orch/` column below is outside a worktree.
- **Main checkouts hold more builds (108.9 GiB) than all worktrees.** Reused writer slots (4.9)
  would not touch them.

## Size by kind and place (GiB)

| Kind | cdamux worktrees | in-repo `.orch/` | main checkouts and the rest | sandbox dirs | `/tmp` | shared caches | Total |
| ---- | ---------------: | ---------------: | --------------------------: | -----------: | -----: | ------------: | ----: |
| Builds | 40.6 | 54.4 | 108.9 | 3.3 | 0.7 | 0.7 | 208.5 |
| Sources | 11.5 | 7.9 | 19.1 | - | - | - | 38.6 |
| Temp | - | - | - | 2.4 | 5.6 | - | 8.0 |
| Caches | - | - | - | - | - | 18.8 | 18.8 |
| Agent home in sandbox | - | - | - | 2.3 | - | - | 2.3 |
| Git data | - | 0.0 | 1.9 | - | - | - | 1.9 |

Plus 0.1 GiB of other cdamux state. Builds by folder name: `target` 200.6, `node_modules` 6.0,
`dist` 1.1, `.output` 0.5, `.turbo` 0.3, `.nuxt` 0.1.

Filesystems (size / free): the one holding the cdamux state 347 / 130, the one holding the
projects 1475 / 968, `/tmp` 15.6 / 9.3.

## Registered worktrees

| Repositories | With a `worktrees/` folder, even empty | Registered | On disk | Missing | Locked |
| ------------ | -------------------------------------: | ---------: | ------: | ------: | -----: |
| Real | 13 | 594 | 588 | 6 | 6 |
| Throwaway repos left in `/tmp` | 1954 | 1752 | 1748 | 4 | 0 |

The 577 worktree folders of the answer above are a different count: those the walk found in the
cdamux state and `.orch/` (579 with 2 found elsewhere), against 588 real registered worktrees on
disk. The other 9 were not located, presumably outside the scanned trees (not checked).

So almost nothing registered has disappeared: worktrees pile up. The `/tmp` rows are leftovers,
apparently from test runs (folder names of `cdamux` tests): tests do not clean up after
themselves.

## Build times of this repo (`cdamux`, `dev` profile)

| Build | Time | Condition |
| ----- | ---: | --------- |
| Cold | 33.6 s | empty `target/`, crates already downloaded, 172 crates |
| Warm, nothing changed | 0.1 s | |
| Warm, one-line change in the core crate | 18.4 s | 3 crates rebuilt |

A fresh `target/` after that cold build is 1.1 GiB.

## What it means for D18

- For this repo, dropping a finished worktree's build costs about 34 s on the next cold start:
  collecting builds (1.8) is cheaper than keeping slots warm.
- Other repositories were not timed; the 16 GiB build is the case where a slot could pay.
- Measure again after 1.8 has run, as D18 already says.

## Method and limits

- One walk over the projects tree, the cdamux state, `/tmp` and the per-user caches (cargo,
  rustup, pnpm, npm, `~/.cache`). Allocated blocks, hard links counted once, no symlink
  followed.
- A build is any folder named `target`, `node_modules`, `.nuxt`, `.output`, `.next`, `dist`,
  `.turbo` or `.pnpm-store`, so a hand-written `dist/` counts as a build. "Sources" is whatever
  is neither that nor another row, data files included.
- 12 entries were unreadable. The Nix store is not counted.
- One snapshot, on a machine in use.

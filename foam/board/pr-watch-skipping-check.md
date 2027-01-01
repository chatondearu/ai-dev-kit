---
title: "fix(cdamux): pr watch stops reading a skipped check as pending"
status: backlog
priority: P1
updated: 2027-01-01
---

## Goal

`cdamux pr watch` (also the CI watch of `cdamux run` and pr-fix) settles on a PR that has a
skipped or neutral check. Today `classify` in `cdamux/crates/cdamux-core/src/pr_watch.rs` is
green only when every check is in the `pass` bucket, so one `skipping` check with nothing red
stays pending until `ORCH_CI_TIMEOUT`. `cdamux merge` (`classify_checks` in `merge.rs`) already
reads it as finished. Read in the code and its unit test, not reproduced on GitHub.

Follow-up of [[../plans/PLAN-factory-throughput|PLAN]] phases 0 and 1.

## Acceptance

- [ ] Passed checks plus a skipped or neutral one are green in `pr watch`, with a test
- [ ] A skipped check hides neither a red nor a pending one, with a test
- [ ] `pr watch` and `cdamux merge` give the same answer on an all-skipped head, as decided in
      [[merge-all-checks-skipped]]
- [ ] `bash scripts/verify.sh` green

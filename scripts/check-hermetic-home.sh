#!/usr/bin/env bash
# #675: `cargo test` must never write to $CDAMUX_HOME. Run the suite twice against a
# sentinel home (plus a throwaway XDG_STATE_HOME so the unset-home fallback is caught too)
# and fail when either changed. Usage: scripts/check-hermetic-home.sh [cargo test args…]
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/home" "$work/fake-home"
printf 'sentinel\n' >"$work/home/sentinel.txt"

snapshot() { (cd "$work/home" && find . -type f -exec cksum {} + | sort); }
before="$(snapshot)"

for run in 1 2; do
  # HOME stays real: the tmux tests need it. XDG_STATE_HOME catches the unset-home fallback.
  (cd "$root/cdamux" && CDAMUX_HOME="$work/home" \
    XDG_STATE_HOME="$work/fake-home/state" cargo test -q "$@") || {
    echo "cargo test failed (run $run)" >&2
    exit 1
  }
done

after="$(snapshot)"
# The gh CLI itself writes state/gh/device-id there; that is not a cdamux write.
stray="$(find "$work/fake-home" -type f -not -path '*/state/gh/*')"
if [ "$before" != "$after" ] || [ -n "$stray" ]; then
  echo "FAIL: tests wrote outside their temp homes" >&2
  diff <(echo "$before") <(echo "$after") >&2 || true
  echo "$stray" >&2
  exit 1
fi
echo "ok: sentinel home untouched after 2 runs"

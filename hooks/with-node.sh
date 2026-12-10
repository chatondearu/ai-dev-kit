#!/bin/sh
# Run a node script from a hook. Grok's hook PATH has no node, and a mise shim
# without a selected version exits before the script.
# shortcut: mise install layout, drop the fallback once node is on the default PATH
set -u

ok() {
  [ -n "$1" ] && [ -x "$1" ] || return 1
  "$1" -e 'process.exit(0)' >/dev/null 2>&1
}

if command -v node >/dev/null 2>&1; then
  n="$(command -v node)"
  if ok "$n"; then exec "$n" "$@"; fi
fi

home="${HOME:-}"
for c in \
  "$home/.local/share/mise/installs/node/lts/bin/node" \
  "$home/.nix-profile/bin/node" \
  /run/current-system/sw/bin/node
do
  if ok "$c"; then exec "$c" "$@"; fi
done

if [ -d "$home/.local/share/mise/installs/node" ]; then
  latest="$(find "$home/.local/share/mise/installs/node" -mindepth 1 -maxdepth 1 -type d -name '[0-9]*' 2>/dev/null | sort -V | tail -1)"
  if [ -n "${latest:-}" ] && ok "$latest/bin/node"; then
    exec "$latest/bin/node" "$@"
  fi
fi

echo "cda-hooks: node not found" >&2
exit 0

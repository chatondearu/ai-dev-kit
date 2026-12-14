#!/usr/bin/env bash
# migrate-layout.sh — move prd/ and plans/ into foam/ (ADR-025). Never commits.
#
# Usage:
#   migrate-layout.sh <repo> [--dry-run]
#
# Refuses a dirty tree, and a file name already present in foam/prd or foam/plans.
# Rewrites markdown links and wikilinks in every tracked .md and .mdc file,
# and the path mentions of AGENTS.md, .cursor/rules and the foam instruction files.
# A fenced tree under foam/ is not prefixed twice. Table padding stays.
# Non-markdown files are listed, never edited.
# bash 3.2 compatible (macOS).
set -euo pipefail

die() { printf 'migrate-layout: %s\n' "$*" >&2; exit 1; }

DRY=0
REPO=''
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY=1 ;;
    -h | --help) sed -n '2,11p' "$0"; exit 0 ;;
    -*) die "unknown option: $1" ;;
    *) [ -z "$REPO" ] || die 'one repo at a time'; REPO="$1" ;;
  esac
  shift
done
[ -n "$REPO" ] || die 'usage: migrate-layout.sh <repo> [--dry-run]'
ROOT="$(git -C "$REPO" rev-parse --show-toplevel 2>/dev/null)" || die "not a git repository: $REPO"
cd "$ROOT"

_status="$(git status --porcelain --untracked-files=normal)" || die 'git status failed'
[ -z "$_status" ] || die "dirty tree: commit or set aside your changes first"
for d in prd plans foam foam/prd foam/plans; do
  [ ! -L "$d" ] || die "$d is a symlink: migrate by hand"
done

T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
git -c core.quotePath=false ls-files >"$T/files"
grep -E '^(prd|plans)/' "$T/files" >"$T/moves" || true
if [ ! -s "$T/moves" ]; then
  echo 'nothing to migrate: no tracked file under prd/ or plans/'
  exit 0
fi

CLASH=''
while IFS= read -r f; do
  if [ -e "foam/$f" ] || [ -L "foam/$f" ]; then CLASH="$CLASH
  $f -> foam/$f"; fi
done <"$T/moves"
[ -z "$CLASH" ] || die "name clash, nothing moved:$CLASH"

# Everything a link can point to: tracked files and their directories.
awk '{ print; p = $0; while (sub(/\/[^\/]*$/, "", p)) print p }' "$T/files" | sort -u >"$T/set"

# Rewrite one file from its old location to its new one. Exit 3 when something changed.
cat >"$T/links.awk" <<'AWK'
function norm(p,   n, i, k, a, s, out) {
  n = split(p, a, "/"); k = 0
  for (i = 1; i <= n; i++) {
    if (a[i] == "" || a[i] == ".") continue
    if (a[i] == "..") { if (k == 0) return "\001"; k--; continue }
    s[++k] = a[i]
  }
  out = ""
  for (i = 1; i <= k; i++) out = out (i > 1 ? "/" : "") s[i]
  return out
}
function dirof(p) { return sub(/\/[^\/]*$/, "", p) ? p : "" }
function moved(p) { return p ~ /^(prd|plans)(\/|$)/ ? "foam/" p : p }
function rel(from, to,   nf, nt, f, t, i, j, out) {
  nf = split(from, f, "/"); nt = split(to, t, "/")
  for (i = 1; i <= nf && i <= nt && f[i] == t[i]; i++) ;
  out = ""
  for (j = i; j <= nf; j++) out = out "../"
  for (j = i; j <= nt; j++) out = out t[j] (j < nt ? "/" : "")
  sub(/\/$/, "", out)
  return out == "" ? "." : out
}
# Existing path named by p, with or without .md; "" when none. Sets NOEXT.
function found(p) {
  NOEXT = 0
  if (p in SET) return p
  if ((p ".md") in SET) { NOEXT = 1; return p ".md" }
  return ""
}
function fix(target, wiki,   path, suffix, trail, p, q, r, loose, p2) {
  path = target; suffix = ""
  # String regexes: a /re/ constant in a ternary is a 0/1 match against $0.
  if (match(path, wiki ? "\\\\?[|#]" : "[#? \t]")) {
    suffix = substr(path, RSTART); path = substr(path, 1, RSTART - 1)
  }
  if (path == "" || path ~ /^[A-Za-z][A-Za-z0-9+.-]*:/) return target
  trail = sub(/\/$/, "", path) ? "/" : ""
  if (substr(path, 1, 1) == "/") {
    p = found(norm(path))
    if (p == "" || NOEXT || moved(p) == p) return target
    return "/" moved(p) trail suffix
  }
  loose = 0
  p = found(norm(dirof(ENVIRON["OLD"]) "/" path))
  # Foam also resolves a wikilink written from the repo or the foam root.
  if (p == "" && wiki && path ~ /\// && path !~ /^\./) {
    loose = 1
    p = found(norm(path))
    if (p == "") p = found(norm("foam/" path))
  }
  # A relative foam/prd/plans path that names no file yet (a template placeholder).
  # Retarget it the same way once the source file itself moves. An absolute path,
  # or one that normalizes outside the repo, stays for a human.
  if (p == "") {
    if (substr(path, 1, 1) != "/") {
      p2 = norm(dirof(ENVIRON["OLD"]) "/" path)
      if (p2 != "\001" && p2 != "" && p2 ~ /^(foam|prd|plans)(\/|$)/) {
        q = moved(p2)
        if (!(q == p2 && ENVIRON["OLD"] == ENVIRON["NEW"])) {
          r = rel(dirof(ENVIRON["NEW"]), q)
          if (r != path && "./" r != path) return r trail suffix
        }
      }
    }
    return target
  }
  q = moved(p)
  if (q == p && (loose || ENVIRON["OLD"] == ENVIRON["NEW"])) return target
  r = rel(dirof(ENVIRON["NEW"]), q)
  if (NOEXT) sub(/\.md$/, "", r)
  if (r == path || "./" r == path) return target
  return r trail suffix
}
# Path mentions in instruction text (never inside a link, which fix() owns).
# skip_tree: an indented child of a fenced `foam/` root. Prefixing it doubles foam/.
function prose(s,   out, pre, hit, rest, prev) {
  if (ENVIRON["PROSE"] != 1 || skip_tree) return s
  out = ""
  while (match(s, /(prd|plans)\//)) {
    pre = substr(s, 1, RSTART - 1); hit = substr(s, RSTART, RLENGTH); rest = substr(s, RSTART + RLENGTH)
    out = out pre
    prev = out == "" ? "" : substr(out, length(out), 1)
    if (prev !~ /[A-Za-z0-9_.\/-]/ && (rest !~ /^[a-z]/ || rest ~ /^(template|graph\/)/)) out = out "foam/"
    out = out hit
    s = rest
  }
  return out s
}
function trail_spaces(s,   n) {
  n = 0
  while (n < length(s) && substr(s, length(s) - n, 1) == " ") n++
  return n
}
function spaces(n,   s, i) {
  s = ""
  for (i = 0; i < n; i++) s = s " "
  return s
}
# Unescaped pipe indexes (1-based). Clear the array first: nawk keeps old slots.
function pipes(s, a,   i, n, c) {
  delete a
  n = 0
  for (i = 1; i <= length(s); i++) {
    c = substr(s, i, 1)
    if (c == "\\") { i++; continue }
    if (c == "|") a[++n] = i
  }
  return n
}
# A cell whose trailing-space run is at least 2 is column padding. Put that width back
# after a shorter or longer link. One syntactic space is left alone.
function pad_table(orig, now,   n, m, a, b, i, oc, nc, body, pad, out) {
  if (substr(orig, 1, 1) != "|" || substr(now, 1, 1) != "|") return now
  n = pipes(orig, a)
  m = pipes(now, b)
  if (n != m || n < 2) return now
  out = ""
  for (i = 1; i < n; i++) {
    oc = substr(orig, a[i] + 1, a[i + 1] - a[i] - 1)
    nc = substr(now, b[i] + 1, b[i + 1] - b[i] - 1)
    if (trail_spaces(oc) >= 2) {
      body = substr(nc, 1, length(nc) - trail_spaces(nc))
      pad = length(oc) - length(body)
      if (pad < 1) pad = 1
      out = out substr(now, b[i], 1) body spaces(pad)
    } else out = out substr(now, b[i], 1) nc
  }
  return out substr(now, b[n])
}
BEGIN { while ((getline line < ENVIRON["SETFILE"]) > 0) SET[line] = 1; fence = 0; foam_at = -1 }
{
  s = $0; out = ""; skip_tree = 0
  if ($0 ~ /^```/) {
    fence = !fence
    foam_at = -1
  } else if (fence && $0 ~ /^ *foam\/([ \t#]|$)/) {
    foam_at = match($0, /[^ ]/) ? RSTART - 1 : 0
  } else if (fence && foam_at >= 0 && match($0, /^ */)) {
    if (RLENGTH > foam_at && substr($0, RLENGTH + 1) ~ /^(prd|plans)\//) skip_tree = 1
  }
  if (match(s, /^[ \t]*\[[^][]+\]:[ \t]+[^ \t]+/)) {
    head = substr(s, 1, RLENGTH); s = substr(s, RLENGTH + 1)
    match(head, /[^ \t]+$/)
    out = substr(head, 1, RSTART - 1) fix(substr(head, RSTART), 0)
  }
  while (match(s, /\]\([^)]*\)|\[\[[^]]+\]\]/)) {
    pre = substr(s, 1, RSTART - 1); link = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH)
    out = out prose(pre)
    if (substr(link, 1, 1) == "[") out = out "[[" fix(substr(link, 3, length(link) - 4), 1) "]]"
    else out = out "](" fix(substr(link, 3, length(link) - 3), 0) ")"
  }
  out = out prose(s)
  if (substr($0, 1, 1) == "|" && out != $0) out = pad_table($0, out)
  if (out != $0) changed = 1
  print out
}
END { if (changed) exit 3 }
AWK

: >"$T/rewrites"
while IFS= read -r f; do
  case "$f" in
    *.md | *.mdc) ;;
    *) continue ;;
  esac
  [ -f "$f" ] && [ ! -L "$f" ] || continue
  case "$f" in prd/* | plans/*) new="foam/$f" ;; *) new="$f" ;; esac
  case "$new" in
    AGENTS.md | .cursor/rules/* | foam/index.md | foam/README.md | foam/product/documentation-layout.md) prose=1 ;;
    *) prose=0 ;;
  esac
  mkdir -p "$(dirname "$T/out/$new")"
  rc=0
  OLD="$f" NEW="$new" PROSE="$prose" SETFILE="$T/set" awk -f "$T/links.awk" "$f" >"$T/out/$new" || rc=$?
  case "$rc" in
    0) ;;
    3) printf '%s\n' "$new" >>"$T/rewrites" ;;
    *) die "link rewrite failed on $f, nothing moved" ;;
  esac
done <"$T/files"

if [ "$DRY" = 1 ]; then
  while IFS= read -r f; do printf 'would move    %s -> foam/%s\n' "$f" "$f"; done <"$T/moves"
  while IFS= read -r f; do printf 'would rewrite %s\n' "$f"; done <"$T/rewrites"
else
  while IFS= read -r f; do
    mkdir -p "$(dirname "foam/$f")"
    git mv -- "$f" "foam/$f"
    printf 'moved     %s -> foam/%s\n' "$f" "$f"
  done <"$T/moves"
  while IFS= read -r f; do
    cat "$T/out/$f" >"$f"
    git add -u -- "$f"
    printf 'rewritten %s\n' "$f"
  done <"$T/rewrites"
  for d in prd plans; do
    [ ! -d "$d" ] || find "$d" -depth -type d -empty -exec rmdir {} \;
    [ ! -d "$d" ] || printf 'left behind: %s/ still holds untracked (ignored) files\n' "$d"
  done
fi

printf '\n%s file(s) to foam/, %s file(s) with rewritten links or paths\n' \
  "$(grep -c . "$T/moves")" "$(grep -c . "$T/rewrites" || true)"

# Non-markdown leftovers (CI, code): markdown is rewritten above, never listed here.
_left="$(git grep -lE '(\.\./|\]\(|\[\[)(prd|plans)/' -- . ':(exclude)foam' ':(exclude)prd' \
  ':(exclude)plans' ':(exclude)AGENTS.md' ':(exclude)README.md' ':(exclude).cursor/rules' 2>/dev/null \
  | grep -vE '\.(md|mdc)$' || true)"
[ -z "$_left" ] || printf 'check by hand (links to the old paths, not rewritten):\n%s\n' "$_left"

if [ "$DRY" = 1 ]; then
  echo 'dry run: nothing changed'
else
  echo 'Nothing committed. Review with `git diff --cached -M`, then commit.'
fi

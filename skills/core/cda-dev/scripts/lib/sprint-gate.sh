#!/usr/bin/env bash
# shellcheck shell=bash
# Source-only library (no main). Source after lib/worktree.sh and lib/verify.sh.
#
# One verify-gate for a batch of open PRs (issue #635). Merges their heads, in
# the order given, into local branch integration/<ORCH_RUN_ID> (merge, no
# rebase) and runs the gate role once. Does not merge any PR into the default
# branch and does not call gh pr merge — that stays on the ADR-016 path.

# Drop a detached worktree. Never touches the repo's current branch.
_sg_drop() {
  local repo="$1" dest="$2"
  if [ -n "$dest" ]; then
    git -C "$repo" worktree remove --force "$dest" >/dev/null 2>&1 || true
    rm -rf "$dest"
  fi
  git -C "$repo" worktree prune >/dev/null 2>&1 || true
}

# stdout: commit sha of the integration base. origin/<default> when origin
# exists (fetched); otherwise the repo's current branch.
_sg_base_sha() {
  local repo="$1" base
  if git -C "$repo" remote get-url origin >/dev/null 2>&1; then
    orch_sync_default "$repo" || return 1
    git -C "$repo" rev-parse "${ORCH_BASE}^{commit}"
    return
  fi
  base="$(git -C "$repo" symbolic-ref --quiet --short HEAD)" || {
    printf 'gate: cannot resolve a base branch (no origin, detached HEAD)\n' >&2
    return 1
  }
  git -C "$repo" rev-parse "${base}^{commit}"
}

# stdout: head oid of PR $2 (the oid gh returned). Fetches refs/heads/<name>
# from origin when that oid is not already local. '+' so a rewritten branch
# replaces the remote-tracking ref. Rejects refspecs (colon, .., leading dash).
_sg_resolve_pr() {
  local repo="$1" pr="$2" line name oid
  line="$(gh pr view "$pr" --json headRefName,headRefOid -q '.headRefName + " " + .headRefOid')" || {
    printf 'gate: cannot resolve PR #%s\n' "$pr" >&2
    return 1
  }
  name="${line%% *}"
  oid="${line#* }"
  if [[ ! "$oid" =~ ^[0-9a-f]{40}$ ]]; then
    printf 'gate: bad head oid for PR #%s\n' "$pr" >&2
    return 1
  fi
  if ! git -C "$repo" cat-file -e "${oid}^{commit}" 2>/dev/null; then
    case "$name" in
      ''|*[!A-Za-z0-9._/-]*|*..*|-*|*/)
        printf 'gate: bad head ref for PR #%s\n' "$pr" >&2
        return 1
        ;;
    esac
    git -C "$repo" fetch -q origin "+refs/heads/${name}:refs/remotes/origin/${name}" || {
      printf 'gate: fetch PR #%s (%s) failed\n' "$pr" "$name" >&2
      return 1
    }
    if ! git -C "$repo" cat-file -e "${oid}^{commit}" 2>/dev/null; then
      printf 'gate: fetch PR #%s (%s) did not bring %s\n' "$pr" "$name" "$oid" >&2
      return 1
    fi
  fi
  printf '%s\n' "$oid"
}

# Merge oid $2 into worktree $1 as "merge PR #$3". Stdout stays clean.
_sg_merge() {
  git -C "$1" \
    -c user.email=orch-gate@localhost \
    -c user.name='orch gate' \
    merge --no-ff --no-edit -m "merge PR #$3" "$2" >&2
}

# First already-merged PR (args after $4) whose diff against base touches a
# conflicted path in $4 (newline-separated). Prints that PR number.
_sg_partner() {
  local repo="$1" base="$2" state="$3" files="$4" pr pfiles f
  shift 4
  for pr in "$@"; do
    pfiles="$(git -C "$repo" diff --name-only "$base" "$(cat "$state/$pr")")" || continue
    while IFS= read -r f; do
      [ -n "$f" ] || continue
      if printf '%s\n' "$pfiles" | grep -Fxq -- "$f"; then
        printf '%s\n' "$pr"
        return 0
      fi
    done <<<"$files"
  done
  return 1
}

# 0 = gate passed, 1 = gate failed, 4 = no verify command.
_sg_run_gate() {
  local dest="$1" log="$2"
  mkdir -p "$(dirname "$log")"
  if ! orch_resolve_verify "$dest" gate >/dev/null; then
    return 4
  fi
  if orch_run_verify "$dest" gate >"$log" 2>&1; then
    return 0
  fi
  return 1
}

# Detached worktree at $3, then merge the PR numbers in $@. Same codes as
# _sg_run_gate, plus 5 when a subset merge conflicts (the full set had merged).
_sg_verify_prs() {
  local repo="$1" dest="$2" base="$3" log="$4" state="$5" pr oid grc
  shift 5
  git -C "$repo" worktree remove --force "$dest" >/dev/null 2>&1 || true
  rm -rf "$dest"
  orch_disk_guard "$dest" "$repo" || return 5
  git -C "$repo" worktree add --detach "$dest" "$base" >&2 || return 5
  for pr in "$@"; do
    oid="$(cat "$state/$pr")"
    if ! _sg_merge "$dest" "$oid" "$pr"; then
      git -C "$dest" merge --abort >&2 || true
      printf 'gate: bisect merge of PR #%s conflicted\n' "$pr" >&2
      return 5
    fi
  done
  _sg_run_gate "$dest" "$log" || grc=$?
  return "${grc:-0}"
}

# Build integration/<run_id>, run verify-gate, print verdicts.
# 0 all pass, 1 a PR failed or the base failed, 2 usage, 3 conflict (stderr
# names the pair; no verdicts). Never merges into the default branch.
orch_sprint_gate() {
  local repo="$1" pr oid base dest state branch run_id files partner
  local vrc=0 grc=0 any=0
  local -a prs=() good=() merged=()
  shift
  [ "$#" -ge 1 ] || { printf 'gate: need at least one PR\n' >&2; return 2; }
  repo="$(cd "$repo" && pwd)"
  local seen=" "
  for pr in "$@"; do
    case "$pr" in
      ''|*[!0-9]*) printf 'gate: not a PR number: %s\n' "$pr" >&2; return 2 ;;
    esac
    case "$seen" in
      *" $pr "*) printf 'gate: duplicate PR #%s\n' "$pr" >&2; return 2 ;;
    esac
    seen="$seen$pr "
    prs+=("$pr")
  done
  run_id="${ORCH_RUN_ID:-$(date -u +%Y%m%dT%H%M%SZ)-$$}"
  if [[ ! "$run_id" =~ ^[A-Za-z0-9._-]+$ ]]; then
    printf 'gate: bad ORCH_RUN_ID\n' >&2
    return 2
  fi
  branch="integration/$run_id"
  if git -C "$repo" show-ref --verify --quiet "refs/heads/$branch"; then
    printf 'gate: branch %s already exists\n' "$branch" >&2
    return 1
  fi
  base="$(_sg_base_sha "$repo")" || return 1
  state="$(mktemp -d)"
  # Under the repo so orch_disk_guard measures .orch/'s filesystem (ADR-017).
  dest="$repo/.orch/worktrees/gate-$run_id"
  for pr in "${prs[@]}"; do
    oid="$(_sg_resolve_pr "$repo" "$pr")" || {
      rm -rf "$state"
      return 1
    }
    printf '%s\n' "$oid" >"$state/$pr"
  done

  orch_disk_guard "$dest" "$repo" || {
    rm -rf "$state"
    return 1
  }
  mkdir -p "$(dirname "$dest")"
  # A killed run leaves this path; it is ephemeral, so replace it.
  if [ -e "$dest" ]; then
    _sg_drop "$repo" "$dest"
  fi
  git -C "$repo" worktree add --detach "$dest" "$base" >&2 || {
    _sg_drop "$repo" "$dest"
    rm -rf "$state"
    return 1
  }
  for pr in "${prs[@]}"; do
    oid="$(cat "$state/$pr")"
    if _sg_merge "$dest" "$oid" "$pr"; then
      merged+=("$pr")
      continue
    fi
    files="$(git -C "$dest" diff --name-only --diff-filter=U || true)"
    git -C "$dest" merge --abort >&2 || true
    _sg_drop "$repo" "$dest"
    if [ -z "$files" ]; then
      rm -rf "$state"
      printf 'gate: merge PR #%s failed\n' "$pr" >&2
      return 1
    fi
    partner=""
    if [ "${#merged[@]}" -gt 0 ]; then
      partner="$(_sg_partner "$repo" "$base" "$state" "$files" "${merged[@]}")" || partner=""
    fi
    if [ -z "$partner" ]; then
      if [ "${#merged[@]}" -eq 0 ]; then
        partner="base"
      else
        partner="${merged[${#merged[@]}-1]}"
      fi
    fi
    rm -rf "$state"
    if [ "$partner" = base ]; then
      printf 'conflict: PR #%s base\n' "$pr" >&2
    else
      printf 'conflict: PR #%s #%s\n' "$partner" "$pr" >&2
    fi
    return 3
  done

  vrc=0
  _sg_run_gate "$dest" "$repo/.orch/gate-verify.log" || vrc=$?
  oid="$(git -C "$dest" rev-parse HEAD)"
  _sg_drop "$repo" "$dest"
  if [ "$vrc" -eq 4 ]; then
    rm -rf "$state"
    printf 'gate: no verify command\n' >&2
    return 1
  fi
  git -C "$repo" branch "$branch" "$oid"
  printf 'integration: %s\n' "$branch"
  if [ "$vrc" -eq 0 ]; then
    for pr in "${prs[@]}"; do
      printf 'verdict PR #%s pass\n' "$pr"
    done
    rm -rf "$state"
    return 0
  fi

  # One gate per prefix on red (the brief allows this linear pass).
  grc=0
  _sg_verify_prs "$repo" "$dest" "$base" "$repo/.orch/gate-base.log" "$state" || grc=$?
  if [ "$grc" -eq 4 ]; then
    _sg_drop "$repo" "$dest"
    rm -rf "$state"
    printf 'gate: no verify command\n' >&2
    return 1
  fi
  if [ "$grc" -ne 0 ] && [ "$grc" -ne 1 ]; then
    _sg_drop "$repo" "$dest"
    rm -rf "$state"
    printf 'gate: could not check the base\n' >&2
    return 1
  fi
  if [ "$grc" -ne 0 ]; then
    _sg_drop "$repo" "$dest"
    rm -rf "$state"
    printf 'gate: base failed\n' >&2
    for pr in "${prs[@]}"; do
      printf 'verdict PR #%s unknown\n' "$pr"
    done
    return 1
  fi
  for pr in "${prs[@]}"; do
    grc=0
    if [ "${#good[@]}" -eq 0 ]; then
      _sg_verify_prs "$repo" "$dest" "$base" "$repo/.orch/gate-pr-$pr.log" "$state" "$pr" || grc=$?
    else
      _sg_verify_prs "$repo" "$dest" "$base" "$repo/.orch/gate-pr-$pr.log" "$state" "${good[@]}" "$pr" || grc=$?
    fi
    case "$grc" in
      0)
        good+=("$pr")
        printf 'verdict PR #%s pass\n' "$pr"
        ;;
      1)
        any=1
        printf 'verdict PR #%s fail\n' "$pr"
        ;;
      4)
        _sg_drop "$repo" "$dest"
        rm -rf "$state"
        printf 'gate: no verify command\n' >&2
        return 1
        ;;
      *)
        _sg_drop "$repo" "$dest"
        rm -rf "$state"
        printf 'gate: bisect could not build the subset including PR #%s\n' "$pr" >&2
        return 1
        ;;
    esac
  done
  _sg_drop "$repo" "$dest"
  rm -rf "$state"
  [ "$any" -eq 0 ] || return 1
  return 0
}

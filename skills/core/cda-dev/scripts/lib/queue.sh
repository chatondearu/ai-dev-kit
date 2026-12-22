#!/usr/bin/env bash
# shellcheck shell=bash
# Source-only library (no main). Durable job queue for the run that holds the repo
# lock (ADR-020 decision 4, amended 2026-12-11; PLAN-549). Layout under
# <repo>/.orch/queue/:
#   <job>.json                        queued job (temp name in the same dir, then mv)
#   claimed/<run_id>/<job>.json       owned by run <run_id> (rename = one owner)
#   claimed/<run_id>/<job>.json.<wid>.pid    pid of the job subshell of worker <wid>
#   …/<job>.json.<wid>.done           worker <wid> of the job has ended
#   bad/<job>.json                    rejected by orch_queue_validate
#   holder.pid                        pid of the run that holds the lock
#   log/<job>.log                     output of the job's drain waiter
# A job file is data: never eval'd; env keys pass an allowlist, ids a pattern.

_ORCH_QUEUE_LIB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=cdamux_state.sh
source "$_ORCH_QUEUE_LIB_DIR/cdamux_state.sh"

# Env a job may carry. Lock, run id and repo variables are never copied.
ORCH_QUEUE_ENV_KEYS="ORCH_AGENT ORCH_MAX_ITER ORCH_FORCE_CLEAN ORCH_SILENT_GRAPH_SECS ORCH_HEARTBEAT_SECS ORCH_CI_TIMEOUT ORCH_TIER ORCH_TIER_MAX"
# Run-scoped variables a drain run must not inherit from the run that started it.
ORCH_QUEUE_RUN_VARS="ORCH_RUN_ID ORCH_JOB_REQUESTER ORCH_PROGRESS_IDS ORCH_PROGRESS_PID ORCH_WORKER_ID ORCH_WT ORCH_WORKER_BRANCH ORCH_PUSH_BRANCH ORCH_VERIFY_TRUST ORCH_HEARTBEAT_PID ORCH_HEARTBEAT_IDS ORCH_HEARTBEAT_STARTED ORCH_RUN_LIVE ORCH_RUN_FINISHED ORCH_BASE ORCH_DEFAULT_BRANCH ORCH_ROLE"

# Holder-side state (main process): pending "file|wid" entries, wid → requester map
# (for the interrupt path), and the holder's own ids (dedupe).
ORCH_QUEUE_PENDING=()
declare -gA ORCH_JOB_REQ=()
ORCH_OWN_IDS=()

orch_queue_dir() {
  printf '%s/.orch/queue\n' "${ORCH_REPO:-.}"
}

orch_queue_poll_secs() {
  printf '%s\n' "${ORCH_QUEUE_POLL_SECS:-1}"
}

orch_queue_env_allowed() {
  case " $ORCH_QUEUE_ENV_KEYS " in *" $1 "*) return 0 ;; esac
  return 1
}

# PR number from N or a PR URL (trailing slashes ignored).
orch_pr_number() {
  local p="$1"
  while [ "${p%/}" != "$p" ]; do p="${p%/}"; done
  printf '%s\n' "${p##*/}"
}

# Job id: sortable UTC stamp + random suffix.
orch_queue_new_id() {
  printf '%s-%04x%04x\n' "$(date -u +%Y%m%dT%H%M%SZ)" "$RANDOM" "$RANDOM"
}

# 0 when job file $1 is well formed: known mode, numeric PR, ids matching the issue or
# foam-slug pattern, a requester id, string env values under allowlisted keys.
orch_queue_validate() {
  local f="$1" k
  command -v jq >/dev/null 2>&1 || return 1
  jq -e '
    type == "object"
    and (.id | type == "string" and test("^[0-9]{8}T[0-9]{6}Z-[0-9a-f]{8}$"))
    and (.requester | type == "string" and test("^[A-Za-z0-9._-]{0,64}$"))
    and (.env | type == "object") and ([.env[] | type == "string"] | all)
    and (.issues | type == "array")
    and ([.issues[] | type == "string" and test("^[A-Za-z0-9][A-Za-z0-9_-]{0,79}$")] | all)
    and (.pr | type == "string")
    and ((.mode == "ready-pickup" and (.issues | length) > 0 and .pr == "")
         or (.mode == "pr-fix" and (.issues | length) == 0 and (.pr | test("^[0-9]{1,9}$"))))
  ' "$f" >/dev/null 2>&1 || return 1
  while IFS= read -r k; do
    orch_queue_env_allowed "$k" || return 1
  done < <(jq -r '.env | keys[]' "$f" 2>/dev/null)
}

# Write one job atomically. Args: mode pr requester env_json [issue...].
# Prints the job id; returns 1 when the job cannot be written or is invalid.
orch_queue_enqueue() {
  local mode="$1" pr="$2" requester="$3" env="$4" q id tmp
  shift 4
  command -v jq >/dev/null 2>&1 || return 1
  q="$(orch_queue_dir)"
  mkdir -p "$q" 2>/dev/null || return 1
  id="$(orch_queue_new_id)"
  tmp="$q/.tmp.$id"
  if ! jq -cn --arg id "$id" --arg created "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
      --arg mode "$mode" --arg pr "$pr" --arg requester "$requester" --argjson env "$env" \
      '{id:$id, created:$created, mode:$mode, issues:$ARGS.positional, pr:$pr,
        requester:$requester, env:$env}' --args "$@" >"$tmp" 2>/dev/null \
    || ! orch_queue_validate "$tmp" \
    || ! mv "$tmp" "$q/$id.json" 2>/dev/null; then
    rm -f "$tmp" 2>/dev/null || true
    return 1
  fi
  printf '%s\n' "$id"
}

# Path of job $1, queued or claimed by any run. Returns 1 when it is gone.
orch_queue_find() {
  local q f
  q="$(orch_queue_dir)"
  for f in "$q/$1.json" "$q"/claimed/*/"$1.json"; do
    [ -f "$f" ] && { printf '%s\n' "$f"; return 0; }
  done
  return 1
}

# Worker ids of a job: its issues, or pr-<n>.
orch_queue_job_ids() {
  jq -r 'if .mode == "pr-fix" then "pr-" + .pr else .issues[] end' "$1" 2>/dev/null
}

_orch_queue_pid_alive() {
  local p
  p="$(cat "$1" 2>/dev/null || true)"
  [[ "$p" =~ ^[0-9]+$ ]] && kill -0 "$p" 2>/dev/null
}

# 0 when one pid file of claimed job $1 names a live process.
orch_queue_job_live() {
  local p
  for p in "$1".*.pid; do
    [ -e "$p" ] || continue
    if _orch_queue_pid_alive "$p"; then return 0; fi
  done
  return 1
}

# Lock holders record their pid right after taking the lock; waiters read it.
orch_queue_holder_mark() {
  local q
  q="$(orch_queue_dir)"
  mkdir -p "$q" 2>/dev/null || return 0
  printf '%s\n' "$$" >"$q/holder.pid" 2>/dev/null || true
}

orch_queue_holder_alive() {
  _orch_queue_pid_alive "$(orch_queue_dir)/holder.pid"
}

# Move a rejected job file to bad/ and report it once (stderr; requester when readable).
orch_queue_reject() {
  local f="$1" reason="$2" q name req
  q="$(orch_queue_dir)"
  name="${f##*/}"
  req="$(jq -r '.requester // empty | strings | select(test("^[A-Za-z0-9._-]{1,64}$"))' "$f" 2>/dev/null || true)"
  mkdir -p "$q/bad"
  mv -f "$f" "$q/bad/$name" 2>/dev/null || rm -f "$f"
  printf 'orch: queue: rejected %s (%s), moved to %s/bad/\n' "$name" "$reason" "$q" >&2
  [ -z "$req" ] || orch_cdamux_msg_send "$req" error "orch: queued job ${name%.json} rejected: $reason" "$req"
}

# Claim job file $1 for this run (rename into claimed/<run_id>/). Done markers of an
# earlier attempt travel with it. Prints the claimed path; 1 when another owner won.
orch_queue_claim() {
  local f="$1" dest m
  dest="$(orch_queue_dir)/claimed/${ORCH_RUN_ID:?}"
  mkdir -p "$dest"
  mv "$f" "$dest/${f##*/}" 2>/dev/null || return 1
  for m in "$f".*.done; do
    if [ -e "$m" ]; then mv -f "$m" "$dest/" 2>/dev/null || true; fi
  done
  printf '%s\n' "$dest/${f##*/}"
}

# At start, under the lock: move every claim of another run back to the queue, unless
# one of its pid files names a live process (a free lock does not prove the other
# run's workers are gone: #550, mkdir takeover). That claim stays and counts for dedupe.
orch_queue_requeue_stale() {
  local q d f m
  q="$(orch_queue_dir)"
  [ -d "$q/claimed" ] || return 0
  for d in "$q"/claimed/*/; do
    d="${d%/}"
    [ -d "$d" ] || continue
    [ "${d##*/}" != "${ORCH_RUN_ID:-}" ] || continue
    for f in "$d"/*.json; do
      [ -f "$f" ] || continue
      if orch_queue_job_live "$f"; then continue; fi
      mv "$f" "$q/${f##*/}" 2>/dev/null || continue
      rm -f "$f".*.pid 2>/dev/null || true
      for m in "$f".*.done; do
        if [ -e "$m" ]; then mv -f "$m" "$q/" 2>/dev/null || true; fi
      done
      printf 'orch: queue: requeued %s from run %s\n' "${f##*/}" "${d##*/}" >&2
    done
    rmdir "$d" 2>/dev/null || true
  done
}

# "<wid> <run_id>" for every id owned outside claimed job $1: this run's own ids
# (remaining args), then every other claimed job's ids not yet marked done.
orch_queue_owned_ids() {
  local skip="$1" f id run
  shift
  for id in "$@"; do printf '%s %s\n' "$id" "${ORCH_RUN_ID:-}"; done
  for f in "$(orch_queue_dir)"/claimed/*/*.json; do
    [ -f "$f" ] && [ "$f" != "$skip" ] || continue
    run="${f%/*}"
    run="${run##*/}"
    while IFS= read -r id; do
      [ -n "$id" ] && [ ! -e "$f.$id.done" ] || continue
      printf '%s %s\n' "$id" "$run"
    done < <(orch_queue_job_ids "$f")
  done
}

# Numeric ids of $2.. held by an open blocker in repo $1: "<id> <blocker>" lines.
# Runs the partition in a subshell: its FRONTIER/HELD globals belong to the holder.
_orch_queue_held() {
  local repo="$1"
  shift
  (
    orch_frontier_partition "$repo" "$@"
    for i in "${!HELD_IDS[@]}"; do printf '%s %s\n' "${HELD_IDS[$i]}" "${HELD_REASON[$i]}"; done
  )
}

# Claim the oldest queued job and turn its ids into pending entries. Invalid files go
# to bad/; an id another worker owns gets one `report` to the requester; a held numeric
# issue gets one `error`. Dropped ids are marked done; an emptied job is deleted.
# Returns 1 when nothing is queued.
orch_queue_take() {
  local q f claimed req mode owned id owner keep=() nums=() held h_id h_by
  q="$(orch_queue_dir)"
  for f in "$q"/*.json; do
    [ -f "$f" ] || continue
    if ! orch_queue_validate "$f" || [ "$(jq -r .id "$f" 2>/dev/null)" != "$(basename "$f" .json)" ]; then
      orch_queue_reject "$f" "invalid job file"
      continue
    fi
    claimed="$(orch_queue_claim "$f")" || continue
    req="$(jq -r .requester "$claimed")"
    mode="$(jq -r .mode "$claimed")"
    owned="$(orch_queue_owned_ids "$claimed" "${ORCH_OWN_IDS[@]+"${ORCH_OWN_IDS[@]}"}")"
    while IFS= read -r id; do
      [ -n "$id" ] || continue
      # A requeued job skips ids that already ended.
      [ ! -e "$claimed.$id.done" ] || continue
      owner="$(awk -v i="$id" '$1 == i { print $2; exit }' <<<"$owned")"
      if [ -n "$owner" ]; then
        printf 'orch: queue: #%s not queued: already in run %s\n' "$id" "$owner" >&2
        orch_cdamux_msg_send "$req" report "#$id not queued: already in run $owner" "$req" </dev/null
        : >"$claimed.$id.done"
        continue
      fi
      owned="$owned"$'\n'"$id ${ORCH_RUN_ID:-}"
      keep+=("$id")
    done < <(orch_queue_job_ids "$claimed")
    if [ "$mode" = ready-pickup ] && [ "${#keep[@]}" -gt 0 ] && [ "${ORCH_FRONTIER:-auto}" != 0 ] \
      && [ -n "${GH_REPO:-}" ] && command -v gh >/dev/null 2>&1; then
      for id in "${keep[@]}"; do
        if orch_is_issue_number "$id"; then nums+=("$id"); fi
      done
      if [ "${#nums[@]}" -gt 0 ]; then
        held="$(_orch_queue_held "$GH_REPO" "${nums[@]}")"
        while read -r h_id h_by; do
          [ -n "$h_id" ] || continue
          printf 'orch: queue: holding #%s (%s)\n' "$h_id" "$(orch_held_phrase "$h_by")" >&2
          orch_cdamux_msg_send "$req" error "#$h_id held: $(orch_held_phrase "$h_by")" "$req" </dev/null
          : >"$claimed.$h_id.done"
          for id in "${!keep[@]}"; do
            [ "${keep[$id]}" != "$h_id" ] || unset 'keep[id]'
          done
        done <<<"$held"
        keep=("${keep[@]+"${keep[@]}"}")
      fi
    fi
    if [ "${#keep[@]}" -eq 0 ]; then
      rm -f "$claimed" "$claimed".*.done "$claimed".*.pid 2>/dev/null || true
      return 0
    fi
    for id in "${keep[@]}"; do
      ORCH_QUEUE_PENDING+=("$claimed|$id")
    done
    return 0
  done
  return 1
}

# Start pending entry $1 ("file|wid") in the pool. The subshell records its pid in the
# claim first, takes the requester (ORCH_JOB_REQUESTER, decision 1a) and the job env,
# runs the worker, then finalizes it. CDAMUX_AGENT_ID stays: it stamps the run JSON.
orch_queue_spawn() {
  local f="${1%|*}" id="${1##*|}" req mode pr
  req="$(jq -r .requester "$f")"
  mode="$(jq -r .mode "$f")"
  pr="$(jq -r .pr "$f")"
  (
    set +e
    printf '%s\n' "$BASHPID" >"$f.$id.pid"
    export ORCH_JOB_REQUESTER="$req"
    unset ORCH_WORKER_ID ORCH_WT ORCH_WORKER_BRANCH ORCH_PUSH_BRANCH ORCH_VERIFY_TRUST
    while IFS= read -r k; do
      orch_queue_env_allowed "$k" || continue
      export "$k=$(jq -r --arg k "$k" '.env[$k]' "$f")"
    done < <(jq -r '.env | keys[]' "$f")
    orch_job_reset "$id"
    if [ "$mode" = pr-fix ]; then
      (set -e; orch_pr_fix_one "$pr")
    else
      orch_ready_pickup_one "$id"
    fi
    orch_job_finalize "$f" "$id"
  ) &
  orch_pool_add $!
  ORCH_JOB_REQ[$id]="$req"
  export ORCH_PROGRESS_IDS="${ORCH_PROGRESS_IDS:+$ORCH_PROGRESS_IDS }$id"
  printf 'orch: queue: started #%s (job %s, requester %s)\n' "$id" "$(basename "$f" .json)" "${req:-none}" >&2
}

# Fill free pool slots (max $1): pending entries first, then new jobs. Non-blocking.
orch_queue_dispatch() {
  local max="$1"
  while :; do
    orch_pool_reap
    [ "${#ORCH_POOL_PIDS[@]}" -lt "$max" ] || return 0
    if [ "${#ORCH_QUEUE_PENDING[@]}" -eq 0 ]; then
      orch_queue_take || return 0
      continue
    fi
    orch_queue_spawn "${ORCH_QUEUE_PENDING[0]}"
    ORCH_QUEUE_PENDING=("${ORCH_QUEUE_PENDING[@]:1}")
  done
}

# Run the pool until it is empty and nothing is queued: dispatch, then poll and reap.
# No blocking `wait -n`: a job enqueued mid-run starts as soon as a slot is free.
orch_queue_drain() {
  local max="$1"
  while :; do
    orch_queue_dispatch "$max"
    [ "${#ORCH_POOL_PIDS[@]}" -gt 0 ] || [ "${#ORCH_QUEUE_PENDING[@]}" -gt 0 ] || return 0
    sleep "$(orch_queue_poll_secs)"
  done
}

# Before a queued worker runs: drop the result files and the terminal-line marker of
# an earlier attempt in this run, so they cannot stand in for this one.
orch_job_reset() {
  local id="$1" d
  d="${ORCH_REPO:-.}/.orch/run"
  rm -f "$d/$id.rc" "$d/$id.status" "$d/$id.json" "$d/${ORCH_RUN_ID:-}.$id.parent_msg" 2>/dev/null || true
}

# After a queued worker: error when it left no result, summary line in the holder's
# log, worktree removed on success (ready-pickup), done marker, job end.
orch_job_finalize() {
  local f="$1" id="$2" d rc line
  d="${ORCH_REPO:-.}/.orch/run"
  rc="$(cat "$d/$id.rc" 2>/dev/null || true)"
  [ -n "$rc" ] || orch_progress_set "$id" error "no worker status file"
  line="$(cat "$d/$id.status" 2>/dev/null || true)"
  if [ -n "$line" ]; then
    printf 'summary #%s %s — %s\n' "$id" "${line%%|*}" "${line#*|}"
  elif [ "$rc" = 0 ]; then
    printf 'summary #%s done\n' "$id"
  else
    printf 'summary #%s blocked\n' "$id"
  fi
  case "$id" in
    pr-*) ;; # the pr-fix worktree follows --force-clean
    *)
      if [ "$rc" = 0 ]; then
        bash "$ORCH_ROOT/orch-cleanup.sh" --repo "$ORCH_REPO" --apply \
          "$(basename "$(orch_worktree_path "$ORCH_REPO" "$id" "issue-$id")")" >/dev/null 2>&1 \
          || echo "queue: worktree cleanup failed for #$id (cdamux missing?); worktree kept" >&2
      fi
      ;;
  esac
  : >"$f.$id.done"
  orch_queue_job_maybe_end "$f"
}

# When every id of claimed job $1 is marked done, the one rename that wins removes the
# job and sends the requester one `report` line (ADR-018: not an outcome, no wake).
orch_queue_job_maybe_end() {
  local f="$1" id end req job
  [ -f "$f" ] || return 0
  while IFS= read -r id; do
    [ -n "$id" ] || continue
    [ -e "$f.$id.done" ] || return 0
  done < <(orch_queue_job_ids "$f")
  end="$f.end.${BASHPID:-$$}"
  mv "$f" "$end" 2>/dev/null || return 0
  req="$(jq -r '.requester // empty' "$end" 2>/dev/null || true)"
  job="$(jq -r '.id // empty' "$end" 2>/dev/null || true)"
  rm -f "$end" "$f".*.done "$f".*.pid 2>/dev/null || true
  [ -z "$req" ] || orch_cdamux_msg_send "$req" report "job $job finished in run ${ORCH_RUN_ID:-unknown}" "$req"
}

# Start a detached drain waiter for job $1 (orch-lock-retry.sh --drain). Own session,
# no lock fd, output in log/<job>.log.
orch_queue_start_waiter() {
  local id="$1" q log script
  script="${ORCH_QUEUE_WAITER:-$_ORCH_QUEUE_LIB_DIR/../orch-lock-retry.sh}"
  q="$(orch_queue_dir)"
  mkdir -p "$q/log" 2>/dev/null || return 0
  log="$q/log/$id.log"
  if command -v setsid >/dev/null 2>&1; then
    setsid bash "$script" --drain "$id" --repo "${ORCH_REPO:-.}" </dev/null >>"$log" 2>&1 8>&- 9>&- &
  else
    nohup bash "$script" --drain "$id" --repo "${ORCH_REPO:-.}" </dev/null >>"$log" 2>&1 8>&- 9>&- &
  fi
}

# After the lock is released: a job still queued (or claimed by this run, interrupted)
# gets a drain waiter, so a job enqueued after the last drain is not stranded.
orch_queue_after_release() {
  local q f
  q="$(orch_queue_dir)"
  [ -d "$q" ] || return 0
  if [ "$(cat "$q/holder.pid" 2>/dev/null || true)" = "$$" ]; then
    rm -f "$q/holder.pid" 2>/dev/null || true
  fi
  for f in "$q"/*.json "$q/claimed/${ORCH_RUN_ID:-}"/*.json; do
    [ -f "$f" ] || continue
    orch_queue_start_waiter "$(basename "$f" .json)"
  done
  rmdir "$q/claimed/${ORCH_RUN_ID:-}" 2>/dev/null || true
}

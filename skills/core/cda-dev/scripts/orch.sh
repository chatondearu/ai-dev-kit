#!/usr/bin/env bash
# orch.sh --mode ready-pickup|pr-fix|drain|intake [options]
#   (drain: no own work; run the jobs queued in .orch/queue/ and exit, PLAN-549)
#   --repo DIR           (default: cwd)
#   --issue N            (repeatable for ready-pickup)
#   --pr N|URL           (pr-fix)
#   --agent CMD          (sets ORCH_AGENT)
#   --sandbox            (ORCH_SANDBOX=1)
#   --max-parallel N
#   --max-iter N
#   --fail-fast          (abort on first worker failure instead of continuing)
#   --dry-run            (print plan: worktrees/branches; no agent invoke)
#   --force-clean        (remove worktrees after — only with explicit flag)
#   --graph-plan FILE    (intra-issue fan-out from JSON plan; opt-in)
#   --no-graph           (disable live graph updates under $CDAMUX_HOME/runs/)
#   --gate-batch N…      (one verify-gate on integration/<run_id>; no --mode)
#   -h|--help
# ORCH_TMUX defaults to 1 (ADR-011); set 0 for headless tests; ignored with --sandbox.
set -euo pipefail
# A role inherited from a calling agent (e.g. a pr-fix worker running orch) is not ours.
unset ORCH_ROLE
ROOT="$(cd "$(dirname "$0")" && pwd)"
PROMPTS_DIR="$(cd "$ROOT/../prompts" && pwd)"
export ORCH_PROMPTS_DIR="$PROMPTS_DIR"

# shellcheck source=lib/worktree.sh
source "$ROOT/lib/worktree.sh"
source "$ROOT/lib/agents.sh"
source "$ROOT/lib/verify.sh"
source "$ROOT/lib/sprint-gate.sh"
source "$ROOT/lib/ci.sh"
source "$ROOT/lib/meta.sh"
source "$ROOT/lib/sandbox.sh"
source "$ROOT/lib/loop.sh"
source "$ROOT/lib/graph.sh"
source "$ROOT/lib/progress.sh"
source "$ROOT/lib/frontier.sh"
source "$ROOT/lib/lock.sh"
source "$ROOT/lib/queue.sh"
source "$ROOT/lib/heavy-lock.sh"

MODE=""; REPO="$(pwd)"; DRY=0; SANDBOX=0; FAIL_FAST=0
MAX_P="${ORCH_MAX_PARALLEL:-3}"; MAX_I="${ORCH_MAX_ITER:-10}"
ISSUES=(); PR=""; FORCE_CLEAN=0; NO_PROGRESS=0; GRAPH_PLAN=""
GATE_BATCH=0; GATE_PRS=()

usage() {
  cat <<'EOF'
orch.sh --mode ready-pickup|pr-fix|drain|intake [options]
  (drain: no own work; run the jobs queued in .orch/queue/ and exit)
  --repo DIR           (default: cwd)
  --issue N            (repeatable for ready-pickup)
  --pr N|URL           (pr-fix)
  --agent CMD          (sets ORCH_AGENT)
  --sandbox            (ORCH_SANDBOX=1)
  --max-parallel N
  --max-iter N
  --fail-fast          (abort on first worker failure instead of continuing)
  --dry-run            (print plan: worktrees/branches; no agent invoke)
  --force-clean        (remove worktrees after — only with explicit flag)
  --no-progress        (disable TTY progress dashboard; ORCH_PROGRESS=0)
  --no-graph           (disable live graph under $CDAMUX_HOME/runs/)
  --graph-plan FILE    (intra-issue task fan-out JSON; opt-in)
  --gate-batch N…      (one verify-gate on integration/<run_id>; not with --mode)
  -h|--help

Env defaults: ORCH_TMUX=1 (headless: ORCH_TMUX=0 or --sandbox).
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --mode) MODE="$2"; shift;;
    --repo) REPO="$2"; shift;;
    --issue) ISSUES+=("$2"); shift;;
    --pr) PR="$2"; shift;;
    --agent) ORCH_AGENT="$2"; export ORCH_AGENT; shift;;
    --sandbox) SANDBOX=1;;
    --max-parallel) MAX_P="$2"; shift;;
    --max-iter) MAX_I="$2"; shift;;
    --fail-fast) FAIL_FAST=1;;
    --dry-run) DRY=1;;
    --force-clean) FORCE_CLEAN=1;;
    --no-progress) NO_PROGRESS=1;;
    --no-graph) export ORCH_GRAPH=0;;
    --graph-plan) GRAPH_PLAN="$2"; shift;;
    --gate-batch)
      GATE_BATCH=1
      shift
      while [ $# -gt 0 ] && [ "${1#--}" = "$1" ]; do
        case "$1" in
          ''|*[!0-9]*) echo "orch: --gate-batch: not a PR number: $1" >&2; exit 2 ;;
        esac
        GATE_PRS+=("$1")
        shift
      done
      continue
      ;;
    -h|--help) usage; exit 0;;
    *) echo "unknown: $1" >&2; exit 2;;
  esac
  shift
done

if [ "$GATE_BATCH" = 1 ] && [ -n "$MODE" ]; then
  echo "orch: --gate-batch does not combine with --mode" >&2
  exit 2
fi
if [ "$GATE_BATCH" = 1 ]; then
  if [ "${#GATE_PRS[@]}" -eq 0 ]; then
    echo "orch: need --gate-batch PR..." >&2
    exit 2
  fi
  MODE=gate-batch
fi

# Ctrl-C / SIGTERM must not orphan headless agents (they would keep editing and pushing).
# Kills this process group (workers, agents, dashboard). Armed after the libs are sourced, so
# sourcing them from a test never installs it. Run orch in its own group (`setsid`, or `set -m`)
# when launching it from a script that must survive an interrupt.
# ORCH_TMUX=1 agents live in tmux, outside this group: kill their sessions too.
orch_on_signal() {
  trap '' INT TERM
  ORCH_ABORT_REASON="interrupted by SIG$1"
  kill -TERM 0 2>/dev/null || true
  orch_tmux_kill_run || true
  exit 130
}
# Workers still in flight when the run dies → `error` on the board and in the cdamux
# registry (agent status), so nothing stays `working` (H9).
orch_progress_abort_open() {
  local id line
  for id in ${ORCH_PROGRESS_IDS:-}; do
    line="$(cat "$(orch_progress_dir)/${id}.status" 2>/dev/null || true)"
    case "${line%%|*}" in done|error|blocked) continue ;; esac
    # A queued job's worker reports to its requester (PLAN-549).
    if [ -n "${ORCH_JOB_REQ[$id]+x}" ]; then
      ORCH_JOB_REQUESTER="${ORCH_JOB_REQ[$id]}" orch_progress_set "$id" error "$1" || true
    else
      orch_progress_set "$id" error "$1" || true
    fi
  done
}
# Any non-zero exit after the lock that did not finish the run (crash, early block,
# interrupt; Q12): the run must not stay `running` nor the parent wait forever. Mark its
# open workers and the run blocked/error, tell the parent (kind error), free the build
# dirs of finished worktrees (interrupted ones keep theirs for the retry), release the lock.
orch_on_exit() {
  local rc=$? reason
  trap - EXIT
  if declare -F orch_heartbeat_stop >/dev/null 2>&1; then
    orch_heartbeat_stop || true
  fi
  if [ "$rc" -ne 0 ] && [ -n "${ORCH_RUN_LIVE:-}" ] && [ -z "${ORCH_RUN_FINISHED:-}" ]; then
    reason="${ORCH_ABORT_REASON:-exited (code $rc)}"
    orch_progress_abort_open "run $reason" || true
    orch_graph_finish interrupted "$reason" || true
    orch_free_build_dirs "$ORCH_REPO" || true
  fi
  _orch_release_lock
  # Jobs queued after the last drain (or claimed by an interrupted run) get a waiter.
  if [ -n "${ORCH_RUN_LIVE:-}" ]; then
    orch_queue_after_release || true
  fi
  exit "$rc"
}
trap 'orch_on_signal INT' INT
trap 'orch_on_signal TERM' TERM
trap orch_on_exit EXIT

export ORCH_MAX_PARALLEL="$MAX_P" ORCH_MAX_ITER="$MAX_I" ORCH_SANDBOX="$SANDBOX"
export ORCH_FAIL_FAST="$FAIL_FAST" ORCH_FORCE_CLEAN="$FORCE_CLEAN" ORCH_ROOT="$ROOT"
REPO="$(orch_repo_root "$REPO")"
export ORCH_REPO="$REPO"
# gh resolves the repo from cwd; pin it to --repo so a run started outside the repo
# (e.g. a global orchestrator) does not silently fail every issue/PR lookup.
if command -v gh >/dev/null 2>&1 && GH_REPO="$(orch_gh_repo_slug "$REPO")"; then
  export GH_REPO
else
  unset GH_REPO
fi
if [ "$NO_PROGRESS" = 1 ]; then
  export ORCH_PROGRESS=0
fi
# One run id for $CDAMUX_HOME/runs/<id>.json and tmux worker sessions (orch-<run>-<worker>).
# A drain run may start in the same second as the run it follows: keep the ids apart.
if [ "$MODE" = drain ] && [ -z "${ORCH_RUN_ID:-}" ]; then
  ORCH_RUN_ID="$(date -u +%Y%m%dT%H%M%SZ)-drain$$"
fi
export ORCH_RUN_ID="${ORCH_RUN_ID:-$(date -u +%Y%m%dT%H%M%SZ)}"
# ADR-011 §1: tmux workers by default; tests set ORCH_TMUX=0; --sandbox forces headless.
# Warn only when the caller explicitly asked for tmux and sandbox overrides it.
_ORCH_TMUX_WAS="${ORCH_TMUX-}"
export ORCH_TMUX="${ORCH_TMUX:-1}"
if [ "$SANDBOX" = 1 ]; then
  if [ "${_ORCH_TMUX_WAS}" = "1" ]; then
    echo "orch: ORCH_TMUX ignored with --sandbox (tmux runs agents outside bwrap)" >&2
  fi
  export ORCH_TMUX=0
fi
unset _ORCH_TMUX_WAS
if [ -n "${ORCH_TIERS_FILE:-}" ] && [ ! -r "$ORCH_TIERS_FILE" ]; then
  echo "orch: ORCH_TIERS_FILE not readable: $ORCH_TIERS_FILE" >&2
  exit 2
fi
case "${ORCH_TIER_MAX:-large}" in small|medium|large|xxl) ;; *)
  echo "orch: ORCH_TIER_MAX must be small, medium, large or xxl (got: $ORCH_TIER_MAX)" >&2
  exit 2 ;;
esac

orch_apply_agents_orch_flags

# GitHub author associations allowed to write the worker contract (brief, body markers).
_orch_trusted_assoc() {
  case "${1:-}" in OWNER|MEMBER|COLLABORATOR) return 0 ;; esac
  return 1
}

# True if issue $1 was opened by a trusted author (fail closed on gh errors).
orch_issue_author_trusted() {
  local assoc
  assoc="$(gh api "repos/{owner}/{repo}/issues/$1" -q .author_association 2>/dev/null || true)"
  _orch_trusted_assoc "$assoc"
}

# Write the latest triage agent brief for issue $1 into $2. Returns 0 if found.
# Only OWNER/MEMBER/COLLABORATOR comments count: anyone else could write the contract.
orch_fetch_agent_brief() {
  local id="$1" dest="$2" body="" raw=""
  mkdir -p "$(dirname "$dest")"
  if ! command -v gh >/dev/null 2>&1 || ! command -v jq >/dev/null 2>&1; then
    return 1
  fi
  # Do not pass --comments with --json (gh rejects the combination).
  raw="$(gh issue view "$id" --json comments)" || {
    printf 'orch: gh issue view %s failed (repo: %s)\n' "$id" "${GH_REPO:-cwd}" >&2
    return 1
  }
  [ -n "$raw" ] || return 1
  body="$(printf '%s' "$raw" | jq -r \
    '[.comments[] | select(.authorAssociation | IN("OWNER","MEMBER","COLLABORATOR")) | .body]
     | map(select(test("## Agent Brief"))) | last // empty' \
    2>/dev/null || true)"
  if [ -z "$body" ] || [ "$body" = "null" ]; then
    return 1
  fi
  printf '%s\n' "$body" >"$dest"
  return 0
}

# Use the foam card of issue $2 as the brief: copy it to $3 and set ORCH_CARD_TITLE.
# The text is read from the base ref (ORCH_BASE), not from worktree $1: a reused worktree or
# branch already ran `claim` (in-progress) or may carry an edited card, so only merged text
# becomes the contract (ADR-006). A card is a brief when its status is `ready` and it has
# a `## Acceptance` section. Returns 0 if so.
orch_foam_card_brief() {
  local wt="$1" id="$2" dest="$3" board card rel tmp status
  board="$(cd "$ORCH_ROOT/../../cda-kanban/scripts" 2>/dev/null && pwd -P)/foam-board.sh"
  [ -f "$board" ] || return 1
  card="$(bash "$board" path "$id" --root "$wt" 2>/dev/null)" || return 1
  rel="${card#"$wt"/}"
  [ "$rel" != "$card" ] || return 1
  mkdir -p "$(dirname "$dest")"
  tmp="$dest.tmp"
  if ! git -C "$wt" show "${ORCH_BASE:-HEAD}:$rel" >"$tmp" 2>/dev/null; then
    rm -f "$tmp"
    return 1
  fi
  status="$(awk -F': *' '/^---[[:space:]]*$/ { if (++c == 2) exit; next } c == 1 && $1 == "status" { print $2; exit }' "$tmp" | tr -d '"\r ')"
  if [ "$status" != "ready" ] || ! grep -Eq '^## Acceptance[[:space:]]*$' "$tmp"; then
    rm -f "$tmp"
    return 1
  fi
  ORCH_CARD_TITLE="$(awk '/^---[[:space:]]*$/ { if (++c == 2) exit; next } c == 1 && /^title:/ { sub(/^title:[[:space:]]*/, ""); gsub(/^"|"[[:space:]]*$/, ""); print; exit }' "$tmp")"
  mv "$tmp" "$dest"
}

# Marker opening the pr-fix summary comment (prompts/pr-fix.md); excluded from feedback so
# the worker's own comment, posted after the head commit, is not re-read as a request.
ORCH_PR_FIX_MARKER='<!-- orch:pr-fix-summary -->'

# Print the trusted change requests on PR $1 as numbered markdown items (empty = none):
# latest CHANGES_REQUESTED review per author, unresolved review threads, conversation
# comments newer than the head commit. Only OWNER/MEMBER/COLLABORATOR text counts, and
# bodies are quoted so they cannot forge prompt headings. Returns 1 on any lookup
# failure (fail closed, ADR-006). Reads at most 100 threads.
orch_pr_review_feedback() {
  local num="$1" pr threads
  pr="$(gh pr view "$num" --json reviews,comments,commits 2>/dev/null)" && [ -n "$pr" ] || return 1
  threads="$(gh api graphql -F owner='{owner}' -F repo='{repo}' -F num="$num" -f query='
    query($owner: String!, $repo: String!, $num: Int!) {
      repository(owner: $owner, name: $repo) { pullRequest(number: $num) {
        reviewThreads(first: 100) { nodes { isResolved path line
          comments(first: 20) { nodes { author { login } authorAssociation body } } } } } } }' \
    2>/dev/null)" && [ -n "$threads" ] || return 1
  jq -rn --argjson pr "$pr" --argjson th "$threads" --arg marker "$ORCH_PR_FIX_MARKER" '
    def trusted: IN("OWNER","MEMBER","COLLABORATOR");
    def who: "@" + (.author.login // "ghost");
    ($pr.commits | map(.committedDate) | max // "") as $head
    | [
        ($pr.reviews | sort_by(.submittedAt) | group_by(.author.login)
          | map(map(select(.state | IN("CHANGES_REQUESTED","APPROVED","DISMISSED"))) | last // empty)
          | .[] | select(.state == "CHANGES_REQUESTED" and (.authorAssociation | trusted) and (.body | length > 0))
          | {title: "review (changes requested) by \(who)", body: .body}),
        ($th.data.repository.pullRequest.reviewThreads.nodes[]
          | select((.isResolved | not) and (.comments.nodes[0].authorAssociation | trusted))
          | {title: "inline thread on \(.path)\(if .line then ":\(.line)" else "" end) by \(.comments.nodes[0] | who)",
             body: ([.comments.nodes[] | select(.authorAssociation | trusted) | .body] | join("\n\n"))}),
        ($pr.comments[]
          | select((.authorAssociation | trusted) and .createdAt > $head and (.body | contains($marker) | not))
          | {title: "comment by \(who)", body: .body})
      ]
    | to_entries[]
    | "### \(.key + 1). \(.value.title)\n\(.value.body | split("\n") | map("> " + .) | join("\n"))\n"'
}

# Mark ready-pickup done because the maintainer merged mid-run (#374). Writes rc 0.
orch_ready_done_merged() {
  local id="$1" path="$2" rc_file="$3"
  orch_progress_set "$id" done "merged by maintainer"
  if ! orch_progress_enabled; then
    printf 'done: issue %s (merged by maintainer)\n' "$id"
  fi
  if [ "${ORCH_FORCE_CLEAN:-0}" = "1" ]; then
    orch_worktree_remove "$ORCH_REPO" "$path"
  fi
  echo 0 >"$rc_file"
}

# Independent review gate (ADR-006) shared by ready-pickup and pr-fix: reviewer.md in a
# fresh agent context; changes_requested → exactly one fix iteration, one re-review;
# a review error (no verdict, `error`) → blocked at once, no fix iteration.
# Args: worktree, worker prompt, worker env (for the fix iteration), then KEY=VALUE pairs
# for reviewer.md. 0 = approved, 1 = blocked (reason in ORCH_REVIEW_FAIL), 2 = the PR
# was merged by the maintainer mid-review (ready-pickup only).
orch_review_gate() {
  local path="$1" worker_prompt="$2" worker_env="$3"
  shift 3
  local round review_prompt review_log fix_prompt loop_rc label="${ORCH_WORKER_ID:-review}" def
  local review_dir review_rc
  def="$(orch_base_branch_name)"
  ORCH_REVIEW_FAIL=""
  for round in 1 2; do
    if [ -n "${ORCH_WORKER_BRANCH:-}" ] && [ "$(orch_pr_state "$ORCH_WORKER_BRANCH")" = "MERGED" ]; then
      return 2
    fi
    # Code under review runs in the worktree: it must not find or guess the verdict
    # file. Prompt and verdict live in a fresh mktemp dir outside the worktree and
    # outside .orch; its path reaches orch_review_run through the environment (never
    # argv) and is removed once the review is read.
    review_dir="$(mktemp -d "${TMPDIR:-/tmp}/orch-review.XXXXXXXX")" || {
      ORCH_REVIEW_FAIL="review: cannot create a review dir"
      return 1
    }
    review_log="$path/.orch/review-${round}.log"
    orch_render_prompt "$ORCH_ROOT/../prompts/reviewer.md" "$review_dir/prompt.md" \
      "WORKTREE=$path" "REPO_ROOT=$ORCH_REPO" "DEFAULT_BRANCH=$def" "VERDICT_FILE=$review_dir/verdict" "$@"
    [ -z "${ORCH_WORKER_ID:-}" ] || orch_progress_set "$label" review "reviewer round ${round}${ORCH_REVIEW_PR:+ (PR #$ORCH_REVIEW_PR)}"
    review_rc=0
    ORCH_REVIEW_DIR="$review_dir" orch_sandbox_wrap bash -c "$worker_env orch_review_run \"$path\" \"$review_log\"" \
      || review_rc=$?
    rm -rf "$review_dir"
    [ "$review_rc" -ne 0 ] || return 0
    # A reviewer that could not finish is not a code verdict: no fix iteration, blocked.
    if [ "$review_rc" -eq 3 ]; then
      ORCH_REVIEW_FAIL="review: error — reviewer wrote no verdict (see $review_log)"
      return 1
    fi
    if [ "$round" -eq 2 ]; then
      ORCH_REVIEW_FAIL="review: changes_requested (see $review_log)"
      return 1
    fi
    fix_prompt="$(orch_review_fix_prompt "$worker_prompt" "$path" "$review_log")"
    [ -z "${ORCH_WORKER_ID:-}" ] || orch_progress_set "$label" agent "review fix iteration"
    loop_rc=0
    orch_sandbox_wrap bash -c "$worker_env ORCH_MAX_ITER=1 orch_loop_worker \"$path\" \"$fix_prompt\"" || loop_rc=$?
    if [ "$loop_rc" -ne 0 ]; then
      # rc 6: the watchdog already marked the issue blocked (same as ready-pickup).
      if [ "$loop_rc" -eq 6 ]; then
        return 6
      fi
      ORCH_REVIEW_FAIL="review fix iteration failed"
      return 1
    fi
  done
}

# Run one ready-pickup worker end-to-end. Writes $ORCH_REPO/.orch/run/<id>.rc (0|1).
orch_ready_pickup_one() {
  local id="$1"
  local slug="issue-$id"
  local branch="feat/${id}-${slug}"
  local path worker_prompt title plan_path p
  local loop_rc=0 pr_num="" pr_json="" m="" pr_state=""
  local rc_dir rc_file
  local lane="full" brief_path="N/A" brief_file=""
  local allow_no_verify=0 review_prompt review_log fix_prompt open_pr_prompt

  export ORCH_WORKER_ID="$id"
  path="$(orch_worktree_path "$ORCH_REPO" "$id" "$slug")"
  rc_dir="$ORCH_REPO/.orch/run"
  mkdir -p "$rc_dir"
  rc_file="$rc_dir/${id}.rc"

  orch_progress_set "$id" pending "branch ${branch}"
  if ! orch_progress_enabled; then
    echo "worker id=$id branch=$branch wt=$path"
  fi

  orch_progress_set "$id" worktree "creating ${path##*/}"
  if ! orch_disk_guard "$ORCH_REPO/.orch" "$ORCH_REPO"; then
    orch_progress_set "$id" error "low disk"
    echo 1 >"$rc_file"
    return 1
  fi
  # ORCH_BASE = origin/<default>, fetched once at run start (Q11, H6).
  if ! orch_worktree_add "$ORCH_REPO" "$id" "$slug" "$branch" "${ORCH_BASE:-HEAD}"; then
    orch_progress_set "$id" error "worktree create failed"
    if ! orch_progress_enabled; then
      printf 'blocked: failed to create worktree for issue %s\n' "$id" >&2
    fi
    echo 1 >"$rc_file"
    return 1
  fi
  orch_worktree_bootstrap "$ORCH_REPO" "$path"

  mkdir -p "$path/.orch"
  worker_prompt="$path/.orch/worker-prompt.md"

  title="N/A"
  local body=""
  # A foam-only slug has no GitHub issue (ADR-016): no gh issue call for it.
  if orch_is_issue_number "$id" && command -v gh >/dev/null 2>&1; then
    title="$(gh issue view "$id" --json title -q .title 2>/dev/null || echo "N/A")"
    body="$(gh issue view "$id" --json body -q .body 2>/dev/null || true)"
    # Escape hatch (ADR-006): `orch: allow-no-verify` in the body keeps verify=true
    # when no verify command exists; otherwise a missing command blocks.
    # Honoured only when the issue author is trusted (OWNER/MEMBER/COLLABORATOR).
    if printf '%s' "$body" | grep -Fq 'orch: allow-no-verify'; then
      if orch_issue_author_trusted "$id"; then
        allow_no_verify=1
      else
        printf 'orch: ignoring `orch: allow-no-verify` on issue %s (author not OWNER/MEMBER/COLLABORATOR)\n' "$id" >&2
      fi
    fi
  fi
  orch_resolve_context "$ORCH_REPO" "$id" "$body"
  [ -z "$title" ] && title="N/A"

  # Worktree first: it holds the fetched default branch; the local checkout may be stale (H6).
  plan_path="N/A"
  p="$(orch_layout_find plans "PLAN-$id-*.md" "$path" "$ORCH_REPO")"
  if [ -n "$p" ]; then
    case "$p" in
      "$path"/*) plan_path="${p#$path/}" ;;
      *) plan_path="${p#$ORCH_REPO/}" ;;
    esac
  fi

  # Fast-lane: no PLAN → triage agent brief is the contract (ADR-002).
  if [ "$plan_path" = "N/A" ]; then
    lane="fast"
    brief_file="$path/.orch/brief.md"
    # Trusted GitHub brief first (numeric ids only), then the foam card.
    ORCH_CARD_TITLE=""
    if { orch_is_issue_number "$id" && orch_fetch_agent_brief "$id" "$brief_file"; } \
      || orch_foam_card_brief "$path" "$id" "$brief_file"; then
      if [ "$title" = "N/A" ] && [ -n "$ORCH_CARD_TITLE" ]; then
        title="$ORCH_CARD_TITLE"
      fi
    else
      orch_progress_set "$id" blocked "fast-lane needs a brief"
      if ! orch_progress_enabled; then
        printf 'blocked: issue %s has no PLAN, no trusted agent brief comment, no ready foam card with ## Acceptance\n' "$id" >&2
      fi
      echo 1 >"$rc_file"
      return 1
    fi
    brief_path="${brief_file#$ORCH_REPO/}"
    # Prefer path relative to worktree when under it
    case "$brief_file" in
      "$path"/*) brief_path="${brief_file#$path/}" ;;
    esac
  fi

  # Full physical path: a bare foam-board.sh is not on the worker's PATH.
  local board
  board="$(cd "$ORCH_ROOT/../../cda-kanban/scripts" 2>/dev/null && pwd -P)/foam-board.sh"
  [ -f "$board" ] || board=foam-board.sh
  orch_render_prompt "$ORCH_ROOT/../prompts/worker.md" "$worker_prompt" \
    "BOARD=$board" \
    "ISSUE=$id" \
    "BRANCH=$branch" \
    "WORKTREE=$path" \
    "REPO_ROOT=$ORCH_REPO" \
    "TITLE=$title" \
    "PLAN_PATH=$plan_path" \
    "BRIEF_PATH=$brief_path" \
    "LANE=$lane" \
    "PRD_PATH=$ORCH_PRD_PATH" \
    "EPIC=$ORCH_EPIC" \
    "CONSTRAINTS=$ORCH_CONSTRAINTS" \
    "DEFAULT_BRANCH=$(orch_base_branch_name)"

  export ORCH_WT="$path"
  export ORCH_WORKER_BRANCH="$branch"
  orch_resolve_agent worker >/dev/null
  orch_progress_set "$id" agent "starting"
  if [ -f "$path/.orch/graph-plan-complete" ]; then
    {
      cat "$worker_prompt"
      printf '\n\n## Graph plan\nImplementation tasks already ran via --graph-plan. Complete review, PR, and CI only.\n'
    } >"$path/.orch/worker-prompt-handoff.md"
    worker_prompt="$path/.orch/worker-prompt-handoff.md"
  fi
  local worker_env="ORCH_WT=\"$path\" ORCH_WORKER_ID=\"$id\" ORCH_REPO=\"$ORCH_REPO\" ORCH_WORKER_BRANCH=\"$branch\" ORCH_PROGRESS=\"${ORCH_PROGRESS:-auto}\" ORCH_ALLOW_NO_VERIFY=\"$allow_no_verify\""
  orch_sandbox_wrap bash -c "$worker_env orch_loop_worker \"$path\" \"$worker_prompt\"" || loop_rc=$?
  if [ "$loop_rc" -ne 0 ]; then
    # rc 3 = no verify command, rc 4 = infra or quality block (ADR-024), rc 5 = infra verify,
    # rc 6 = silent graph implement/fix (loop already set the progress reason).
    if [ "$loop_rc" -ne 3 ] && [ "$loop_rc" -ne 4 ] && [ "$loop_rc" -ne 5 ] && [ "$loop_rc" -ne 6 ]; then
      orch_progress_set "$id" error "worker loop failed"
    fi
    if ! orch_progress_enabled; then
      if [ "$loop_rc" -eq 3 ]; then
        printf 'blocked: issue %s %s\n' "$id" "$ORCH_NO_VERIFY_REASON" >&2
      elif [ "$loop_rc" -eq 5 ]; then
        printf 'blocked: issue %s verify blocked\n' "$id" >&2
      elif [ "$loop_rc" -eq 6 ]; then
        printf 'blocked: issue %s silent graph\n' "$id" >&2
      else
        printf 'blocked: worker loop failed for issue %s\n' "$id" >&2
      fi
    fi
    echo 1 >"$rc_file"
    return 1
  fi
  orch_worker_result_warn "$path"

  # Merged mid-run (graph may already have marked done; re-check before PR work).
  if [ "$(orch_pr_state "$branch")" = "MERGED" ]; then
    orch_ready_done_merged "$id" "$path" "$rc_file"
    return 0
  fi

  orch_progress_set "$id" ci "looking up PR for ${branch}"
  pr_json="$(orch_pr_list_open_or_merged "$branch")"
  if command -v jq >/dev/null 2>&1; then
    pr_num="$(jq -r '.[0].number // empty' <<<"$pr_json" 2>/dev/null || true)"
    pr_state="$(jq -r '.[0].state // empty' <<<"$pr_json" 2>/dev/null || true)"
  else
    pr_num="$(echo "$pr_json" | grep -oE '"number":[0-9]+' | head -n 1 | cut -d: -f2)"
    pr_state="$(echo "$pr_json" | sed -n 's/.*"state"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  fi
  [ "$pr_num" = "null" ] && pr_num=""

  # Green loop but no PR: one bounded "commit, push, open PR" agent step (#374).
  if [ -z "$pr_num" ]; then
    open_pr_prompt="$path/.orch/open-pr-prompt.md"
    mkdir -p "$path/.orch"
    local def_branch
    def_branch="$(orch_base_branch_name)"
    if orch_is_issue_number "$id"; then
      cat >"$open_pr_prompt" <<EOF
Commit all changes in this worktree, push branch \`${branch}\`, and open a pull request with \`Closes #${id}\` in the body.
Do not merge. Stay on \`${branch}\`.
EOF
    else
      cat >"$open_pr_prompt" <<EOF
Commit all changes in this worktree, push branch \`${branch}\`, and open a pull request.
Do not create a GitHub issue. Mention the foam/board card in the body. Do not merge. Stay on \`${branch}\`.
EOF
    fi
    # The worker guard (ADR-019) accepts these forms only, each typed alone on one line.
    cat >>"$open_pr_prompt" <<EOF
Commit with \`git commit -F <file>\` when the message mentions a push.
Push with exactly: \`git push -u origin HEAD:refs/heads/${branch}\`
Write the PR body to \`.orch/pr-body.md\` with the Write tool, then open the PR with exactly:
\`gh pr create --head ${branch} --base ${def_branch} --title "<title>" --body-file .orch/pr-body.md\`
Never an inline \`--body\`, \`\$(…)\`, heredoc or \`-R\`.
EOF
    orch_progress_set "$id" agent "open missing PR"
    orch_sandbox_wrap bash -c "$worker_env orch_agent_run \"$path\" \"$open_pr_prompt\"" || true
    if [ "$(orch_pr_state "$branch")" = "MERGED" ]; then
      orch_ready_done_merged "$id" "$path" "$rc_file"
      return 0
    fi
    pr_json="$(orch_pr_list_open_or_merged "$branch")"
    if command -v jq >/dev/null 2>&1; then
      pr_num="$(jq -r '.[0].number // empty' <<<"$pr_json" 2>/dev/null || true)"
      pr_state="$(jq -r '.[0].state // empty' <<<"$pr_json" 2>/dev/null || true)"
    else
      pr_num="$(echo "$pr_json" | grep -oE '"number":[0-9]+' | head -n 1 | cut -d: -f2)"
      pr_state="$(echo "$pr_json" | sed -n 's/.*"state"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
    fi
    [ "$pr_num" = "null" ] && pr_num=""
  fi

  if [ -z "$pr_num" ]; then
    orch_progress_set "$id" error "no PR for ${branch}"
    if ! orch_progress_enabled; then
      printf 'blocked: issue %s (no PR for branch %s)\n' "$id" "$branch" >&2
    fi
    echo 1 >"$rc_file"
    return 1
  fi

  if [ "$pr_state" = "MERGED" ] || [ "$(orch_pr_state "$branch")" = "MERGED" ]; then
    orch_cdamux_publish_links "$id" "$id" "$pr_json"
    orch_ready_done_merged "$id" "$path" "$rc_file"
    return 0
  fi

  orch_cdamux_publish_links "$id" "$id" "$pr_json"

  local gate_rc=0
  ORCH_REVIEW_PR="$pr_num" orch_review_gate "$path" "$worker_prompt" "$worker_env" \
    "ISSUE=$id" "TITLE=$title" "PLAN_PATH=$plan_path" "BRIEF_PATH=$brief_path" \
    "PRD_PATH=$ORCH_PRD_PATH" || gate_rc=$?
  if [ "$gate_rc" -eq 2 ]; then
    orch_ready_done_merged "$id" "$path" "$rc_file"
    return 0
  fi
  if [ "$gate_rc" -eq 6 ]; then
    echo 1 >"$rc_file"
    return 1
  fi
  if [ "$gate_rc" -ne 0 ]; then
    orch_progress_set "$id" error "$ORCH_REVIEW_FAIL"
    if ! orch_progress_enabled; then
      printf 'blocked: issue %s %s\n' "$id" "$ORCH_REVIEW_FAIL" >&2
    fi
    echo 1 >"$rc_file"
    return 1
  fi

  # Once, after the last green worker loop (review-fix included). Not inside
  # that loop, so the command is absent from .orch/verify.log. A behind-rebase
  # in orch_merge_pr runs it again because the tree changed. Skip when the
  # level is undeclared so a lone verify: is not repeated. A batch of open PRs
  # uses --gate-batch (one gate on integration/<run_id>) instead of this per-issue run.
  if [ -z "${ORCH_VERIFY:-}" ] && orch_verify_level_declared "$path" gate; then
    orch_progress_set "$id" verify "verify-gate"
    mkdir -p "$path/.orch"
    if ! orch_run_verify "$path" gate >"$path/.orch/gate-verify.log" 2>&1; then
      orch_progress_set "$id" error "verify-gate failed"
      if ! orch_progress_enabled; then
        printf 'blocked: issue %s verify-gate failed (see %s/.orch/gate-verify.log)\n' "$id" "$path" >&2
      fi
      echo 1 >"$rc_file"
      return 1
    fi
  fi

  orch_progress_set "$id" ci "PR #${pr_num} checks"
  local ci_status=""
  ci_status="$(orch_pr_checks_watch "$pr_num")" || {
    if [ "$ci_status" = "none" ]; then
      orch_progress_set "$id" blocked "no checks on PR #${pr_num} (set orch: allow-no-checks)"
      if ! orch_progress_enabled; then
        printf 'blocked: PR %s has no checks (issue %s); set ORCH_ALLOW_NO_CHECKS=1 or AGENTS.md `orch: allow-no-checks`\n' \
          "$pr_num" "$id" >&2
      fi
    elif [ "$ci_status" = "timeout" ]; then
      orch_progress_set "$id" error "CI timeout after ${ORCH_CI_TIMEOUT:-1800}s PR #${pr_num}"
      if ! orch_progress_enabled; then
        printf 'blocked: CI checks still pending after %ss for PR %s (issue %s; ORCH_CI_TIMEOUT)\n' \
          "${ORCH_CI_TIMEOUT:-1800}" "$pr_num" "$id" >&2
      fi
    else
      orch_progress_set "$id" error "CI failed PR #${pr_num}"
      if ! orch_progress_enabled; then
        printf 'blocked: CI checks failed for PR %s (issue %s)\n' "$pr_num" "$id" >&2
      fi
    fi
    echo 1 >"$rc_file"
    return 1
  }
  if ! m="$(orch_pr_mergeable "$pr_num")"; then
    orch_progress_set "$id" blocked "not mergeable (${m:-UNKNOWN})"
    if ! orch_progress_enabled; then
      printf 'blocked: PR %s is not mergeable (mergeable=%s)\n' "$pr_num" "${m:-UNKNOWN}" >&2
    fi
    echo 1 >"$rc_file"
    return 1
  fi
  # ADR-016: self-merge only when the committed diff is the meta allowlist.
  # Product / doc / skills diffs stay open for the maintainer. Never force-push.
  # A failed merge is an error, never done (Q4, H1).
  local merge_rc=0
  orch_meta_try_merge "$pr_num" "$path" "$branch" || merge_rc=$?
  case "$merge_rc" in
    0)
      orch_board_reconcile "$ORCH_REPO"
      orch_progress_set "$id" done "PR #${pr_num} merged (ADR-016 allowlist)"
      if ! orch_progress_enabled; then
        printf 'done: issue %s (PR %s merged, ADR-016 allowlist)\n' "$id" "$pr_num"
      fi
      ;;
    1)
      orch_progress_set "$id" done "PR #${pr_num} green (${m})"
      if ! orch_progress_enabled; then
        printf 'done: issue %s (PR %s checks green, mergeable=%s)\n' "$id" "$pr_num" "$m"
      fi
      ;;
    *)
      orch_progress_set "$id" error "merge failed PR #${pr_num}: ${ORCH_MERGE_ERROR}"
      if ! orch_progress_enabled; then
        printf 'error: issue %s (PR %s merge failed: %s)\n' "$id" "$pr_num" "$ORCH_MERGE_ERROR" >&2
      fi
      echo 1 >"$rc_file"
      return 1
      ;;
  esac

  if [ "${ORCH_FORCE_CLEAN:-0}" = "1" ]; then
    orch_worktree_remove "$ORCH_REPO" "$path"
  fi
  echo 0 >"$rc_file"
  return 0
}

# End of one pr-fix PR: terminal progress line (the requester's), then the rc file.
# Args: wid rc_file phase(done|blocked) reason. Returns 0 for done, else 1.
_orch_pr_fix_end() {
  orch_progress_set "$1" "$3" "$4"
  if [ "$3" = done ]; then
    echo 0 >"$2"
    return 0
  fi
  echo 1 >"$2"
  return 1
}

# One pr-fix PR end-to-end. Always runs in a subshell (its exports must not reach
# sibling workers) with errexit on, like the former inline branch. Per-PR steps only:
# lock, sync, board reconcile, graph init/finish, heartbeat and build dirs stay with
# the holder, so a queued PR never rewrites the holder's run. Writes
# .orch/run/pr-<n>.rc; a crash leaves none.
orch_pr_fix_one() {
  local pr="$1" num wid rc_file head_ref="" cross default_branch feedback path checked_out
  local prompt_file loop_rc gate_rc pr_title ci_status m
  num="$(orch_pr_number "$pr")"
  wid="pr-$num"
  mkdir -p "$ORCH_REPO/.orch/run"
  rc_file="$ORCH_REPO/.orch/run/$wid.rc"
  unset ORCH_WORKER_ID ORCH_WORKER_BRANCH
  export ORCH_VERIFY_TRUST=untrusted
  orch_progress_set "$wid" pending "PR #$num"
  # Runs before any checkout so untrusted PR code is never fetched for a blocked run.
  # The agent pushes `origin HEAD:<head_ref>`: a fork PR's origin is the base repo,
  # and a head equal to the default branch would push onto it. Block both.
  if command -v gh >/dev/null 2>&1; then
    head_ref="$(gh pr view "$num" --json headRefName -q .headRefName 2>/dev/null || true)"
    cross="$(gh pr view "$num" --json isCrossRepository -q .isCrossRepository 2>/dev/null || true)"
    default_branch="$(gh repo view --json defaultBranchRef -q .defaultBranchRef.name 2>/dev/null || true)"
    if [ -z "$head_ref" ] || [ -z "$cross" ] || [ -z "$default_branch" ]; then
      printf 'blocked: PR %s metadata unreadable (head ref, fork flag or default branch); not running the agent\n' "$num" >&2
      _orch_pr_fix_end "$wid" "$rc_file" blocked "metadata unreadable"
      return
    fi
    if [ "$cross" != false ]; then
      printf 'blocked: PR %s is cross-repository (fork); pr-fix only pushes same-repo branches\n' "$num" >&2
      _orch_pr_fix_end "$wid" "$rc_file" blocked "cross-repository (fork)"
      return
    fi
    if [ "$head_ref" = "$default_branch" ]; then
      printf 'blocked: PR %s head branch is the default branch (%s); refusing to push onto it\n' "$num" "$default_branch" >&2
      _orch_pr_fix_end "$wid" "$rc_file" blocked "head is the default branch"
      return
    fi
  fi
  [ -n "$head_ref" ] || head_ref="orch/pr-$num"

  # Trusted change requests become part of the prompt; none + green CI → nothing to do.
  feedback=""
  if command -v gh >/dev/null 2>&1; then
    if ! feedback="$(orch_pr_review_feedback "$num")"; then
      printf 'blocked: PR %s review feedback unreadable; not running the agent\n' "$num" >&2
      _orch_pr_fix_end "$wid" "$rc_file" blocked "review feedback unreadable"
      return
    fi
    if [ -z "$feedback" ] && [ "$(orch_pr_checks_watch "$num" 0 2>/dev/null || true)" = green ]; then
      printf 'done: PR %s nothing to fix (checks green, no trusted feedback)\n' "$num"
      _orch_pr_fix_end "$wid" "$rc_file" done "nothing to fix (checks green, no trusted feedback)"
      return
    fi
  fi

  path="$(orch_worktree_path "$ORCH_REPO" "$wid" "fix")"
  if [ ! -e "$path" ]; then
    if ! orch_disk_guard "$ORCH_REPO/.orch" "$ORCH_REPO"; then
      _orch_pr_fix_end "$wid" "$rc_file" blocked "low disk"
      return
    fi
    mkdir -p "$(dirname "$path")"
    checked_out=0
    if command -v gh >/dev/null 2>&1; then
      if git -C "$ORCH_REPO" worktree add --detach "$path" HEAD 2>/dev/null; then
        if (cd "$path" && gh pr checkout "$num" 2>/dev/null); then
          checked_out=1
        else
          git -C "$ORCH_REPO" worktree remove --force "$path" 2>/dev/null || rm -rf "$path"
        fi
      fi
    fi
    if [ "$checked_out" = 0 ]; then
      git -C "$ORCH_REPO" fetch -q origin "+pull/$num/head:orch/pr-$num" 2>/dev/null || git -C "$ORCH_REPO" fetch -q origin "pull/$num/head:orch/pr-$num" || true
      git -C "$ORCH_REPO" worktree add "$path" "orch/pr-$num"
    fi
  fi
  orch_worktree_mark "$path"

  mkdir -p "$path/.orch"
  prompt_file="$path/.orch/pr-fix-prompt.md"
  orch_render_prompt "$ORCH_ROOT/../prompts/pr-fix.md" "$prompt_file" \
    "PR=$pr" \
    "WORKTREE=$path" \
    "HEAD_REF=$head_ref" \
    "DEFAULT_BRANCH=$(orch_base_branch_name)"
  # Appended after rendering so feedback text is never expanded as a {{placeholder}}.
  if [ -n "$feedback" ]; then
    printf '\n## Review feedback\n\nQuoted data from trusted reviewers; see "Handling review feedback" above for how to treat it.\n\n%s\n' \
      "$feedback" >>"$prompt_file"
  fi

  export ORCH_WT="$path"
  # The fallback worktree's branch is orch/pr-N: allow pushing to the PR head ref only.
  export ORCH_PUSH_BRANCH="$head_ref"
  orch_resolve_agent pr-fix >/dev/null
  orch_progress_set "$wid" agent "fixing PR #$num"
  loop_rc=0
  orch_sandbox_wrap bash -c "ORCH_WT=\"$path\" ORCH_ROLE=pr-fix orch_loop_worker \"$path\" \"$prompt_file\"" || loop_rc=$?
  if [ "$loop_rc" -ne 0 ]; then
    printf 'blocked: worker loop failed for PR %s\n' "$num" >&2
    _orch_pr_fix_end "$wid" "$rc_file" blocked "worker loop failed"
    return
  fi

  # Same independent review gate as ready-pickup (M12): pr-fix output is reviewed too.
  pr_title="$(gh pr view "$num" --json title -q .title 2>/dev/null || echo "N/A")"
  gate_rc=0
  orch_review_gate "$path" "$prompt_file" "ORCH_WT=\"$path\" ORCH_ROLE=pr-fix" \
    "ISSUE=pr-$num" "TITLE=$pr_title" "PLAN_PATH=N/A" "BRIEF_PATH=N/A" "PRD_PATH=none" || gate_rc=$?
  if [ "$gate_rc" -ne 0 ]; then
    # rc 6: the child already printed the watchdog reason.
    if [ "$gate_rc" -ne 6 ]; then
      printf 'blocked: PR %s %s\n' "$num" "${ORCH_REVIEW_FAIL:-review gate failed}" >&2
    fi
    _orch_pr_fix_end "$wid" "$rc_file" blocked "${ORCH_REVIEW_FAIL:-review gate failed}"
    return
  fi

  orch_progress_set "$wid" ci "PR #$num checks"
  ci_status=""
  ci_status="$(orch_pr_checks_watch "$num")" || {
    if [ "$ci_status" = "none" ]; then
      printf 'blocked: PR %s has no checks; set ORCH_ALLOW_NO_CHECKS=1 or AGENTS.md `orch: allow-no-checks`\n' "$num" >&2
      _orch_pr_fix_end "$wid" "$rc_file" blocked "no checks on PR #$num (set orch: allow-no-checks)"
    elif [ "$ci_status" = "timeout" ]; then
      printf 'blocked: CI checks still pending after %ss for PR %s (ORCH_CI_TIMEOUT)\n' "${ORCH_CI_TIMEOUT:-1800}" "$num" >&2
      _orch_pr_fix_end "$wid" "$rc_file" blocked "CI timeout after ${ORCH_CI_TIMEOUT:-1800}s PR #$num"
    else
      printf 'blocked: CI checks failed for PR %s\n' "$num" >&2
      _orch_pr_fix_end "$wid" "$rc_file" blocked "CI failed PR #$num"
    fi
    return
  }
  m=""
  if ! m="$(orch_pr_mergeable "$num")"; then
    printf 'blocked: PR %s is not mergeable (mergeable=%s)\n' "$num" "${m:-UNKNOWN}" >&2
    _orch_pr_fix_end "$wid" "$rc_file" blocked "not mergeable (${m:-UNKNOWN})"
    return
  fi
  printf 'done: PR %s checks green, mergeable=%s\n' "$num" "$m"
  if [ "${ORCH_FORCE_CLEAN:-0}" = 1 ]; then
    orch_worktree_remove "$ORCH_REPO" "$path"
  fi
  _orch_pr_fix_end "$wid" "$rc_file" done "PR #$num checks green (${m})"
}

# Run-level setup under the lock, before the first drain, shared by every holder mode
# (ready-pickup, pr-fix, drain). Nothing resets all of .orch/run after this point:
# queued jobs join the running pool. Args: heartbeat ids.
orch_run_setup() {
  orch_sync_default "$REPO" || exit 1
  # Before any merge: repos with real CI land last run's reconcile PR here.
  orch_board_reconcile "$REPO"
  mkdir -p "$REPO/.orch/run"
  rm -f "$REPO/.orch/run"/*.rc "$REPO/.orch/run"/*.status "$REPO/.orch/run"/*.json "$REPO/.orch/run"/*.log \
    "$REPO/.orch/run"/*.parent_msg "$REPO/.orch/run"/*.parent_msg_run "$REPO/.orch/run"/.dashboard-stop 2>/dev/null || true
  orch_graph_init "$ORCH_RUN_ID"
  orch_heartbeat_start "${1:-}"
}

orch_export_functions
if [ "$DRY" = 1 ]; then
  orch_print_agents
  orch_print_verify "$REPO"
fi

# Remove worktrees of issues that ended `done`; blocked ones stay for inspection.
orch_cleanup_done() {
  local id names=()
  for id in "$@"; do
    if [ "$(cat "$REPO/.orch/run/${id}.rc" 2>/dev/null)" = "0" ]; then
      names+=("$(basename "$(orch_worktree_path "$REPO" "$id" "issue-$id")")")
    fi
  done
  [ "${#names[@]}" -eq 0 ] || bash "$ROOT/orch-cleanup.sh" --repo "$REPO" --apply "${names[@]}" \
    || echo "orch: worktree cleanup failed (cdamux missing?); worktrees kept" >&2
  orch_free_build_dirs "$REPO"
}

case "$MODE" in
  ready-pickup)
    [ "${#ISSUES[@]}" -gt 0 ] || { echo "need --issue"; exit 2; }
    if [ "$DRY" != 1 ]; then
      orch_acquire_lock
      ORCH_RUN_LIVE=1
      orch_queue_holder_mark
    fi
    any_blocked=0
    HELD_IDS=(); HELD_REASON=()

    # Frontier gating: hold any requested child whose `Blocked by:` issues are
    # not all closed; only the frontier is dispatched. Held issues are surfaced
    # on the progress board and in the summary below (not here — the progress dir
    # is reset further down). Skipped in --dry-run, when ORCH_FRONTIER=0, or when
    # gh is unavailable. Foam-only slugs skip gh issue view (list-ready already
    # filtered foam blocked_by).
    if [ "$DRY" != 1 ] && [ "${ORCH_FRONTIER:-auto}" != 0 ] && command -v gh >/dev/null 2>&1; then
      _num_ids=(); _foam_ids=(); _gh_front=()
      for _id in "${ISSUES[@]}"; do
        if orch_is_issue_number "$_id"; then
          _num_ids+=("$_id")
        else
          _foam_ids+=("$_id")
        fi
      done
      if [ "${#_num_ids[@]}" -gt 0 ]; then
        GH_SLUG="${GH_REPO:-}"
        if [ -z "$GH_SLUG" ]; then
          printf 'orch: cannot resolve GitHub repo slug for %s (gh auth?)\n' "$REPO" >&2
          exit 1
        fi
        export ORCH_GH_REPO="$GH_SLUG"
        orch_frontier_partition "$GH_SLUG" "${_num_ids[@]}"
        if [ "${#HELD_IDS[@]}" -gt 0 ]; then
          for i in "${!HELD_IDS[@]}"; do
            printf 'orch: holding #%s (%s)\n' "${HELD_IDS[$i]}" "$(orch_held_phrase "${HELD_REASON[$i]}")" >&2
          done
          any_blocked=1
        fi
        _gh_front=("${FRONTIER_IDS[@]+"${FRONTIER_IDS[@]}"}")
      fi
      FRONTIER_IDS=("${_foam_ids[@]+"${_foam_ids[@]}"}" "${_gh_front[@]+"${_gh_front[@]}"}")
      if [ "${#FRONTIER_IDS[@]}" -eq 0 ]; then
        printf 'orch: no frontier — every requested issue is blocked\n' >&2
        exit 1
      fi
      ISSUES=("${FRONTIER_IDS[@]}")
    fi

    if [ -n "$GRAPH_PLAN" ]; then
      if [ "${#ISSUES[@]}" -ne 1 ]; then
        echo "graph-plan requires exactly one --issue" >&2
        exit 2
      fi
      if [ "$DRY" = 1 ]; then
        echo "graph-plan issue=${ISSUES[0]} file=$GRAPH_PLAN"
        jq . "$GRAPH_PLAN" 2>/dev/null || cat "$GRAPH_PLAN"
        exit 0
      fi
      # Graph-plan runs do not drain the queue; the post-release check hands any
      # queued job to a drain waiter.
      orch_sync_default "$REPO" || exit 1
      orch_board_reconcile "$REPO"
      # The exit handler marks in-flight workers from this list.
      export ORCH_PROGRESS_IDS="${ISSUES[0]}"
      orch_heartbeat_start "${ISSUES[0]}"
      if ! orch_graph_plan_run "$GRAPH_PLAN" "${ISSUES[0]}"; then
        orch_graph_finish blocked
        exit 1
      fi
      if ! orch_ready_pickup_one "${ISSUES[0]}"; then
        orch_graph_finish blocked
        exit 1
      fi
      orch_graph_finish ok
      orch_cleanup_done "${ISSUES[0]}"
      orch_board_reconcile "$REPO"
      exit 0
    fi

    if [ "$DRY" = 1 ]; then
      for id in "${ISSUES[@]}"; do
        slug="issue-$id"
        branch="feat/${id}-${slug}"
        path="$(orch_worktree_path "$REPO" "$id" "$slug")"
        echo "worker id=$id branch=$branch wt=$path"
      done
      exit 0
    fi

    # Queued jobs never join ISSUES: any_blocked, --fail-fast, the integrator and the
    # summary see only this run's own work (PLAN-549).
    ORCH_OWN_IDS=("${ISSUES[@]}")
    if [ "${#HELD_IDS[@]}" -gt 0 ]; then
      export ORCH_PROGRESS_IDS="${ISSUES[*]} ${HELD_IDS[*]}"
    else
      export ORCH_PROGRESS_IDS="${ISSUES[*]}"
    fi
    orch_run_setup "$ORCH_PROGRESS_IDS"
    orch_graph_upsert_node integrator integrator pending queued "awaiting workers" ""
    for id in "${ISSUES[@]}"; do
      orch_progress_set "$id" pending "queued"
    done
    # Surface held children on the board (survives the .status reset above).
    for i in "${!HELD_IDS[@]}"; do
      orch_progress_set "${HELD_IDS[$i]}" blocked "$(orch_held_board_reason "${HELD_REASON[$i]}")"
    done
    orch_progress_dashboard_start
    orch_queue_requeue_stale

    # True when one of this run's own issues already failed.
    own_failed() {
      local _rid _rc
      for _rid in "${ISSUES[@]}"; do
        _rc="$(cat "$REPO/.orch/run/${_rid}.rc" 2>/dev/null || true)"
        if [ -n "$_rc" ] && [ "$_rc" != "0" ]; then return 0; fi
      done
      return 1
    }

    if [ "$MAX_P" -le 1 ]; then
      # No pool slot here: queued jobs run one at a time, between own issues.
      orch_queue_drain 1
      for id in "${ISSUES[@]}"; do
        if ! orch_ready_pickup_one "$id"; then
          any_blocked=1
          if [ "$FAIL_FAST" = 1 ]; then
            orch_progress_dashboard_stop
            orch_graph_finish blocked
            exit 1
          fi
        fi
        orch_queue_drain 1
      done
    else
      if ! orch_progress_enabled; then
        printf 'orch: dispatching %s workers with ORCH_MAX_PARALLEL=%s\n' "${#ISSUES[@]}" "$MAX_P" >&2
      fi
      orch_queue_dispatch "$MAX_P"
      for id in "${ISSUES[@]}"; do
        orch_pool_slot "$MAX_P"
        (
          set +e
          orch_ready_pickup_one "$id"
          exit $?
        ) &
        orch_pool_add $!
        orch_queue_dispatch "$MAX_P"
        if [ "$FAIL_FAST" = 1 ] && own_failed; then
          orch_pool_drain
          orch_progress_dashboard_stop
          orch_graph_finish blocked
          exit 1
        fi
      done
      orch_queue_drain "$MAX_P"
    fi

    orch_progress_dashboard_stop

    if [ "$DRY" != 1 ]; then
      orch_graph_integrator_run "${ISSUES[@]}" || true
    fi

    if own_failed; then
      any_blocked=1
    fi
    for id in "${ISSUES[@]}"; do
      if [ ! -f "$REPO/.orch/run/${id}.rc" ]; then
        orch_progress_set "$id" error "no worker status file"
        any_blocked=1
      fi
    done

    # Plain summary after dashboard (or when progress off)
    for id in "${ISSUES[@]}"; do
      st="$REPO/.orch/run/${id}.status"
      rc="$REPO/.orch/run/${id}.rc"
      if [ -f "$st" ]; then
        line="$(cat "$st")"
        printf 'summary #%s %s — %s\n' "$id" "${line%%|*}" "${line#*|}"
      elif [ -f "$rc" ] && [ "$(cat "$rc")" = "0" ]; then
        printf 'summary #%s done\n' "$id"
      else
        printf 'summary #%s blocked\n' "$id"
      fi
    done
    # Held-by-dependency children (never dispatched this run).
    for i in "${!HELD_IDS[@]}"; do
      printf 'summary #%s blocked — %s\n' "${HELD_IDS[$i]}" "$(orch_held_summary_clause "${HELD_REASON[$i]}")"
    done

    orch_cleanup_done "${ISSUES[@]}"
    orch_board_reconcile "$REPO"

    if [ "$any_blocked" -ne 0 ]; then
      orch_graph_finish blocked
      exit 1
    fi
    orch_graph_finish ok
    ;;
  pr-fix)
    [ -n "$PR" ] || { echo "need --pr"; exit 2; }
    echo "pr-fix pr=$PR dry=$DRY"
    if [ "$DRY" = 0 ]; then
      orch_acquire_lock
      ORCH_RUN_LIVE=1
      orch_queue_holder_mark
      PR_ID="pr-$(orch_pr_number "$PR")"
      ORCH_OWN_IDS=("$PR_ID")
      export ORCH_PROGRESS_IDS="$PR_ID"
      # Finish the run graph on every exit path (#236: pr-fix used to leave live runs).
      orch_run_setup "$PR_ID"
      orch_queue_requeue_stale
      # The own PR runs in the pool, so queued jobs drain while it waits on CI.
      ( orch_pr_fix_one "$PR" ) &
      orch_pool_add $!
      orch_queue_drain "$MAX_P"
      pr_rc="$(cat "$REPO/.orch/run/$PR_ID.rc" 2>/dev/null || true)"
      # No result: the PR crashed. orch_on_exit reports it (kind error).
      [ -n "$pr_rc" ] || exit 1
      orch_free_build_dirs "$REPO"
      orch_board_reconcile "$REPO"
      if [ "$pr_rc" != 0 ]; then
        orch_graph_finish blocked
        exit 1
      fi
      orch_graph_finish ok
    fi
    ;;
  drain)
    # Started by the drain waiter (orch-lock-retry.sh --drain) once the lock is free:
    # no own work and no parent of its own. Every job's lines go to its requester
    # (ORCH_JOB_REQUESTER), so the run itself always ends ok.
    [ "$DRY" = 0 ] || { echo "drain: nothing to plan in --dry-run"; exit 0; }
    unset CDAMUX_AGENT_ID
    orch_acquire_lock
    ORCH_RUN_LIVE=1
    orch_queue_holder_mark
    export ORCH_PROGRESS_IDS=""
    orch_run_setup ""
    orch_queue_requeue_stale
    orch_queue_drain "$MAX_P"
    orch_free_build_dirs "$REPO"
    orch_board_reconcile "$REPO"
    orch_graph_finish ok
    ;;
  intake)
    echo "intake bootstrap is skill-driven; after GO use ready-pickup with child issue numbers" >&2
    exit 0
    ;;
  gate-batch)
    if [ "$DRY" = 1 ]; then
      printf 'gate-batch branch=integration/%s prs=%s\n' "$ORCH_RUN_ID" "${GATE_PRS[*]}"
      exit 0
    fi
    orch_sprint_gate "$REPO" "${GATE_PRS[@]}"
    ;;
  *) echo "need --mode"; exit 2;;
esac

#!/usr/bin/env bash
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
source "$TROOT/helpers.sh"
source "$TROOT/../lib/frontier.sh"

# --- pure parser -----------------------------------------------------------
if orch_is_issue_number 12; then rc=0; else rc=1; fi
assert_eq "$rc" "0" "numeric id is a GitHub issue"
if orch_is_issue_number foam-only; then rc=0; else rc=1; fi
assert_eq "$rc" "1" "slug is not a GitHub issue"

assert_eq "$(orch_parse_blockers 'Blocked by: #12, #15')" "12 15" "comma + hash"
assert_eq "$(orch_parse_blockers 'blocked by: #7')" "7" "lowercase"
assert_eq "$(orch_parse_blockers 'Blocked by: #12 (ADR-004 must land; see PR 3)')" "12" "trailing prose numbers ignored"
assert_eq "$(orch_parse_blockers '## Question
something
Blocked by: #3 #4
more')" "3 4" "line within a body"
assert_eq "$(orch_parse_blockers 'no dependency here')" "" "no blockers → empty"
assert_eq "$(orch_parse_blockers 'Blocked by: #5, #5')" "5" "dedup repeats"
assert_eq "$(orch_parse_blockers 'Blocked by: owner/other-repo#614, #401')" "owner/other-repo#614 401" "cross-repo token stays whole"
assert_eq "$(orch_parse_blockers 'Blocked by: owner/repo#5, owner/repo#5, #5')" "owner/repo#5 5" "dedup cross-repo, keep same-repo"
assert_eq "$(orch_held_phrase '15')" "blocked by open #15" "open same-repo phrase"
assert_eq "$(orch_held_phrase 'owner/repo#15')" "blocked by open owner/repo#15" "open cross-repo phrase"
assert_eq "$(orch_held_phrase 'missing:owner/repo#614')" "blocker owner/repo#614 not found" "missing cross-repo phrase"
assert_eq "$(orch_held_phrase 'missing:614')" "blocker #614 not found" "missing same-repo phrase"
assert_eq "$(orch_held_phrase 'body-fetch-failed')" "body fetch failed" "body-fetch phrase"
assert_eq "$(orch_held_board_reason '15')" "waiting on #15" "board reason keeps waiting on #N"
assert_eq "$(orch_held_board_reason 'owner/repo#15')" "waiting on #owner/repo#15" "board reason keeps cross-repo token"
assert_eq "$(orch_held_board_reason 'missing:owner/repo#614')" "waiting on #blocker owner/repo#614 not found" "board reason phrases a missing ref"
assert_eq "$(orch_held_board_reason 'body-fetch-failed')" "waiting on #body fetch failed" "board reason phrases a body-fetch failure"
assert_eq "$(orch_held_summary_clause '15')" "waiting on #15" "summary keeps waiting on #N"
assert_eq "$(orch_held_summary_clause 'owner/kit#16')" "waiting on #owner/kit#16" "summary keeps an open cross-repo token"
assert_eq "$(orch_held_summary_clause 'missing:owner/missing#9')" "blocker owner/missing#9 not found" "summary names an unresolved ref"
assert_eq "$(orch_held_summary_clause 'body-fetch-failed')" "body fetch failed" "summary names a body-fetch failure"

assert_eq "$(orch_gh_repo_slug 'owner/repo')" "owner/repo" "slug passthrough"
if orch_gh_repo_slug '/tmp/not-a-repo-orch-frontier-test' 2>/dev/null; then
  echo "FAIL: orch_gh_repo_slug should not resolve nonsense path" >&2
  exit 1
fi

# Inherited GH_REPO must not override the repo at the given path.
_SLUG_BIN="$(mktemp -d)"
printf '#!%s\necho "${GH_REPO:-from-cwd}"\n' "$(command -v bash)" >"$_SLUG_BIN/gh"
chmod +x "$_SLUG_BIN/gh"
assert_eq "$(PATH="$_SLUG_BIN:$PATH" GH_REPO=other/repo orch_gh_repo_slug "$_SLUG_BIN")" "from-cwd" "slug ignores inherited GH_REPO"
rm -rf "$_SLUG_BIN"

# --- partition with a stubbed gh -------------------------------------------
# Layout: #20 blocked by closed #12 → frontier; #21 blocked by open #15 → held;
#         #22 no blockers → frontier; #23 body fetch fails → held.
_ORIG_PATH="$PATH"
FAKE="$(mktemp -d)"
STUB_BASH="$(command -v bash)"
trap 'PATH="$_ORIG_PATH"; rm -rf "$FAKE"' EXIT
cat >"$FAKE/gh" <<EOF
#!$STUB_BASH
num="\$3"
case "\$*" in
  *"--json state"*)
    # owner/kit#15 is CLOSED only in that repo. Same-repo #15 stays OPEN,
    # so a lookup that ignores the cross-repo target fails the #30 case.
    case "\$*" in
      *"--repo owner/kit "*)
        case "\$num" in 15) echo CLOSED ;; *) echo OPEN ;; esac
        exit 0 ;;
      *"--repo owner/missing "*) exit 1 ;;
    esac
    case "\$num" in 12) echo CLOSED ;; *) echo OPEN ;; esac ;;
  *"--json body"*)
    case "\$num" in
      20) printf '%s\n' '{"body":"Goal: x\nBlocked by: #12"}' ;;
      21) printf '%s\n' '{"body":"Goal: y\nBlocked by: #15"}' ;;
      23) exit 1 ;;
      30) printf '%s\n' '{"body":"Blocked by: owner/kit#15"}' ;;
      31) printf '%s\n' '{"body":"Blocked by: owner/kit#16"}' ;;
      32) printf '%s\n' '{"body":"Blocked by: owner/missing#9"}' ;;
      33) printf '%s\n' '{"body":"Blocked by: owner/kit#15, #15"}' ;;
      *) printf '%s\n' '{"body":"Goal: z"}' ;;
    esac ;;
esac
EOF
chmod +x "$FAKE/gh"
PATH="$FAKE:$_ORIG_PATH"

orch_frontier_partition "owner/repo" 20 21 22
assert_eq "${FRONTIER_IDS[*]}" "20 22" "frontier = unblocked + closed-blocker"
assert_eq "${HELD_IDS[*]}" "21" "held = open blocker"
assert_eq "${HELD_REASON[*]}" "15" "held reason = the open blocker"

orch_frontier_partition "owner/repo" 23
assert_eq "${#FRONTIER_IDS[@]}" "0" "body fetch fail → not frontier"
assert_eq "${HELD_IDS[*]}" "23" "body fetch fail → held"
assert_eq "${HELD_REASON[*]}" "body-fetch-failed" "held reason = body-fetch-failed"

# #30 cross-repo #15 closed in owner/kit (open in this repo) → frontier.
# #31 cross-repo open → held. #32 gh failure → explicit missing reason.
# #33 closed cross-repo then open same-repo #15 → held on the same-repo issue.
orch_frontier_partition "owner/repo" 30 31 32 33
assert_eq "${FRONTIER_IDS[*]}" "30" "closed cross-repo blocker is not held"
assert_eq "${HELD_IDS[*]}" "31 32 33" "open, missing, and later same-repo are held"
assert_eq "${HELD_REASON[*]}" "owner/kit#16 missing:owner/missing#9 15" "open token, missing reason, same-repo"

summary

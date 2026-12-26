#!/usr/bin/env bash
# Put a block of evidence where a human can read it: one comment, edited in place.
#
# Why this exists: the jobs here write their proof to the job summary and to
# artifacts, but both live in storage that is not reachable from every network
# (this repository's own audits hit that repeatedly - a run can be green while
# every log download fails with EOF). An issue comment is served by the plain
# REST API, so test names and SHA-256 lines survive where the log does not.
#
# Two rules, both learned the hard way:
#   1. it never fails a build - publishing evidence must not turn a green run
#      red, so `set -e` is off and every exit is 0;
#   2. it always says what it did, through ::warning annotations, because those
#      are readable through the API when the job log is not.
#
# Usage: upsert-comment.sh <marker> <body-file>
set +e
set -uo pipefail

marker="${1:-}"; body="${2:-}"
repo="${GITHUB_REPOSITORY:-}"
branch="${GITHUB_HEAD_REF:-${GITHUB_REF_NAME:-}}"
owner="${repo%%/*}"

note() { echo "::warning title=upsert-comment::$*"; echo "upsert-comment: $*"; }

note "start: event=${GITHUB_EVENT_NAME:-?} repo=${repo:-?} branch=${branch:-?} gh=$(gh --version 2>&1 | head -n1)"

if [ -z "$marker" ] || [ ! -s "${body:-/nonexistent}" ]; then
  note "nothing to publish (marker='$marker', body='$body')"
  exit 0
fi
if [ -z "$repo" ]; then
  note "no GITHUB_REPOSITORY"
  exit 0
fi

number="${PR_NUMBER:-}"
if [ -z "$number" ] && [ -n "${GITHUB_EVENT_PATH:-}" ] && [ -f "${GITHUB_EVENT_PATH}" ]; then
  number=$(node -e 'const fs=require("fs");const e=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));process.stdout.write(String((e.pull_request&&e.pull_request.number)||(e.issue&&e.issue.number)||""))' "$GITHUB_EVENT_PATH" 2>/dev/null)
  [ -z "$number" ] && note "event payload carries no pull request number"
fi

if [ -z "$number" ]; then
  out=$(gh api "repos/${repo}/pulls?head=${owner}:${branch}&state=open" --jq '.[0].number // empty' 2>&1); rc=$?
  note "pull lookup: rc=${rc} out='$(echo "${out:-}" | head -c 300)'"
  case "$out" in
    ''|*[!0-9]*) number="" ;;
    *) number="$out" ;;
  esac
fi

if [ -z "$number" ]; then
  out=$(gh pr list --repo "$repo" --head "$branch" --state open --json number --jq '.[0].number // empty' 2>&1); rc=$?
  note "pr list fallback: rc=${rc} out='$(echo "${out:-}" | head -c 300)'"
  case "$out" in
    ''|*[!0-9]*) number="" ;;
    *) number="$out" ;;
  esac
fi

if [ -z "$number" ]; then
  note "no pull request found for '${branch}': evidence stays in the job summary and the artifacts"
  exit 0
fi

id=$(gh api "repos/${repo}/issues/${number}/comments" --paginate --jq ".[] | select(.body | contains(\"$marker\")) | .id" 2>/dev/null | head -n1)
if [ -n "${id:-}" ]; then
  if gh api --method PATCH "repos/${repo}/issues/comments/${id}" -F body=@"$body" >/dev/null 2>/tmp/gh.txt; then
    note "updated comment ${id} on #${number}"
  else
    note "PATCH failed on #${number}: $(cat /tmp/gh.txt 2>/dev/null | head -c 300)"
  fi
else
  if gh api --method POST "repos/${repo}/issues/${number}/comments" -F body=@"$body" >/dev/null 2>/tmp/gh.txt; then
    note "created a comment on #${number}"
  else
    note "POST failed on #${number}: $(cat /tmp/gh.txt 2>/dev/null | head -c 300)"
  fi
fi
exit 0

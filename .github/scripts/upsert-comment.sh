#!/usr/bin/env bash
# Put a block of evidence where a human can read it: one comment, edited in place.
#
# Why this exists: the jobs here write their proof to the job summary and to
# artifacts, but both live in storage that is not reachable from every network
# (this repository's own audits hit that repeatedly - a run can be green while
# every log download fails with EOF). An issue comment is served by the plain
# REST API, so test names and SHA-256 lines survive where the log does not.
#
# It never fails a build: publishing evidence must not be able to turn a green
# run red. When it cannot publish, it says why in an annotation, which is itself
# readable through the API.
#
# Usage: upsert-comment.sh <marker> <body-file>
set -uo pipefail

marker="${1:?usage: upsert-comment.sh <marker> <body-file>}"
body="${2:?usage: upsert-comment.sh <marker> <body-file>}"
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}"
branch="${GITHUB_HEAD_REF:-${GITHUB_REF_NAME:-}}"
owner="${repo%%/*}"

note() { echo "::warning title=upsert-comment::$*"; echo "upsert-comment: $*"; }

if [ ! -s "$body" ]; then
  note "nothing to publish: $body is empty"
  exit 0
fi

number="${PR_NUMBER:-}"
if [ -z "$number" ] && [ -n "${GITHUB_EVENT_PATH:-}" ] && [ -f "${GITHUB_EVENT_PATH}" ]; then
  number=$(node -e 'const fs=require("fs");const e=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));process.stdout.write(String((e.pull_request&&e.pull_request.number)||(e.issue&&e.issue.number)||""))' "$GITHUB_EVENT_PATH" 2>/dev/null || true)
fi
if [ -z "$number" ]; then
  lookup_err=$(gh api "repos/$repo/pulls?head=${owner}:${branch}&state=open" --jq '.[0].number // empty' 2>&1 >/tmp/pr.txt)
  lookup_rc=$?
  number=$(cat /tmp/pr.txt 2>/dev/null || true)
  if [ -z "$number" ]; then
    note "no pull request found for branch '${branch}' (owner='${owner}', rc=${lookup_rc}, branch='${branch}'): ${lookup_err:-lookup returned nothing}"
    exit 0
  fi
fi

id=$(gh api "repos/$repo/issues/${number}/comments" --paginate --jq ".[] | select(.body | contains(\"$marker\")) | .id" 2>/dev/null | head -n1 || true)
if [ -n "$id" ]; then
  if gh api --method PATCH "repos/$repo/issues/comments/$id" -F body=@"$body" >/dev/null 2>/tmp/gh.txt; then
    echo "updated comment $id on #$number"
  else
    note "could not update comment $id on #$number: $(cat /tmp/gh.txt)"
  fi
else
  if gh api --method POST "repos/$repo/issues/${number}/comments" -F body=@"$body" >/dev/null 2>/tmp/gh.txt; then
    echo "created a comment on #$number"
  else
    note "could not comment on #$number: $(cat /tmp/gh.txt)"
  fi
fi
exit 0

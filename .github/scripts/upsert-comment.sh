#!/usr/bin/env bash
# Put a block of evidence where a human can read it: one comment, edited in place.
#
# Why this exists: the jobs here already write their proof to the job summary and
# to artifacts, but both live in storage that is not reachable from every network
# (this repository's own audits hit that repeatedly - a run can be green while
# every log download fails with EOF). An issue comment is readable through the
# plain REST API, so the test names and the SHA-256 lines survive where the log
# does not.
#
# Usage: upsert-comment.sh <marker> <body-file>
#   marker: a hidden HTML marker that identifies the comment to edit
set -uo pipefail

marker="${1:?usage: upsert-comment.sh <marker> <body-file>}"
body="${2:?usage: upsert-comment.sh <marker> <body-file>}"
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}"
branch="${GITHUB_HEAD_REF:-${GITHUB_REF_NAME}}"
owner="${repo%%/*}"

if [ ! -s "$body" ]; then
  echo "nothing to publish: $body is empty"
  exit 0
fi

# The run may be a pull_request event (number right there) or a dispatch on a
# branch that has an open pull request. Ask the API for the latter.
number="${PR_NUMBER:-}"
if [ -z "$number" ] && [ -n "${GITHUB_EVENT_PATH:-}" ] && [ -f "${GITHUB_EVENT_PATH}" ]; then
  number=$(node -e 'const fs=require("fs");const e=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));process.stdout.write(String((e.pull_request&&e.pull_request.number)||(e.issue&&e.issue.number)||""))' "$GITHUB_EVENT_PATH" 2>/dev/null || true)
fi
if [ -z "$number" ]; then
  number=$(gh api "repos/$repo/pulls?head=${owner}:${branch}&state=open" --jq '.[0].number // empty' 2>/dev/null || true)
fi
if [ -z "$number" ]; then
  echo "no pull request for ${branch}: the evidence stays in the job summary and the artifacts"
  exit 0
fi

id=$(gh api "repos/$repo/issues/${number}/comments" --paginate \
      --jq ".[] | select(.body | contains(\"$marker\")) | .id" 2>/dev/null | head -n1 || true)
if [ -n "$id" ]; then
  gh api --method PATCH "repos/$repo/issues/comments/$id" -F body=@"$body" >/dev/null && echo "updated comment $id on #$number"
else
  gh api --method POST "repos/$repo/issues/${number}/comments" -F body=@"$body" >/dev/null && echo "created a comment on #$number"
fi

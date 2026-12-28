#!/usr/bin/env bash
# Network-enabled CI vendor setup.
#
# The local build environment reaches only github.com (see tools/vendor/unavailable.json),
# which is why vendor/ is rebuilt there from pinned git sources (tools/vendor/resolve.py,
# used by tools/vendor/vendor.sh). GitHub-hosted runners reach the open internet instead,
# so CI does the one thing that needs no second source of truth at all:
#
#   1. for every registry crate in Cargo.lock absent from vendor/, download the
#      canonical crates.io .crate archive and import it — crate-import.py checks
#      the SHA-256 of every archive against Cargo.lock before extracting anything
#      (all-or-nothing per crate) and writes .cargo-checksum.json per crate;
#   2. run the strict verifier (no --allow-unavailable) — the job fails otherwise;
#   3. switch .cargo/config.toml to the offline vendored-sources replacement.
#
# Cargo.lock is never touched, and no .crate that fails the lock checksum enters
# the tree. The vendor/ directory is cached across runs, and the cache step saves
# it even when a job fails, so re-runs download only what is missing and verify
# re-checks the rest of the tree file-by-file before cargo ever runs.
#
# This script replaces the previous git-clone-based resolve path in CI, which
# aborted the whole vendor step whenever a single clone failed (run 52320618245:
# 'Empty reply from server' / 'fatal: could not set core.repositoryformatversion').

set -Eeuo pipefail

# Which stage the script is in right now, so the ERR trap can say so in one
# line the log (and the PR comment it is published into) always shows.
CURRENT_STAGE=init
trap 'echo "CI-VENDOR-FAIL stage=${CURRENT_STAGE} line=${LINENO}"' ERR

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

echo "== 1/3 import every registry crate missing from vendor/ (canonical crates.io .crate) =="
CURRENT_STAGE=download
mkdir -p build-out/vendor-drop
rm -f build-out/vendor-drop/*.crate 2>/dev/null || true
MISSING="$(python3 - <<'PY'
import os, re
missing = []
lock = open('Cargo.lock').read()
for m in re.finditer(r'\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"\nsource = "registry\+[^"]*"', lock):
    name, version = m.group(1), m.group(2)
    if not os.path.isdir(f"vendor/{name}-{version}"):
        missing.append(f"{name} {version}")
print('\n'.join(missing))
PY
)"
if [ -n "$MISSING" ]; then
  count=$(echo "$MISSING" | wc -l)
  echo "$count lock crate(s) missing; downloading the canonical .crate archives:"
  # tr -d '\r': Python prints CRLF on Windows runners, which broke the URLs.
  echo "$MISSING" | tr -d '\r' | while read -r name version; do
    CURRENT_STAGE="download:${name}"
    url="https://static.crates.io/crates/${name}/${name}-${version}.crate"
    curl -fsSL --retry 5 --retry-delay 2 --retry-all-errors -sS \
      -w "HTTP %{http_code}  " \
      -o "build-out/vendor-drop/${name}-${version}.crate" "$url"
    printf '%s\n' "${name}-${version}.crate"
  done
  CURRENT_STAGE=import
  python3 tools/vendor/crate-import.py build-out/vendor-drop
else
  echo "nothing missing — every lock crate is already vendored"
fi

echo "== 2/3 strict verification (no allow-unavailable) =="
CURRENT_STAGE=verify
python3 tools/vendor/verify.py

echo "== 3/3 offline source replacement =="
CURRENT_STAGE=install
tools/vendor/vendor.sh install
echo "CI-VENDOR-OK"

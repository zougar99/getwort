#!/usr/bin/env bash
# Network-enabled CI vendor setup.
#
# The local build environment reaches only github.com (see tools/vendor/unavailable.json),
# so four canonical crates could not be vendored there. GitHub-hosted runners reach
# the open internet, which lets this script do the job honestly, without weakening
# any check:
#
#   1. rebuild vendor/ from the git sources pinned by Cargo.lock (resolve.py
#      already tries the canonical GitLab sources opportunistically); only the
#      crates absent from the cache are resolved (--missing-only) — the CI
#      cache step saves vendor/ even when a job fails, so re-runs repair the
#      tree incrementally instead of re-cloning everything;
#   2. for any of the four still missing, download the canonical crates.io
#      .crate artifacts and import them — every file is SHA-256-verified
#      against Cargo.lock by crate-import.py (all-or-nothing; a mismatch
#      fails the job and nothing is imported);
#   3. run the strict verifier (no --allow-unavailable) — job fails otherwise;
#   4. switch .cargo/config.toml to the offline vendored-sources replacement.
#
# Cargo.lock is never touched. The .crate downloads themselves are printed with
# their SHA-256 so the run log shows exactly what entered the tree.

set -Eeuo pipefail

# Which stage the script is in right now, so the ERR trap can say so in one
# line the log (and the PR comment it is published into) always shows.
CURRENT_STAGE=init
trap 'echo "CI-VENDOR-FAIL stage=${CURRENT_STAGE} line=${LINENO}"' ERR

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

echo "== 1/4 resolve from pinned git sources (only what is missing) =="
CURRENT_STAGE=resolve
# --missing-only: crates already present in the cache are not re-cloned.
# verify.py (stage 3) re-checks every file listed in .cargo-checksum.json
# before cargo runs, so a restored tree is revalidated, not trusted.
python3 tools/vendor/resolve.py --missing-only || echo "resolve.py could not vendor everything — importing the canonical crates.io artifacts next"

echo "== 2/4 import the canonical crates.io .crate files (if missing) =="
CURRENT_STAGE=download
mkdir -p build-out/vendor-drop
MISSING="$(python3 - <<'PY'
import json, os
missing = []
for e in json.load(open('tools/vendor/unavailable.json')):
    if not os.path.isdir(f"vendor/{e['name']}-{e['version']}"):
        missing.append(f"{e['name']} {e['version']}")
print('\n'.join(missing))
PY
)"
if [ -n "$MISSING" ]; then
  echo "$MISSING" | while read -r name version; do
    CURRENT_STAGE="download:${name}"
    url="https://static.crates.io/crates/${name}/${name}-${version}.crate"
    echo "downloading $url"
    curl -fL --retry 5 --retry-delay 2 --retry-all-errors \
      -w 'HTTP %{http_code} for %{url_effective}\n' \
      -o "build-out/vendor-drop/${name}-${version}.crate" "$url"
    sha256sum "build-out/vendor-drop/${name}-${version}.crate"
  done
  echo "expected checksums (from Cargo.lock via unavailable.json):"
  cat tools/vendor/unavailable.json
  CURRENT_STAGE=import
  python3 tools/vendor/crate-import.py build-out/vendor-drop
else
  echo "the four canonical crates resolved from git sources — nothing to import"
fi

echo "== 3/4 strict verification (no allow-unavailable) =="
CURRENT_STAGE=verify
python3 tools/vendor/verify.py

echo "== 4/4 offline source replacement =="
CURRENT_STAGE=install
tools/vendor/vendor.sh install
echo "CI-VENDOR-OK"

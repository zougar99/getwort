#!/usr/bin/env bash
# Reproduce the offline build from a pristine clone of this branch.
#
# Steps: clone -> copy vendor/ (network regeneration is exercised separately
# via tools/vendor/vendor.sh regenerate) -> setup -> cargo check + tests with
# --locked --offline -> assert Cargo.lock is byte-identical afterwards.
#
# Usage: tools/vendor/vendor.sh fresh-checkout-test

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BRANCH="$(git -C "$REPO_ROOT" branch --show-current)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "cloning $BRANCH into $TMP/getwort ..."
git clone --quiet --branch "$BRANCH" "file://$REPO_ROOT" "$TMP/getwort"
cd "$TMP/getwort"

echo "copying vendor/ ($(du -sh "$REPO_ROOT/vendor" | cut -f1)) ..."
cp -a "$REPO_ROOT/vendor" "$TMP/getwort/vendor"

echo "setup ..."
"./tools/vendor/vendor.sh" setup

LOCK_SHA_BEFORE="$(sha256sum Cargo.lock | cut -d' ' -f1)"

echo "cargo check --locked --offline -p getwort-engine -p getwort-host --all-targets ..."
cargo check --locked --offline -p getwort-engine -p getwort-host --all-targets

echo "cargo test --locked --offline -p getwort-engine -p getwort-host --all-targets ..."
cargo test --locked --offline -p getwort-engine -p getwort-host --all-targets

LOCK_SHA_AFTER="$(sha256sum Cargo.lock | cut -d' ' -f1)"
if [ "$LOCK_SHA_BEFORE" != "$LOCK_SHA_AFTER" ]; then
  echo "error: Cargo.lock changed during verification" >&2
  exit 1
fi
git diff --exit-code -- Cargo.lock >/dev/null

echo
echo "fresh-checkout offline verification PASSED"

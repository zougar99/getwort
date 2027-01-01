#!/usr/bin/env bash
# GetWort offline vendor tooling.
#
# Subcommands:
#   setup [--verify-only]   Make offline builds work (default command).
#                           Verifies vendor/, regenerates it from git sources when
#                           missing/invalid, and (re)creates .cargo/config.toml so
#                           cargo uses vendor/. Never touches Cargo.lock.
#   install                 (Re)create .cargo/config.toml with the offline source
#                           replacement. Same as what `setup` does at the end.
#   uninstall               Remove .cargo/config.toml so cargo uses stock crates.io
#                           again. Refuses to delete a tracked or hand-modified
#                           config. vendor/ stays on disk, unused.
#   regenerate              Rebuild vendor/ from scratch (network: github.com).
#   verify                  Verify vendor/ integrity against Cargo.lock and the
#                           .cargo-checksum.json files. Fast; no network.
#   manifest [OUT]          Write a file-level SHA-256 manifest of vendor/.
#                           Default: <repo>/build-out/archive/MANIFEST.sha256
#   import-crates [DIR]     Import user-supplied crates.io .crate archives from
#                           DIR (default: <repo>/build-out/vendor-drop). Each
#                           .crate is SHA-256-verified against Cargo.lock before
#                           extraction; a mismatch rejects the file. Used for the
#                           crates listed in tools/vendor/unavailable.json.
#   archive [OUT]           Create a compressed vendor archive + .sha256 sidecar.
#                           Default: <repo>/build-out/archive/getwort-vendor.tar.xz
#   fresh-checkout-test     Clone this branch into a temp dir, reuse vendor/,
#                           and run cargo check + tests with --locked --offline.
#
# .cargo/config.toml is NOT committed: a fresh clone keeps normal online
# cargo behaviour. `setup` is the one command that switches on the offline
# replacement; `uninstall` switches it off again. Cargo.lock is never touched.
#
# Exit codes are meaningful: nonzero on any verification failure.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

VENDOR_DIR="$REPO_ROOT/vendor"
WORK_DIR="$REPO_ROOT/build-out/vendor-work"
CONFIG="$REPO_ROOT/.cargo/config.toml"
OFFLINE_CFG="$REPO_ROOT/tools/vendor/config-offline.toml"

need_python() {
  if ! command -v python3 >/dev/null 2>&1; then
    echo "error: python3 >= 3.11 is required" >&2
    exit 2
  fi
}

verify() {
  need_python
  python3 "$REPO_ROOT/tools/vendor/verify.py"
}

cmd="${1:-setup}"
shift || true

case "$cmd" in
  setup)
    verify_only=0
    for a in "$@"; do
      case "$a" in
        --verify-only) verify_only=1 ;;
        *) echo "unknown setup arg: $a" >&2; exit 2 ;;
      esac
    done
    need_python
    if ! python3 "$REPO_ROOT/tools/vendor/verify.py" --quiet; then
      if [ "$verify_only" = "1" ]; then
        echo "error: vendor/ is missing or invalid and --verify-only was given" >&2
        echo "hint: run 'tools/vendor/vendor.sh setup' (network) or restore vendor/ from a backup archive" >&2
        exit 1
      fi
      echo "vendor/ is missing or invalid — regenerating from git sources (this takes a while)..."
      mkdir -p "$WORK_DIR" "$VENDOR_DIR"
      python3 "$REPO_ROOT/tools/vendor/resolve.py"
      python3 "$REPO_ROOT/tools/vendor/verify.py"
    fi
    # Make sure the offline source replacement is active (.cargo/config.toml is
    # created on demand; it is not committed).
    if ! grep -q 'vendored-sources' "$CONFIG" 2>/dev/null; then
      mkdir -p "$REPO_ROOT/.cargo"
      cp "$OFFLINE_CFG" "$CONFIG"
      echo "note: .cargo/config.toml created (offline source replacement)"
    fi
    echo
    echo "Offline setup OK."
    echo "  cargo check --locked --offline -p getwort-engine -p getwort-host"
    echo "To go back to plain crates.io: tools/vendor/vendor.sh uninstall"
    ;;

  install)
    mkdir -p "$REPO_ROOT/.cargo"
    cp "$OFFLINE_CFG" "$CONFIG"
    echo "offline source replacement enabled (.cargo/config.toml)"
    ;;

  uninstall)
    if [ -e "$CONFIG" ]; then
      if git -C "$REPO_ROOT" ls-files --error-unmatch .cargo/config.toml >/dev/null 2>&1; then
        echo "error: .cargo/config.toml is tracked in git — refusing to delete it" >&2
        exit 1
      fi
      if ! grep -q 'GetWort offline source replacement (managed by tools/vendor/vendor.sh)' "$CONFIG"; then
        echo "error: .cargo/config.toml was not created by vendor.sh — refusing to delete it" >&2
        echo "hint: inspect it manually, then remove it yourself if you really want to" >&2
        exit 1
      fi
      rm "$CONFIG"
      echo "offline source replacement removed (.cargo/config.toml deleted)"
      echo "note: vendor/ is still on disk but unused; cargo talks to crates.io again"
    else
      echo "nothing to do: .cargo/config.toml does not exist"
    fi
    ;;

  regenerate)
    need_python
    mkdir -p "$WORK_DIR" "$VENDOR_DIR"
    rm -rf "$VENDOR_DIR"
    mkdir -p "$VENDOR_DIR"
    python3 "$REPO_ROOT/tools/vendor/resolve.py"
    python3 "$REPO_ROOT/tools/vendor/verify.py"
    ;;

  verify)
    # note: the top-level `shift` already consumed the subcommand name
    need_python
    python3 "$REPO_ROOT/tools/vendor/verify.py" "$@"
    ;;

  manifest)
    need_python
    mkdir -p "$REPO_ROOT/build-out/archive"
    python3 "$REPO_ROOT/tools/vendor/manifest.py" > "$REPO_ROOT/build-out/archive/MANIFEST.sha256"
    echo "wrote build-out/archive/MANIFEST.sha256 ($(wc -l < "$REPO_ROOT/build-out/archive/MANIFEST.sha256") entries)"
    ;;

  import-crates)
    need_python
    python3 "$REPO_ROOT/tools/vendor/crate-import.py" "${1:-$REPO_ROOT/build-out/vendor-drop}"
    ;;
  archive)
    out="${1:-$REPO_ROOT/build-out/archive/getwort-vendor.tar.xz}"
    mkdir -p "$(dirname "$out")"
    verify
    tar -C "$REPO_ROOT" -cJf "$out" vendor
    (cd "$(dirname "$out")" && sha256sum "$(basename "$out")" > "$(basename "$out").sha256")
    echo "archive: $out"
    echo "sha256:  $(cut -d' ' -f1 "$out.sha256")"
    echo "keep both files; verify with: sha256sum -c $(basename "$out").sha256"
    ;;

  fresh-checkout-test)
    bash "$REPO_ROOT/tools/vendor/fresh-checkout-test.sh"
    ;;

  *)
    echo "usage: tools/vendor/vendor.sh {setup|install|uninstall|regenerate|verify|manifest|archive|fresh-checkout-test} [args]" >&2
    exit 2
    ;;
esac

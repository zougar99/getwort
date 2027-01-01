#!/usr/bin/env bash
# Package the extension for the two stores.
#
# The build itself is `scripts/build.mjs`: TypeScript in `src/` is bundled with
# esbuild into `dist/{chrome,firefox}/`, the two manifests are generated from
# `manifest.json`, and the archives are written by `scripts/zip.mjs` — a writer
# that pins timestamps and sorts entries, so the same tree produces the same bytes
# on any machine. This script stays because every document, the CI and a decade of
# muscle memory call it.
#
# Usage: ./build.sh            → dist/GetWort-<version>-{chrome,firefox}.zip
#        ./build.sh --no-zip   → the two unpacked folders only
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
cd "$here"

command -v node >/dev/null || { echo "node is required" >&2; exit 1; }
if [ ! -d node_modules ]; then
  echo "installing the extension's build dependencies (esbuild, typescript)" >&2
  npm install --no-audit --no-fund >&2
fi

exec node scripts/build.mjs "$@"

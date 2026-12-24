#!/usr/bin/env bash
# Sign and upload the Firefox package to addons.mozilla.org from your own machine.
#
#   export WEB_EXT_API_KEY='user:12345678:123'      # JWT issuer
#   export WEB_EXT_API_SECRET='0abc…'               # JWT secret
#   ./extension/sign.sh            # listed  → a new public version on AMO
#   CHANNEL=unlisted ./extension/sign.sh            # unlisted → a self-hosted .xpi
#
# The keys come from https://addons.mozilla.org/developers/addon/api/key/ and are
# read from the environment only — never commit them, never paste them into a
# workflow file.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
cd "$here"

: "${WEB_EXT_API_KEY:?export WEB_EXT_API_KEY with your AMO JWT issuer}"
: "${WEB_EXT_API_SECRET:?export WEB_EXT_API_SECRET with your AMO JWT secret}"

channel="${CHANNEL:-listed}"

./build.sh
npx --yes web-ext@8 sign \
  --source-dir dist/firefox \
  --artifacts-dir dist/signed \
  --channel "$channel"

echo
echo "signed artifacts:"
ls -l dist/signed || true

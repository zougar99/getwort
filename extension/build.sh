#!/usr/bin/env bash
# Package the extension for the two stores.
#
# Chrome/Edge take `background.service_worker` (MV3); Firefox does not implement
# MV3 service workers — it runs an event page from `background.scripts` — and AMO
# validation rejects the service_worker key outright. So every store gets its own
# manifest, generated here from the single source of truth in this folder.
#
# Usage: ./build.sh       → extension/dist/GetWort-<version>-{chrome,firefox}.zip
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
cd "$here"

command -v node >/dev/null || { echo "node is required to read and rewrite the manifest" >&2; exit 1; }
command -v zip  >/dev/null || { echo "zip is required to build the archives" >&2; exit 1; }

version="$(node -p "require('./manifest.json').version")"
dist="$here/dist"

rm -rf "$dist"
mkdir -p "$dist/chrome" "$dist/firefox"

# Everything in the folder is part of the add-on except the build output itself.
find . -mindepth 1 -maxdepth 1 \
  ! -name dist ! -name '*.sh' ! -name README.md ! -name node_modules ! -name .DS_Store \
  ! -name test \
  -exec cp -r {} "$dist/chrome/" \; \
  -exec cp -r {} "$dist/firefox/" \;

# ---------------------------------------------------------------------- Chrome
# Chromium and Edge only: a stable extension id, the way Prism does it. The
# public half of a key pair goes in the manifest, so reloading an unpacked build
# keeps its identity and the native host's `allowed_origins` stays correct
# instead of changing on every reload. Only the public half is here: no private
# key is in this repository, and none is needed to load unpacked — Chrome derives
# the id from this value alone.
#
#   chrome-extension://elejdlbdkkmokmoppaegakokkejkkgbb/
node - "$dist/chrome/manifest.json" <<'NODE'
const path = process.argv[2];
const fs = require('fs');
const manifest = JSON.parse(fs.readFileSync(path, 'utf8'));
manifest.key = 'MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAt6Z1cvXtH6VFgTTj67YM7YkYnArcRhHYsDcmL7AV1MXqk8t50IvSUhIhFkqRNeAlDtexK+Hhbb9YqxEyOdYJdu9L0y53hjSTQz+EjVJbOyo73DeSI5B5HbjzFgWtMRRmLzVjk7gpc9DRPQNbUHkr3SPziczAp02zVDyZ9uVND6pOHc33PpiA7dQYyjIVCmO1IwvudjWmKdfRPQKEzURtuF9N5sWWS8shHv3yjKkLJHBvtlkjqOTnyZE/Iw3zNgltApGZlgbj4qcZdOwiqXxyQ/s59SOLaXGSlOQCywCmtS6y9QlbMyEQJ4paXWWaXNMlXAiuLgQgP48louU+3OBFGwIDAQAB';
fs.writeFileSync(path, `${JSON.stringify(manifest, null, 2)}\n`);
NODE

# ---------------------------------------------------------------------- Firefox
node - "$dist/firefox/manifest.json" <<'NODE'
const path = process.argv[2];
const fs = require('fs');
const manifest = JSON.parse(fs.readFileSync(path, 'utf8'));
manifest.background = { scripts: ['background.js'] };
// Firefox-only, exactly as Prism's build does it: the blocking form of
// webRequest is what lets Firefox decide *before* a download starts instead of
// cancelling one that already began.
manifest.permissions = [...manifest.permissions, 'webRequestBlocking'];
// Firefox MV3 does not grant host permissions at install: the user grants them,
// and until they do, `webRequest` and the content scripts see nothing at all.
// Declaring them optional is what lets the interface ask for them with a click.
manifest.optional_host_permissions = ['<all_urls>'];
// A temporary add-on has no identity, so its storage and its native-messaging
// host registration do not survive a restart.
// A stable Chromium extension id, the way Prism does it: the public half of a
// key pair goes in the manifest, so an unpacked reload keeps its identity and
// the native host's `allowed_origins` stays right. Only the public half is here;
// there is no private key in this repository, and none is needed to load
// unpacked — Chrome derives the id from this value alone.
// Firefox has no `key`: it uses the gecko id below, which is already stable.

manifest.browser_specific_settings = {
  gecko: {
    id: 'getwort@zougar99.github.io',
    strict_min_version: '128.0',
    // AMO now asks every add-on to declare this, and it is true: nothing leaves
    // the browser except the request to the app on this machine.
    data_collection_permissions: { required: ['none'] },
  },
};
fs.writeFileSync(path, `${JSON.stringify(manifest, null, 2)}\n`);
NODE

# ------------------------------------------------------------------- guards
# The failure this prevents is invisible: a Firefox build that still carries
# `background.service_worker` loads happily and then does nothing at all — no
# interception, no badge, no error. Fail the build instead of shipping it.
node - "$dist/chrome/manifest.json" "$dist/firefox/manifest.json" <<'NODE'
const fs = require('fs');
const chrome = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const firefox = JSON.parse(fs.readFileSync(process.argv[3], 'utf8'));
const bad = [];
if (!chrome.background || !chrome.background.service_worker) bad.push('chrome build has no background.service_worker');
if (chrome.background && chrome.background.scripts) bad.push('chrome build carries background.scripts');
if (!firefox.background || !Array.isArray(firefox.background.scripts)) bad.push('firefox build has no background.scripts');
if (firefox.background && firefox.background.service_worker) bad.push('firefox build carries background.service_worker — it would load and never run');
if (!firefox.permissions.includes('webRequestBlocking')) bad.push('firefox build cannot block a request before it starts');
if (bad.length) {
  console.error('manifest guard failed:\n  ' + bad.join('\n  '));
  process.exit(1);
}
console.log('manifests: chrome=service_worker, firefox=scripts+webRequestBlocking');
NODE

# ------------------------------------------------------------------------- zip
# Reproducible archives: `zip` records each file's mtime, so two builds of the
# same source produced different bytes and a published SHA-256 proved nothing.
# Every entry is stamped with one fixed date (the zip epoch, 1980-01-01) and
# `-X` drops the extra attributes that also carry timestamps. Two runs from the
# same tree now hash identically — verified, not assumed.
export TZ=UTC
find "$dist/chrome" "$dist/firefox" -exec touch -t 198001010000 {} +
(cd "$dist/chrome"  && zip -qrX "../GetWort-$version-chrome.zip"  .)
(cd "$dist/firefox" && zip -qrX "../GetWort-$version-firefox.zip" .)
# dist/chrome and dist/firefox are left in place: CI signs the firefox folder
# with web-ext, and both are git-ignored (only the zips are committed).

echo "built:"
ls -l "$dist"

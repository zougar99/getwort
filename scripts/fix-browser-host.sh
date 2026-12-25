#!/bin/sh
# Repairs the GetWort browser integration on Linux and macOS.
#
#   sh scripts/fix-browser-host.sh [path/to/getwort-server]
#
# Writes the native-messaging manifest every browser on this machine looks for,
# with the path it found and every add-on id this build answers to. Firefox on
# Windows also needs a registry key; this script is not for Windows — use
# `scripts/fix-browser-host.ps1` there.
#
# Not run against a real Chrome/Firefox before it was committed: it is the same
# logic as `engine/src/native.rs::ensure`, which the app runs by itself.
set -eu

HOST_NAME="com.getwort.host"
SERVER="${1:-}"

if [ -z "$SERVER" ]; then
  for candidate in \
    "$(dirname "$0")/../target/release/getwort-server" \
    "$(dirname "$0")/../target/debug/getwort-server" \
    /usr/lib/getwort/getwort-server \
    /usr/local/bin/getwort-server \
    /usr/bin/getwort-server \
    /opt/getwort/getwort-server
  do
    if [ -f "$candidate" ]; then SERVER="$candidate"; break; fi
  done
fi

if [ -z "$SERVER" ] || [ ! -f "$SERVER" ]; then
  echo "getwort-server not found. Pass its path:" >&2
  echo "  sh $0 /path/to/getwort-server" >&2
  exit 1
fi

SERVER="$(cd "$(dirname "$SERVER")" && pwd)/$(basename "$SERVER")"
JSON=$(cat <<EOF
{
  "name": "$HOST_NAME",
  "description": "GetWort engine bridge",
  "path": "$SERVER",
  "type": "stdio",
  "allowed_extensions": ["getwort@zougar99.github.io", "getwort@local"]
}
EOF
)

written=0
for dir in \
  "$HOME/.mozilla/native-messaging-hosts" \
  "$HOME/Library/Application Support/Mozilla/NativeMessagingHosts" \
  "$HOME/.config/google-chrome/NativeMessagingHosts" \
  "$HOME/.config/chromium/NativeMessagingHosts" \
  "$HOME/.config/microsoft-edge/NativeMessagingHosts" \
  "$HOME/.config/BraveSoftware/Brave-Browser/NativeMessagingHosts" \
  "$HOME/Library/Application Support/Google/Chrome/NativeMessagingHosts" \
  "$HOME/Library/Application Support/Chromium/NativeMessagingHosts"
do
  parent="$(dirname "$dir")"
  if [ -d "$parent" ] || [ "$written" -eq 0 ]; then
    mkdir -p "$dir"
    printf '%s\n' "$JSON" > "$dir/$HOST_NAME.json"
    echo "wrote $dir/$HOST_NAME.json"
    written=$((written + 1))
  fi
done

echo
echo "Now restart the browser completely, then: getwort-server --doctor"

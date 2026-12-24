#!/usr/bin/env bash
# GetWort — Stage B verification script (read-only w.r.t. the application).
#
# Confirms, refutes or blocks the T-A / T-B / T-C / T-D claims recorded in
# docs/audit/VERIFY.md and docs/audit/AUDIT-2026-12-20.md.
#
# What this script DOES:
#   · builds only `getwort-engine`, server binary only
#   · runs it against an isolated temporary data + download directory
#   · sends four documented requests and records status + body verbatim
#
# What this script NEVER does:
#   · edit any application file, Cargo.toml, Cargo.lock or extension bundle
#   · run a formatter or a code generator
#   · touch the user's real GetWort profile or download folder
#   · delete anything outside its own mktemp directory
#   · commit, push or tag
#
# Result vocabulary — and nothing else:
#   PASS          the assertion as written was observed
#   FAIL          the assertion as written was not observed
#   BLOCKED       environment prevented execution; no claim is made either way
#   INCONCLUSIVE  it ran, but the evidence cannot decide
#
# ASSERTION POLARITY is what makes PASS readable. Every test carries a TYPE:
#   [finding]  the assertion describes the INSECURE state that the audit claims.
#              PASS ⇒ that insecure state reproduced. After a fix, it must FAIL.
#   [control]  the assertion describes a SAFE boundary.
#              PASS ⇒ the boundary held. After a fix it should keep PASSing.
# So "PASS" on a control and "PASS" on a finding mean opposite things about
# safety. The TYPE column exists for exactly that reason; never read PASS alone.
#
# WHAT A RESULT PROVES is deliberately narrower than what it seems to:
#   · `200` with a forged Host proves the header is NOT validated.
#     It does NOT prove DNS rebinding works in a browser.
#   · `200` on an unauthenticated route proves no auth is enforced there.
#     It does NOT prove remote code execution.
#   · T-D proves the request reached the OS-opener path (by recording the
#     opener's argv). It does NOT prove an arbitrary process can be started.
# The PROVES column states the claim each test is allowed to support.
#
# Usage:
#   bash docs/audit/verify.sh                 # T-A, T-B, T-C
#   bash docs/audit/verify.sh --enable-open-test   # adds T-D (spawns an opener)
#   bash docs/audit/verify.sh --keep-work     # leaves the temp dir for inspection
#
# Exit codes: 0 = all tests executed · 3 = BLOCKED · 4 = at least one INCONCLUSIVE

set -uo pipefail

# ----------------------------------------------------------------------------- args
ENABLE_OPEN_TEST=0
KEEP_WORK=0
for arg in "$@"; do
  case "$arg" in
    --enable-open-test) ENABLE_OPEN_TEST=1 ;;
    --keep-work)        KEEP_WORK=1 ;;
    -h|--help)          sed -n '2,40p' "$0"; exit 0 ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
RESULTS_DIR="$REPO_ROOT/docs/audit/results"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
REPORT="$RESULTS_DIR/verify-$STAMP-$$.log"

mkdir -p "$RESULTS_DIR" || { echo "cannot create $RESULTS_DIR" >&2; exit 3; }

# Everything below is appended to the report as well as printed.
exec > >(tee -a "$REPORT") 2>&1

echo "GetWort verification — $STAMP"
echo "repo:    $REPO_ROOT"
echo "report:  $REPORT"
echo "open-test: $([ "$ENABLE_OPEN_TEST" -eq 1 ] && echo enabled || echo disabled)"
echo

# ----------------------------------------------------------------------------- state
BLOCKED_REASONS=()
declare -a TEST_ID=() TEST_EXPECTED=() TEST_OBSERVED=() TEST_STATUS=() TEST_EVIDENCE=()
WORK=""
SERVER_PID=""
SERVER_EXIT="n/a"

note()  { printf '  %s\n' "$*"; }
block() { BLOCKED_REASONS+=("$*"); note "BLOCKED: $*"; }

record() { # id expected observed status evidence
  TEST_ID+=("$1"); TEST_EXPECTED+=("$2"); TEST_OBSERVED+=("$3")
  TEST_STATUS+=("$4"); TEST_EVIDENCE+=("$5")
  printf '  [%s] %-6s (%s)\n        assertion: %s\n        observed:  %s\n        proves:    %s\n        evidence:  %s\n' \
    "$4" "$1" "$(polarity_for "$1")" "$2" "$3" "$(proves_for "$1")" "$5"
}

# finding = the audit's insecure claim · control = a safe boundary
polarity_for() {
  case "$1" in
    T-A|T-A2|T-B1|T-B2|T-C|T-D) echo "finding" ;;
    T-C2)                        echo "control" ;;
    *)                           echo "finding" ;;
  esac
}

# The narrowest claim each test is allowed to support. Nothing wider.
proves_for() {
  case "$1" in
    T-A)  echo "no auth is enforced on /api/settings" ;;
    T-A2) echo "secrets are readable by an unauthenticated caller" ;;
    T-B1) echo "the Host header is not validated (a precondition of DNS rebinding)" ;;
    T-B2) echo "CORS accepts a foreign extension origin (a precondition of abuse)" ;;
    T-C)  echo "a caller-supplied dir is accepted (a precondition of arbitrary write)" ;;
    T-C2) echo "boundary check: whether a dir outside the root was materialised" ;;
    T-D)  echo "the path reached an opener invocation intact — NOT that the file was opened, executed or handled" ;;
    *)    echo "—" ;;
  esac
}

# ----------------------------------------------------------------------------- preflight
echo "== preflight ================================================================="

for tool in cargo rustc curl; do
  if command -v "$tool" >/dev/null 2>&1; then
    note "$tool: $(command -v "$tool")  ($("$tool" --version 2>&1 | head -1))"
  else
    block "$tool not found on PATH"
  fi
done

if [ ! -f "$REPO_ROOT/engine/Cargo.toml" ]; then
  block "engine/Cargo.toml missing — is this the right checkout?"
fi
if [ ! -f "$REPO_ROOT/Cargo.lock" ]; then
  block "Cargo.lock missing — cannot build reproducibly"
fi

# Dependencies must already be resolvable. A sandbox without crates.io access
# fails here, and that is a BLOCKED — never a security conclusion.
if command -v cargo >/dev/null 2>&1; then
  if cargo metadata --format-version 1 --offline --no-deps >/dev/null 2>&1; then
    note "cargo metadata (offline, no-deps): ok"
  else
    block "cargo metadata failed offline — no vendored/cached dependencies"
  fi
  if ! ( cd "$REPO_ROOT" && cargo fetch --locked --offline >/dev/null 2>&1 ); then
    note "cargo fetch --offline did not succeed — build may still work from a warm cache"
  fi
fi

# A free loopback port in the engine's own window (it binds 5178 first).
PORT=""
if command -v python3 >/dev/null 2>&1; then
  PORT="$(python3 - <<'PY'
import socket
for p in range(5199, 5219):
    s = socket.socket()
    try:
        s.bind(("127.0.0.1", p)); print(p); break
    except OSError:
        pass
    finally:
        s.close()
PY
)"
else
  for p in $(seq 5199 5218); do
    if ! (exec 3<>"/dev/tcp/127.0.0.1/$p") 2>/dev/null; then PORT="$p"; break; fi
    exec 3>&- 2>/dev/null || true
  done
fi
if [ -n "${PORT:-}" ]; then note "free port: $PORT"; else block "no free port in 5199..5218"; fi

if [ ${#BLOCKED_REASONS[@]} -gt 0 ]; then
  echo
  echo "== result: BLOCKED ==========================================================="
  echo "No test was executed. Nothing below is a security conclusion."
  for reason in "${BLOCKED_REASONS[@]}"; do echo "  · $reason"; done
  echo
  echo "report written to $REPORT"
  exit 3
fi
echo

# ----------------------------------------------------------------------------- isolated work area
WORK="$(mktemp -d "${TMPDIR:-/tmp}/getwort-verify.XXXXXXXX")" || { echo "mktemp failed"; exit 3; }
DATA_DIR="$WORK/data"
DL_DIR="$WORK/downloads"
ESCAPED_DIR="$WORK/escaped-outside-root"   # deliberately NOT under DL_DIR
MARKER="$WORK/marker.txt"
SERVER_LOG="$WORK/server.log"
SHIM_DIR="$WORK/bin"
mkdir -p "$DATA_DIR" "$DL_DIR" "$SHIM_DIR"

# T-D needs proof that the request reached the *opener*, not just a 200. The
# cheapest honest proof is to put a recorder earlier on PATH: if `open_external`
# runs, our `xdg-open` (or `gio`) receives the path as argv and writes it down.
# The recorder does nothing else — no process is started, no file is touched.
OPENER_SENTINEL="$WORK/opener.argv"
LAUNCH_PATH="$PATH"
if [ "$ENABLE_OPEN_TEST" -eq 1 ]; then
  for shim in xdg-open gio; do
    # One record per line, one line per argument. Joining argv with spaces would
    # make `"/tmp/a b"` (one argument) indistinguishable from `"/tmp/a" "b"`
    # (two arguments) — verified: both produced a byte-identical line.
    cat > "$SHIM_DIR/$shim" <<SHIM
#!/bin/sh
printf 'CALL\t%s\n' "\$0" >> "$OPENER_SENTINEL"
for a in "\$@"; do printf 'ARG\t%s\n' "\$a" >> "$OPENER_SENTINEL"; done
printf 'END\n' >> "$OPENER_SENTINEL"
exit 0
SHIM
    chmod +x "$SHIM_DIR/$shim"
  done
  LAUNCH_PATH="$SHIM_DIR:$PATH"
  note "opener recorders installed in $SHIM_DIR"
fi

cleanup() {
  local code=$?
  echo
  echo "== cleanup ==================================================================="
  if [ -n "$SERVER_PID" ] && kill -0 "$SERVER_PID" 2>/dev/null; then
    kill -TERM "$SERVER_PID" 2>/dev/null
    for _ in $(seq 1 20); do kill -0 "$SERVER_PID" 2>/dev/null || break; sleep 0.1; done
    if kill -0 "$SERVER_PID" 2>/dev/null; then
      note "server ignored SIGTERM — sending SIGKILL"
      kill -KILL "$SERVER_PID" 2>/dev/null
    fi
    wait "$SERVER_PID" 2>/dev/null
    SERVER_EXIT=$?
  fi
  note "server exit status: $SERVER_EXIT"
  note "isolated work dir: $WORK"
  if [ "$KEEP_WORK" -eq 1 ]; then
    note "--keep-work given: left in place"
  else
    # Only ever removes the directory this script created with mktemp.
    case "$WORK" in
      "${TMPDIR:-/tmp}"/getwort-verify.*) rm -rf -- "$WORK" && note "work dir removed" ;;
      *) note "refusing to remove unexpected path: $WORK" ;;
    esac
  fi
  exit "$code"
}
trap cleanup EXIT INT TERM

# ----------------------------------------------------------------------------- build
echo "== build (engine server only) ================================================"
BUILD_LOG="$WORK/build.log"
( cd "$REPO_ROOT" && cargo build --locked -p getwort-engine --bin getwort-server ) >"$BUILD_LOG" 2>&1
BUILD_STATUS=$?
if [ $BUILD_STATUS -ne 0 ]; then
  echo "build failed with status $BUILD_STATUS — tail of build log:"
  tail -n 25 "$BUILD_LOG"
  echo
  echo "== result: BLOCKED ==========================================================="
  echo "A build failure is an environment result, not a security finding."
  echo "report written to $REPORT"
  exit 3
fi
note "build ok ($(tail -n 1 "$BUILD_LOG"))"

BIN=""
for candidate in "$REPO_ROOT/target/debug/getwort-server" "$REPO_ROOT/engine/target/debug/getwort-server"; do
  [ -x "$candidate" ] && BIN="$candidate" && break
done
if [ -z "$BIN" ]; then
  echo "== result: BLOCKED ==========================================================="
  echo "build succeeded but the server binary was not found."
  exit 3
fi
note "binary: $BIN"

# ----------------------------------------------------------------------------- run
echo
echo "== start (isolated profile) =================================================="
GETWORT_DATA_DIR="$DATA_DIR" \
GETWORT_DOWNLOAD_DIR="$DL_DIR" \
GETWORT_PORT="$PORT" \
GETWORT_HOST="127.0.0.1" \
PATH="$LAUNCH_PATH" \
  "$BIN" >"$SERVER_LOG" 2>&1 &
SERVER_PID=$!
note "pid $SERVER_PID · port $PORT · data $DATA_DIR"

READY=0
for _ in $(seq 1 60); do
  if ! kill -0 "$SERVER_PID" 2>/dev/null; then break; fi
  code="$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 "http://127.0.0.1:$PORT/api/health" 2>/dev/null)"
  [ "$code" = "200" ] && READY=1 && break
  sleep 0.5
done
if [ $READY -ne 1 ]; then
  echo "server never became ready — log tail:"
  tail -n 25 "$SERVER_LOG"
  echo
  echo "== result: BLOCKED ==========================================================="
  echo "The server did not answer /api/health; no test was run."
  exit 3
fi
note "server ready"

BASE="http://127.0.0.1:$PORT"

# request <outfile> <curl args...> → prints status on stdout
request() {
  local body_file="$1"; shift
  curl -s --max-time 10 -o "$body_file" -w '%{http_code}' "$@" 2>>"$WORK/curl.err"
}

echo
echo "== T-A · unauthenticated API (F-01) =========================================="
TA_BODY="$WORK/ta.json"
TA_CODE="$(request "$TA_BODY" "$BASE/api/settings")"
TA_BODY_TXT="$(head -c 4000 "$TA_BODY" 2>/dev/null)"
if [ "$TA_CODE" = "200" ]; then
  record "T-A" "200 (no token configured ⇒ every route open)" "$TA_CODE" "PASS" "GET /api/settings"
elif [ "$TA_CODE" = "401" ]; then
  record "T-A" "200" "$TA_CODE" "FAIL" "GET /api/settings — auth is now enforced"
else
  record "T-A" "200" "$TA_CODE" "INCONCLUSIVE" "GET /api/settings returned neither 200 nor 401"
fi

SECRETS="$(printf '%s' "$TA_BODY_TXT" | grep -o -E '"(apiToken|pairingCode)"' | sort -u | tr '\n' ' ')"
if [ -n "$SECRETS" ]; then
  record "T-A2" 'settings body exposes apiToken/pairingCode (F-07)' "found: $SECRETS" "PASS" "GET /api/settings body"
else
  record "T-A2" 'settings body exposes apiToken/pairingCode (F-07)' "not found in first 4 KB" "INCONCLUSIVE" "body truncated — inspect $REPORT"
fi

echo
echo "== T-B · Host / Origin validation (F-02, F-03) =============================="
TB_BODY="$WORK/tb.json"
TB_CODE="$(request "$TB_BODY" -H 'Host: attacker.example' "$BASE/api/settings")"
if [ "$TB_CODE" = "200" ]; then
  record "T-B1" "200 with a forged Host (no validation)" "$TB_CODE" "PASS" "GET /api/settings · Host: attacker.example"
elif [ "$TB_CODE" = "403" ] || [ "$TB_CODE" = "421" ]; then
  record "T-B1" "200" "$TB_CODE" "FAIL" "Host header now rejected"
else
  record "T-B1" "200" "$TB_CODE" "INCONCLUSIVE" "unexpected status for a forged Host"
fi

TB2_BODY="$WORK/tb2.json"
TB2_HEAD="$WORK/tb2.head"
TB2_CODE="$(curl -s --max-time 10 -D "$TB2_HEAD" -o "$TB2_BODY" -w '%{http_code}' \
  -H 'Origin: chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' "$BASE/api/settings" 2>>"$WORK/curl.err")"
CORS_ECHO="$(grep -i '^access-control-allow-origin:' "$TB2_HEAD" 2>/dev/null | tr -d '\r' | head -1)"
if [ "$TB2_CODE" = "200" ] && [ -n "$CORS_ECHO" ]; then
  record "T-B2" "200 + CORS echoed for a foreign extension id (F-03)" "$TB2_CODE · ${CORS_ECHO}" "PASS" "GET /api/settings · foreign Origin"
elif [ "$TB2_CODE" = "403" ]; then
  record "T-B2" "200 + CORS echoed" "$TB2_CODE" "FAIL" "foreign extension origin now rejected"
else
  record "T-B2" "200 + CORS echoed" "$TB2_CODE · ${CORS_ECHO:-<none>}" "INCONCLUSIVE" "see $TB2_HEAD"
fi

echo
echo "== T-C · arbitrary write root (F-05) ========================================="
TC_BODY="$WORK/tc.json"
TC_PAYLOAD="$(printf '{"urls":["http://127.0.0.1:9/getwort-probe"],"start":false,"dir":"%s"}' "$ESCAPED_DIR")"
TC_CODE="$(request "$TC_BODY" -X POST -H 'content-type: application/json' -d "$TC_PAYLOAD" "$BASE/api/downloads")"
TC_ECHO="$(grep -c "$ESCAPED_DIR" "$TC_BODY" 2>/dev/null || true)"
if [ "$TC_CODE" = "400" ] || [ "$TC_CODE" = "403" ]; then
  record "T-C" "escaped dir accepted" "$TC_CODE" "FAIL" "POST /api/downloads — dir now rejected"
elif printf '%s' "$TC_ECHO" | grep -q '^[1-9]'; then
  record "T-C" "escaped dir accepted verbatim" "$TC_CODE · path echoed back" "PASS" "POST /api/downloads · dir outside root"
else
  record "T-C" "escaped dir accepted verbatim" "$TC_CODE · path not echoed" "INCONCLUSIVE" "inspect body in $REPORT"
fi
if [ -d "$ESCAPED_DIR" ]; then
  record "T-C2" "no directory created outside the download root" "directory exists" "FAIL" "$ESCAPED_DIR"
else
  record "T-C2" "no directory created outside the download root" "not created" "PASS" "$ESCAPED_DIR"
fi

echo
echo "== T-D · /api/open reaches the OS opener (F-04) =============================="
if [ "$ENABLE_OPEN_TEST" -ne 1 ]; then
  record "T-D" "opener spawned for a foreign path" "not requested" "BLOCKED" "--enable-open-test not given (by design)"
else
  printf 'getwort verification marker — safe to delete\n' > "$MARKER"
  TD_BODY="$WORK/td.json"
  TD_PAYLOAD="$(printf '{"target":"folder","path":"%s"}' "$MARKER")"
  TD_CODE="$(request "$TD_BODY" -X POST -H 'content-type: application/json' -d "$TD_PAYLOAD" "$BASE/api/open")"
  # Wait for a *condition*, not for a fixed delay: the opener record is complete
  # only once our shim has written END, or until the server dies, or a bound.
  TD_WAIT_START="$(date +%s%N 2>/dev/null || date +%s)"
  TD_WHY="timeout"
  for _ in $(seq 1 100); do
    if grep -qx 'END' "$OPENER_SENTINEL" 2>/dev/null; then TD_WHY="recorded"; break; fi
    if ! kill -0 "$SERVER_PID" 2>/dev/null; then TD_WHY="server-exited"; break; fi
    sleep 0.1
  done
  TD_ELAPSED_MS=$(( ( $(date +%s%N 2>/dev/null || date +%s) - TD_WAIT_START ) / 1000000 ))
  note "opener wait: $TD_WHY after ${TD_ELAPSED_MS} ms"
  if [ "$TD_CODE" = "400" ] || [ "$TD_CODE" = "403" ]; then
    record "T-D" "the request reached the OS opener with an arbitrary path" \
      "$TD_CODE · handler rejected it" "FAIL" "POST /api/open — arbitrary path now rejected"
  elif grep -qxF -- "$(printf 'ARG\t%s' "$MARKER")" "$OPENER_SENTINEL" 2>/dev/null; then
    # Exact, whole-argument match: the marker arrived as ONE argv element.
    record "T-D" "the request reached the OS opener with the path as a single argument" \
      "$TD_CODE · CALL + exact ARG recorded ($TD_WHY, ${TD_ELAPSED_MS} ms)" "PASS" \
      "$(grep -E '^(CALL|ARG)' "$OPENER_SENTINEL" | tr '\n' '|')"
  elif grep -qF -- "$MARKER" "$OPENER_SENTINEL" 2>/dev/null; then
    record "T-D" "the request reached the OS opener with the path as a single argument" \
      "$TD_CODE · marker present but not as one whole argument" "INCONCLUSIVE" \
      "$(grep -E '^(CALL|ARG)' "$OPENER_SENTINEL" | tr '\n' '|')"
  elif [ -s "$OPENER_SENTINEL" ]; then
    record "T-D" "the request reached the OS opener with the path as a single argument" \
      "$TD_CODE · opener ran, marker absent from argv" "INCONCLUSIVE" "$(head -3 "$OPENER_SENTINEL")"
  else
    record "T-D" "the request reached the OS opener with the path as a single argument" \
      "$TD_CODE · no opener invocation recorded ($TD_WHY)" "INCONCLUSIVE" \
      "no $OPENER_SENTINEL; inspect $TD_BODY and $SERVER_LOG"
  fi
  note "the recorder only writes argv — it starts nothing and opens nothing"
fi

# ----------------------------------------------------------------------------- report
echo
echo "== results ==================================================================="
printf '%-6s %-9s %-34s %-10s %s\n' "ID" "TYPE" "OBSERVED" "STATUS" "EVIDENCE"
for i in "${!TEST_ID[@]}"; do
  printf '%-6s %-9s %-34s %-10s %s\n' \
    "${TEST_ID[$i]}" "$(polarity_for "${TEST_ID[$i]}")" \
    "${TEST_OBSERVED[$i]}" "${TEST_STATUS[$i]}" "${TEST_EVIDENCE[$i]}"
done
echo
echo "== what each result is allowed to prove ======================================"
for i in "${!TEST_ID[@]}"; do
  printf '  %-6s (%s) %s\n' "${TEST_ID[$i]}" "$(polarity_for "${TEST_ID[$i]}")" "$(proves_for "${TEST_ID[$i]}")"
done
echo
echo "  PASS on [finding] = the insecure state reproduced, and a fix must turn it FAIL."
echo "  PASS on [control] = a safe boundary held, and a fix must keep it PASSing."
echo "  Neither column proves exploitability on its own."
echo
echo "== chain assessment (deliberately narrow) ===================================="
echo "  This script can establish the PRECONDITIONS of the audit's chain:"
echo "    no auth (T-A) + no Host validation (T-B1) + foreign-origin CORS (T-B2)"
echo "    + caller-chosen dir (T-C) + request reaching the OS opener (T-D)."
echo "  It does NOT establish, and must never be read as establishing:"
echo "    · that a browser actually performs DNS rebinding here;"
echo "    · that a page can drive the API same-origin end to end;"
echo "    · that arbitrary code executes (Windows-only: cmd metacharacters,";
echo "      see docs/audit/VERIFY.md §5);"
echo "    · that the opener actually opened the file. T-D records the argv handed"
echo "      to a recorder on PATH; it proves DELIVERY of the path, not that a real"
echo "      handler consumed it, and not that anything ran or was executed;"
echo "    · anything about the GUI/tray notification path (VERIFY.md §6)."
echo "  Turning preconditions into a demonstrated exploit needs a browser-driven"
echo "  test on a machine with a desktop session — a separate, later gate."
echo
echo "raw evidence: build.log, curl.err, ta/tb/tc/td bodies and server.log inside $WORK"

blocked=0; inconclusive=0
for status in "${TEST_STATUS[@]}"; do
  [ "$status" = "BLOCKED" ] && blocked=$((blocked+1))
  [ "$status" = "INCONCLUSIVE" ] && inconclusive=$((inconclusive+1))
done

echo
echo "PASS here means the finding reproduced — it does not mean the system is secure."
echo "report: $REPORT"

if [ $inconclusive -gt 0 ]; then exit 4; fi
exit 0

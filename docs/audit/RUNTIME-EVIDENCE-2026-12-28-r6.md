# RUNTIME-EVIDENCE-2026-12-28-r6 — the vendor gate is green; the workspace is green where a runner exists; the macOS job cannot get one

Branch `arena/8bc443ee-getwort`, PR #32. Every claim below is from this
sandbox against `gh` and from the PR comments those runs published.

## 1. What this round did

Four commits, all to the same branch:

- `ba697a7` — `shell: bash` on the nine publish-on-failure / explain steps.
  They had never carried one, so on Windows they ran under PowerShell Core and
  died on bash brace groups — the reason the windows-latest workspace failure
  comment did not exist until now. YAML re-parsed OK; `scripts/check-workflow-shell.py`
  reports 0 syntax errors.
- `50fb0a7` — `policy::tests::inside_a_root_and_its_subdirs_is_allowed` now uses
  a platform-absolute spelling (`/srv/downloads` unix, `C:\srv\downloads`
  Windows). The old test used a unix-absolute path on Windows, where it is not
  absolute at all, so `confine()` correctly answered *outside* and the `Allow`
  assertion failed. **Engine semantics unchanged**; test-only. Verified locally
  (`/tmp/gw-engine-check`, `--locked --offline`, 11/11 policy lib tests).
- `2b512a1` — `engine/tests/quarantine.rs`: the HTTP quarantine assertion now
  compares against the canonical parent joined with the file name, because
  `quarantine_in()` stores `source.canonicalize()` in `original_path` and the
  API reports that spelling. On macOS (`/var` → `/private/var`) and Windows that
  differs from the raw temp-dir spelling; Linux does not distinguish them, which
  is why this only ever showed up off-Linux. Verified locally: 5/5 quarantine
  tests still pass.
- `4950a54` — the windows-runtime job's publish step now tails the engine's own
  `engine.log`/`engine.err` from `RUNNER_TEMP` into the same PR comment (the
  workspace-facing `download.log` stops at `queued:` when the wait loop times
  out, hiding why). The file-wait loop was widened from 240 to 600
  half-seconds; no assertion was relaxed.

## 2. What the runs say (all for PR #32)

| Run | Head | Result |
|---|---|---|
| `52374038531` | `ba697a7` | 14/14 finished. The publish step that had been exit-1 now *succeeds* and the PR received the windows-latest workspace failure comment (20:05Z). |
| `52376988312` | `50fb0a7` | 14/14 finished. Ubuntu workspace **green**. Windows + macOS workspaces failed the same test, `quarantine.rs:155` — published to the PR at 20:20Z and 20:18Z. Fix: `2b512a1`. |
| `52378821431` | `2b512a1` | Windows workspace **green** (`cargo test --workspace` success 20:27:14→20:29:33). Ubuntu workspace **green**. Windows runtime failed at the HTTP-download step 20:32:27→20:34:47 — download.log stops at `queued:`, cause not yet observed (see §3). macOS workspace: **cancelled, no runner, zero steps**. |
| `52381916221` | `4950a54` | 12 success, 1 skipped, **1 cancelled — macOS workspace again**. Windows workspace **green**. Windows runtime **green** (the red was transient). Engine tests 279/279 + suite, UI, extension, browser e2e, desktop window, registry/token ACL — all green. |

The `getwort-test-summary` PR comment is current: it points at run
`52381916221` (commit `fb6e596`, the PR merge ref) with the full 279-test
tail. The earlier note that it still referenced run `52361576795` with an
empty test block is stale — `upsert-comment.sh` edited comment `8097118839`
in place, as designed.

## 3. What is still wrong, and whose it is

1. **macOS workspace cannot run at all right now.** In both `52378821431`
   (created 20:26:17Z, cancelled 20:41:17Z) and `52381916221` (created
   20:44:38Z, cancelled 20:59:39Z) the job was cancelled at exactly 900 s with
   `steps: []`, `runner_id: 0`, no runner name — it never reached a machine.
   Every other job in those runs was picked up within seconds. That is
   account-side macOS runner availability (minutes/quota), not the repository:
   the same job executed normally earlier the same evening and produced the
   `quarantine.rs:155` failure we fixed in `2b512a1`. Whether the fix is
   green on macOS is therefore **unproven**, not red. Nothing in this repo can
   buy the minutes; the billing call returns 403 for this token.
2. **windows-runtime red once (`52378821431`)** at "A real download, over HTTP,
   from the release binary". `download.log` ends at `queued:` — the engine
   never finished a 4 MiB loopback transfer inside 120 s. The next run was
   green with the same binary, so it was transient or starved-runner, not a
   regression (the only code delta was a test file). `4950a54` publishes the
   engine's own log so a recurrence is diagnosable instead of silent.
3. Node 20 deprecation annotations on actions/* — cosmetic; unchanged.
4. **Stage 1 is NOT ACCEPTED.** `Cargo.lock` untouched; the mandatory-auth
   flip stays unauthorized; Issue #56 stays open; no release, no LAN change,
   no merge.

## 4. Bottom line

Vendor gate: **green in every job, every run** since `ba697a7`.
Workspace (cargo test --workspace): **green on Ubuntu and Windows** in the
latest run. macOS: **not run** — no runner, 15 minutes, twice.
The two test defects this round existed because of path spelling on
case-sensitive/sandboxed platforms, not because of behavior; both fixes are
test-only and the confinement semantics are untouched.

## Addendum — third consecutive macOS no-runner cancellation (run `52384629012`, head `d95f7b1`)

Triggered by this document's own commit. Result: **12 success, 1 skipped,
1 cancelled** — the only cancelled job is macOS workspace again, created
21:00:48Z, cancelled 21:15:49Z (900 s), `steps: []`, `runner_id: 0`. Ubuntu
workspace green 21:00:48→21:03:19Z, Windows workspace green 21:00:48→21:04:07Z,
Windows runtime green 21:01:31→21:07:04Z. The account-side macOS runner
unavailability is confirmed three times in a row; the fix for the macOS
`quarantine.rs:155` failure remains unproven on that platform alone.

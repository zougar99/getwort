# Round 4 — Runtime Evidence Addendum (2026-12-28)

**Status: Stage 1 remains NOT ACCEPTED. This document records what was actually executed, and nothing more.**

Companion to `STAGE1-SEC-COMPLETION-2026-12-20.md` (rounds 1–3), `STAGE1-SEC-REGISTER.md`, `STAGE1-ACCEPTANCE-MATRIX.md`.
HEAD at the time of writing: `ac42f42` (round 4; base `a295efd`; round-4 commits `3605472` + `ac42f42`), branch `arena/8bc443ee-getwort` (PR #32 open, **not pushed**).

## 1. What was executed, on what

| Item | What | Result |
|---|---|---|
| Engine test suite, default config | pruned scratch `/tmp/gw-engine-check`, `cargo test --offline`, Rust 1.101.0 | **270 lib + full suites green** before `ac42f42`; **272 lib green after**; all integration binaries green (approvals 2/2, engine.rs 22/22, mandatory_auth 5/5, recovery 2/2, roots_gate 1/1, native_install_gate 1/1, host 2/0) |
| Engine test suite, flipped config | `/tmp/gw-flip`, `authRequired: true` in the scratch only | **272 lib green after `ac42f42`**; earlier run 270/0 |
| `getwort-server` binary | built in the scratch | Linux x86_64 binary ~119 MB, runs, serves `/api/*` and the UI |
| `getwort-host` binary | built in the scratch | runs the native-messaging stdio protocol; simulated-browser frames verified |
| **Real-engine E2E** (`tools/e2e/real-engine.mjs`) | 41 HTTP/stdio assertions against the **real** `getwort-server` (loopback `127.0.0.1:5197`), scratch `HOME=/tmp/gw-e2e-home`, `GETWORT_DATA_DIR=/tmp/gw-e2e-data`, fresh for every run | **41/41 PASS** (see §3) |

Not executed, and not claimed: the Tauri desktop shell (never built — vendor blocker), any browser, D-Bus/Secret Service, macOS, Windows, Firefox/Chromium extension runtime, the web UI against this engine build (round-3 web smoke 48/0 and ipc 15/0 remain the only app-level evidence).

## 2. Round 4 changes verified here

### 2.1 SEC-05/SEC-12 — kernel-rooted archive extraction (`3605472`)
`engine/src/fsx.rs`: `ExtractionRoot` opens the destination fd once; every member path is resolved fd-relative with `openat2` (`RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS | RESOLVE_NO_SYMLINKS`); directories via `mkdirat` + reopen (the kernel refuses `O_CREAT|O_DIRECTORY`); files `O_WRONLY|O_CREAT|O_EXCL`. Zip and tar writers route through it. Adversarial test: a symlink doorway inside the destination is never followed. Round-3 semantics preserved on non-Linux with the residual documented. **Windows junctions/reparse and macOS APFS: unverified, not claimed.** Non-extraction paths (`open_path` folder branch, native-install thread) unchanged.

### 2.2 A6 bypass — startup auto-registered a browser host without any approval (`ac42f42`)
Found by this round's E2E (scratch `HOME` contained manifests the user never approved, pointing at `…/getwort-server` — a path no browser can drive):

- `native::ensure()` ran at **every** engine start and **created** Chrome/Chromium/Edge/Brave/Firefox manifests where none existed, via `exe_path()` (the *server*, never `getwort-host`).
- This walked straight through the A6 boundary (`POST /api/native/install` writes nothing until a human approves in the dock).
- The Windows registry half had the same class of defect, plus the missing `HKCU\` hive prefix that `install()` had already fixed.

Fix (`ac42f42`): `ensure()` is now **repair-only** — it rewrites a manifest only if one already exists, always with `host_binary()` (the `getwort-host` resolution, never the server), and on Windows refreshes registry keys only alongside an existing installation. Creation stays exclusively with the A6 approval flow and `getwort-host --install-native-host`. Unit tests prove repair never creates and repairs exactly the stale target. **Untested here:** Windows (not buildable), real browsers.

### 2.3 Flip-off semantics — fail-safe, documented, verified
`PATCH {authRequired:false}` does **not** re-open the engine while a token is set: the Bearer gate applies whenever a non-empty token exists, regardless of the flag. Re-opening requires clearing the token (`apiToken:""`). This is fail-safe (a flipped-off install stays locked rather than silently open) and was verified live. Not a defect; recorded because it surprised during verification and because recovery is `/api/pair` or the explicit clear.

## 3. Real-engine E2E — verdicts (run twice; identical)

Phase A (committed default + mandatory candidate): health answers (fresh-default `tokenRequired:false` — the F-20 baseline); settings redact `apiToken`/`hfToken`; `authRequired:true` accepted and a token minted at the data dir (0600); unauthenticated `/api/approvals` and `/api/downloads` refused (401) in mandatory mode; authenticated call works.

Native-host channel (simulated browser over stdio): `ping` answers with `tokenRequired:true`; `request GET /api/approvals` proxied with the token read from the 0600 file (no caller token); a non-`/api` path is refused.

Phase B (real downloads + approvals): record created and **completed** (engine fetching itself over loopback); pipeline rule stored; command step queued an approval instead of executing; `deny` decides once (200) and replay is refused (409); **a denied command never ran**; a second run's **approve executed the bound argv** (marker file `/tmp/gw-e2e-data/marker-e2e.txt` appeared); native-install queued, listed, denied, and — after fix 2.2 — **no manifest was written**.

Phase B3 (A6 for real): approved native-install **wrote** the Chromium manifest (path == the `getwort-host` binary, never the server) carrying the exact approved id, the Mozilla manifest with `allowed_extensions`, and `POST /api/native/uninstall` **removed both**. This is the first time the A6 install-after-approve path was seen working end-to-end on a real binary.

Phase B2 (SEC-09 armed gate): `approvedDownloadRoots` armed → `/api/tools/hash`, `/api/browse`, `/api/space` outside the roots all **403**; inside the roots **200**; disarm restores the open gate.

Phase A2 (leave the machine as found): `authRequired:false` restored; unauthenticated call still refused while the token exists (fail-safe); `apiToken:""` clears → engine is back to the committed default posture (`tokenRequired:false`). **The throwaway scratch used for verification was discarded after the run; the committed default remains `authRequired:false` (`types.rs`) and the flip is NOT authorized.**

## 4. Still not done — unchanged blockers

- **P1 vendor import** — 4 crates (`cargo_toml 1.0.1`, `dunce 1.0.5`, `soup3/soup3-sys 0.9.0`) unreachable; full workspace (incl. `src-tauri`) never built; strict vendor verify still rc=1; `--allow-unavailable` is not used and not presented.
- **P3 native secret runtime** — Windows CredMan / macOS Keychain / Linux Secret Service never compiled or executed; 0600 fallback is not OS-backed.
- **P4 real application verification** — no Tauri shell, no browsers; the desktop dock approve/deny/expiry/replay UX unverified at runtime; web smoke/ipc green but stale (pre-round-4).
- **P5 / Issue #56** — R10 quarantine architecture not prepared; quarantine WIP stays parked (Option A); Issue #56 remains open.
- **Mandatory-auth flip (P7)** — NOT authorized; F-20 tripwire status unchanged (candidate PASS / shipped default FAIL, by design).
- **No remote push/merge/release** — this round's commits are local; PR #32 is not updated.
- **Local git bundle ≠ durable external backup.** No external backup target has been identified or authorized.

## 5. Deliverable status for round 4

Produced: this evidence addendum; updated `STAGE1-SEC-REGISTER.md` and `STAGE1-ACCEPTANCE-MATRIX.md` (round-4 addendum); `patches/STAGE1-ROUND4.patch` (delta `a295efd..HEAD`); regenerated `patches/STAGE1-CUMULATIVE.patch` (base `6e18e483…`..HEAD); `SHA256` manifest `STAGE1-SHA256-CUMULATIVE-2026-12-28-r4.txt`; `tools/e2e/real-engine.mjs` (41 checks); round-4 unit tests (`fsx.rs`, archive doorway, `ensure_*`); a refreshed local bundle under `build-out/` (not an external backup).

Not produced / not possible here: P3/P4 evidence, external backup, authorized flip, Stage 2.

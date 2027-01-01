# Feature & Behaviour Parity Matrix

**Read with:** `PRISM-COMPARISON.md` (architectures) and `ROOT-CAUSE-ANALYSIS.md` (why the gaps exist).
**Legend:** `IMP` implemented · `CON` connected to a caller · `TST` a test asserts it · `RT` runtime-verified ·
`BRK` broken · `BLK` blocked · `UNK` unknown.
Nothing in the Prism column is `RT`: Prism was read, not run (no `cargo` here). Nothing in the
GetWort `RT` column exists either — the desktop has never been run in this environment. That is not
a soft caveat; it is the largest single gap in this audit and it is repeated in every row.

---

## 1. Engine — getting bytes

| # | Capability | Prism (source) | GetWort (source) | GetWort status | Gap |
|---|---|---|---|---|---|
| E1 | Multi-connection segmented download | `crates/prism-engine/src/segmented/{supervisor,table,worker,writer}.rs` | `engine/src/job.rs` (`plan_segments`, workers claim/steal) | IMP · CON · TST (13 integration) | none functional |
| E2 | Dynamic segment stealing | `segmented/supervisor.rs` | `job.rs` `workers_claim_then_steal_the_largest_tail` | IMP · TST | none |
| E3 | Resume after restart | `resume.rs`, `parts.rs` | `job.rs` + the store's checkpoint, **measured across a real `SIGKILL`** (`engine/tests/recovery.rs`, run `52095571109`) | IMP · RT | none for a killed process; a crash *during* the store's own write is not covered |
| E4 | Range probe / unknown size | `http/fetcher.rs` | `probe.rs`, `plans_one_segment_for_unknown_size` | IMP · TST | none |
| E5 | Retry with backoff | `backoff.rs` | retry in `job.rs`/`manager.rs` (no dedicated backoff module) | IMP · partially TST | Prism's backoff is a tested unit; GetWort's is inline |
| E6 | Per-host connection limits | `hostlimits.rs` | `hosts.rs` (learned caps, parked hosts) | IMP · TST | GetWort *learns* a cap and stores it — a GetWort improvement |
| E7 | Speed limiter (global + per download) | `limiter.rs`, `speed.rs` | `net.rs` `SpeedLimiter`, `a_per_download_limit_throttles_only_that_download` | IMP · TST | none |
| E8 | Proxy | reqwest `system-proxy` | `settings.proxy` → rebuilt `Client` (`manager.rs`, `lib.rs`) | IMP · CON | GetWort is explicit-only (no system auto-detect) |
| E9 | HTTP auth to servers | `http/auth.rs` | headers pass-through (`types.rs` headers), HF token | IMP · partial | no digest/NTLM |
| E10 | Cookies / Referer carried from the browser | `capture.ts` + `cookies-correlator.test.ts` | `extension/background.js:385-467` remembers Cookie/Referer per URL | IMP · CON · TST (extension) | GetWort stores them for 60 s in memory only |
| E11 | **FTP** | `ftp.rs` (whole module) | — | **MISSING** | real capability gap |
| E12 | Checksum verification | `checksum.rs` (sha2/sha1/md5) | `job.rs` + `dna.rs` (expected hash) | IMP · TST | none |
| E13 | Duplicate detection | `db.rs` (unique rows) | `dna.rs` fingerprint + `manager.rs` refuse | IMP · TST | different mechanism, same outcome |
| E14 | Filename sanitising / Content-Disposition | `filename.rs`, `encoding.rs` | `util.rs`, `job.rs` | IMP · TST | Prism has RFC 5987 tests; GetWort's parsing is thinner |
| E15 | Disk space / allocation guard | `storage.rs`, `zone.rs` | `manager.rs` disk guard (`disk_ok`, `disk_warned_at`) | IMP · TST | none |
| E16 | Site/zone policy (per-site limits) | `site.rs`, `zone.rs` | `rules.rs`-equivalent inside `manager.rs` + UI Rules section | IMP · CON | Prism's is a module, GetWort's is fields |

## 2. Media, video, torrent, LAN

| # | Capability | Prism | GetWort | GetWort status | Gap |
|---|---|---|---|---|---|
| M1 | HLS | `media/hls.rs` | `job.rs` media playlist (`media_playlist_resolves_segments_keys_and_sequence`) | IMP · TST | none |
| M2 | DASH | `media/dash.rs` | `dash.rs` (`picks_the_biggest_rendition_and_numbers_segments`) | IMP · TST | none |
| M3 | Remux to one container | `media/remux.rs` (`prism-video` 16,292 lines) | `mux.rs` (arguments never re-encode) | IMP · TST · **not wired to UI** | GetWort's mux has **zero call sites in `web/src`** — `IMP` but not `CON` |
| M4 | DRM refusal | `media/limits.rs` | `dash.rs` `drm_manifests_are_refused` | IMP · TST | none |
| M5 | Video button on pages | `content/video-button.ts` (178-line `video.ts` background) | `extension/media.js` (505 lines) + `showVideoButton` setting | IMP · CON · TST | none |
| M6 | Torrent | `crates/prism-torrent` (Rust, 1,997) | `torrent.rs` + Node sidecar `sidecar/torrent.mjs` | IMP · **CON?** | GetWort needs Node at runtime for magnets — Prism does not |
| M7 | LAN transfer | `crates/prism-send` (5,314) | `localsend.rs` (plain HTTP, PIN in query) | IMP · **BLK** (no TLS, zero UI call sites, decision O-2) | Prism ships it; GetWort must not until TLS |
| M8 | Archive extraction | `archive.rs`, `zipdir.rs` | `pilot.rs` `a_real_zip_extracts_next_to_itself` | IMP · TST | none |
| M9 | Antivirus scan of finished files | `antivirus.rs` | `engine/src/antivirus.rs` | IMP · CON · TST | landed in commit `50f67f1`, run `51988074324`; custom command or OS scanner, verdict on the row, never deletes |
| M10 | Site extraction (YouTube et al.) | yt-dlp integration + a native YouTube resolver (`crates/prism-core/src/manager/capture.rs:1040-1062,1957`) | — | **MISSING** | GetWort has no extractor at all; `pilot.rs` pipelines are a different thing |

## 3. app ↔ extension plumbing

| # | Capability | Prism | GetWort | GetWort status | Gap |
|---|---|---|---|---|---|
| P1 | Native messaging bridge | `crates/prism-native-host` (separate crate, 5,059) | `engine/src/native.rs` inside the server binary | IMP · CON · TST (13 native tests) | same idea, different home |
| P2 | Host registered **by the installer** | `packaging/windows/native-host.wxs`, `installer-hooks.nsh`, `linux/postinst.sh`, `macos/…` | CLI `getwort-server --install-native-host <id>` + in-app repair route | IMP · CON | **the step a user can miss** |
| P3 | Port discovery | `ipc.json` + health challenge | `ipc.json` + 20-port scan (`PORT_FIRST 5178`) | IMP · CON · TST | scan is a fallback Prism does not need |
| P4 | Bearer token | 256-bit, owner-only file, constant-time, HMAC challenge | optional, `/api/state` leaks it, query accepted, `==` compare | IMP · CON · TST (P1 gate only) | **Stage 2A S1–S6** |
| P5 | **Local REST API (49 routes)** | — (message API only) | `engine/src/api.rs` 49 routes | IMP · CON | GetWort-only; it is also the attack surface |
| P6 | MCP server for agents | `prism-native-host/src/mcp.rs` | `engine/src/mcp.rs` (stdio JSON-RPC) | IMP · TST (`the_tool_list_is_the_documented_set`) | none |
| P7 | Pairing | token in file, no user-visible code | 8-char code → token (`api.rs:202-234`) | IMP · CON · TST | GetWort's code never expires (S4) |
| P8 | Browser download fallback | `capture.ts` "backstop" via `downloads.onCreated` | clickguard → `takeover-click` → engine, plus `downloads.onDeterminingFilename`/`onCreated` behind it | IMP · CON · **RT** (run `52100020631`: a click on a page is taken over, and a link the app cannot check is downloaded by the browser) | no Referer is forwarded: Chrome gives `onDeterminingFilename` an empty `referrer` |

## 4. Desktop app

| # | Capability | Prism | GetWort | GetWort status | Gap |
|---|---|---|---|---|---|
| D1 | Tray + close-to-tray | `app/src-tauri/src/tray.rs`, `main.rs:248-254,402` | `src-tauri/src/main.rs` tray | IMP · CON | none |
| D2 | Single instance | `tauri-plugin-single-instance` | `engine/src/single.rs` file lock (`instance_lock_tests`) | IMP · TST | none |
| D3 | Window state restore | `tauri-plugin-window-state` | `engine/src/window_state.rs` (pure rule + 10 tests) and `src-tauri/src/main.rs` (`restore_window`/`remember_window`), `window.json` in the data folder | IMP · TST · RT | none: a window that fits is put back whole, one that does not keeps a grabbable strip |
| D4 | Global shortcut | `tauri-plugin-global-shortcut` | — | **MISSING** | small, real |
| D5 | In-app update | `tauri-plugin-updater`, signed `latest.json`, checkpointed | `/api/update` check only (`api.rs:1053-1070`) | IMP (check) · **no install** | user downloads manually |
| D6 | Notifications | `tauri-plugin-notification` | Web Notifications API (`web/src/notify.ts`) | IMP · CON | works only while the webview lives |
| D7 | Autostart | `tauri-plugin-autostart` | `.desktop` / Run key written by `manager.rs` | IMP · TST (`enabling_writes_the_run_key`) | none |
| D8 | Drag & drop onto the window | `dragged.rs` | web `onDrop` in `App.tsx` | IMP · CON | Prism also fixes network-share drag (`vendor/drag`) |
| D9 | Clipboard watch | `clipboard.rs` | `manager.rs` clipboard watch + `web/src/clipboard.ts` | IMP · CON | none |
| D10 | Categories | `categories.rs` + `categories` table | `category_dirs` map in `Settings` | IMP · CON · TST | Prism's is a first-class entity |
| D11 | Queue scheduling / time windows | `scheduler.rs` + `queues` table | `scheduler` settings fields + `manager.rs` | IMP · CON | Prism's has its own module and table |
| D12 | Stats | `stats.rs` | `history.rs`, `dash.rs` calendar | IMP · CON · TST | none |
| D13 | Announcements | `announcements.rs` | — | **MISSING** | minor |
| D14 | Design system | `design/` + `docs/design-system.md` | `web/src/styles.css` + accent tokens; one dialog contract in `web/src/dialog.ts` (`useDialogFocus`) shared by every modal — `Modal` and the command palette: Trap keeps Tab inside, hands the focus back on close, and only the top dialog answers Escape (`web/test/smoke.mjs`, 6 assertions on the settings dialog and 3 on the palette); a skip link is the first thing Tab reaches and moves the focus to the download list (2 more) | IMP | Prism's is documented and shared |
| D15 | In-app keyboard shortcuts | menu accelerators in `app/src-tauri` | `web/src/shortcuts.ts`: one table of bindings that the Settings page renders and that the window handler is typed against (`Record<ActionId, () => void>`, so a documented key without a handler fails `tsc`). Ctrl/⌘ N, K, F, A, `/`, Esc at window level; `x`, `o`, Ctrl/⌘ ⏎ on the row and the dialog. Keys a text field needs (Ctrl+A, `/`) stay with the field, and an open dialog keeps the keyboard except Escape (`web/test/smoke.mjs`, 17 assertions) | IMP · TST | still no OS-level global hotkey: that is D4 |

D15 is not one of the 56 compared capabilities: Prism's equivalent is a Tauri menu accelerator, and
that was not audited. The row exists so the shortcut work has a place in the record, and so it is not
mistaken for the OS-level hotkey in D4, which is still missing.

## 5. Extension surface

| # | Capability | Prism | GetWort | GetWort status | Gap |
|---|---|---|---|---|---|
| X1 | MV3 service worker (Chromium/Edge) | `build.mjs` chromium manifest | `build.sh` chrome manifest | IMP · CON · TST (guard) | none |
| X2 | Firefox event page + `webRequestBlocking` | `build.mjs` firefox manifest, `strict_min_version 140` | `build.sh` firefox manifest, `128.0` | IMP · CON · TST (guard) | none |
| X3 | Stable extension identity | `keys/public-key.txt` → `mmcdeiglkbfbicdjboocmhehodogilfl` | `key` inline → `elejdlbdkkmokmoppaegakokkejkkgbb` | IMP · **verified** (derived id == `native.rs` `CHROME_ID`) | none |
| X4 | Side panel | — | — | — | neither ships it |
| X5 | Options UI | `options.ts` (native HTML/CSS/TS) | `options.js` (382 lines) | IMP · CON | GetWort's is 1 file |
| X6 | Per-site rules in the extension | `rules.ts` + `rules.test.ts` | rules live in the app, not the extension | IMP (app-side) | different placement |
| X7 | Permission set | 9 (`downloads, nativeMessaging, cookies, storage, contextMenus, scripting, webRequest, webNavigation, alarms`) | 12 (+ `activeTab, notifications, tabs`) | IMP — all three are used (`background.js:88,617,983,1100,1751`) | 3 more than Prism needs for the same outcomes |
| X8 | Bundled + typed | esbuild + TS, 116 files | 9 plain JS files | IMP | no type checking, no module boundaries |
| X9 | e2e harness | Playwright `mock-app` + `real-app` | `extension/test/browser/{chrome-e2e,download-workflow,interception}.mjs` on Windows + Chromium | IMP · RT | it is one browser: Firefox has no runtime harness yet |
| X10 | i18n | `_locales` + `i18n.rs` (Rust side) | `i18n.ts` + `extension/i18n.js` | IMP · CON · TST (13) | none |

## 6. Scorecard

| Area | Prism | GetWort | Reading |
|---|---|---|---|
| Engine breadth | 8 modules incl. FTP | 6 modules, no FTP | GetWort is behind on breadth, comparable on core transfer |
| Engine depth | `segmented/` split into 4 files + tests | `job.rs` monolith with tests | same behaviour, worse locality |
| Persistence | SQLite, 7 tables | one JSON blob | **GetWort's biggest structural debt** |
| Trust boundary | challenge + owner-only token + CSP + capabilities | optional token, no CSP, no capabilities | **GetWort's biggest security debt** |
| Extension engineering | TS + bundler + 37 tests + e2e | JS + 4 harnesses | code is fine; process is thin |
| Desktop integration | 9 Tauri plugins | 1 feature flag | GetWort does less, and needs less |
| Distribution | installer-registers-host, updater, 7 targets | 7 targets, host installed by CLI, no updater | gap is in *installation*, not in *building* |
| GetWort-only strengths | — | local REST API, MCP, webhook, HF panel, learned per-host caps, `probe.rs` pre-flight | worth keeping; none of them exist in Prism |

**Count, as of the audit:** 56 capabilities compared. GetWort was missing 7 outright (E11 FTP, M9
antivirus, M10 site extraction, D3 window state, D4 global shortcut, D13 announcements, X9 e2e) and
had 4 that were implemented but not connected or blocked (M3 mux, M7 LAN, D5 update install, P2 host
install-by-installer). The rest are present on both sides with different internals. **Two of the
seven have since landed** — see the update at the end of this file; the code and its evidence are the
record, not this paragraph.

---

## Update — 2026-12-27, after the audit

Written down rather than silently edited, because a matrix that quietly changes is a matrix nobody
can cite.

| # | was | now, and where it is proven |
| --- | --- | --- |
| E11 FTP | MISSING | **still missing.** The blocker is unchanged: `ftp://user:pass@…` would put credentials into `state.json`, `/api/state`, the export and the logs |
| M9 antivirus | MISSING | **IMP · CON · TST** — `50f67f1`, run `51988074324` |
| M10 site extraction | MISSING | **still missing** (no extractor; `pilot.rs` pipelines are a different thing) |
| D3 window state | MISSING | **IMP · TST · RT** — `window.json` written on move/resize and read back on start (commit `f5e2488`, run `52092434927`; the desktop job asserts `1024x768+0+0` in the file after the window is driven). The rule is in the engine, not in a plugin: a saved position on a monitor that is gone comes back fully on screen |
| D4 global shortcut | MISSING | **still missing** |
| D13 announcements | MISSING | **still missing** |
| X9 e2e harness | MISSING | **present, on two levels**: a real browser loads the built extension, starts the MV3 worker and talks to a real `getwort-host` (`Browser · a real browser loads the package and talks to the host`, run `52039730794`, 7 assertions); and the desktop's own bundle is mounted twice in jsdom — over IPC and against a shell that fails (`web/test/ipc.mjs`, 10 assertions) |
| P1 native host | inside the server binary | `host/` is its own crate and `getwort-host` binary |
| P2 host install | CLI only | CLI **and** an in-app repair route (`/api/native/{install,repair,uninstall}`, the "Browser integration" settings panel); the installer hook is still missing — that is the step a user can still miss |
| P4 token | injected into the page for every request | **done in the code**: requests go through `api_request` (the shell adds the token in process) and events arrive on the shell's Tauri channel (`relay_events`), so `shell_init_script` no longer emits `apiToken` at all — asserted by `the_token_never_reaches_the_document`. Verified by tests and compile (run `52041896285` for the transport, and the commit after it for the events), **not** in a real window: no display here, and the GUI job is what closes that |
| M3 mux | IMP · not wired | **unchanged**: still zero call sites in `web/src` |
| M7 LAN | IMP · BLK | **unchanged** (no TLS) |

**The browser workflow is runtime-verified too** (run `52054227724`, `Browser · a real browser loads the package and talks to the host`, 22 assertions): from an extension page, through `connectNative`, an add with a SHA-256 lands a 3 MiB file on disk, the engine reports `verified: true`, the test hashes the same file with `node:crypto`, a wrong checksum fails with "Checksum mismatch — expected … got …", a second identical link is refused once `duplicateCheck` is on, and pause → resume → cancel work on a transfer that is genuinely moving. That run also found a real bug: the host quoted a body the caller had already serialised, so every such add was a `400` with `"[object Object]"` for an explanation.

The fixture is instrumented, because a server that honours `Range` proves only that it *could* serve pieces. What the server recorded, and what is asserted:

| claim | what the record shows |
| --- | --- |
| the engine used more than one connection | a throttled 1 MiB file (8 KiB every 30 ms): several distinct `Range` starts and **max overlap 3** — a fast file finishes in milliseconds, where "two at once" measures the scheduler rather than the engine |
| it did not fetch the file twice | the ranges together served 1 048 577 bytes for a 1 048 576-byte file |
| a resume continues | after pause + resume the server received requests starting at 1 089 536 and 40 960, and served **2 015 232 bytes for 2 015 232 remaining** — the remainder, not the file |
| a cancel cleans up | the cancelled download's own `.part` is gone (a *failed* one keeps its file on purpose: that is what retry resumes from) |
| a server without `Range` | a route that always answers 200 with the whole body completes with the right SHA-256 |

Two of those numbers were wrong before they were right, and both mistakes are the kind that makes a suite lie: the first version measured four ranges in three milliseconds and called the overlap 1, and the second summed three different downloads of the same path into one "resume" figure that looked like a 3× re-download.

A *page* download intercepted and taken over, and the hand-back when the app refuses it, are no longer on that list either: `interception.mjs` clicks a link on a real page in a real Chromium and measures both (run `52100020631`, below). Recovery across an engine *restart* is measured against a killed process in the section at the end of this file. What #64 still tracks: Firefox, media/HLS on a real page, the extension's own host install/repair UI, the hand-back when the app *dies* rather than refuses, and the error cases — expired links, redirects, a dead network, a full disk.

**The desktop itself is now runtime-verified** (run `52047291575`, `Desktop · the real window, driven`): the Tauri shell starts on a Windows runner, its WebView2 is driven over CDP, the bundle renders, `__GETWORT_IPC__` is true, the document holds no token, a download added through the shell's transport answers 200, the interface updates from an event, and the file lands on disk. What remains runtime-unverified about the desktop is the tray menu, notification banners and high-DPI layout.

So the shortfall is now **4 outright missing** (E11, M10, D4, D13), 4 partially done (M3, M7, D5,
P2) and one capability that is done for requests and half done for the event stream (P4).

## Recovery after a kill — what was measured, 2026-12-27

`engine/tests/recovery.rs` starts a **real engine process**, lets it get megabytes into a file, sends it
`SIGKILL` (no handler, no flush), then starts a second process on the same data folder. The fixture is a
hand-written HTTP server that records every `Range` and `If-Range` it is sent. Run `52095571109`:

```
getwort-measure: killed at 12943148 bytes, resumed at 10436396 of 16777216,
                 23118037 bytes served in total across 3 requests, checksum verified
getwort-measure: the file changed 4194304 -> 3145728 bytes across the kill;
                 the stale If-Range "getwort-v1" fetched 3145728 bytes of the new copy
                 and the file on disk is the new copy whole
```

Read those numbers carefully, because they are the whole claim:

* **12 943 148 bytes were in flight when the process died, and the restart asked for bytes from
  10 436 396** — the progress that had been written down, not zero and not what the UI had drawn.
  About 2.5 MB was in flight but unsaved; a save happens every 1.5 s, so that is expected, and it is
  re-fetched rather than trusted.
* the resume carried **`If-Range: "getwort-v1"`**, and the final file equals the fixture byte for byte
  with `verified: true` on the checksum, so the resumed bytes belong to the same file as the old ones.
* 23 118 037 bytes served for a 16 777 216-byte file is one copy plus the wasted part of the killed
  connection (the fixture keeps writing into a dead socket until the write fails). A restart from zero
  would have been about 29.7 MB, and the test asserts against that.
* the second test replaces the file **while the app is closed** (new ETag, 4 MiB → 3 MiB, different
  bytes). The stale `If-Range` gets a `200` with the whole new body; the engine now takes that body from
  zero and truncates the preallocated part file to the new length. Before this commit it failed with
  *"The server ignored the resume request — retry restarting this download"*, which is a message that
  asks a user to diagnose HTTP.

What this does **not** cover yet, in the order it matters: a kill *during* the store's own write (the
store writes atomically, but nothing kills it mid-rename on purpose), a full disk, a permission error,
an expired URL or a redirect chain across the restart, a network that disappears mid-transfer, a
corrupted `getwort.db`, and the multi-segment version of the changed-file case (it fails with a clear
message instead of adopting the new copy, because the other workers are writing into the same file).
Those are #43 items, not silent assumptions.

## A click on a page, measured in a real browser — 2026-12-27

`extension/test/browser/interception.mjs`, run `52100020631` (`Browser · a real browser loads the
package and talks to the host`, Windows, Chromium, the built package, the real `getwort-host`). The
fixture is a page with two links on it, so the trigger is a click and not an API call:

```
PASS  a click on a page link reaches the engine — http://127.0.0.1:51074/file.bin
PASS  the engine downloads it — completed
PASS  the file is on disk at the size the fixture served — 393216 bytes
PASS  and it is the fixture byte for byte — 393216 bytes compared
PASS  the browser never started its own copy of the file it handed over — no download event for it
PASS  the extension recorded the hand-over — cancelled — handed to the app
PASS  the engine fetched it, not the browser — 3 request(s) with the engine's user agent, 0 with the browser's
PASS  the session cookie came with the hand-over — getwort-session=behind-a-login ×3
PASS  a link the app refuses to take is downloaded by the browser — 22 bytes, expected 22
PASS  and the engine did not take a row for it — 6 → 6 downloads
PASS  the extension said why it left the download alone — declined — the app cannot fetch it (HTTP 500)
```

Four things had to be right before those numbers meant anything, and each of them was wrong first:

* **the capture path is the click guard, not the download hook.** `clickguard.ts` asks *before* a
  download exists, so `downloads.onDeterminingFilename` is the fallback and never fires for a plain
  link click. The fixture's log is what said so: no browser request for the file at all, and the
  other link fetched as a navigation.
* **an extension page is not an extension context.** Playwright evaluates in the page's main world,
  where `chrome.storage` and `chrome.downloads` are not available: two assertions passed by measuring
  `null`. The reads go to the MV3 service worker now.
* **a 404 is never a download.** Chromium shows the body of a 404 instead of saving it, so the
  hand-back fixture was asking for a file the browser would never write. The link the app cannot take
  is now a HEAD the server refuses (500) with an ordinary `attachment` GET behind it.
* **`chrome.downloads` answered `[]` even for the download the browser definitely made**, so the
  hand-back is measured on Playwright's own `download` event and on the bytes it saved — 22 for 22.

Three product bugs came out of the same run: a click capture recorded no decision (the popup showed
nothing after the most common capture of all), Chromium never recorded a capture mode (the selftest
told Chrome users capture could not work *while it worked*), and the selftest did not know the
Chromium hook. All three are fixed and asserted.

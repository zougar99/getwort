# GetWort and Prism, side by side

> Backend-to-backend (process shape, auth, storage, torrents, video, LAN):
> [`comparison-backend.md`](comparison-backend.md).


Both are Rust + Tauri 2 + React 19 + Vite, both are download managers with a
browser extension, both are MIT. This page compares them by **what is in the
source**, not by what either README says, and it says how each line was checked.

Measured on 2026-12-25 against
`FortoGraphy/prism-download-manager` (extension v1.4.0) and this repository
(getwort, extension 2.2.0).

## How each line was checked

| Mark | Means |
|---|---|
| **source** | the module list or file was read through the GitHub API at the paths quoted |
| **run** | a test or a build in this repository produced the result, and the run is named |
| **claim** | taken from a README or a comparison table, **not** verified here |

Nothing in this page was measured by running both programs side by side. No
speed, memory or stability number appears, because nobody has produced one.

## The table

| Capability | GetWort | Prism | Verdict |
|---|---|---|---|
| Language / shell | Rust, Tauri 2, React 19, Vite — `Cargo.toml`, `package.json` **source** | same stack — `app/package.json`, `src-tauri` **source** | equal |
| Segmented HTTP downloads | 1–32 connections, work stealing — `engine/src/manager.rs` **source** | `segmented.rs`, `parts.rs`, `transfer.rs` **source** | equal |
| Resume validation | ETag / Last-Modified refused on change — `resume` path in `engine/src/job.rs` **source** | `resume.rs` **source** | equal |
| HLS / DASH | `engine/src/dash.rs`, `job::run_hls` **source** | `media`, `job.rs` **source** | equal |
| Per-host limits that persist | AIMD, `engine/src/hosts.rs` + `hosts.json` **source** | `hostlimits.rs` **source** | comparable |
| FTP | not implemented | `ftp.rs` **source** | **Prism** |
| Checksums | SHA-256/1, MD5 — `job::hash_file` **source** | `checksum.rs` **source** | equal |
| File identity ("DNA") | `engine/src/dna.rs`, verify later **source** | no equivalent module **source** | **GetWort** |
| Pipelines over finished files | AutoPilot, `engine/src/pilot.rs` **source** | not found **source** | **GetWort** |
| Aggregate queue view | Mission Control, `web/src/components/MissionControl.tsx` **source** | `BottomPane`, `StatusBar` **source** | comparable |
| Agent access | MCP server, `engine/src/mcp.rs` **source** | not found **source** | **GetWort** |
| **Video: split streams** | `engine/src/mux.rs` — `ffmpeg -c copy`, system ffmpeg, `GETWORT_FFMPEG` (264 lines) **source**, **run** (3 unit tests, CI `Engine · tests`) | `crates/prism-video/src/ffmpeg.rs` + `plan.rs` (16 modules) **source** | **Prism** (bundles the binary, more site logic) |
| Video: site extractors | yt-dlp does the lookup; no per-site code **source** | `crates/prism-video/src/site.rs`, `choices.rs`, `sponsorblock.rs` **source** | **Prism** |
| **BitTorrent** | `sidecar/torrent.mjs` + `engine/src/torrent.rs` — torrent-stream in a Node sidecar, one JSON line per event **source**, **run** (sidecar starts; 5 unit tests) | `crates/prism-torrent/src/lib.rs` — 1215 lines, librqbit **source** | **Prism** (in-process, no Node needed) |
| **LAN receiving** | `engine/src/localsend.rs` — LocalSend protocol v2, receiver only, http mode, PIN always, off by default (597 lines) **source**, **run** (6 unit tests) | `crates/prism-send/src/{client,server,discovery,identity,proto}.rs` (15 modules) **source** | **Prism** (both directions, encrypted by default) |
| Languages: app | 3 — English, Arabic (RTL), French — `web/src/i18n.ts` **source** | 20 locale files — `app/src/locales/*.json` **source** | **Prism** |
| Languages: extension | 3 — `extension/i18n.js`, 66 strings each **source**, **run** (`extension/test/i18n.test.mjs`, 13 cases) | `_locales` not at `extension/src/_locales` **source**; unknown where | inconclusive |
| Extension build | plain JS, no build step, 8 files **source** | TypeScript, esbuild, vitest, playwright — `extension/package.json` **source** | **Prism** (tooling) |
| Extension capture path | blocking `webRequest` on Firefox (cancel before the first byte), `downloads.onDeterminingFilename` on Chromium — `extension/background.js` **source**, **run** (44 cases) | `background.ts` + `content.ts` **source** | comparable |
| Native messaging | `engine/src/native.rs`, `--install-native-host`, `--doctor` **source**, **run** (CI compile both OS) | `crates/prism-native-host` **source** | equal |
| Store distribution | self-distributed, pairing code **claim** | "Chrome Web Store + AMO" **claim** | unverified on both sides |
| Design system | components in `web/src/components`, no moodboard **source** | `design/`, `app/src/design/`, `app/src/styles/` **source** | **Prism** |
| Security documentation | `docs/audit/`, 34 rounds, `PASS/FAIL/BLOCKED/INCONCLUSIVE` **source** | `SECURITY.md`, `THIRD_PARTY.md` **source** | different, not ranked |

## Where GetWort is ahead

Three of these are modules Prism has no counterpart for, checked by listing
`crates/prism-*`:

1. **File DNA** (`engine/src/dna.rs`) — a content identity you can re-verify
   later, kept across sessions.
2. **AutoPilot pipelines** (`engine/src/pilot.rs`) — a rule over finished files,
   including relocating them.
3. **MCP** (`engine/src/mcp.rs`) — an agent can drive the queue over a documented
   protocol instead of scrape a UI.

The fourth is a habit rather than a feature: every claim in this repository is
meant to carry a `PROVES` line or a run log, and the vocabulary is fixed at
`PASS / FAIL / BLOCKED / INCONCLUSIVE`. Prism has a `SECURITY.md`; GetWort has an
audit that sometimes concludes the thing does not work.

## Where Prism is ahead

1. **BitTorrent.** 1215 lines of librqbit integration. Ours would be a new
   dependency, a new protocol surface and a new failure mode; nothing about it
   is small.
2. **Video.** Prism's `prism-video` is 16 modules: site rules, format planning,
   SponsorBlock, ffmpeg with a bundled binary. Ours asks `yt-dlp` for a direct
   URL and remuxes when an ffmpeg happens to exist. For a hard site, theirs
   will work and ours will not.
3. **Sending as well as receiving.** `prism-send` has both directions and
   identity; `localsend.rs` is a receiver that only speaks the unencrypted mode.
4. **20 locales against 3.** Translating a UI is human work, not a build step.
5. **Extension tooling.** `vitest` + `playwright` + type checking. Ours runs the
   real files through a hand-built harness, which is honest but narrower.

## What is a decision, not a gap

| Row | Why it is not engineering |
|---|---|
| Bundling ffmpeg | adds ~70 MB per platform and a licence obligation; GetWort asks `yt-dlp` and ffmpeg to be present |
| HTTPS on the LAN receiver | needs a certificate generator (`rcgen`); the trade is written in `docs/lan-receive.md` |
| Store listing | signing keys and publisher accounts belong to the person who owns the repository |
| 17 more languages | a translator per language |

## What neither side has shown

No benchmark of the two engines on the same URL, no memory figures under load,
no crash-rate comparison, and no third-party audit of either. Any table that
ranks them on speed or stability today is inventing the numbers.

For the file-by-file version of the gap, see `docs/PRISM-GAP.md`.

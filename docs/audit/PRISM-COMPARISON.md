# Prism ↔ GetWort — Comparative Engineering Audit (Stage 0)

**Date:** 2026-12-26 · **Mode:** read-only for both trees (no source file of either project was modified for this stage)
**GetWort:** `arena/8bc443ee-getwort` @ `2171849`, working tree clean
**Prism:** `FortoGraphy/prism-download-manager`, tarball of `main` fetched 2026-12-26 (`codeload`, 110,571,443 B),
workspace version **1.4.4** (`Cargo.toml`), MIT (`LICENSE`)
**ECC:** pinned `88e768f5966094ce7ee163d205ce61c0a566ae31` — skill names verified earlier by API listing,
no hook and no script was installed or executed.

**Status vocabulary used in every document of this stage:**
`IMPLEMENTED` (code exists) · `CONNECTED` (something calls it) · `TESTED` (a test asserts it) ·
`RUNTIME-VERIFIED` (a real user-visible run proved it) · `BROKEN` · `BLOCKED` · `UNKNOWN`.
A green test is not a green download; a parse is not a compile; a CI conclusion is not a read log.

This file is the index. The other nine are the evidence:

| Document | Question it answers |
|---|---|
| `FEATURE-PARITY.md` | what Prism does, what GetWort does, and which of those is actually wired |
| `ROOT-CAUSE-ANALYSIS.md` | **why** GetWort behaves differently — code, language, framework, or platform |
| `TECHNOLOGY-EVALUATION.md` | should each subsystem stay Rust/Tauri/TS, or move |
| `RESTRICTIONS.md` | what is genuinely impossible vs. what is only unbuilt (A–L) |
| `LICENSE-REVIEW.md` | what may legally be reused, and what may not |
| `TARGET-ARCHITECTURE.md` | three architectures, with a recommendation and its evidence |
| `EXTENSION-ARCHITECTURE.md` | both extensions, module by module |
| `REBUILD-ROADMAP.md` | twelve stages, each with an acceptance gate |
| `BUILD-STRATEGY.md` | build environments, artifact matrix, what already works |
| `ECC-SKILLS.md` | the 329 verified skill names, and which decision each informed |

---

## 1. Both systems, measured

| | Prism | GetWort |
|---|---|---|
| Language core | Rust 2024 edition, `rust-version = 1.88` | Rust 2021, `rust-version = 1.83` |
| Crates | **8 workspace members** (+2 vendored patches) | **2** (`engine`, `src-tauri`) |
| Rust files / lines | 172 / **81,468** | 33 / **20,387** |
| Desktop shell | Tauri 2.12 | Tauri 2 (`tray-icon` only) |
| UI | React + TS: 55 `.tsx`, 15,814 lines | React + TS: 32 files, 9,340 lines |
| Extension | TypeScript, 116 files / 14,958 lines, esbuild bundle | **plain JS, 9 files / 4,381 lines**, no bundler |
| Extension tests | 37 vitest files + Playwright e2e (`extension/e2e/{mock-app,real-app,site,video-overlay}.mjs`) | 4 node harness files, 121 assertions |
| Rust tests | **514** `#[test]` | 154 attributes → 169 executed on CI (144 + 12 + 13) |
| Persistence | **SQLite** (`rusqlite`), tables `meta, settings, categories, queues, downloads, grabber_projects, …` | one `state.json`, whole-file rewrite (`store.rs:63-80`) |
| IPC to the app | 127.0.0.1, **random port**, 256-bit bearer, owner-only `ipc.json`, **HMAC challenge** | 127.0.0.1, **scanned port**, **optional** bearer, `ipc.json` with default file mode (it holds no secret), no challenge |
| Shell CSP | set (`default-src 'self'; … connect-src 'self' ipc: http://ipc.localhost`) | `null` |
| Shell capabilities | `capabilities/default.json`, 27 explicit permissions | **no `capabilities/` directory** |
| Bundle targets | `nsis, msi, deb, rpm, appimage, app, dmg` | default "all" (msi, nsis, deb, rpm, appimage, pacman) |
| Updates | `tauri-plugin-updater` + signed `latest.json`, checkpointed install | `/api/update` version *check* only |
| Native host install | **at install time** (WiX `.wxs`, NSIS `.nsh`) | CLI `getwort-server --install-native-host <id>` |

Both projects are the same *kind* of thing: a Rust engine + a Tauri shell + an MV3 extension + a
native-messaging bridge. The differences are not language choices. They are **decomposition and
trust models**, and that is what the rest of this audit is about.

---

## 2. Prism's architecture, from source

```
prism (Tauri 2.12)
├─ app/src-tauri/            7,102 lines — tray, single-instance, window-state, updater,
│   ├─ main.rs               global-shortcut, vibrancy, autostart, deep OS integration
│   ├─ tray.rs windows.rs updates.rs integration.rs send.rs sound.rs i18n.rs
│   └─ capabilities/default.json   ← 27 permissions, explicit
├─ app/src/                  15,814 lines React/TS (design/ + components/)
├─ crates/prism-core/       25,851 — db(SQLite) categories scheduler stats clipboard grabber
│   ├─ ipc.rs               archive antivirus zipdir huggingface announcements media
│   ├─ manager/             ← the state machine, split from day one
│   └─ model.rs settings.rs events.rs rt.rs paths.rs platform.rs
├─ crates/prism-engine/     17,506 — transfer, segmented/{supervisor,table,worker,writer},
│   ├─ http/{auth,client,download,fetcher,remote} ftp.rs resume.rs checksum.rs
│   └─ hostlimits.rs backoff.rs limiter.rs parts.rs zone.rs speed.rs storage.rs
├─ crates/prism-video/      16,292 — dash, hls, remux, limits
├─ crates/prism-native-host/ 5,059 — framing, protocol, registration, control, mcp, cli
├─ crates/prism-send/        5,314 — LAN transfer
├─ crates/prism-torrent/     1,997
├─ crates/prism-testserver/  2,257 — a real HTTP server the tests drive
├─ extension/               TS → esbuild → chromium + firefox manifests from one build.mjs
│   └─ src/background/{capture,sniffer,video,native,requests,collect,menus,state,badge}.ts
└─ packaging/{windows,linux,macos}  ← installer hooks that register the native host
```

The shape is: **one process, many crates, each crate owns one question.** `prism-core` owns
persistence and the manager; `prism-engine` owns bytes on the wire; `prism-video` owns manifests
and remuxing; `prism-native-host` is a *binary crate* that the installer registers. The extension
is a TS project with a bundler, unit tests and a Playwright harness that drives a **mock app** and
a **real app**.

## 3. GetWort's architecture, from source

```
getwort (Tauri 2)
├─ engine/                  20,387 lines in 27 modules — api.rs alone is 2,632 lines
│   ├─ api.rs               49 routes + require_token + P1 gate + DTO shaping in one file
│   ├─ manager.rs           Shared, settings mutation, spawn/download orchestration (2,000+)
│   ├─ job.rs               the transfer: segments, resume, checksum
│   ├─ store.rs             state.json: temp + fsync + rename
│   ├─ dash.rs mux.rs video.rs torrent.rs localsend.rs hf.rs webhook.rs pilot.rs dna.rs
│   └─ native.rs            native-messaging host, *inside the server binary*
├─ src-tauri/               shell: tray, runtime window (windows: []), no capabilities/, csp null
├─ web/                     9,340 lines React/TS; SettingsModal 2,346 after the Stage 2B slice
└─ extension/               4,381 lines of plain JS: background.js (2,307), media.js (505),
                            popup.js (435), options.js (382), diagnose.js, clickguard.js, …
```

The shape is: **one engine crate that owns everything server-side**, one binary that is
simultaneously the REST server, the embedded UI host, the CLI and the native-messaging host, and a
plain-JS extension with no module system.

---

## 4. The five structural differences that explain everything else

### D1 — Trust model: challenge-and-token vs. "first run just works"

Prism writes `ipc.json` **owner-only**, with a 256-bit token, and refuses to trust the server it
finds until that server proves it holds the token (`crates/prism-core/src/ipc.rs:1-15,200-230`:

```rust
// ipc.rs:3-5
//! Binds `127.0.0.1:<random port>`, authenticates with a 256-bit bearer token and
//! publishes `{port, token, pid, version, challenge}` in `ipc.json` (owner-only readable on Unix).
```

and the reason is named in the file, GHSA-p4jr-mgjh-7vfr: another program can take the port after
the app quits. GetWort has none of that: the token is optional and empty by default
(`engine/src/types.rs:417`), `ipc.json` publishes `tokenRequired` to anyone
(`engine/src/lib.rs:226-234`), the token is returned by `/api/state` (`api.rs:238-243`), accepted in
a query string (`api.rs:1072-1079`) and compared with `==` (`api.rs:1068`). Stage 2A findings
S1–S6 are literally the diff against `ipc.rs`.

### D2 — Persistence: SQLite rows vs. one JSON blob

Prism has `categories`, `queues`, `downloads`, `grabber_projects` as **tables** (`db.rs:86-110`).
That is why its scheduler, categories and queue UI can be separate features without fighting the
store. GetWort rewrites the entire `state.json` on every change (`store.rs:63-80`), so every new
feature is a new field on a struct that is serialised wholesale — and nothing can be updated
without holding the same mutex.

### D3 — Decomposition: 8 crates vs. 2

`api.rs` at 2,632 lines holds routes, middleware, DTO shaping and the static-file fallback. There
is no `middleware.rs`, so the security step P1 (Host/Origin) had to be inserted into the same file
as the routes. Prism's equivalents are `ipc.rs` (the whole trust boundary, 400 lines), `control.rs`,
`protocol.rs`, `framing.rs` — one file each.

### D4 — Extension: bundled TS with tests vs. 9 hand-written JS files

Prism's `build.mjs` produces both manifests from one source with `esbuild`, and its 37 vitest files
import modules (`capture.ts`, `sniffer.ts`, `native.ts`) directly. GetWort's `background.js` is
2,307 lines loaded as-is by the browser; its tests run the file through a hand-rolled `chrome`
mock. Both capture the same way (`onHeadersReceived` + `downloads.onCreated`, verified in both
trees), so **the browser API is not the difference — the module boundary is.**

### D5 — Verification: a mock app and a real app vs. jsdom

Prism ships `extension/e2e/{mock-app,real-app,site,video-overlay,run}.mjs` — a Playwright harness
that starts an app and a website. GetWort's strongest UI evidence is `web/test/smoke.mjs` in
jsdom, which by construction cannot prove a window draws, a tray icon appears, or a handoff
completes. Everything GetWort claims about the desktop is therefore `TESTED` at best, never
`RUNTIME-VERIFIED` in this environment.

---

## 5. What is *not* a difference (checked, to avoid a false diagnosis)

| Hypothesis | Verdict | Evidence |
|---|---|---|
| "Rust is the problem" | **no** | both are ~80% Rust; Prism is 4× the Rust and finishes 7 bundle targets in one run |
| "Tauri is the problem" | **no** | both are Tauri 2; Prism uses *more* plugins (updater, single-instance, window-state, global-shortcut) |
| "MV3 blocks capture" | **no** | both intercept with `webRequest.onHeadersReceived` (+ blocking only on Firefox); GetWort's FF build already ships `webRequestBlocking` |
| "the extension has to be plain JS" | **no** | nothing in MV3 forbids a bundler; Prism bundles to a single `background.js` |
| "Windows can't build it" | **no** | GetWort's Windows MSI + NSIS built green on run 51972948315 |
| "React makes the UI heavy" | **no** | both React; Prism's UI is 1.7× larger |

What *is* a difference is where the seams are, and what the code does at each seam.

---

## 6. Scope of this stage, and what it did not do

* No source file of either project was modified. Only these documents were written.
* Prism was read from a tarball of `main` (no history, no issues). Issue numbers that appear in
  Prism comments (`#232`, `#245`) are quoted as source text, not verified against the tracker.
* No Prism binary was built or run here (no `cargo`), so every Prism claim is **static evidence
  from source**, never a runtime observation. That is enough to compare designs; it is not enough
  to claim Prism's behaviour in the field.
* Nothing in this stage authorises copying Prism code. See `LICENSE-REVIEW.md`.

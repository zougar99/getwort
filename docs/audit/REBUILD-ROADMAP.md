# Rebuild Roadmap — twelve stages, each with a gate

Every stage below has **one gate**: a command or a run whose output can be pasted. A stage is not
"done" because code exists; it is done when the gate is green and the log is attached.

Ordering rule that governs the whole list: **seams before features, security before default
changes, tests before deletions.** That ordering is the difference between this roadmap and the
previous four audits.

Legend: ✅ done · ▶ next · ⏸ blocked (reason named).

| # | Stage | State |
|---|---|---|
| 0 | Comparative audit (Prism) | ✅ this document set |
| 1 | Architecture foundation (seams) | ▶ next |
| 2 | Download engine | ⏸ mostly done — spool/extraction gaps |
| 3 | Desktop backend & native integration | ⏸ needs Windows to verify |
| 4 | Desktop application | ⏸ partially done |
| 5 | Extension backend | ⏸ |
| 6 | Extension interface | ⏸ |
| 7 | App↔extension communication | ⏸ security gate first |
| 8 | Prism functional parity | ⏸ |
| 9 | GetWort-specific improvements | ⏸ |
| 10 | Security, performance, reliability | ⏸ P1 ✅ of P1–P7 |
| 11 | Real browser & desktop testing | ⏸ **BLOCKED in this sandbox** |
| 12 | Production builds & installers | ⏸ builds ✅, release gated on «طلقو» |

---

## Stage 1 — Architecture foundation (the seams)

**Goal:** make every later stage a small change instead of a risky one.

| Work | Files |
|---|---|
| Split `api.rs` into `api/{routes,middleware}.rs`, keeping all 49 routes and every response shape | `engine/src/api.rs` → `engine/src/api/` |
| Extract the native host into `crates/native-host` (framing, protocol, registration, mcp) | `engine/src/native.rs`, `engine/src/mcp.rs`, `engine/src/main.rs` |
| Introduce `store/` with a `Store` trait over today's `state.json`, so SQLite can land behind it | `engine/src/store.rs` |
| One credential channel: owner-only `ipc.json` (256-bit), HMAC health proof, token accessible to the shell only | new `engine/src/ipc.rs` |
| `capabilities/default.json`, CSP, static window declaration | `src-tauri/tauri.conf.json`, `src-tauri/capabilities/` |
| One workspace version; extension manifests stamped from it | `Cargo.toml`, `extension/build.sh` |

**Gate:** `cargo test --locked -p getwort-engine --all-targets` green on CI **and** the 49 routes
still listed by a test that counts them; `cargo tauri build` still green on both OSes.
**Risk:** moving files breaks imports — mitigated by doing one file per commit.
**Not in this stage:** any behaviour change. If a stage-1 commit changes behaviour, it is wrong.

---

## Stage 2 — Download engine

Already strong: segments, resume, checksums, learned host caps, 13 end-to-end tests. What is
genuinely missing here:

| Work | Why | Gate |
|---|---|---|
| Split `job.rs` into `segmented/{supervisor,worker,writer,table}` + `resume` | locality, testability | the 13 e2e tests unchanged and green |
| FTP | real Prism capability (E11) | a test against a local FTP server; `BLOCKED` until one exists in CI |
| Extractors / site resolution (yt-dlp-class) | Prism has it (M10) | a test that resolves a fixed HLS fixture, no network |
| Remux wiring (`mux.rs` → UI) | implemented, unreachable (M3) | a UI test that muxes two fixed segments |
| Torrent without Node | removes `sidecar/` (L13) | a magnet test with a local seeder in CI |

**Gate:** all engine tests green **and** the new modules each have their own test file.

---

## Stage 3 — Desktop backend & native integration

| Work | Detail | Gate |
|---|---|---|
| Installer registers the host | WiX/NSIS fragments (Prism's `packaging/` is the model) | a fresh Windows install + Firefox: the extension pairs with **no** CLI command |
| Host handshake | owner-only `ipc.json`, HMAC health proof, typed error codes | a test where a foreign server holds the port and the host refuses it (GHSA-p4jr-mgjh-7vfr shape) |
| In-app update **check** | keep today's `/api/update`; add the updater plugin only when a signed manifest exists | a run that reports "update available" without installing |

**Gate:** on Windows, a real install → extension captures a download → file lands. That is the first
`RUNTIME-VERIFIED` claim this project can make, and it needs a GUI — see Stage 11.

---

## Stage 4 — Desktop application

| Work | Gate |
|---|---|
| Window declared statically + window-state restore | the app reopens at the same size/position |
| Single-instance focuses the existing window (today: a file lock, no focus) | two launches, one window, second exits 0 |
| Notifications through the OS plugin so they survive a hidden window | a notification with the window in the tray |
| Tray menu parity with the app's actions | every tray item has a tested command |

---

## Stage 5 — Extension backend

| Work | Gate |
|---|---|
| TS + esbuild, modules per `EXTENSION-ARCHITECTURE.md` §5 | 121 assertions ported and green **before** the old files are deleted |
| One channel: host only (HTTP fallback kept) | a test where the host exists and no port is known |
| Typed protocol + error codes | a test per code |
| Permissions down to 9 | a manifest test asserting the exact list |

---

## Stage 6 — Extension interface

Popup, options, media overlay, the save dialog (`ask.js`). Gate: **Playwright** — a click path from
button to queued download, run on Chromium and Firefox (see Stage 11; until then this stage is
`BLOCKED` by environment, not by code).

---

## Stage 7 — App↔extension communication

This is where the security steps land, in the order `STAGE2A-SECURITY.md` §5.3 fixed:

P2 (stop leaking credentials) → P3 (single-use expiring pairing) → P4 (extension TTL ≤ 30 d) →
P5 (shell token) → P6 (CLI token file) → **P7 (default-on auth)**.

**Gate for each:** the four-client compatibility matrix still passes — desktop, extension, CLI, MCP —
plus the new negative test (wrong token ⇒ 401; foreign host ⇒ 403; expired pair code ⇒ 403).

---

## Stage 8 — Prism functional parity

Fill the seven missing capabilities: FTP, antivirus hook, site extraction, window state, global
shortcut, announcements, e2e harness — plus wire the four that exist but are unreachable (mux, LAN
after TLS, torrent without Node, installer-registered host).

**Gate per capability:** a test that runs it, and a UI path that reaches it. "Implemented but no call
site" counts as not done — that is exactly how mux/LAN/torrent accumulated.

---

## Stage 9 — GetWort-specific improvements

Keep and deepen what Prism does not have: REST API (49 routes), MCP, webhooks, the HF panel, learned
per-host caps, the pre-flight probe, the DNA fingerprint, diagnostics (`diagnose.js`, `/api/logs`).

**Gate:** each one gets a test **and** a UI surface. `/api/logs` is today's clearest example of a
capability with no UI (`grep` over `web/src`: no caller).

---

## Stage 10 — Security, performance, reliability

| Item | Gate |
|---|---|
| Dependency audit (`cargo audit`, `npm audit`) — neither project runs one today | a CI job whose failure blocks the merge |
| Rate limiting on `/api/pair` (module exists, unwired) | N wrong codes ⇒ 429 |
| Constant-time compare everywhere a token is compared | unit test + code review note |
| No token in query strings | a route table test that rejects `?token=` |
| Performance baseline: 8/16/32 connections against a local server | numbers in a report, not adjectives |
| Crash recovery: kill -9 mid-download, resume | a test that verifies bytes on disk after resume |

---

## Stage 11 — Real browser and desktop testing (⏸ blocked here)

Prism's `extension/e2e/{mock-app,real-app,site,video-overlay,run}.mjs` is the model: a real browser,
a mock engine, and the real engine.

**Gate:** Playwright in CI on Chromium + Firefox; a Windows runner that installs the MSI, opens the
app, and captures a download end to end. Until that exists, every desktop claim in this repository
stays `TESTED`, never `RUNTIME-VERIFIED` — and the reports must keep saying so.

---

## Stage 12 — Production builds & installers

Already working (see `BUILD-STRATEGY.md`): seven targets green on run 51972948315.

**Gate for a *release* (not a build):** signed Windows installers, a signed update manifest, a
`SHA256SUMS` published with the artifacts, a `THIRD_PARTY.md`, licences inside every archive, and a
`v*` tag — which requires «طلقو» explicitly.

---

## 1. Dependency graph

```
Stage 1 ──▶ Stage 3 ──▶ Stage 7 ──▶ Stage 8 ──▶ Stage 12 (release)
   │            ▲          ▲
   ├─▶ Stage 2 ─┘          │
   ├─▶ Stage 4 ────────────┘
   └─▶ Stage 5 ──▶ Stage 6 ──▶ Stage 11 (gates 6/9/12)
                                  ▲
Stage 10 runs alongside 1–9 ──────┘
```

Stage 1 gates everything: without the seams, every later stage touches the same three files.

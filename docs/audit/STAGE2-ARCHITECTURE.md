# Stage 2B — Modular Architecture (plan + slice 1)

**Date:** 2026-12-20 · **Branch:** `arena/8bc443ee-getwort`
**Rules for this stage (from the user):** incremental, no rewrite from scratch, no feature
removed, API compatibility preserved, one verifiable slice at a time. Nothing here proposes
moving a file that has no test to catch it.

---

## 1. The system as it stands

```
┌─ Desktop shell — src-tauri (Rust, Tauri v2) ─────────────────────────────────────┐
│ tauri.conf.json: app.windows [] · app.security.csp null · no capabilities/       │
│ web/ — React + TS, 9,319 lines, 20 components, no codegen                        │
│   App.tsx ─┬─ Toolbar / Sidebar / DownloadList / DownloadRow                     │
│            ├─ DetailsPanel · FinishedPage · StatsPage · MissionControl           │
│            ├─ SettingsModal  (2,346 lines after slice 1)                         │
│            │    ├─ settings/sections.tsx   registry, 13 sections                 │
│            │    └─ settings/controls.tsx   Row, Switch                           │
│            ├─ AddDownloadModal · SaveDialog · FolderPicker · Modal               │
│            └─ Toasts · CommandPalette · AutoPilotCard · MiniWidget               │
│   api.ts (fetch + bearer) · store.ts (state) · types.ts (hand-written)           │
└──────────────────────────────────────────────────────────────────────────────────┘
                    │  HTTP  127.0.0.1:<port>  (bearer token, or nothing)
                    ▼
┌─ engine/ — Rust, 20,191 lines, 27 modules, 49 routes on 127.0.0.1:<port> ────────┐
│ api.rs      routes + require_token + extractors  (the monolith to split)         │
│ manager.rs  Shared, settings mutation, spawn/download orchestration              │
│ types.rs    the wire contract — hand-mirrored in web/src/types.ts                │
│ job.rs      the transfer itself: segments, resume, checksum                      │
│ store.rs    crash-safe state.json (temp + fsync + rename)                        │
│ net.rs · hosts.rs · ratelimit.rs · probe.rs    network policy & limits           │
│ hf.rs · webhook.rs · pilot.rs · dash.rs · dna.rs    integrations                 │
│ native.rs   native-messaging host (spawned by the browser)                       │
│ localsend.rs LAN receiver (plain HTTP, latent — zero UI call sites)              │
│ mcp.rs      MCP server (stdio) → REST client with bearer                         │
│ config.rs · util.rs · history.rs · single.rs · mux.rs · video.rs · torrent.rs    │
└──────────────────────────────────────────────────────────────────────────────────┘
      ▲ HTTP, port found by a scan        ▲ HTTP via ipc.json        ▲ stdio
┌───────────────────────┐  ┌────────────────────────┐  ┌──────────────────────┐
│ extension/ MV3        │  │ native host            │  │ CLI / MCP            │
│ 4,381 lines           │  │ engine/src/native.rs   │  │ `getwort mcp`        │
│ background.js         │  │ ipc.json → port        │  │ GETWORT_TOKEN        │
│ 12 permissions        │  │ forwards page token    │  │ stdio JSON-RPC       │
│ <all_urls>            │  └────────────────────────┘  └──────────────────────┘
│ token: chrome.storage │
│ .local · no TTL       │   ┌──────────────────────────────────────────────┐
└───────────────────────┘   │ LAN peer ─ plain HTTP + ?pin= ─ BLOCKED      │
                            │ until TLS (frozen decision O-2)              │
                            └──────────────────────────────────────────────┘
```

### Where the coupling actually is

| Coupling | Evidence | Consequence |
|---|---|---|
| **Wire contract duplicated by hand** | `engine/src/types.rs` ↔ `web/src/types.ts` (both hand-written; no generator in any `package.json`) | every field addition is a two-file edit with no compiler between them |
| **One giant modal** | `SettingsModal.tsx`: 2,514 → **2,346** after slice 1 | 13 section bodies, handlers and copy still share one file, though the registry and the two controls no longer do |
| **One 2,000-line route file** | `engine/src/api.rs` (49 routes, middleware, DTO shaping) | auth and rate-limiting have no single obvious home |
| **Four credential paths** | `api.ts:22`, `background.js:319`, `bin/getwort.rs:58`, `native.rs:308` | see Stage 2A §5 |

---

## 2. Target module boundaries (incremental, in this order)

Each row is a slice with its own proof. Nothing is "rewritten"; files are **cut along seams that
already exist** (a table, a handler group, a component) and re-exported so no import path breaks.

| # | Slice | Cut | Compatibility device | Proof |
|---|---|---|---|---|
| 1 ✅ | Settings registry + controls | `settings/sections.tsx`, `settings/controls.tsx` | `SECTIONS`, `Row`, `Switch` re-exported through the existing import site | `tsc -b`, `npm run build`, smoke 18/18 |
| 2 | Section bodies → `settings/sections/<id>.tsx` | one per section, starting with the three that share nothing (`about`, `scheduler`, `watchers`) | `SettingsModal` keeps the switch and imports the bodies | smoke still walks all 13 sections (it already asserts each one renders) |
| 3 | `settings/hooks.ts` — the load/save/patch plumbing (`change()`, dirty state, optimistic update) | out of the modal body | same call signature | smoke + a new test that a patched field round-trips through the fixture engine |
| 4 | `engine/src/api/` modules (`downloads.rs`, `settings.rs`, `hosts.rs`, `pair.rs`, `mod.rs` keeping `router()`) | route groups | `api::router` stays the single entry point | `cargo test` (13 end-to-end) + route count unchanged at 49 |
| 5 | `api/middleware.rs` — `require_token` + the future `Host`/`Origin` allowlist | middleware | same layer order | engine test matrix from 2A P1 |
| 6 | Shared contract: `docs/api.md` generated from `api.rs` route table, `web/src/types.ts` checked against `types.rs` by a test | — | additive only | a test that fails when a field exists in one and not the other |
| 7 | Extension: `capture/`, `handoff/`, `guard/` split | three behaviours already separated by function name | same message names (they are the extension's API) | 57/25/26/13 extension tests unchanged |
| 8 | Design-system foundation: tokens (colour/space/type) out of `styles.css` into `design/tokens.css`, primitives (`Button`, `Field`, `Card`) | — | CSS variables keep their names | visual smoke + `npm run build` |

**Explicitly out of scope for 2B:** the Rust transfer engine (`job.rs`), the store, the resume
logic, the extraction pipeline. They work, they are heavily tested, and restructuring them
buys nothing for the security story.

---

## 3. Slice 1 — what changed, exactly

Three files, one seam, zero behaviour change.

**New — `web/src/components/settings/sections.tsx` (152 lines).** `SectionId`, `Section` and
`SECTIONS` (13 entries) moved verbatim out of `SettingsModal.tsx`, now `export`ed. It imports the
icons it uses (`Clock, Download, External, Filter, Globe, HardDrive, Moon, Refresh, Server,
SettingsIcon, Sliders, Zap`) and nothing else — the registry no longer drags in the modal.

**New — `web/src/components/settings/controls.tsx` (37 lines).** `Row` and `Switch`, `export`ed.
Both were pure presentational helpers defined mid-file.

**Changed — `web/src/components/SettingsModal.tsx` (2,514 → 2,346 lines, −168).** The four blocks
(registry 58–187, `Row` 189–207, `Switch` 233–244) are gone and replaced by:

```ts
import { Row, Switch } from './settings/controls';
import { SECTIONS, type SectionId } from './settings/sections';
```

Its own icon import list lost the seven icons only the registry used (`Clock, Filter, Globe,
HardDrive, Moon, Refresh, Server`) and the now-unused `ReactNode` — `tsc` flagged each one
(`TS6133`) rather than a human guessing, which is the point of doing this under a typechecker.

`web/dist/` is a tracked build artifact in this repo, so the build regenerated it: the JS
bundle is `index-Cq2iygLd.js` **408,412 B** → `index-Emso6cTT.js` **408,406 B** (−6 B, 0.001%),
and the CSS file kept the same content hash (`index-35rFqLHo.css`), i.e. no CSS changed.

**Not changed:** every section body, every handler, the modal's props, the store, `api.ts`, any
Rust file, any test file. No API surface was added or removed.

---

## 4. Things this stage deliberately did **not** claim

* A green `tsc`/`build`/`smoke` does **not** mean the settings UI is correct: the smoke test is
  jsdom, and "a file that passes jsdom is not a window that draws". Real-browser verification is
  Stage 9 and is `BLOCKED` in this environment.
* The smoke test walking all 13 sections is real evidence that the registry still resolves and
  every section still mounts — it is not evidence about layout, focus order or contrast.
* No performance claim. No "the modal is now faster" — the bundle moved by 6 bytes, which is nothing.

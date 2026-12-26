# Restrictions & Feasibility Analysis (A–L)

Every entry answers the same six questions: **what causes it**, **permanent or temporary**, **does
another technology remove it**, **is an independent implementation possible**, **does it need a
different architecture**, **what is the compliant alternative**.

A restriction is only listed here if there is source or platform evidence for it. "We have not
built it yet" is `L`, not `D` — and confusing the two is the mistake this file exists to prevent.

---

## A — Programming language limitations

| # | Restriction | Cause | Permanent? | Another language? | Independent impl.? | Architecture? | Compliant alternative |
|---|---|---|---|---|---|---|---|
| A1 | none found | — | — | — | — | — | — |

**Evidence for "none":** both projects implement the same class of workload — segmented HTTP,
manifest parsing, torrent, LAN transfer, native messaging — in Rust. The only language-shaped
limitation in GetWort is that its extension is plain JS, and that is `L` (an engineering choice),
not `A`.

---

## B — Framework limitations

| # | Restriction | Cause | Permanent? | Another framework? | Independent impl.? | Architecture? | Alternative |
|---|---|---|---|---|---|---|---|
| B1 | Tauri has no built-in auto-updater until the plugin is added | plugin, not framework | no | Electron bundles one | yes | no | `tauri-plugin-updater` with a signed `latest.json` (Prism: `updates.rs`) |
| B2 | Tauri's window must be declared statically to get restore/state | configuration | no | — | yes | no | declare the window in `tauri.conf.json` (Prism) instead of building it at runtime (GetWort `windows: []`) |
| B3 | Tauri v2 denies IPC commands unless a capability file allows them | design | no | — | yes | no | write `capabilities/default.json` (Prism has 27 permissions listed explicitly) |
| B4 | Web Notifications from the webview stop when the webview is gone | framework | no | OS notification plugin | yes | no | `tauri-plugin-notification` (Prism) — GetWort uses the web API today |

**Verdict:** every framework restriction found is a *missing declaration or plugin*, each fixable
without leaving Tauri.

---

## C — Browser API limitations

| # | Restriction | Cause | Permanent? | Another language? | Independent impl.? | Architecture? | Alternative |
|---|---|---|---|---|---|---|---|
| C1 | Chromium has **no blocking `webRequest`** in MV3 | platform policy | **yes** (permanent for MV3) | no | yes | no | let the browser start the download, cancel it in `onHeadersReceived`, hand off to the app. Prism does exactly this (`capture.ts:238-305`) and GetWort does it too |
| C2 | Firefox grants blocking `webRequest` only when declared `webRequestBlocking` and signed | policy + manifest | temporary (per-add-on grant) | no | yes | no | declare it in the Firefox manifest (both projects do) and keep the non-blocking path as the fallback |
| C3 | A page's `Referer`/`Cookie` cannot be read after the fact | API design | yes | no | yes | no | capture them at `onSendHeaders` (GetWort `background.js:385-467`) |
| C4 | Native messaging must be registered in the OS, with an allowed-extension list | Chrome/Firefox security model | **yes** | no | yes | no | installer-registered manifests (Prism) or an explicit install command (GetWort) |
| C5 | Extension cannot write outside its sandbox or spawn processes | browser sandbox | yes | no | yes | yes (needs the host) | native messaging host |

---

## D — Manifest V3 and store requirements

| # | Restriction | Cause | Permanent? | Another technology? | Independent impl.? | Architecture? | Alternative |
|---|---|---|---|---|---|---|---|
| D1 | No remotely hosted code | MV3 / both stores | yes | no | yes | no | bundle everything at build time (Prism's esbuild) |
| D2 | `<all_urls>` + `cookies` + `tabs` invite review scrutiny | store policy | yes | no | yes | no | justify each in the listing, or drop it (GetWort has 3 more than Prism, all used — see R11) |
| D3 | AMO manual review can reject `webRequestBlocking` for new submissions | policy | **UNKNOWN** here | no | yes | no | ship without it on Firefox first (fallback path exists), then apply — verification is a `BLOCKED` check, not a finding |
| D4 | Chrome Web Store forbids download managers silently hijacking the browser's download UI | policy | yes | no | yes | no | always show the app's own confirmation (`askWhereToSave`) and keep `downloads.onCreated` as the backstop |

---

## E — Operating system restrictions

| # | Restriction | Cause | Permanent? | Another tech? | Architecture? | Alternative |
|---|---|---|---|---|---|---|
| E1 | Unsigned Windows installers trigger SmartScreen | Windows policy | no (buy a cert) | no | no | sign in CI when `WINDOWS_CERT_PFX` exists — the step is written and inert |
| E2 | MSI is per-machine, NSIS per-user; only one can self-update | Windows installer model | yes | no | no | NSIS in-place updater, MSI/portable → website (Prism `updates.rs:22-26`) |
| E3 | Tray icon and single-instance behaviour differ per desktop environment (Linux) | XDG/appindicator | partial | no | no | test on GNOME and KDE; document it |
| E4 | `state.json` file permissions are not enforceable across filesystems | OS | partial | no | yes | use SQLite + a restricted directory; never rely on mode bits alone |

---

## F — Networking and protocol limitations

| # | Restriction | Cause | Permanent? | Another tech? | Architecture? | Alternative |
|---|---|---|---|---|---|---|
| F1 | Plain-HTTP LAN transfer cannot be made safe by adding a PIN | protocol | no (add TLS) | no | yes | TLS with a self-signed cert + pairing; keep the feature off until then (decision O-2) |
| F2 | DNS rebinding defeats "it only listens on 127.0.0.1" | DNS + HTTP | no | no | no | validate `Host`/`Origin` (P1, implemented) — the browser cannot forge either |
| F3 | Range requests are optional per server | HTTP | yes | no | no | fall back to a single stream (both engines do) |
| F4 | Some servers throttle per-connection, so more connections is not always faster | server policy | yes | no | no | learned per-host caps (GetWort `hosts.rs`) — a genuine improvement over Prism |

---

## G — Third-party library limitations

| # | Restriction | Cause | Permanent? | Another tech? | Architecture? | Alternative |
|---|---|---|---|---|---|---|
| G1 | Remuxing needs an external tool (ffmpeg-class) unless one embeds a demuxer | library scope | no | partially | no | keep `mux.rs`'s "never re-encode" contract, bundle or detect the tool |
| G2 | Magnet downloads currently need Node (`sidecar/torrent.mjs`) | implementation choice | no | yes — Rust | yes | `prism-torrent` shows a Rust implementation of the same job |
| G3 | `rusqlite` (Prism) vs `sqlx` (async) — either works | dependency | no | no | no | `rusqlite` + a single writer thread is enough for a download manager |

---

## H — Licensing and intellectual-property restrictions

| # | Restriction | Cause | Permanent? | Alternative |
|---|---|---|---|---|
| H1 | Prism is MIT: code may be reused **with the copyright notice and permission text** | licence terms | no | reuse with attribution; `docs/extension-port.md` already tracks this |
| H2 | Prism's `THIRD_PARTY.md` (66 KB) lists its dependencies; copying code can import obligations | transitive | no | re-derive dependencies, publish GetWort's own notices |
| H3 | DRM circumvention is not a feature request | law (DMCA/EUCD) | **yes** | refuse DRM manifests (both engines do; `dash.rs` test) |
| H4 | Trademark: "Prism" is not GetWort's name to use | trademark | yes | keep the name GetWort; credit Prism as a reference in docs only |

Full analysis: `LICENSE-REVIEW.md`.

---

## I — Security and privacy requirements

| # | Restriction | Cause | Permanent? | Alternative |
|---|---|---|---|---|
| I1 | A local API that is open by default cannot be "fixed" by documentation | design | no | P1 Host/Origin (done) then P5/P7 credentials |
| I2 | `cookies` permission exposes session cookies to the extension | platform | yes | request it, justify it, store nothing beyond the pending handoff |
| I3 | Pairing codes shown on screen can be photographed | human | yes | single-use, expiring, rate-limited (P3) |
| I4 | A token in `state.json` is readable by any process running as the user | OS | no | OS keychain or owner-only file (Prism's `ipc.json` pattern) |
| I5 | Dependency advisories are inherited | ecosystem | no | `cargo audit`/`npm audit` in CI (neither project runs one today — a shared gap) |

---

## J — Arena environment limitations (ours, not the product's)

| # | Restriction | Cause | Permanent? | Alternative |
|---|---|---|---|---|
| J1 | No Rust toolchain, and rustup's CDN is unreachable | sandbox network policy | per-session | build on GitHub Actions (used: run 51972948315) |
| J2 | No browser, no Playwright, no GUI | sandbox | per-session | extension unit tests locally; e2e `BLOCKED` |
| J3 | GitHub artifact/log blobs unreachable (`EOF`) | sandbox network policy | per-session | publish evidence as PR comments (implemented) |
| J4 | No Windows, no wine, no NSIS/WiX | sandbox | per-session | Windows runners |
| J5 | No access to Prism's issue tracker or CI | external | maybe | read source only; do not cite issue numbers as facts |

**These four are the ones most often mistaken for product defects.** They are not: the same code
builds and passes on CI, and the artifacts exist.

---

## K — Missing source or dependencies

| # | Item | Status |
|---|---|---|
| K1 | Prism source | **available** — MIT, tarball of `main`, 110,571,443 B, read in full for this audit |
| K2 | ECC skills | **available** — pinned `88e768f5…`, 329 canonical skill names verified by API listing |
| K3 | Prism's runtime behaviour | **not available** — no build, no run, no logs |
| K4 | Windows/macOS runtime | **not available** here |

---

## L — Missing implementation or engineering defects (the real list)

| # | Item | Type | Owner |
|---|---|---|---|
| L1 | API open by default, no `Host`/`Origin`, token in `/api/state`, token in query, `==` compare | defect | `api.rs`, `types.rs` |
| L2 | Pairing code permanent, 40-bit, unmetered | defect | `api.rs:202-234` |
| L3 | No `capabilities/`, `csp: null`, runtime-only window | defect | `src-tauri/tauri.conf.json` |
| L4 | `state.json` whole-file persistence | design debt | `store.rs` |
| L5 | `api.rs` 2,632 lines with 49 routes | design debt | `api.rs` |
| L6 | Extension plain JS, 2,307-line `background.js`, no bundler | design debt | `extension/` |
| L7 | Mux/LAN/torrent implemented, zero UI call sites | unbuilt wiring | `web/src` |
| L8 | Native host registered by CLI, not by the installer | gap | packaging |
| L9 | No in-app updater | gap | shell |
| L10 | No window-state, no global shortcut, no announcements | gap | shell |
| L11 | 1.6.0 vs 2.2.0 version skew | process | repo root |
| L12 | No e2e harness, no SQLite, no FTP, no antivirus hook | gap | several |
| L13 | Torrent needs a Node sidecar | dependency | `sidecar/` |

---

## 1. Summary

| Category | Count | Permanently blocks parity? |
|---|---|---|
| A language | 0 | no |
| B framework | 4 | no — all configuration/plugins |
| C browser API | 5 | **C1, C4 are permanent** — but both projects already work within them |
| D store policy | 4 | no, one is `UNKNOWN` (D3) and needs a submission to settle |
| E OS | 4 | no, except cost (a certificate) |
| F networking | 4 | no — TLS and header validation are implementable |
| G libraries | 3 | no |
| H licensing | 4 | no — MIT reuse is permitted with notice |
| I security | 5 | no — these are the P1–P7 steps |
| J Arena | 5 | **yes, for this sandbox only** — not for the product |
| K missing source | 4 | no — Prism was obtained |
| L engineering | 13 | no — that is the roadmap |

**Nothing in A–K prevents GetWort from reaching Prism's capability set.** The only genuinely
unavailable things are: blocking `webRequest` on Chromium (C1), process spawning from an extension
(C5), DRM (H3) — and Prism does not have those either. Everything else is L.

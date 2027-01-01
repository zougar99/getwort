# Technology & Language Evaluation

**Rule for this file:** nothing here recommends a language because it is liked. Each verdict names
the evidence it rests on and what would falsify it.

**What could not be measured here.** No benchmark was run: there is no `cargo`, no Windows, no GUI.
Every performance statement below is *structural* (what the code does) or *platform* (what a runtime
is known to require), never a measured number. Numbers that do appear were read from the two source
trees — line counts, crate counts, plugin counts — not from timings.

**Baseline that any proposal must beat.** Prism: 81,468 lines of Rust, 8 crates, Tauri 2.12, 7
bundle targets, 514 Rust tests, an extension with a bundler and a Playwright e2e harness. GetWort:
20,387 lines of Rust, 2 crates, 49 REST routes, 169 tests green on CI, MSI+NSIS+deb+rpm+AppImage
built green on run 51972948315.

---

## 1. Languages

| Language | Where it would go | Structural pros | Structural cons | Evidence from these two trees |
|---|---|---|---|---|
| **Rust** | engine, native host, shell | same runtime as both projects today; `tokio` + `reqwest` already do segmented transfers; zero-cost FFI to Tauri; single `cargo` builds 7 artifacts | compile times; `unsafe` care in FFI; steeper onboarding | Prism: 81k lines, 514 tests, 8 crates — the reference implementation of exactly this workload |
| **C** | nothing | — | manual memory, no async ecosystem for this workload | neither project contains any |
| **C++ / Qt** | desktop shell + engine | mature native UI, strong Windows integration | two toolchains, no shared code with the extension or the current engine, GPL/LGPL decisions to make | no Qt anywhere in either tree; adopting it would orphan 20k lines of tested Rust |
| **C# / .NET** | Windows shell, tray, installers | first-class WinUI/WPF, excellent MSI story | loses Linux/macOS parity unless Avalonia is added (a second UI stack); the engine stays Rust or is rewritten | neither tree uses it; Prism's Windows installers are WiX/NSIS driven from Rust |
| **Java / Kotlin** | nothing here | JVM tooling | heaviest runtime for a tray downloader; packaging per-OS is the weakest part | neither tree uses it |
| **Go** | engine, HTTP side | simple concurrency, fast builds, single binary | no Tauri-class shell; Wails exists but is a different ecosystem from the one already shipping; rewrites 20k tested lines | neither tree uses it |
| **Python** | tooling/tests only | unrivalled for audit scripts | unacceptable footprint for a background downloader | neither tree ships it; this audit uses it for read-only analysis |
| **TypeScript** | extension, web UI | types across the app↔extension contract; testable modules | needs a bundler step (Prism proves this is fine) | Prism: 116 `.ts` + 55 `.tsx`; GetWort: plain JS in the extension, TS only in `web/` |
| **JavaScript** | extension today | zero build step | no types, no module seams at 2,307 lines in one file | GetWort `background.js` |

**Verdict on "change the language":** the only subsystem where a language change has a *mechanism*
is the extension (JS → TS) and it changes maintainability, not capability. For the engine and shell,
no source evidence supports a change; see `ROOT-CAUSE-ANALYSIS.md` §1 (0% of measured gaps are
language-caused).

---

## 2. Desktop frameworks

| Framework | Downloads traffic it must carry | Evidence / note |
|---|---|---|
| **Tauri 2** (current) | one webview + a Rust core already present | GetWort: builds on Windows + Linux in CI today; Prism: same framework, 9 plugins, 7 targets |
| Electron | Chromium per window (~100 MB+ RSS before the app does anything) | not measured here; the structural point is that both projects already ship a Rust core, so Electron would *add* a runtime, not replace one |
| Avalonia / WPF / WinUI | Windows-only or second stack | would split the UI in two (web UI for Linux/macOS, XAML for Windows) |
| Qt | native widgets, C++ boundary | requires rewriting the 9,340-line React UI and its 2,346-line settings modal |

**Verdict:** retain Tauri. The framework is not in the defect list; the *missing declarations* are
(`csp: null`, no `capabilities/`), and both are configuration, not framework limits.

---

## 3. Per-subsystem verdict

| Subsystem | Current | Verdict | Why (evidence) |
|---|---|---|---|
| Transfer engine (`job.rs`, `net.rs`, `probe.rs`, `hosts.rs`) | Rust, 1 crate | **RETAIN + REFACTOR** | 13 end-to-end tests green; segments/resume/checksum correct; needs splitting along the seams Prism uses (`segmented/`, `resume`, `checksum`, `limiter`), not a rewrite |
| REST API (`api.rs`, 49 routes) | Rust, 1 file | **REFACTOR** | split into route modules + `middleware.rs`; keep every path and response shape (compatibility is a hard requirement) |
| Persistence (`store.rs`, `state.json`) | Rust, JSON blob | **REPLACE with SQLite** | Prism's `db.rs` shows the shape; a JSON blob cannot express categories/queues/grabber as entities and rewrites everything on each change |
| Native host (`native.rs`) | inside the server binary | **EXTRACT to its own binary/crate** | the host must start when the browser starts it, without a server; Prism ships it as `crates/prism-native-host` and its installer registers that path |
| MCP server (`mcp.rs`) | inside the engine | **RETAIN, re-home next to the host** | it is a thin REST client; it belongs with the host (Prism: `prism-native-host/src/mcp.rs`) |
| Shell (`src-tauri`) | 1 crate, no capabilities, no CSP, runtime window | **REPAIR** | add `capabilities/`, a CSP, static window config; add single-instance focus and window-state — configuration and two plugins |
| Web UI (`web/`) | TS/React, 9,340 lines | **REFACTOR incrementally** | Stage 2B slice 1 already moved the registry and controls out of the 2,346-line modal; continue, do not rewrite |
| Extension (`extension/`) | plain JS, 9 files, 4,381 lines, no bundler | **MIGRATE to TS + esbuild** | Prism proves both browsers accept a bundled worker; the win is modules + types + testable units, not a capability |
| Settings store (app-side) | fields on one struct | **REFACTOR behind a store trait** | so a SQLite migration does not touch every call site |
| Design tokens | `styles.css` + accent table | **RETAIN** | works; Prism's `design/` + documented design system is the model for documenting it, not for replacing it |
| LAN receiver (`localsend.rs`) | plain HTTP, PIN in query | **KEEP DISABLED until TLS** | decision O-2; wiring it now would ship an unauthenticated file receiver |
| Torrent (`torrent.rs` + Node sidecar) | Rust + Node | **REPAIR: remove the Node dependency** | a download manager that needs a Node runtime for magnets is a packaging liability; Prism does it in `prism-torrent` (Rust) |
| Mux (`mux.rs`) | Rust, calls an external `ffmpeg`-class tool | **RETAIN, then wire** | the test asserts arguments never re-encode; the missing piece is a UI decision, not code |
| Build system | npm + `build.sh` + `cargo` | **REFACTOR** | three entry points with three version numbers (`1.6.0` / `2.2.0`); one workspace version + generated manifests, as Prism's `build.mjs` does |

---

## 4. What a rewrite would cost (and buy)

| Option | Code to write | Tests to re-earn | Platforms to re-verify | What it buys over repair |
|---|---|---|---|---|
| Engine rewrite in Go/C++ | ~15k lines | 169 → 0 | 3 | nothing identified |
| Shell rewrite in C#/WinUI | ~7k lines + a second UI for Linux | 0 | 3 → 1 | Windows integration GetWort has not asked for |
| Extension rewrite in TS | 4,381 lines (mostly mechanical) | 121 assertions to port | 3 browsers | module seams + types — **but this is a migration, not a rewrite** |
| Persistence SQLite | ~1,500 lines + a migration | new tests | 0 extra | entities, queries, crash isolation |

**Conclusion:** the only replacement with a demonstrated payoff is persistence (JSON → SQLite) and
the only migration is the extension (JS → TS). Everything else is repair and refactor inside Rust.

---

## 5. Build environments required (for the roadmap)

| Target | Needs |
|---|---|
| Windows exe/MSI/NSIS | `rust` (MSVC toolchain), WiX + NSIS (Tauri fetches), Node 22 |
| Linux deb/rpm/AppImage/pacman | `rust`, `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `patchelf` |
| macOS dmg/app | `rust`, Xcode CLT, signing identity (not attempted) |
| Extension zips | Node + `zip` (no browser) |
| Extension e2e | a browser + Playwright (the gap in this sandbox) |
| Engine tests | `rust` only |
| Desktop runtime verification | a real GUI session — still `BLOCKED` here |

That table is exactly what Prism's `BUILD.md` documents and what GetWort's CI already implements
(run 51972948315 built Windows and Linux artifacts).

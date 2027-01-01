# Root-Cause Analysis — why GetWort behaves differently from Prism

The question this file answers is narrow and unflattering: for each visible symptom, **which
layer owns the cause** — the code, the language, the framework, the app↔extension channel, or a
platform/browser constraint? A wrong answer here produces a wrong rebuild.

Each root cause carries: the symptom it explains, the evidence, the owning layer, and the cheapest
change that actually removes it.

**Layer key:** `CODE` · `LANG` · `FRAMEWORK` · `CHANNEL` (app↔extension) · `PLATFORM` (OS/browser/store) · `PROCESS` (build/test discipline).

---

## R1 — The engine is open by default → **CODE** (trust model), not Rust, not Tauri

**Symptom.** Any local process — and, via DNS rebinding, any web page — can drive GetWort with no
credential. Stage 2A S1/S2.

**Evidence.** `engine/src/types.rs:417` (`api_token: String::new()`) + `engine/src/api.rs:1050-1053`
(empty token ⇒ `next.run(request)`). Prism's equivalent is a 256-bit token written owner-only and
proven with an HMAC challenge (`crates/prism-core/src/ipc.rs:1-15,200-230`).

**Why it happened.** The product promise was "first run just works"; a token that must be typed
would have broken that, and there was no non-typed path (no shell→engine channel), so the default
became "no auth". The missing piece was never the language — it was a desktop credential path.

**Cheapest real fix.** P1 (done, tested: `api::tests::loopback_hosts_pass_and_rebinding_hosts_fail`)
+ P5 (shell-obtained token) + P7 (default-on) in that order. Rust is not involved in the decision.

---

## R2 — One 2,632-line `api.rs` → **CODE** (decomposition)

**Symptom.** Security work has no obvious home; adding the P1 middleware meant editing the same
file that holds 49 route handlers and the static-file fallback.

**Evidence.** `engine/src/api.rs` — routes (`:23-86`), middleware (`:1045-1120`), DTO shaping
(`:238-243`, `:1053+`), UI serving (`include_dir!` at `:22`). Prism splits the same concerns across
`ipc.rs` (trust), `protocol.rs`, `framing.rs`, `control.rs` in a separate crate.

**Layer.** CODE. Not a language property: the same Rust compiles fine at 400 lines per file.

---

## R3 — `state.json` rewritten whole → **CODE** (persistence), and it constrains features

**Symptom.** Every new capability becomes a new field on one struct; concurrent updates serialise
behind one mutex; nothing can be queried; a corrupt file loses the download list.

**Evidence.** `engine/src/store.rs:63-80` (serialise `Persisted { settings, downloads, all_time }`,
fsync, rename). Prism: `crates/prism-core/src/db.rs:86-110` — `settings, categories, queues,
downloads, grabber_projects` as tables.

**Why it matters for parity.** Prism's categories, queues and grabber are *entities*. GetWort's are
fields (`category_dirs: HashMap`, scheduler fields, `watchers: Vec`). Adding Prism-grade behaviour
(category CRUD, queue reordering, per-project grabbers) on a JSON blob means rewriting the blob on
every keystroke.

**Not a language problem.** `rusqlite` is a Rust crate; the same toolchain would do it.

---

## R4 — Four credential paths, none shared → **CHANNEL**

**Symptom.** "Turn on the token" is not a switch, it is four migrations: the desktop prompts with
`window.prompt` and keeps the token in `localStorage` (`web/src/api.ts:22,43-57`), the extension
keeps `pairingToken` in `chrome.storage.local` (`extension/background.js:319`), the CLI/MCP reads
`GETWORT_TOKEN` (`engine/src/bin/getwort.rs:58-62`), the native host forwards whatever the page
sends (`engine/src/native.rs:308-310`).

**Layer.** CHANNEL. Prism has one: the token in `ipc.json`, read by the host and by the app; the
extension never sees it.

**Consequence.** Any auth hardening applied before unifying the channel breaks at least one client.

---

## R5 — The native host is registered by a command, not by the installer → **PROCESS + CODE**

**Symptom.** A user can install GetWort, install the extension, and still have nothing work,
because nothing wrote the native-messaging manifest. The failure is silent in Firefox (it simply
never dispatches).

**Evidence.** GetWort: `engine/src/main.rs:13-26` (`--install-native-host <id>` writes manifests),
in-app repair route `/api/native/repair` (`api.rs:52`). Prism: the manifests are written by the
installers — `packaging/windows/native-host.wxs`, `packaging/windows/installer-hooks.nsh`,
`packaging/linux/postinst.sh`, `packaging/macos/`.

**Layer.** PROCESS/CODE, not PLATFORM. Both apps face the same browser rule.

---

## R6 — Extension engineered without a bundler or types → **CODE/PROCESS**

**Symptom.** `background.js` is 2,307 lines; changes to capture are risky; tests must mock `chrome`
by hand; no shared types with the app, so the wire contract is re-stated in a fourth place.

**Evidence.** `extension/*.js` — 9 files, 4,381 lines, no `package.json` build step beyond
`build.sh` (manifest rewrite + zip). Prism: `extension/build.mjs` + esbuild, 116 `.ts` files,
37 vitest files importing modules directly.

**What it is not.** Not an MV3 constraint: Prism ships a bundled `background.js` under the same
manifest version. Not a language constraint: TS compiles *to* JS and the browser sees JS.

---

## R7 — Mux / LAN / torrent features exist but no UI path → **CODE** (wiring), honestly a product choice

**Symptom.** `mux.rs`, `localsend.rs`, `torrent.rs` are implemented and tested, and `grep` over
`web/src` finds **zero** call sites. Users cannot reach them.

**Evidence.** `docs/audit/STAGE2-REPORT.md` §2 (recorded in the earlier audit), re-verified:
`grep -rn "mux\|localsend\|torrent" web/src` → no call sites.

**Layer.** CODE/wiring. LAN additionally `PLATFORM`-blocked by decision O-2 (no TLS ⇒ stays off).

**Why it persists.** Each of the three needs a design decision (when to mux, which container; who
receives a LAN file; which torrent client) that was never made, so the code landed without a door.

---

## R8 — Auto-mux, SponsorBlock-style extraction, 17+ languages: not started → **CODE** (scope), not infeasible

**Symptom.** The gap list keeps re-appearing in every audit.

**Evidence.** `web/src/i18n.ts` language table vs. the requested set; `mux.rs` tests exist, no UI
integration; `pilot.rs` has pipelines, no SponsorBlock module anywhere.

**Layer.** CODE/scope. There is no browser or OS rule preventing any of these.

---

## R9 — Desktop behaviour can't be proven in this environment → **PLATFORM (Arena)**, misread as a product defect

**Symptom.** "Does the tray icon really appear? Does the handoff really complete?" — no answer.

**Evidence.** No `cargo`, no browser, no GUI here; logs and artifacts on Azure blob storage are
unreachable (`EOF`). The strongest desktop evidence to date is a green `cargo tauri build` on
GitHub Actions (run 51972948315) and a green `npm run build` + jsdom smoke test locally.

**Layer.** PLATFORM (our sandbox), not the product. Prism would be equally unverifiable here — which
is why "Prism works better" is a claim this audit does **not** make.

---

## R10 — Version skew: app 1.6.0, extension 2.2.0 → **PROCESS**

**Symptom.** "GetWort 1.6.0" ships an extension labelled 2.2.0; the audit trail cannot say which
pair was tested together.

**Evidence.** `Cargo.toml`/`tauri.conf.json`/`web/package.json` = 1.6.0; `extension/manifest.json` =
2.2.0; artifact names confirm both (`GetWort_1.6.0_x64_en-US.msi` vs `GetWort-2.2.0-chrome.zip`).

**Layer.** PROCESS. Prism keeps one workspace version (`1.4.4`) and stamps the extension from
`package.json` during `build.mjs`.

---

## R11 — The extension requests three permissions Prism does without → **CODE**, and a store risk

**Symptom.** 12 permissions; Prism ships 9. Extra: `tabs`, `notifications`, `activeTab`.

**Evidence, checked rather than assumed.** All three are genuinely used:
`chrome.tabs.query/sendMessage/onUpdated/create` (`background.js:617,749-750,1100,1917`),
`chrome.notifications.create/onButtonClicked/clear` (`background.js:88,1697,1751,1765-1794`),
`chrome.scripting.executeScript` with `activeTab` (`background.js:983`). So this is **not** a
permission nobody uses — it is three permissions Prism achieves its outcomes without: its popup
reads the active tab through the content script it already injects, and its "saved" feedback goes
to the app's own UI instead of an OS notification.

**Layer.** CODE. Each one is removable with a small design change and a re-test, not a rewrite.

**Store risk.** Extra permissions are the first thing a reviewer questions, and `tabs` in
particular reads as "this add-on watches your browsing". Justifying or removing them is cheaper
than defending them.

## R12 — Single-instance and "the second launch vanishes" → **already fixed, and the fix is the model to copy**

**Symptom (historical).** A second launch disappeared with no window.

**Evidence.** `engine/src/single.rs` (file lock) + test
`instance_lock_tests::the_second_holder_is_refused_until_the_first_lets_go`. Prism uses
`tauri-plugin-single-instance` with a callback that focuses the existing window — a different
mechanism, same guarantee.

**Point.** This one was a *code* bug and it was fixed by code, with a test. That is the template for
the others.

---

## 1. Verdict per layer

| Layer | Share of the visible gaps | Examples |
|---|---|---|
| CODE (decomposition, wiring, persistence, trust defaults) | **~70%** | R1, R2, R3, R7, R8, R11 |
| PROCESS (build/test/release discipline) | **~15%** | R5, R6, R10 |
| CHANNEL (app↔extension credentials) | **~10%** | R4 |
| PLATFORM (OS/browser/store/Arena) | **~5%**, and mostly *our* sandbox | R9, O-2 (TLS) |
| LANG (Rust/TS itself) | **0%** measured | none found |

**Therefore:** a language migration would not fix anything on this list. A decomposition migration
(crates, SQLite, one credential channel, bundler + types, installer-registered host, e2e harness)
fixes almost all of it. That is what `TARGET-ARCHITECTURE.md` proposes.

## 2. What could change the verdict

Three findings would justify a language or framework change, and none of them exists today:

1. **A measured performance ceiling in Rust** — e.g. segment scheduling dominated by allocator or
   lock contention at 32 connections. Not measured; Prism runs the same architecture and does not
   report one.
2. **A Tauri capability Tauri 2 cannot express** — e.g. a required OS integration with no plugin.
   Not found: Prism uses nine plugins GetWort does not need.
3. **A browser store rule that forbids the current capture path** — e.g. AMO rejecting
   `webRequestBlocking` for new submissions. Currently AMO grants it to signed add-ons; unverified
   here and listed as a `BLOCKED` check in `RESTRICTIONS.md`.

Until one of those is measured, "rewrite in Go/C#/C++" is a hypothesis with no evidence behind it.

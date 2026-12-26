# Target Architecture — three options, one recommendation

The choice is between repairing, partially migrating, and re-engineering. Each option is judged on
the same two questions: **does it remove the root causes in `ROOT-CAUSE-ANALYSIS.md`?** and **what
does it cost in tests that must be re-earned?**

Constraint from the owner, binding on all three: **no feature removal, API compatibility preserved,
no mandatory auth before the credential channel exists, nothing claimed without a run log.**

---

## Option A — Repair in place (same 2 crates, same files)

```
getwort
├─ engine/                     one crate, 27 modules
│   ├─ api.rs                  still the server's only entry point (split into mod files only)
│   ├─ native.rs               host stays inside the server binary
│   └─ store.rs                still state.json
├─ src-tauri/                  window at runtime; capabilities + CSP added; no new plugins
├─ web/                        SettingsModal continues to shrink
└─ extension/                  plain JS, build.sh, same 4 test harnesses
```

**Languages / frameworks:** unchanged (Rust 2021, Tauri 2, React/TS, JS).
**Communication:** unchanged (HTTP + `state.json`-backed settings).
**Security model:** P1 Host/Origin + P2 redaction + P3 single-use pairing + P5 shell token. LAN
stays off (O-2).
**Advantages:** smallest diff; every existing test keeps meaning; ships inside one milestone.
**Disadvantages:** persistence stays a JSON blob (R3 unfixed); `api.rs` stays a single file (R2
unfixed); the extension keeps its 2,307-line worker (R6 unfixed); the native host still cannot be
started by the browser alone.
**Migration risk:** low. **Maintenance complexity:** grows linearly with features.
**Parity feasibility:** ~80% — everything except Prism's entity-shaped features (categories, queues,
grabber projects) and installer-registered host.
**Testing:** today's suite (169 Rust + 121 extension assertions + jsdom smoke) is sufficient.

**Verdict:** safe, insufficient. It fixes security and leaves the structural debt that causes the
next four audits.

---

## Option B — Hybrid migration (recommended)

Replace the two subsystems whose *shape* blocks everything else (persistence, credential channel),
extract the one binary that must be able to run alone (the native host), and migrate the extension
to TypeScript + esbuild. Keep the transfer engine, the REST API surface and the React UI.

```
getwort
├─ engine/                        (crate: getwort-engine — retained, split internally)
│   ├─ api/                       routes/{downloads,settings,hosts,pair,ui}.rs + middleware.rs
│   ├─ ipc/                       ipc.json (owner-only) + 256-bit token + HMAC challenge
│   ├─ store/                     SQLite (rusqlite): settings, categories, queues, downloads,
│   │                             watchers, history   + one-shot state.json importer
│   ├─ job.rs probe.rs net.rs hosts.rs   ← untouched (13 e2e tests stay green)
│   └─ mux.rs dash.rs video.rs hf.rs webhook.rs pilot.rs dna.rs single.rs
├─ crates/native-host/            NEW binary crate: framing, protocol, registration, mcp
├─ src-tauri/                     capabilities/default.json + CSP + static window +
│                                 single-instance plugin + window-state + updater
├─ web/                           React/TS; settings split by section; SQLite-backed
└─ extension/                     src/{background,capture,sniffer,native,video}.ts
                                  → esbuild → dist/{chromium,firefox}/ + zips
```

### B1 — Diagram, end to end

```
┌──────────────── Desktop (Tauri 2) ───────────────┐
│  UI (React) ──IPC──▶ shell commands ──▶ engine in-process (no HTTP, no token)
│                        │
│                        ├─ tray · single-instance · window-state · updater · autostart
└───────────────────────┼──────────────────────────────────────────────────────────
                        │  loopback HTTP 127.0.0.1:<port>   (Host/Origin gate first)
┌───────────────────────▼──────────────────────────────────────────────────────────
│ engine: api/ (49 routes, unchanged shapes) → manager → job/segmented → SQLite
│         ipc/: owner-only ipc.json {port, token, challenge:true}, HMAC health proof
└───────────────────────┬──────────────────────────────────────────────────────────
        ▲ native messaging (stdio, length-prefixed JSON)
┌───────┴───────────────┐        ┌─────────────────────────────┐
│ crates/native-host    │◀──────▶│ extension (TS → esbuild)    │
│ registration + MCP    │        │ capture · sniffer · native  │
└───────────────────────┘        └─────────────────────────────┘
```

### B2 — What moves, and why

| Move | Removes | Evidence it is the right seam |
|---|---|---|
| `state.json` → SQLite (+ import once) | R3 | Prism's `db.rs:86-110` shows the exact tables GetWort's features already need |
| `api.rs` → `api/{routes,middleware}` | R2 | the P1 gate already had to be inserted into a 2,632-line file |
| `native.rs` → `crates/native-host` binary | R5, R7 | the browser starts the host itself; today a user must run a command |
| token → `ipc.json` (owner-only) + HMAC challenge | R1, R4 | `prism-core/src/ipc.rs` — reimplemented, not copied |
| window declared statically + capabilities + CSP | R2 (shell) | `capabilities/default.json` exists in Prism; GetWort has none |
| extension → TS + esbuild | R6 | same MV3 manifests, one build step, testable modules |
| one workspace version + generated extension manifests | R10 | Prism stamps the extension from `package.json` in `build.mjs` |

### B3 — What deliberately does **not** move

* `job.rs`, `probe.rs`, `net.rs`, `hosts.rs` — 13 end-to-end tests, correct behaviour, no defect.
* The 49 REST routes and their response shapes — GetWort's own strength; external clients depend on
  them (and the pre-flight probe and MCP do).
* The React component tree — only the settings modal keeps shrinking, section by section.
* `dash.rs`, `mux.rs`, `video.rs`, `hf.rs`, `webhook.rs`, `pilot.rs`, `dna.rs` — retained, then wired
  to a UI in the roadmap, never rewritten.

### B4 — Costs

| Item | Cost | Risk |
|---|---|---|
| SQLite migration | ~1,500 lines + importer + tests | a bad importer loses a user's queue — mitigated by importing into a *new* file and keeping `state.json` untouched |
| Credential channel | ~600 lines across engine/shell/extension/CLI | four clients must move together; the compat matrix in `STAGE2A-SECURITY.md` §5.2 covers it |
| Native host extraction | ~700 lines moved + installer hooks | Windows registry paths; testable only on Windows |
| Extension TS migration | mechanical, ~4,400 lines | the 121 assertions must be ported **before** the old files are deleted |
| Shell plugins | 3 dependencies | updater needs a signed manifest; without signing it must stay a "check only" |

**Migration risk:** medium, and *ordered* — each step ships alone, each step keeps the old path as a
fallback until its replacement is proven.

---

## Option C — Full independent re-engineering

New project, new repository layout, engine rewritten (Rust or Go), UI rewritten, extension rewritten,
sharing only the protocol.

**Advantages:** clean seams from day one; no legacy fields.
**Disadvantages:** 20,387 lines of tested Rust and 9,340 of TS become 0 lines of evidence; 169 + 121
assertions must be re-earned; the four GetWort-only strengths (REST API, MCP, webhooks, learned host
caps) exist nowhere to copy from; the owner's constraint "no feature removal" is violated for as
long as the rebuild takes.
**What would justify it (from `ROOT-CAUSE-ANALYSIS.md` §2):** a measured Rust ceiling, a Tauri
capability gap, or a store rule forbidding the capture path. None has been measured.

**Verdict:** not justified by evidence today.

---

## 1. Recommendation: **Option B**, sequenced

| Phase | Work | Gate (what proves it) |
|---|---|---|
| B-1 | P1 (done) + P2 redaction + P3 pairing lifecycle | `cargo test` green on CI **and** a live request with `Host: evil.example` → 403 |
| B-2 | Credential channel: owner-only `ipc.json`, HMAC proof, shell-obtained token, extension TTL | all four clients still work with a token set; extension re-pairs after expiry |
| B-3 | Native host as its own crate + installer registration | a fresh install pairs with no CLI command |
| B-4 | SQLite + one-shot import | a real `state.json` from a running install imports with identical queue order |
| B-5 | `api/` split | route count still 49; every engine test unchanged and green |
| B-6 | Extension TS + esbuild | 121 assertions ported, both manifests unchanged in behaviour, id derivation identical |
| B-7 | Shell hardening (capabilities, CSP, window state, updater check) | the app starts with the CSP on and every UI action still works |

Each gate is a **command whose output is pasted into a report**, not a sentence. That is the only
difference between this roadmap and the previous four audits.

## 2. What Option B does not fix, and says so

* No FTP, no antivirus hook, no yt-dlp extraction (Prism has all three) — those are new modules,
  added *after* the seams exist.
* LAN transfer stays off until TLS (decision O-2) regardless of architecture.
* macOS and real-browser verification remain `BLOCKED` in this environment; Option B cannot change
  that, and no architecture can.

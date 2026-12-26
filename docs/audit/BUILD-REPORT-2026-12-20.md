# Build Report — Desktop + Extension

**Date:** 2026-12-20 · **Branch:** `arena/8bc443ee-getwort` · **HEAD:** `df685016ec7fa0a60976776505aa804e040d5782`
**Working tree:** dirty on purpose — Stage 2B slice 1, the Stage 2A security gate P1, and the
build-system changes described below are all **uncommitted** (no commit, no push, no release).
**Status of every artifact below: `DEVELOPMENT / TEST ONLY`.**

> **No desktop binary was produced in this environment.** No `getwort.exe`, no `.msi`, no
> NSIS `-setup.exe`, no AppImage/`.deb`, no native-messaging host. Nothing in this report
> pretends otherwise: §3 is a blocker list, not a build log.

---

## 1. Baseline and environment

| Item | Value |
|---|---|
| Branch | `arena/8bc443ee-getwort` |
| HEAD | `df685016ec7fa0a60976776505aa804e040d5782` |
| Tree before this turn | Stage 2B slice 1 (settings extraction) — preserved untouched |
| OS | Debian 12 (bookworm), Linux 6.1.158, x86_64 |
| node | v22.22.3 |
| npm | 10.9.8 |
| python3 | 3.11.2 |
| `cargo` | **ABSENT** |
| `rustc` | **ABSENT** |
| `tauri-cli` | **ABSENT** (`npm`-installed bundler only; it still needs `cargo`) |
| `makensis` | **ABSENT** (no NSIS) |
| `wine` | **ABSENT** (cannot even *run* a Windows toolchain) |
| Windows SDK / MSVC | **ABSENT** |
| `static.rust-lang.org` (rustup CDN) | **unreachable** — `curl` → `SSL_ERROR_SYSCALL`, HTTP 000 |

The only package sources this sandbox can reach are `registry.npmjs.org`, `pypi.org` and
`github.com`/`codeload`. A Rust toolchain is not installable from any of them, so the
"prepare missing dependencies" step of §1 could not produce `cargo` — this is a hard limit of
the environment, not a skipped step.

---

## 2. What *was* built here (real files, real hashes)

### 2.1 Browser extension — Chrome / Edge, Firefox

Produced by `extension/build.sh` from the current source tree, twice, to prove reproducibility
(see §5.4). The build's own manifest guards passed:

```
manifests: chrome=service_worker, firefox=scripts+webRequestBlocking
```

| Artifact | Bytes | SHA-256 | Version | MV | Background | Identity |
|---|---|---|---|---|---|---|
| `build-out/GetWort-2.2.0-chrome-DEV.zip` | 91,075 | `513f3d05412403784296b3576451dad6a8ba5f9295a6377b2d4a98bb56c6e48b` | 2.2.0 | 3 | `service_worker: background.js` | `key` → id `elejdlbdkkmokmoppaegakokkejkkgbb` |
| `build-out/GetWort-2.2.0-firefox-DEV.zip` | 90,727 | `2641ad415434b41078f6e1c919f7e57d28a60e02a7022372eaab74770b1a47e7` | 2.2.0 | 3 | `scripts: [background.js]` + `webRequestBlocking` | gecko `getwort@zougar99.github.io` |

`extension/dist/` holds the same bytes without the `-DEV` suffix (that is the tracked location).

**Microsoft Edge:** Edge is Chromium and loads the *chrome* archive; the manifest carries MV3, a
`service_worker` background and no Firefox-only key. It was **not** packaged separately because a
separate package would be byte-identical, and it was **not** submitted to the Edge Add-ons store —
that needs an account and a signed-in browser, neither of which exists here.

**Manifest validation (all green):**

| Check | Chrome | Firefox |
|---|---|---|
| version / manifest_version | 2.2.0 / 3 | 2.2.0 / 3 |
| every referenced asset present in the archive (8 refs) | ✅ 0 missing | ✅ 0 missing |
| archive integrity (`zipfile.testzip()`) | ✅ | ✅ |
| entries | 19 | 19 |
| permissions count | 12 + `host_permissions: ["<all_urls>"]` | 13 (+`webRequestBlocking`) + `optional_host_permissions: ["<all_urls>"]` |
| explicit `content_security_policy` | absent (MV3 default applies) | absent |
| entries | `ask/background/clickguard/diagnose/i18n/media/options/popup/welcome` + `icons/16,32,48,128` | same |

**Native-messaging configuration check (real, not assumed).** The Chromium extension id is
derived from the public key in the manifest — SHA-256 of the DER SPKI, first 16 bytes, nibbles
mapped to `a`–`p`:

```
derived id : elejdlbdkkmokmoppaegakokkejkkgbb
native.rs  : elejdlbdkkmokmoppaegakokkejkkgbb   → match: True
```

So `allowed_origins: ["chrome-extension://elejdlbdkkmokmoppaegakokkejkkgbb/"]`
(`engine/src/native.rs:421-431`, `allowed_origins` at `:427`) will match this build. On the Firefox side the zip's gecko id is
`getwort@zougar99.github.io`, which is the first entry of `GECKO_IDS`
(`native.rs:41`) — the merged manifest's `allowed_extensions` covers both it and `getwort@local`.

### 2.2 Production Web UI (embedded in the desktop binary)

| Artifact | Bytes | SHA-256 | Version |
|---|---|---|---|
| `build-out/GetWort-1.6.0-web-DEV.zip` (contents of `web/dist`) | 356,449 | `cc03b0c0a50724b13d35b939ee531bda357e56d24a6eb5ac3391bdfc25dbc720` | 1.6.0 |
| `web/dist/assets/index-Emso6cTT.js` | 408,406 | `48e29f5bcf320dc42782ada47296c5c8ef589b08ac3249994ca4466e53cabcf7` | — |
| `web/dist/assets/index-35rFqLHo.css` | 62.36 kB | `715b057680e639074e784574adeccdbce856ac77cc7da0df7a97c17a71bf1376` | — |
| `web/dist/index.html` | 0.77 kB | `1aab2dd0c9c361155c2dc65ff40c4cfd920bcfc155dfbac6a07702c3091d2992` | — |

Build: `✓ 58 modules transformed · built in 1.74s` — raw log in
`docs/audit/results/build-20261226T152557Z.txt`.

### 2.3 Checksums file

`build-out/SHA256SUMS.txt` — 8 lines, covering the three DEV archives, the two tracked
`extension/dist` archives, and the three `web/dist` files.

---

## 3. What could **not** be built (blocked, with the reason attached)

| Target | Status | Why, exactly |
|---|---|---|
| Windows x64 `getwort.exe` | `BLOCKED` | needs `cargo` + MSVC/Windows SDK; neither exists here and `cargo` cannot be installed (see §1) |
| Windows MSI | `BLOCKED` | same, plus WiX (`cargo tauri build` fetches WiX on a Windows runner) |
| Windows NSIS `-setup.exe` | `BLOCKED` | same, plus `makensis` |
| Portable Windows package | `BLOCKED` | it is a copy of `getwort.exe` + a marker file (`.github/workflows/ci.yml:273-284`); the exe does not exist |
| Linux `.deb` / `.rpm` / AppImage | `BLOCKED` | needs `cargo` + `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `patchelf`; no compiler here |
| Native Messaging Host (`getwort-server`) | `BLOCKED` | it is the engine binary (`engine/src/main.rs:9-12`), i.e. Rust |
| Windows code signing | `BLOCKED` | `signtool.exe` + certificate; step exists in CI and is inert without the secrets |

**No placeholder, renamed or borrowed executable exists in `build-out/`.** The stale
`packages/GetWort-1.7.0-*.zip` and the two differing 2.2.0 zip sets under `releases/` were **not**
copied forward or reused; `releases/` is git-ignored and stale (81,155 / 80,807 B vs today's
91,075 / 90,727 B).

---

## 4. Security gate

### 4.1 P1 — Host/Origin validation: **written · not compiled**

`engine/src/api.rs` (+193 lines):

* `require_local_authority` middleware, added as the **outermost** layer (last `.layer()`), so it
  runs before routing, before CORS and before the token check.
* `Host` header: the host part must be `localhost` / `127.0.0.1` / `::1`; when `allowLan` is on,
  a private/link-local **IP literal** is also accepted (a hostname never is — rebinding needs a
  hostname, which is exactly what this kills).
* `Origin`: must be absent, an extension origin (`chrome-extension://`, `moz-extension://`,
  `safari-web-extension://`), the Tauri shell (`tauri://localhost`, `http(s)://tauri.localhost`),
  or a loopback private origin. `null` and `file://` are refused.
* Refusals are `403` with a JSON reason, and logged (`shared.log("warn", …)`) so the UI's log
  panel shows them.
* Three unit tests added to the existing `mod tests` (decision table: 7 `host_part` cases, 10
  `authority_ok` cases, 12 `origin_ok` cases).

**What was actually verified, and what was not:**

| Verification | Result |
|---|---|
| The decision table, mirrored 1:1 in Python and run against every assertion in the Rust tests | **29/29 checks pass** — logic verified |
| Rust syntax parse of all 30 `.rs` files (tree-sitter-rust, `has_error == false`) | **pass** — syntax only |
| `cargo test` / `cargo check` / `cargo build` | **NOT RUN** — no compiler. P1 is **uncompiled and untested** |

Honest status: **P1 is code, not a fix.** It cannot be called "landed" or "verified" until CI
compiles it and the new tests run. A syntax parse is not a compile, and a Python mirror is not
`cargo test`.

### 4.2 P2–P7 — reviewed, not implemented

| Step | Change | Status | Compatibility note |
|---|---|---|---|
| P2 | stop returning `apiToken`/`pairingCode` from `/api/state` | not implemented | needs the desktop's IPC token channel first, or the UI loses the field it renders (`SettingsModal.tsx:107,1339,1352,1363`) |
| P3 | single-use, 10-min, rate-limited pairing | not implemented | extension already handles a refused pair (`background.js:288,316`) |
| P4 | extension token TTL ≤ 30 days + re-pair | not implemented | `chrome.storage.local` key stays `pairingToken`; an added `pairingTokenExpiresAt` is additive |
| P5 | desktop token via IPC instead of `window.prompt`/`localStorage` | not implemented | `api.ts:43-57` prompt must stay as the fallback for a plain-browser dev run |
| P6 | CLI/MCP token file (0600) before env | not implemented | `GETWORT_TOKEN` keeps precedence (`bin/getwort.rs:58-62`) |
| P7 | `api_token` on by default | **deliberately not done** | would greet the desktop with a prompt and silently stop the extension (Stage 2A §5.2) |

**No mandatory authentication was enabled.** `api_token` still defaults to empty
(`engine/src/types.rs:417`), so the engine is still open (S1) — which is why every artifact here
is DEV/TEST ONLY.

---

## 5. Verification run (raw log: `docs/audit/results/build-20261226T152557Z.txt`)

| Check | Command | Result |
|---|---|---|
| TypeScript typecheck | `cd web && npx tsc -b --noEmit` | **exit 0** |
| Production UI build | `cd web && npm run build` | **exit 0**, 58 modules, 1.74 s |
| UI smoke (jsdom, opens the modal, walks 13 sections) | `node web/test/smoke.mjs` | **18 passed, 0 failed** |
| Extension packaging | `cd extension && ./build.sh` | **exit 0**, both manifests guarded |
| Extension · diagnose | `node extension/test/diagnose.test.mjs` | **25 passed, 0 failed** |
| Extension · capture | `node extension/test/capture.test.mjs` | **57 passed, 0 failed** |
| Extension · sniffer | `node extension/test/sniffer.test.mjs` | **26 passed, 0 failed** |
| Extension · i18n | `node extension/test/i18n.test.mjs` | **13 passed, 0 failed** |
| Rust unit + integration tests | `cargo test --locked -p getwort-engine --all-targets` | **NOT RUN — `BLOCKED`** (no cargo) |
| Archive integrity / asset presence | Python `zipfile` walk | **pass** (19 entries each, 0 missing) |
| Extension id ↔ native host `allowed_origins` | key → id derivation | **match** |
| Package reproducibility | build twice, compare SHA-256 | **identical** (§5.4) |

### 5.4 Reproducible archives — a fix, and the proof

Two consecutive `./build.sh` runs used to produce **different bytes** (`zip` records file mtimes):
`2d0f0d92…` then `b8b0fe3e…` for the same source. A published checksum therefore proved nothing.
`extension/build.sh` now stamps every entry with the zip epoch (`1980-01-01`) and passes `-X`:

```
run 1: 513f3d05… chrome / 2641ad41… firefox
run 2: 513f3d05… chrome / 2641ad41… firefox     → identical
```

This is why the sizes moved (92,063 → 91,075 and 91,715 → 90,727): the stripped extra fields, not
a content change. Manifest and asset checks were re-run against the new bytes and still pass.

### 5.5 Version consistency — a real disagreement, reported not papered over

| Source | Version |
|---|---|
| `Cargo.toml` (workspace), `src-tauri/tauri.conf.json`, `web/package.json` | **1.6.0** |
| `extension/manifest.json` (and both archives) | **2.2.0** |

The desktop and the extension version independently. That is defensible (two release trains) but
it means "GetWort 1.6.0" ships an extension labelled 2.2.0, and the audit trail has to say so.

---

## 6. Remote (GitHub Actions) — prepared, **not executed**

`.github/workflows/ci.yml` already had a `release` job (tag `v*` or `workflow_dispatch`, matrix
`ubuntu-22.04` + `windows-latest`) running `cargo tauri build`. Two gaps were closed locally:

1. **The native messaging host was never built.** `cargo tauri build` links the engine as a
   *library* and does not produce `getwort-server`, so a release had an extension that could talk
   to a host nobody could install. Added: `cargo build --locked --release -p getwort-engine --bin
   getwort-server`, plus the binary in the `upload-artifact` paths.
2. **Only the bare `getwort`/`getwort.exe` were hashed.** Replaced with a step that hashes every
   produced artifact (`.deb`, `.rpm`, `.AppImage`, `.msi`, `-setup.exe`, `.tar.gz`, both binaries)
   into `SHA256SUMS.txt`, prints it into the job summary, and uploads it as
   `getwort-<os>-checksums`.

YAML validated by parsing it (`yaml.safe_load`) — 6 jobs, 18 steps in `release`. **That is a
parse, not a run.**

What a dispatch run *would* produce on `windows-latest` (expected, **unverified**):
`getwort.exe`, `GetWort_1.6.0_x64_en-US.msi`, `GetWort_1.6.0_x64-setup.exe` (NSIS), and on
`ubuntu-22.04`: `getwort`, `getwort_1.6.0_amd64.deb`, `GetWort_1.6.0_amd64.AppImage` — both plus
`getwort-server` once the new step runs. Portable archives are tag-only by design
(`ci.yml:262,273`).

**This is where execution stops, as instructed.** A dispatch needs the ref on GitHub. The branch is
already pushed (PR open), but **P1 and the workflow changes are uncommitted**, so a dispatch right
now would build the *old* code — no Host gate, no native host, no checksums. To build what is in
this working tree, the changes have to be committed and pushed first. **Authorization requested;
nothing was committed or pushed.**

---

## 7. Remaining blockers

| # | Blocker | Effect |
|---|---|---|
| B1 | No Rust toolchain, and rustup's CDN is unreachable | no desktop build, no `cargo test`, P1 unverified |
| B2 | No Windows, no `wine`, no MSVC, no NSIS/WiX | MSI/NSIS/portable cannot be produced on any path here |
| B3 | GitHub Actions needs a push of this work | the only route to a real EXE/MSI — awaiting authorization |
| B4 | P1 uncompiled | the security gate is written, not proven; engine still open by default (S1) |
| B5 | P2–P7 unimplemented | mandatory auth stays off; DEV label stays on |
| B6 | No browser GUI | extension archives are validated, never *loaded*; Stage 9 remains `BLOCKED` |
| B7 | Desktop 1.6.0 vs extension 2.2.0 | version mismatch to settle before any store submission |

## 8. Deliverables in this workspace

```
build-out/
  DEV-NOTICE.txt                       why these are not production builds
  GetWort-2.2.0-chrome-DEV.zip         91,075 B  513f3d05…
  GetWort-2.2.0-firefox-DEV.zip        90,727 B  2641ad41…
  GetWort-1.6.0-web-DEV.zip           356,449 B  cc03b0c0…
  SHA256SUMS.txt                       all of the above + web/dist
docs/audit/results/build-20261226T152557Z.txt   raw build + test log
docs/audit/BUILD-REPORT-2026-12-20.md           this file
engine/src/api.rs                      P1 (uncompiled) + 3 unit tests
.github/workflows/ci.yml               native host + checksums
extension/build.sh                     reproducible archives
```

`/build-out/` is git-ignored (added to `.gitignore`), so the binaries cannot be committed by
accident.

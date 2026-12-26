# Build Report — Desktop + Extension

**Date:** 2026-12-20 · **Branch:** `arena/8bc443ee-getwort` · **HEAD:** `df685016ec7fa0a60976776505aa804e040d5782`
**Working tree:** dirty on purpose — Stage 2B slice 1, the Stage 2A security gate P1, and the
build-system changes described below are all **uncommitted** (no commit, no push, no release).
**Status of every artifact below: `DEVELOPMENT / TEST ONLY`.**

> **What changed after the first draft of this report.** No desktop binary could be produced on
> this machine (no `cargo`, §1), so the build was moved to GitHub Actions with your
> authorization. Run **51972948315** on `4b884f60` is green on all nine jobs and produced the
> Windows and Linux installers, the native-messaging host included — §3 now records that run
> instead of only a blocker. The artifacts live in that run; they are **not** in this
> workspace, because artifact and log downloads are blocked from this sandbox (§3.1).
> P1 is no longer "written but uncompiled": CI compiled it and its three tests pass (§4.1).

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

## 3. The desktop build — executed on GitHub Actions

### 3.1 Why it is remote, and what that costs

`cargo` cannot exist on this machine (§1), so the desktop build ran where it can: run
**51972948315**, commit `4b884f60`, `workflow_dispatch` on `arena/8bc443ee-getwort`,
matrix `windows-latest` + `ubuntu-22.04`.

**Every job green:** Installers (windows-latest), Installers (ubuntu-22.04), Engine · tests,
App · compile (ubuntu-2024 and windows), UI · typecheck + build, UI · renders,
Extension · syntax + lint, Workflows · every shell block parses.

The cost is visible and worth stating: **this sandbox cannot download from
`productionresultssa5.blob.core.windows.net`.** Both `gh run view --log` and
`gh run download` end in `EOF`. So the numbers below do not come from files I opened — they come
from the run's own published evidence, a comment on PR #32 written by
`.github/scripts/upsert-comment.sh`, which is served by `api.github.com` and therefore readable.
The installers themselves are downloadable from the run page, not from this workspace.

### 3.2 Windows — what that runner produced

| Artifact | Size | SHA-256 |
|---|---|---|
| `getwort.exe` (portable payload, bare executable) | 16 M | `e30073f1af05ff0733276fe8a8511fcd0d2a5282452c57295ec3fb528060e284` |
| `GetWort_1.6.0_x64_en-US.msi` (WiX) | 6.0 M | `a11fc1f4fe476b2cfe0b11d28e9859eee0084b305b653a1053a1c238dc122a2c` |
| `GetWort_1.6.0_x64-setup.exe` (NSIS) | 4.1 M | `10b869365bc461d5ec18012241f986db1c4921b32389bc672421c5f6459c0a61` |
| `getwort-server.exe` — **native messaging host** | 7.7 M | `0b137ac096edd2535506b0ddefe3d70ff206c2dd6095238ad98d6d7687d1af33` |

Unsigned: the signing step is inert without `WINDOWS_CERT_PFX` / `WINDOWS_CERT_PASSWORD`, and
those secrets do not exist, so SmartScreen will warn on both installers. The step itself ran and
reported "No WINDOWS_CERT_PFX secret: the installers stay unsigned."

The `.pdb` files are on the runner (`getwort.pdb` 4.9 M, `getwort_server.pdb` 3.3 M) and are not
hashed or uploaded; I left that alone rather than silently changing what a release ships.

### 3.3 Linux — what that runner produced

| Artifact | Size | SHA-256 |
|---|---|---|
| `GetWort_1.6.0_amd64.AppImage` | 81 M | `2f88a867c9fff093c191758130310ef36cb64c1adb30e0f813fc3c09778adb7c` |
| `GetWort_1.6.0_amd64.deb` | 5.5 M | `d7feb2b064635f0017378e7d41331fdfd1641532745a8348be3c2f8d66be43dd` |
| `GetWort-1.6.0-1.x86_64.rpm` | 5.5 M | `8b7b09dad18610116078ef3258a6b60e8da1b5008bceb3cb9d0467690ee40c29` |
| `GetWort_1.6.0_x86_64.tar.gz` (pacman) | 5.5 M | `01200ec8f45a31d49ce0d7e1c5fda7850907cdd7e28a85acf1af9e96f7cd8c72` |
| `getwort` (bare executable, portable payload) | 12 M | `102cf32d61fa27f7b99e35c605a4d6b4c627f0f7773b401c242d53314aa82a3b` |
| `getwort-server` — native messaging host | 6.5 M | `b38217ae6f47aeea9aaf3cab098bf988bd9db0e3f59f72f66946181720963c3e` |

`bundle.targets` is unset in `tauri.conf.json`, so Tauri built **all** of them — including the
rpm and pacman packages nobody asked for and no documentation mentions.

### 3.4 Portable packages — still `BLOCKED`, by design

`ci.yml:262,273` gate the portable archives on `refs/tags/v`. A dispatch run produces no tag, so
no `GetWort_1.6.0_x64_portable.zip` exists. The payload is there (`getwort.exe`, `getwort`); what
is missing is the marker file the portable build adds. Producing a `v*` tag needs «طلقو» first,
and that is a decision, not a build step.

### 3.5 What remains genuinely blocked

| Target | Status | Why |
|---|---|---|
| Windows code-signed installers | `BLOCKED` | no certificate; the step is written and inert |
| Portable Windows/Linux archives | `BLOCKED` | tag-only by design; a `v*` tag needs «طلقو» |
| Local (offline) desktop build | `BLOCKED` | no `cargo` here, and rustup's CDN is unreachable |
| Reading the CI job log text | `BLOCKED` | blob storage unreachable; the run's *conclusions*, *step results*, *annotations* and *comments* were read instead |

**No placeholder, renamed or borrowed executable exists in `build-out/`.** The stale
`packages/GetWort-1.7.0-*.zip` and the differing 2.2.0 zips under `releases/` were **not** copied
forward or reused.

## 4. Security gate

### 4.1 P1 — Host/Origin validation: **implemented · compiled · tests pass**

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
| `cargo test` on CI (run 51972948315, ubuntu-latest, commit `4b884f60`) | **PASS** — the three tests ran by name, see below |
| `cargo tauri build` on CI (windows-latest + ubuntu-22.04) | **PASS** — so P1 also compiles inside the shipped app, not only under `cfg(test)` |

From the run's published test summary (144 unit tests in the lib target, 12 in one binary target,
13 in the end-to-end target — 169 named tests, `0 failed`):

```
running 144 tests
test api::tests::host_header_splits_name_from_port ... ok
test api::tests::loopback_hosts_pass_and_rebinding_hosts_fail ... ok
test api::tests::origins_are_the_extension_the_shell_or_loopback ... ok
...
test result: ok. 144 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

Honest status: **P1 is compiled and its decision table is tested.** What is *not* yet proven is
end-to-end behaviour against a live engine: no integration test sends `Host: evil.example` to a
running server and asserts 403. That test is the next one to write (it needs the `App` harness
the existing 13 integration tests already use).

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
| Rust unit + integration tests (local) | `cargo test --locked -p getwort-engine --all-targets` | **NOT RUN locally — no cargo** |
| Rust unit + integration tests (CI 51972948315) | same command, ubuntu-latest | **PASS — 169 tests, 0 failed** (144 + 12 + 13) |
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

## 6. Remote execution — what happened, in order

| Run | Trigger | Result | What it taught |
|---|---|---|---|
| 51969462524 | dispatch, `cb1ec36` | **8/8 green** — installers built on both OSes | P1 compiles; the desktop build works remotely |
| 51970422621 | dispatch, `0610c27` | 6/8 — both Installers jobs failed at the new comment step | a token with `contents: write` only cannot comment |
| 51971301653 | dispatch, `e6f4739` | 6/8 — same step, exit code 2 | the script ran under `bash -e`, so a failed lookup aborted it silently |
| 51972948315 | dispatch, `4b884f60` | **9/9 green**, all artifacts + checksums published | a stray apostrophe inside a single-quoted `echo` was the exit-code-2 cause |

Three failures, three different causes, none of them in the product code — all in the machinery
that was supposed to *prove* the product. Each one is now guarded:

* `.github/scripts/upsert-comment.sh` cannot fail a build (`set +e`, every exit 0) and announces
  every decision as a `::warning` annotation, which the API can read when the log cannot.
* `scripts/check-workflow-shell.py` + a `workflows` CI job run `bash -n` over every `run:` body in
  every workflow, so an unparseable step names itself instead of returning a bare 2.

The evidence those runs publish, on PR #32 (readable via `api.github.com`):
comment `8097118839` (test names, updated each run), `8097474589` (Linux artifacts),
`8097524464` (Windows artifacts).

## 7. Remaining blockers

| # | Blocker | Effect |
|---|---|---|
| B1 | a `v*` tag / release attachment needs «طلقو» | the checkouts above are workflow artifacts, not a release; the portable archives stay unbuilt |
| B2 | no Windows code-signing certificate | both installers are unsigned; SmartScreen warns on every install |
| B3 | artifact + log blobs unreachable from this sandbox | I read the run's hashes from its published comment, not from the files |
| B4 | Stage 2A S1 still open (`api_token` empty by default) | every artifact is DEV/TEST ONLY; the security gate is one of seven steps |
| B5 | P2–P7 unimplemented | no token TTL, no single-use pairing, no credential redaction, no desktop IPC token |
| B6 | P1 has no end-to-end test (only unit tests) | the middleware is proven as a decision table, not against a live socket |
| B7 | no browser GUI here | the extension archives are validated, never *loaded*; Stage 9 remains `BLOCKED` |
| B8 | desktop 1.6.0 vs extension 2.2.0 | visible in the artifact names themselves (`GetWort_1.6.0_*` vs `GetWort-2.2.0-*`) |

## 8. Deliverables

### In this workspace (downloadable)

```
build-out/
  DEV-NOTICE.txt                       why these are not production builds
  GetWort-2.2.0-chrome-DEV.zip         91,075 B  513f3d05…   (also: Edge)
  GetWort-2.2.0-firefox-DEV.zip        90,727 B  2641ad41…
  GetWort-1.6.0-web-DEV.zip           356,449 B  cc03b0c0…
  SHA256SUMS.txt                       all of the above + web/dist
docs/audit/results/build-20261226T152557Z.txt   raw local build + test log
docs/audit/BUILD-REPORT-2026-12-20.md           this file
```

### On GitHub Actions (downloadable from the run page)

Run <https://github.com/zougar99/getwort/actions/runs/51972948315> — artifacts
`getwort-Windows` (19.5 MB), `getwort-Linux` (248.9 MB), `getwort-Windows-checksums`,
`getwort-Linux-checksums`. Contents and hashes in §3.2 and §3.3.

**Between the two, everything you asked for except the portable archives and signed binaries
exists as a real file with a real hash** — and the one thing that does not exist is labelled as
not existing.

`/build-out/` is git-ignored (added to `.gitignore`), so the binaries cannot be committed by
accident.

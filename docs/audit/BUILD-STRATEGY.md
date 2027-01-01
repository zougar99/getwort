# Build Strategy — environments, artifacts, evidence

This file records what GetWort can build **today**, what it took to make each artifact verifiable,
and what must be true before anything is called a release. Everything in §1 is a run, not a plan.

---

## 1. What already builds (evidence)

**Run 51972948315**, commit `4b884f60`, `workflow_dispatch` on `arena/8bc443ee-getwort`,
matrix `windows-latest` + `ubuntu-22.04`. **All nine jobs green.**

| Artifact | Where | Size | SHA-256 |
|---|---|---|---|
| `getwort.exe` | `getwort-Windows` | 16 M | `e30073f1af05ff0733276fe8a8511fcd0d2a5282452c57295ec3fb528060e284` |
| `GetWort_1.6.0_x64_en-US.msi` (WiX) | `getwort-Windows` | 6.0 M | `a11fc1f4fe476b2cfe0b11d28e9859eee0084b305b653a1053a1c238dc122a2c` |
| `GetWort_1.6.0_x64-setup.exe` (NSIS) | `getwort-Windows` | 4.1 M | `10b869365bc461d5ec18012241f986db1c4921b32389bc672421c5f6459c0a61` |
| `getwort-server.exe` (native host) | `getwort-Windows` | 7.7 M | `0b137ac096edd2535506b0ddefe3d70ff206c2dd6095238ad98d6d7687d1af33` |
| `GetWort_1.6.0_amd64.AppImage` | `getwort-Linux` | 81 M | `2f88a867c9fff093c191758130310ef36cb64c1adb30e0f813fc3c09778adb7c` |
| `GetWort_1.6.0_amd64.deb` | `getwort-Linux` | 5.5 M | `d7feb2b064635f0017378e7d41331fdfd1641532745a8348be3c2f8d66be43dd` |
| `GetWort-1.6.0-1.x86_64.rpm` | `getwort-Linux` | 5.5 M | `8b7b09dad18610116078ef3258a6b60e8da1b5008bceb3cb9d0467690ee40c29` |
| `GetWort_1.6.0_x86_64.tar.gz` (pacman) | `getwort-Linux` | 5.5 M | `01200ec8f45a31d49ce0d7e1c5fda7850907cdd7e28a85acf1af9e96f7cd8c72` |
| `getwort` (bare) | `getwort-Linux` | 12 M | `102cf32d61fa27f7b99e35c605a4d6b4c627f0f7773b401c242d53314aa82a3b` |
| `getwort-server` (native host) | `getwort-Linux` | 6.5 M | `b38217ae6f47aeea9aaf3cab098bf988bd9db0e3f59f72f66946181720963c3e` |
| Chrome/Edge zip (local, reproducible) | `build-out/`, `extension/dist/` | 91,075 B | `513f3d05412403784296b3576451dad6a8ba5f9295a6377b2d4a98bb56c6e48b` |
| Firefox zip (local, reproducible) | same | 90,727 B | `2641ad415434b41078f6e1c919f7e57d28a60e02a7022372eaab74770b1a47e7` |

**Portable archives do not exist**: they are gated on `refs/tags/v` (`ci.yml:262,273`) and no tag has
been made — a tag needs «طلقو». The payload is there (`getwort.exe`, `getwort`); only the marker file
and the naming step are missing.

---

## 2. Environments, per target

| Target | Runner | Needs | Status |
|---|---|---|---|
| Windows exe | `windows-latest` | rust (MSVC), Node 22 (`npm ci`) | ✅ run 51972948315 |
| Windows MSI | `windows-latest` | WiX (fetched by `cargo tauri build`) | ✅ |
| Windows NSIS | `windows-latest` | NSIS (fetched) | ✅ |
| Windows signing | `windows-latest` | `WINDOWS_CERT_PFX` + `WINDOWS_CERT_PASSWORD` secrets | ⏸ inert without a certificate |
| Native host (both) | any | `cargo build -p getwort-engine --bin getwort-server` | ✅ added to CI in this stage |
| Linux deb/rpm/AppImage/pacman | `ubuntu-22.04` | `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf` | ✅ |
| macOS app/dmg | `macos-latest` | Xcode CLT + signing identity | ✖ never attempted (`tauri.conf.json` targets include it, CI matrix does not) |
| Extension zips | any with Node + `zip` | `extension/build.sh` | ✅ local, reproducible |
| Extension e2e | a browser | Playwright + Chromium/Firefox | ⏸ `BLOCKED` here |
| Engine tests | any with rust | `cargo test --locked -p getwort-engine --all-targets` | ✅ 169 tests on CI |
| Desktop runtime | a GUI | — | ⏸ `BLOCKED` here |

**macOS is the honest gap in the matrix.** GetWort's `tauri.conf.json` has no `bundle.targets` key, so
Tauri builds the platform default — which on macOS would be `.app`/`.dmg` — but the CI matrix has no
`macos-latest` entry and nothing has ever verified a macOS build. (Prism, in contrast, lists all seven
targets explicitly, including `app` and `dmg`.)

---

## 3. CI design (current, and what this stage added)

```
ci.yml
├─ engine        cargo test --all-targets          → publishes test names as a PR comment
├─ app           cargo check  (ubuntu + windows)
├─ workflows     bash -n over every run: body      ← new: catches unparseable steps
├─ web           tsc -b && vite build, dist committed-check
├─ extension     syntax, sniffer/capture/diagnose tests, build archives, web-ext lint
├─ ui-smoke      build the bundle, open every settings section in jsdom
└─ release       (tag v* or dispatch) cargo tauri build + native host + checksums + artifacts
```

Added in this stage, each because a run failed without it:

1. **`Build the native messaging host`** — `cargo tauri build` links the engine as a library and never
   produces `getwort-server`; without it a release shipped an extension that could talk to a host
   nobody could install.
2. **`SHA256SUMS` for every artifact** (incl. `.deb/.rpm/.AppImage/.msi/-setup.exe`, both binaries),
   published as an artifact **and** as a PR comment — because blob storage is unreachable from some
   networks, while `api.github.com` is not.
3. **`scripts/check-workflow-shell.py`** + the `workflows` job — a step with a shell syntax error dies
   with "exit code 2" and no message.
4. **`upsert-comment.sh`** — one comment per marker, edited in place, never able to fail a build.

---

## 4. Reproducibility

**Extension archives are now byte-reproducible.** `zip` was recording file mtimes, so two builds of
the same tree hashed differently (`2d0f0d92…` → `b8b0fe3e…`) and a published checksum proved nothing.
`extension/build.sh` stamps every entry with the zip epoch and passes `-X`:

```
run 1  513f3d05… / 2641ad41…
run 2  513f3d05… / 2641ad41…   identical
```

**Desktop binaries are not claimed reproducible.** No `--remap-path-prefix`, no pinned toolchain in
CI, no reproducible-build flag; two runs would differ. Do not publish a claim that they match.

---

## 5. Versioning — the one thing to settle before any store submission

| Source | Version |
|---|---|
| `Cargo.toml` workspace · `tauri.conf.json` · `web/package.json` · `extension/manifest.json` | **1.6.0** |

**Resolved.** This table used to read 1.6.0 for the desktop and 2.2.0 for the extension, and the
artifact names advertised the mismatch (`GetWort_1.6.0_x64_en-US.msi` next to
`GetWort-2.2.0-chrome.zip`). `scripts/check-version.py` now fails the build unless every copy —
including the `getwort-*` entries in `Cargo.lock` and the archive names in `extension/dist` —
agrees with `Cargo.toml`, and `--set` changes them together. Which number a release carries is
still a release decision (#45); having two of them at once is no longer possible.

---

## 6. Release gate (what "release" will require)

A green build is not a release. Before any `v*` tag or attachment — and the tag itself needs «طلقو»:

| Requirement | Today |
|---|---|
| signed Windows installers | ✖ no certificate |
| signed update manifest (`latest.json`) | ✖ no updater plugin |
| `SHA256SUMS` next to the artifacts | ✅ produced by CI (as an artifact + comment) |
| `THIRD_PARTY.md` | ✖ absent (Prism generates one) |
| licence inside every extension archive | ✖ (19 entries, no `LICENSE`) |
| version consistency | ✖ 1.6.0 vs 2.2.0 |
| macOS artifacts | ✖ never built |
| Stage 10 security items (P2–P7) | ✖ only P1 done |
| DEV/TEST-ONLY label removed | only after the above; until then every artifact keeps it |

---

## 7. What the next build should change

1. ~~**Stamp one version** through `build.sh`, `tauri.conf.json` and the artifact names.~~
   **Done** — `scripts/check-version.py` (commit `0530146`, CI step "One version, or no build"):
   `Cargo.toml` is the source and the extension, the Tauri config, `package.json`, `Cargo.lock` and
   the archive names are checked against it. The extension is 1.6.0 like everything else;
   `--set X.Y.Z` rewrites every copy at once. See §5.
2. **Add macOS to the release matrix** (or delete the targets from `tauri.conf.json` so the intent and
   the CI agree).
3. **Bundle the licences**: `LICENSE` + a generated `THIRD_PARTY.md` inside each installer and each
   zip.
4. **Sign**: the step exists; the secret is the only missing piece.
5. **Attach the extension zips to the same run** as the installers, so one run yields one coherent
   set with one `SHA256SUMS`.

None of these needs an architecture change; they are all release discipline.

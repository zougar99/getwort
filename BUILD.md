# BUILD — getting a GetWort you can actually run

The last published release is **v1.0.2** (app 1.0.2, extension 1.3.1). The source
in this branch is **1.6.0 / 1.8.1**, and none of the fixes below are inside that
installer. Two differences matter more than the rest: a release whose only
releases were marked pre-release answered `404` to the update check, and the
extension cancelled the browser's copy of a download *before* asking the app
whether it wanted it.

## Offline builds (Rust)

`vendor.sh setup` creates `.cargo/config.toml` (not committed) that replaces
crates.io with a `vendor/` directory which is **not** in git. On a fresh
clone, run this once before any offline cargo command:

```bash
tools/vendor/vendor.sh setup
```

then use `--locked --offline` as usual. Verification, regeneration, recovery
and the durable vendor backup are documented in
[docs/offline-vendor.md](docs/offline-vendor.md).

Pick a path.

---

## A. GitHub Actions — nothing to install, needs billing

`.github/workflows/ci.yml` already builds installers **on a tag**:

```yaml
on:
  push:
    tags: ['v*']        # → package job
  workflow_dispatch:     # → same, by hand
```

1. Settings → **Billing & plans**: clear the failed payment / raise the spending
   limit. While it is blocked every job fails before it starts with
   *"The job was not started because recent account payments have failed…"*.
2. Tag the release:

```bash
git tag v1.6.0 && git push origin v1.6.0 && gh run watch
```

3. When the `package` job finishes, the **release assets** are
   `GetWort_1.6.0_x64-setup.exe`, `.msi`, `GetWort_1.6.0_amd64.AppImage`,
   `.deb`, and the extension zips.
4. Publish it as the latest release, or the update check points at `v1.0.2`:

```bash
gh release edit v1.6.0 -R zougar99/getwort --draft=false --prerelease=false --latest
```

> A release marked **pre-release** is invisible to `/releases/latest`. That is
> exactly why "Check now" used to answer 404.

## B. Build on Windows — no CI, no billing

Once, for the toolchain:

```powershell
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools   # "Desktop development with C++"
# Rust 1.83+ is required (check: rustc --version)
cargo install tauri-cli --version "^2" --locked
```

Every build wants WebView2: it ships with Windows 11 and current Windows 10;
otherwise install the Evergreen Runtime from Microsoft.

Then, from the repository root:

```powershell
cargo tauri build
```

Output:

```
src-tauri\target\release\bundle\nsis\GetWort_1.6.0_x64-setup.exe
src-tauri\target\release\getwort.exe            # the app itself
```

## C. Extension alone — no Rust at all

The packaged build is already in the repository:

```
extension/dist/chrome/      → chrome://extensions → Developer mode → Load unpacked
extension/dist/firefox/     → about:debugging → This Firefox → Load Temporary Add-on
```

or build it fresh (needs `node` — not `zip`: the archives are written by
`extension/scripts/zip.mjs`, which sorts entries and pins timestamps so a rebuild
produces the same bytes):

```bash
npm ci                          # once, from the repository root
npm run build --workspace extension   # → extension/dist/GetWort-<version>-{chrome,firefox}.zip
# or, the old way, which is now a one-line wrapper:
cd extension && ./build.sh
```

The sources are TypeScript in `extension/src/`: `background.ts` is the MV3 service
worker (bundled with `lib/transport.ts`, `lib/settings.ts`, `lib/protocol.ts`),
the pages and content scripts are transpiled beside it, and `dist/{chrome,firefox}`
are the unpacked packages with their own generated manifests.

Pair the **same generation** of both halves. An old app with a new extension (or
the reverse) is a protocol mismatch that looks like a bug.

---

## After installing — the three things worth checking

| check | how | what it proves |
|---|---|---|
| does the app start? | `%TEMP%\getwort-startup.log` | one line per launch, plus `engine listening on …` |
| did it die? | `%TEMP%\getwort-crash.log` | the panic message |
| is the engine up? | `http://127.0.0.1:5178/api/health` | JSON with `"app":"getwort"` |
| where is it? | `<data>/ipc.json` | `{port, pid, version, tokenRequired}` |

`<data>` is `%APPDATA%\GetWort` on Windows, `~/.config/GetWort` on Linux — or
`<folder-of-exe>\data` in portable mode (a `getwort.portable` marker file next
to the executable, or `GETWORT_PORTABLE=1`).

## Known limits of a build from this branch

* **Not code-signed.** Windows SmartScreen will warn; *More info → Run anyway*.
  No signing key exists in the workflow, so this stays true until one is added.
* **What is proven, and where.** Every claim this branch makes is asserted by a CI
  job whose output is pasted into a pull-request comment, because artifacts expire:
  the engine's tests, both apps compiling on Ubuntu and Windows, the extension's
  six behaviour suites, the workflow files parsing, the Windows install → download →
  token → 401 → uninstall cycle, and a real browser loading the built package and
  talking to a real `getwort-host` (see §D). There is no macOS job and no signed
  release.
* **No torrents.** `/api/video` (yt-dlp) exists; a BitTorrent engine does not.
* **No single instance.** A second launch starts a second engine on the next
  free port. `tauri-plugin-single-instance` fixes it in three lines, but adding
  the dependency needs a `Cargo.lock` refresh, which needs this build.

## D. The browser test, by hand

Two programs, no browser first: if the host cannot start, this says why in seconds.

```bash
node extension/test/browser/host-ping.mjs        # builds nothing; uses target/release/getwort-host
```

It spawns the host with the argument a browser passes
(`chrome-extension://elejdlbdkkmokmoppaegakokkejkkgbb/`), writes a framed
`{"cmd":"ping"}`, and asserts the reply carries the engine's port. Run it while an
engine is up; `getwort-server` writes `api_token` in its data directory and the
host picks it up from there.

Then the whole thing in a browser — Playwright's Chromium, because branded Chrome
no longer honours `--load-extension`:

```bash
npm ci && npm run build --workspace extension
npm install --no-save playwright@1.49.1 && npx playwright install chromium
GETWORT_E2E_HEADFUL=1 GETWORT_ENGINE_PORT=5178 \
  node extension/test/browser/chrome-e2e.mjs
```

`e2e.json` and `popup.png` land next to the script. The e2e resolves the host
through the registry on Windows; on Linux it copies the *installed* manifest into
the profile as well, and on this account's Playwright build that was not enough —
a Chromium started with `--user-data-dir` reads hosts from the profile, and it
reported "Native host has exited" without ever running the manifest's `path`
(documented in `docs/ARCHITECTURE.md` §4b). The CI job therefore runs it on
`windows-latest`.

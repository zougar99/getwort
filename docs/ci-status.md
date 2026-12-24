# CI: what is blocked, why, and what was run instead

Raw annotation on all five jobs of run `51513102840`:

> The job was not started because recent account payments have failed or your
> spending limit needs to be increased. Please check the 'Billing & plans'
> section in your settings

Every job failed in **0–9 seconds** with that text. Nothing in the repository
caused it.

## Resolved: the repository is public now

`gh repo view zougar99/getwort --json isPrivate` → **`false`**. Public
repositories get free standard runners, and the five jobs started immediately:

```
Engine · tests               success   1m00s
UI · typecheck + build       success   0m22s
Extension · syntax + lint    success   0m19s
App · compile (windows)      success   1m44s
App · compile (ubuntu)       success   0m39s
```

This is the first time in the project's history that the Rust tree was
compiled at all, and the first time `cargo test` ran. **0 compile evidence →
compile evidence, from GitHub's own log.** What the test output says is not
quoted here because job logs are served from `*.blob.core.windows.net`, which
this sandbox cannot reach; the conclusion above comes from the Jobs API.

## The installer build found a real defect — mine

`cargo tauri build` runs `npm run build` through `beforeBuildCommand`, and the
Installers job had never installed node. It died **56 s in**, on the first
dispatch, with `tsc` missing. Fixed by adding `setup-node` + `npm ci` to that
job, plus a step that turns the first lines of `build.log` into annotations,
because a `workflow_dispatch` run has no pull request to comment on and the logs
are unreachable from here.

Second dispatch, run `51517937420`:

```
Installers (windows-latest): completed/success
Installers (ubuntu-22.04):   completed/success
```

## The artifacts

| Artifact | Size | Contents |
|---|---|---|
| `getwort-Windows` | 4.1 MB | `target/release/bundle/nsis/GetWort_1.6.0_x64-setup.exe` |
| `getwort-Linux` | 239 MB | `.deb` and `.AppImage` |

Run page: `https://github.com/zougar99/getwort/actions/runs/51517937420`
Artifact: `.../actions/runs/51517937420/artifacts/17741140690` (Windows)

Artifacts need a GitHub login and expire after 90 days. A release would not, and
this job already knows how to attach its files to one (`gh release upload` on a
`v*` tag) — it has never run, because no tag has been pushed since that step was
written. Attaching the installer to a release is a publishing decision, so it
waits for an explicit word.

**Unsigned.** There is no code-signing certificate, so Windows SmartScreen will
show "Windows protected your PC" on first run: *More info → Run anyway*.

## Reproduced locally as well (2 of 5 jobs)



`UI · typecheck + build`:

```
$ npm run typecheck
tsc -b --noEmit                                  (silent = no errors)

$ npm run build
dist/assets/index-B4CqXLMk.js   406.78 kB │ gzip: 119.07 kB
✓ built in 1.70s

$ git diff --exit-code --stat -- web/dist
(no output — the committed bundle matches a fresh build)
```

`Extension · syntax + lint`:

```
$ for f in extension/*.js; do node --check "$f"; done
ok  extension/background.js
ok  extension/clickguard.js
ok  extension/media.js
ok  extension/options.js
ok  extension/popup.js

$ node extension/test/sniffer.test.mjs
26 passed, 0 failed

$ npx web-ext@8 lint --source-dir extension/dist/firefox
errors 0 · notices 0 · warnings 0
```

That is every step of those two jobs, run here, green.



## What was not reproducible here (3 of 5 jobs)

| Job | Needs | State |
|---|---|---|
| `App · compile (ubuntu-latest)` | `cargo check -p getwort-app` | **PASS on GitHub** |
| `App · compile (windows-latest)` | the same, on Windows | **PASS on GitHub** |
| `Engine · tests` | `cargo test` | **PASS on GitHub** |

Those three need a toolchain, and this sandbox has neither `cargo` nor `rustc`.
They were the block for the whole project; they are now green, once.

## What is still unproven

A green `cargo test` is not a green download. Nothing here shows that a file
actually transfers, that a pause resumes, that the trailer and CRC path behaves,
or that the app starts on Windows with the right port. The installer is a
compile; the run is still somebody's first click.

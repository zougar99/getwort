# Building and running on Windows, without guessing

Two commands are all you need. Everything else on this page exists because
`cargo install tauri-cli` is **not** one of them.

```console
> npm install
> npm run build                     # writes web/dist — the app embeds it
> cargo run -p getwort-app          # the window
```

and, for the engine alone (UI + API on <http://127.0.0.1:5178>):

```console
> cargo run -p getwort-engine       # -> getwort-server, see default-run below
```

## Why the first command used to stop

```
error: `cargo run` could not determine which binary to run.
available binaries: getwort, getwort-server, mz1-bench
```

The engine crate holds three binaries: `getwort-server` (`src/main.rs`), the
`getwort` command-line client (`src/bin/getwort.rs`) and `mz1-bench`
(`src/bin/mz1-bench.rs`, the audit probe described in `docs/HYBRID.md`).
`cargo run -p <package>` refuses to choose between them.

It now has an answer (`engine/Cargo.toml`):

```toml
[package]
name = "getwort-engine"
default-run = "getwort-server"
```

The other two are still one flag away:

```console
> cargo run -p getwort-engine --bin getwort -- add https://example.com/big.iso
> cargo run -p getwort-engine --bin mz1-bench -- measure
```

## `tauri-cli` is only for the installers

`cargo install tauri-cli --version "^2" --locked` is needed by **one** thing: the
bundler that produces `.msi` / `.deb` / `.AppImage`. The application itself is a
normal Rust binary — `cargo run -p getwort-app` compiles it and opens the window.
`src-tauri/build.rs` (`tauri_build::build()`) does the code generation that the
CLI would otherwise wrap.

So if the install fails, you lose nothing but the installer:

```
error: error writing dependencies to
`C:\Users\…\AppData\Local\Temp\cargo-install61DNIf\release\build\parking_lot_core-…\build_script_build-….d`:
The system cannot find the path specified. (os error 3)
```

`os error 3` on Windows for a path inside `%TEMP%` is almost always one of three
things — and none of them is your code:

1. **Something is deleting `%TEMP%` while cargo writes into it.** Cleaners (CCleaner,
   "Storage Sense", some corporate agents) do exactly this during a long build.
2. **The short (8.3) name in the path** — `C:\Users\WERLIS~1\…` — stops resolving
   partway through the build. Enabling long paths helps:
   ```console
   > reg add "HKLM\SYSTEM\CurrentControlSet\Control\FileSystem" /v LongPathsEnabled /t REG_DWORD /d 1 /f
   ```
   (needs an administrator shell, then a reboot of the shell).
3. **The temp folder is not writable** (a redirected `TEMP` to a network share or a
   OneDrive-synced folder).

The workaround that addresses all three — a short, local, ASCII path:

```console
> mkdir C:\cb
> set TMP=C:\cb
> set TEMP=C:\cb
> set CARGO_TARGET_DIR=C:\cb\target
> cargo install tauri-cli --version "^2" --locked
```

If it still fails, skip it. Build the window with `cargo run -p getwort-app`, and
let CI produce the installers (`.github/workflows/ci.yml`, job `Installers`).

## Two things that look like errors and are not

**`warning: package serde v1.0.229 in Cargo.lock is yanked`.** That warning is
about `tauri-cli`'s own lockfile, not this repository's build. Our `Cargo.lock`
pins `serde` deliberately and CI builds with `--locked`; a yanked version still
resolves when it is already in the lock. Changing it is a separate decision, not a
fix for a failing build.

**A missing `web/dist`.** `tauri::generate_context!()` embeds the folder named by
`frontendDist` (`../web/dist`) **at compile time**, so a fresh clone that never ran
`npm run build` fails to compile the shell. `npm run build` at the repository root
builds the workspace's `web` package and writes it.

## What each command gives you

| command | what runs | what you see |
|---|---|---|
| `npm run build` | vite → `web/dist` | nothing; it writes files |
| `cargo run -p getwort-app` | the shell + the engine + the webview | the window |
| `cargo run -p getwort-engine` | the engine only (axum) | the same UI in a browser at `http://127.0.0.1:5178` |
| `cargo test -p getwort-engine` | 141 engine tests | pass/fail, no window |
| `node web/test/smoke.mjs` | the built bundle in jsdom | 18 checks, no browser needed |

## When the window does not appear

That is not a build problem; see [`app-wont-open.md`](app-wont-open.md) — the
`%TEMP%\getwort-startup.log` line tells the four causes apart.

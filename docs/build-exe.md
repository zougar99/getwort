# Making the .exe

The app cannot be built where this branch was written: `cargo` and `rustc` do
not exist in that sandbox, and GitHub Actions refuses to start on the account
(*"recent account payments have failed or your spending limit needs to be
increased"*). Both are outside the repository.

What *is* verified, from this sandbox:

```
$ npx @tauri-apps/cli@2 build --no-bundle
> getwort@1.6.0 build
> npm run build --workspace web
vite v6.4.6 building for production...
✓ 56 modules transformed.
dist/assets/index-B4CqXLMk.js   406.78 kB │ gzip: 119.07 kB
✓ built in 1.57s
failed to build app: failed to build app        ← stops at the Rust compile
```

So the config parses, the workspace is found, and `beforeBuildCommand` rebuilds
the UI with the right working directory. **Everything except the compiler
works.** That is the whole of what can be proven without a toolchain.

---

## The one command, on Windows

```powershell
powershell -ExecutionPolicy Bypass -File .\build-windows.ps1
```

It checks the toolchain, installs what is missing through `winget`, builds, and
prints where the artifacts landed:

| File | What it is |
|---|---|
| `target\release\getwort.exe` | the bare executable, no installer |
| `target\release\bundle\nsis\GetWort_1.6.0_x64-setup.exe` | the installer |
| `target\release\bundle\msi\GetWort_1.6.0_x64_en-US.msi` | the MSI, for group policy |

The bare `getwort.exe` is the one to try first — nothing to install, no
uninstall entry, delete it when you are done.

### What it needs, and why

| Requirement | Why | If it is missing |
|---|---|---|
| Rust (rustup) | it is a Rust application | `winget install Rustlang.Rustup` |
| Visual Studio Build Tools with **C++** | Rust on Windows links with `link.exe`; the MSVC linker is not optional | `winget install Microsoft.VisualStudio.2022.BuildTools` with the VCTools workload |
| Node 20+ | the UI is built by Vite | `winget install OpenJS.NodeJS.LTS` |
| WebView2 | Windows 10/11 ships it; the installer bundles it otherwise | — |

The script does not need `tauri-cli` installed globally; it uses
`cargo install tauri-cli --version "^2" --locked` into `~/.cargo/bin` once.

### Then, on Linux or macOS

```bash
npm run build                      # the UI into web/dist
cargo install tauri-cli --version "^2" --locked
cargo tauri build
```

Linux additionally needs `libwebkit2gtk-4.1-dev libgtk-3-dev
libayatana-appindicator3-dev librsvg2-dev patchelf` — that is the list the CI
job installs, and it is the list that matters.

---

## What will still be unverified after you build it

The build answering with an executable proves the code **compiles and links**.
It does not prove the 101 tests pass, that a download completes, that resuming
after a crash works, or that the trailer/CRC path is correct. Those need the
binary to be *run*, which is what the test plan in `docs/manual-test-extension.md`
starts to do.

If the build fails, the first 40 lines of the error are what matters — send
those, not the last ones.

**Untested here:** `build-windows.ps1` itself. There is no Windows machine in
this sandbox, so it is written from the CI steps that are known to work
(`dtolnay/rust-toolchain`, `cargo install tauri-cli`, `cargo tauri build`) rather
than from having run it. The commands inside it are the CI commands, verbatim.

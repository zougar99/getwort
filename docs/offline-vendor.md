# Offline builds and the vendored dependency tree

Cargo.lock pins *versions and file hashes*, but a normal `cargo build` still
downloads those crates from crates.io. The offline setup removes that network
dependency: every crate in the lock is rebuilt into `vendor/` from the
**git sources pinned by the lock**, and cargo is configured to use that
directory instead of the registry.

Why: release builds, CI and audits need to be reproducible and must not
depend on crates.io being reachable (or on what it serves) at build time.

## Layout

| Path | Purpose |
| --- | --- |
| `.cargo/config.toml` | **Not committed.** Created by `vendor.sh setup`; replaces `crates-io` with `vendored-sources` (`directory = "vendor"`). Removed by `vendor.sh uninstall`. |
| `vendor/` | **Not committed** (git-ignored). The generated crate sources + `.cargo-checksum.json` files. |
| `tools/vendor/resolve.py` | Rebuilds `vendor/` from the git remotes pinned by `Cargo.lock`. No PyPI deps (tomli_w is vendored under `tools/vendor/vendor_lib`). |
| `tools/vendor/normalize2.py` | Reproduces `cargo publish` manifest rewriting (workspace inheritance → concrete values). |
| `tools/vendor/vendor.sh` | The entry point: `setup`, `install`, `uninstall`, `regenerate`, `verify`, `manifest`, `archive`, `fresh-checkout-test`. |
| `tools/vendor/verify.py` | Checks `vendor/` against `Cargo.lock` + `.cargo-checksum.json` (no network). |
| `tools/vendor/manifest.py` | Emits a file-level SHA-256 manifest of `vendor/` (stdout). |
| `tools/vendor/config-offline.toml` | The offline config template (copied to `.cargo/config.toml` by `setup`/`install`). |
| `tools/vendor/fresh-checkout-test.sh` | Clone → setup → `--locked --offline` check + tests. |
| `tools/vendor/crate-import.py` | Imports user-supplied crates.io `.crate` archives into `vendor/`, SHA-256-verifying each against `Cargo.lock` first. |
| `tools/vendor/unavailable.json` | The locked crates whose canonical sources are outside the hosts reachable from this build environment (with checksums). |

## Quick start (fresh clone)

```bash
git clone <repo> && cd getwort
tools/vendor/vendor.sh setup     # one time; needs network to github.com
cargo test --locked --offline -p getwort-engine -p getwort-host --all-targets
```

`setup` does two things and nothing else: verifies `vendor/` (regenerating it
from GitHub when missing/invalid) and re-enables the committed offline config
if it was disabled with `uninstall`. It never touches `Cargo.lock`.

## Cargo cannot do conditional source replacement

Cargo has no conditional source replacement: a replacement, once configured,
applies to every cargo invocation for the whole tree. This is why
`.cargo/config.toml` is **deliberately not committed** — a fresh clone keeps
normal online cargo behaviour, and only `vendor.sh setup` switches the
replacement on. After `setup`, cargo uses `vendor/` for every command in the
repository; without `vendor/` present that fails fast with "failed to load
source", which is the intended, self-describing failure mode.

Recovery is one command:

```bash
tools/vendor/vendor.sh setup        # rebuild vendor/ from GitHub + re-enable
```

If you specifically want cargo to talk to crates.io (e.g. to add a new
dependency), switch the replacement off for as long as you need:

```bash
tools/vendor/vendor.sh uninstall    # removes .cargo/config.toml
# ... work, cargo add, cargo update, etc. ...
tools/vendor/vendor.sh install      # or: setup — re-creates it
```

`uninstall` refuses to delete a tracked or hand-modified `.cargo/config.toml`.
`Cargo.lock` is never modified by `install`/`uninstall`/`setup`.

## Verification

```bash
tools/vendor/vendor.sh verify
```

checks, without network:

1. every registry package in `Cargo.lock` (including build and target-gated
   dependencies) exists under `vendor/` as `<name>-<version>/`;
2. every file listed in a crate's `.cargo-checksum.json` matches its recorded
   SHA-256;
3. files present but not listed are reported as warnings;
4. (inside a git checkout) `Cargo.lock` is byte-identical to `HEAD`.

`verify` fails (exit 1) on any of: missing crate, missing checksum manifest,
checksum mismatch, missing Cargo.lock, modified Cargo.lock.

`tools/vendor/vendor.sh fresh-checkout-test` clones this branch into a
temporary directory, copies `vendor/`, then runs
`cargo check --locked --offline` and `cargo test --locked --offline` for
`getwort-engine` and `getwort-host`, and finally asserts that `Cargo.lock`
did not change.

## Regenerating `vendor/`

```bash
tools/vendor/vendor.sh regenerate     # deletes vendor/, rebuilds everything
```

The resolver works from **git tags/commits**, not from crates.io tarballs:

- tags are listed with `gh api repos/<repo>/git/refs/tags --paginate` when the
  GitHub CLI is authenticated (falling back to `git ls-remote --tags`);
- for repositories without usable tags it falls back to scanning the
  repository history (`git clone --filter=blob:none`) for the commit whose
  crate manifest matches the locked version;
- monorepo members whose releases don't align with tags are pinned
  explicitly in `MONO_EXACT` inside `resolve.py` (with the exact ref);
- `.cargo-checksum.json` is regenerated per crate (file list + the lock's
  `checksum` recorded verbatim), symlinks are materialized (cargo's rule:
  hash of the link target), and `#[doc = include_str!(..)]` / readme /
  license-file paths that escape the crate directory are materialized from
  the repository root (what `cargo package` would have copied into the
  `.crate`);
- the `ring-0.17.14` crate gets an empty `.git` marker directory — its
  build.rs then takes the local-hacking path (perlasm + perl) instead of the
  packaged-build path, which requires the `pregenerated/` directory that
  only exists in crates.io tarballs.

### Crates outside the reachable hosts

A handful of locked crates are not hosted on GitHub. `tools/vendor/unavailable.json` documents the ones that were unreachable from the authoring environment (soup3, soup3-sys — GNOME GitLab; cargo_toml 1.0.1 — lib.rs's GitLab; dunce 1.0.5 — kornelski's GitLab), each with its crates.io SHA-256 and the reason.

The resolver tries each of them anyway, opportunistically: a fast reachability pre-check runs first, and whenever the canonical host answers, the crate is rebuilt from that git source exactly like any other (this is what makes CI work on a cold `vendor/` cache, where those hosts are normally reachable). Only when the host refuses to answer does the crate stay marked unavailable. So, in an environment where the host *is* reachable, a plain `vendor.sh setup` produces a complete `vendor/` and `verify` passes with no flags; where it is not, the resolver reports them as `SKIPPED-UNAVAILABLE` and `verify` fails unless you either:

1. supply the canonical `.crate` archives in `build-out/vendor-drop/` and run
   `tools/vendor/vendor.sh import-crates` (each archive is hashed against
   `Cargo.lock` before anything is extracted; a mismatch aborts with an
   error), or
2. pass `--allow-unavailable` to `verify` to treat exactly those crates as
   known-missing warnings (e.g. for platforms where they are never built).

Never "fix" such a crate by substituting a lookalike source — the lock
checksum and this file are the guard against that.

**`dirs` 7.0.0 is one such crate that has since been reconstructed.** It
moved from GitHub (`dirs-dev/dirs-rs`, which stops at 6.0.0) to Codeberg.
Codeberg is not reachable from this build environment, so `vendor/dirs-7.0.0`
is rebuilt from `FermataRest/dirs-rs`, a declared public GitHub mirror of
`codeberg.org/dirs/dirs-rs` whose HEAD manifest is exactly `dirs 7.0.0`.
That is a *mirror of the canonical git source*, not the crates.io tarball:
if you can fetch the official `.crate`, drop it into `build-out/vendor-drop/`
and run `vendor.sh import-crates` — the import re-hashes against `Cargo.lock`
and replaces the reconstructed tree with the official bytes.



A full regenerate takes on the order of 10–30 minutes depending on network
and disk. The heavy inputs (tarballs, history clones, tag lists) are cached
under `build-out/vendor-work/` — keep it to make regeneration cheap.

## Durable backup

`vendor/` is ~1.3 GB across 455 locked crates. Do not commit it. Instead:

```bash
tools/vendor/vendor.sh archive                # -> build-out/archive/getwort-vendor.tar.xz (+ .sha256)
tools/vendor/vendor.sh manifest               # -> build-out/archive/MANIFEST.sha256 (file-level)
sha256sum -c build-out/archive/getwort-vendor.tar.xz.sha256
```

The archive, its `.sha256` sidecar and `MANIFEST.sha256` are the durable
backup unit — keep all three together, outside the repository (e.g. object
storage). They are deliberately NOT committed. Restore by untarring into the
repository root and running `tools/vendor/vendor.sh verify`.

## CI

The GitHub Actions jobs that invoke cargo either carry a
`vendor-${{ hashFiles('Cargo.lock') }}` `actions/cache` entry plus
`tools/vendor/vendor.sh setup` before the first cargo command, or explicitly
opt out with `tools/vendor/vendor.sh uninstall` where the job must reach
crates.io (the `lock` job, and the release job that installs `tauri-cli`).
Cache keys derive from `Cargo.lock`, so any dependency change invalidates the
cache and regenerates `vendor/` exactly once.

`cargo install` ignores `vendor/` replacement? No — it honors it. That is why
the `lock` and release jobs above use `uninstall`.

## Limitations, honestly

- Regenerating `vendor/` needs network access to `github.com` (and, for tag
  listing, the GitHub CLI or unauthenticated git). crates.io is *not*
  required.
- `cargo` cannot conditionally ignore a committed source replacement, which
  is why `uninstall`/`install` exist and why the failure mode without
  `vendor/` is a hard error, not a fallback.
- `vendor/` produced from git trees is byte-different from crates.io
  `.crate` tarballs (cargo normalizes manifests at publish time). We
  reproduce the *manifest* result with `normalize2.py`; the *checksums* we
  record in `.cargo-checksum.json` therefore describe our tree, and the
  crates.io checksums live in `Cargo.lock`. `verify` checks our tree; the
  lock checksums of the corresponding `.crate` files are preserved verbatim
  in the `package` field but cannot be recomputed offline without
  crates.io. The build-time guarantee comes from the lock being
  byte-identical; the *content* guarantee comes from
  resolve.py pulling from the same git refs cargo upstream would have
  packaged.

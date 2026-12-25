# The twelve-item roadmap, against this repository

A list circulated as "build this from zero". Most of it already exists here. This
page says where each item lives, so the list can be read as status rather than as
a plan — and it names the two that are genuinely open, with the reason.

| # | Item on the list | Where it is here | Status |
|---|---|---|---|
| 1 | Rust workspace + Tauri 2 | `Cargo.toml` (workspace), `engine/`, `src-tauri/` — `tauri = "2"` with `tray-icon` | **done** |
| 2 | React 19 + Vite | `package.json`, `web/` rebuilt into `web/dist` (CI fails if it is stale) | **done** |
| 3 | Per-host limits, AIMD, `hosts.json` | `engine/src/hosts.rs`, persisted beside the config | **done** |
| 4 | BitTorrent via librqbit | `sidecar/torrent.mjs` (Node + torrent-stream) driven by `engine/src/torrent.rs`, `getwort torrent`, `POST /api/torrent` | **done by delegation** (see below) |
| 5 | yt-dlp + ffmpeg muxing | `engine/src/video.rs` (lookup), `engine/src/mux.rs` (`-c copy`), `getwort mux`, `POST /api/tools/mux` | **done** (ffmpeg found, not bundled) |
| 6 | Prism Send / LocalSend | `engine/src/localsend.rs`: receiver (4 routes + multicast), sender (`getwort lan send`) | **done** (http mode, PIN always) |
| 7 | Mission Control | `web/src/components/MissionControl.tsx` | **done** |
| 8 | File DNA | `engine/src/dna.rs`, `/api/dna`, `/api/dna/verify` | **done** |
| 9 | 17+ languages | `web/src/i18n.ts` — 3 (en, ar with RTL, fr); extension `i18n.js` — 3 | **open**, and it is translators |
| 10 | Extension + native messaging | `extension/` (MV3), `engine/src/native.rs`, `--install-native-host`, `--doctor` | **done** |
| 11 | Checksums, AutoPilot, and the rest | `job::hash_file`, `/api/tools/hash`; `engine/src/pilot.rs`; plus `mcp.rs`, `webhook.rs`, `probe.rs`, `dash.rs` | **done** |
| 12 | — | — | — |

## Item 4, BitTorrent: done by delegation, in another language

The protocol does not run in Rust here: it runs in `sidecar/torrent.mjs`, a Node
script over `torrent-stream`, and `engine/src/torrent.rs` starts it and reads one
JSON line per event. Same goal, same algorithm, different language — because the
Rust version needs a dependency this workspace cannot lock. Details and the exact
contract: `docs/bittorrent.md`.

It needs Node.js on the machine, and `--doctor` says which node it found.

## Item 4 as Rust, if you have a compiler

`librqbit` is not in `Cargo.lock`. Adding it changes `Cargo.toml` **and**
`Cargo.lock`, and this workspace has no `cargo` — only CI does, and CI builds with
`--locked`, which refuses a lock file that does not match. Writing that lock by
hand is not possible: librqbit brings its own tree of transitive dependencies,
each with a checksum.

In an environment with a compiler, the whole change is:

```console
$ cd engine
$ cargo add librqbit --features torrent
$ cargo build
```

and then a module that maps a magnet to `Session::add_torrent`, with progress
into the same queue as everything else. That is a real piece of work, not a
one-liner — Prism's version is 1215 lines.

## Item 9, languages: why it is not a build step

Twenty locale files is twenty translators. The three here were written by hand,
and the extension's Arabic is right-to-left because it was written as Arabic, not
translated word by word into it. A machine pass would fill the table and make the
app worse in eighteen languages at once.

## What this page is not

It is not a claim that the twelve items equal Prism. The remaining differences —
site-specific video extraction, SponsorBlock, both-direction encrypted send,
torrent — are listed with evidence in `docs/comparison-prism.md`.

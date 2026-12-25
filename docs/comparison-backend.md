# GetWort's backend next to Prism's — where the difference actually is

Both are Tauri 2 apps with a Rust download engine. Below that sentence they are
two different shapes, and the shape decides what can go wrong. Every claim here
is tied to a file in one of the two trees; nothing is inferred from a screenshot.

Prism tree: `FortoGraphy/prism-download-manager` @ `HEAD`, MIT.
GetWort tree: this repository.

## The one-sentence difference

**Prism's UI never speaks HTTP**: it calls 117 `#[tauri::command]` functions that
are thin wrappers over an in-process `Core`, and the loopback HTTP server that
does exist is a narrow door for the browser extension and for agents, always
token-authenticated, on a random port.

**GetWort's UI *is* HTTP**: the webview is pointed at `http://127.0.0.1:<port>`,
the same origin serves the HTML and the 49 API routes, and the token is optional.

```rust
// engine/src/api.rs:76 — the UI arrives through the same router as the API
.fallback(get(static_file))
// engine/src/api.rs:77-89 — optional token, extension-only CORS
.with_state(shared.clone())
.layer(axum::middleware::from_fn_with_state(shared.clone(), require_token))
.layer(axum::middleware::from_fn(allow_extensions))
```

```rust
// src-tauri/src/main.rs — the window is an external URL, not bundled assets
WebviewWindowBuilder::new(app, "main", WebviewUrl::External(parsed))
```

## Side by side

| | GetWort | Prism |
|---|---|---|
| UI ↔ backend | HTTP on loopback: `WebviewUrl::External` + `fallback(get(static_file))` (`src-tauri/src/main.rs`, `engine/src/api.rs:76`) | `invoke` → 117 `#[tauri::command]`s in `app/src-tauri/src/commands.rs`, bundled assets |
| API surface | 49 routes, all on the same origin as the UI (`engine/src/api.rs:25-75`) | `POST /v1/message` (extension) and `POST /v1/control` (agents) only — `crates/prism-core/src/ipc.rs` |
| Authentication | bearer token **optional, off by default** (`engine/src/api.rs:78`, `engine/src/api.rs:1050-1053`, `api_token` defaults to empty in `engine/src/types.rs:417`), minted by trading a pairing code (`/api/pair`) | 256-bit token, always; published in `ipc.json` with port, pid, version |
| Port | 5178 first, then 5178–5197, then random (`src-tauri/src/main.rs`, `engine/src/lib.rs:234` writes `ipc.json`) | random only (`crates/prism-core/src/ipc.rs`) |
| "Is that really you?" | pairing code + `GET /api/health` flags (`engine/src/api.rs:184-187`) | HMAC-SHA256 health challenge (`x-prism-challenge` → `proof`), added after GHSA-p4jr-mgjh-7vfr |
| Persistence | one JSON snapshot, CRC-checked, atomic rename, Safe Mode on mismatch (`engine/src/store.rs:1`) | SQLite, WAL, `synchronous=NORMAL`, schema v3 with migrations (`crates/prism-core/src/db.rs:1-12`) |
| Download engine | `engine/src/manager.rs`: segments, resume, per-host budget | `crates/prism-engine`: 30+ modules — `parts`, `resume`, `backoff`, `hostlimits`, `ftp`, `site`, `zone`, … |
| FTP | none (`grep -rl 'ftp://' engine/src` → nothing) | `crates/prism-engine/src/ftp.rs` |
| BitTorrent | delegated to a Node sidecar (`engine/src/torrent.rs:1-10`) — no new crates, `--locked` | `librqbit 9`, in-process (`crates/prism-torrent/Cargo.toml`) |
| Video | `yt-dlp` resolves the URL, the engine downloads it (`engine/src/video.rs:1-8`); fixed binary candidates, never `PATH` | managed `yt-dlp` / `ffmpeg` / `deno`, quality planning (`crates/prism-video/Cargo.toml`) |
| LAN send | LocalSend v2 over HTTP, deliberately off until TLS (O-2) | LocalSend v2 over HTTPS (`crates/prism-send/Cargo.toml`) |
| Agents | MCP over stdio JSON-RPC, opt-in `getwort mcp` (`engine/src/mcp.rs:1-11`) | MCP-ish commands over `/v1/control` |

## Where this leaves GetWort

Three honest statements, in the order they matter:

1. **One surface, one process.** In Prism a web page cannot reach anything,
   because there is nothing to reach: the UI path is `invoke`, not a socket. In
   GetWort the UI and the API are the same socket, so the boundary around the API
   is the boundary around the whole app. That is why `require_token` and
   `allow_extensions` matter so much here — and why "token off by default" is a
   weaker position than the same setting would be in Prism.
2. **`ipc.json` is a discovery file, not a credential.** GetWort publishes port
   and pid; Prism publishes port, token and pid, which is why Prism needed the
   HMAC challenge after GHSA-p4jr-mgjh-7vfr — a stale `ipc.json` pointing at
   somebody else's listener. GetWort's equivalent of that mistake is smaller
   (there is no token in the file) but the same class: *whoever answers on that
   port is treated as the engine*.
3. **The dependencies are the architecture.** Prism's SQLite, `librqbit` and
   managed binaries are why it can do FTP, torrents in-process and quality
   planning. GetWort's `--locked` rule (no new crates) is why torrents are
   delegated and why persistence is a JSON file with a CRC. That is a trade
   recorded in the code, not a design that was forgotten — `engine/src/torrent.rs`
   says so in its first paragraph.

## What this page does not say

It does not say either backend is safe, and it does not say GetWort is "like
Prism with fewer features". The difference is structural: an in-process command
channel with a narrow authenticated socket next to it, versus a single HTTP
surface that carries the UI, the API and the extension. Nothing on this page was
measured by running Prism; it is read from its tree, file by file.

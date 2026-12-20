# GetWort — Architecture

GetWort is a download manager with a clear split between an **engine** that owns every byte and
a **UI** that only talks to it through HTTP + Server-Sent Events:

```
┌──────────────────────────── Browser / Electron window ────────────────────────────┐
│  React UI                                                                          │
│    fetch() ── REST commands ─────────────┐        ┌── EventSource (SSE) ◀────────┐ │
└──────────────────────────────────────────┼────────┼───────────────────────────────┘
                                           ▼        │
┌──────────────────────────────────── Node.js process ────────────────────────────┐
│  http.Server                                                                     │
│    ├── /api/*        REST handlers ──────► Manager                              │
│    ├── /api/events   SSE stream ◄──────── Manager events                        │
│    └── /*            static web/dist (production)                                │
│                                                                                  │
│  Manager                                                                         │
│    ├── queue / scheduler (maxConcurrent)                                        │
│    ├── DownloadJob × N ──► net.ts (http/https, keep-alive agents)               │
│    │                       rate limiter (token bucket)                          │
│    │                       fs.FileHandle positioned writes                      │
│    └── Store ──► state.json (temp file + rename)                                │
└──────────────────────────────────────────────────────────────────────────────────┘
```

There are **no runtime dependencies** in the engine. It only uses `node:http`, `node:https`,
`node:fs`, `node:crypto`, `node:url`, `node:os` and `node:child_process`. That keeps the desktop
bundle tiny, avoids native modules (no rebuilds between Electron versions) and makes the engine
easy to test in isolation.

## 1. Process model

| Mode | What runs | UI served from |
|---|---|---|
| `npm run dev` | `tsx watch` engine on `:5178`, Vite on `:5173` | Vite, proxying `/api` (SSE included) |
| `npm start` | engine on `:5178`, `web/dist` served by the engine | the engine |
| `npm run desktop` / installers | Electron main process starts the engine on a **random loopback port**, then loads it in a `BrowserWindow` | the engine inside the app |

In the desktop build the engine runs **inside the Electron main process** — no child process, no
port file, no extra binary to ship. The window is created after `startServer()` resolves, so the
UI can never race the API.

Data locations:

| Platform | `state.json` |
|---|---|
| Windows | `%APPDATA%\GetWort\state.json` |
| Linux | `~/.config/getwort/state.json` |
| Desktop (any) | Electron `app.getPath('userData')` |

## 2. Download lifecycle

```
Manager.add(url)
  └─ record { status: queued, segments: [] } persisted
       │  (scheduler starts it when a slot is free)
       ▼
DownloadJob.start()
  ├─ prepare()
  │    ├─ Probe: GET Range: bytes=0-0
  │    │    206 + Content-Range  → size, resumable=true, ETag/Last-Modified
  │    │    200                  → size, resumable=false (single stream)
  │    │    416                  → empty file / total from Content-Range
  │    ├─ filename from Content-Disposition → URL basename → "download"
  │    ├─ uniquePath() to avoid overwriting ("file (1).zip")
  │    └─ planSegments(size, connections, resumable)
  ├─ openFile()   <name>.getwort.part  (r+ when resuming, w+ otherwise)
  ├─ Promise.all(segments.map(runSegment))
  └─ finish()     fsync → optional checksum → atomic rename → status = completed
```

### 2.1 Probing without downloading twice

The probe request asks for a **single byte**. A `206` response proves range support and its
`Content-Range` header carries the total size:

```
Content-Range: bytes 0-0/17122494
```

Servers that answer `200` are treated as non-resumable: the engine downloads them in one stream
and a network failure means starting over (the UI shows `Resumable: No`). The probe also captures
`ETag`, `Last-Modified`, `Content-Type` and `Content-Disposition`.

### 2.2 Segmentation

`planSegments()` balances the file into `connections` ranges, but never creates a range smaller
than 512 KiB (a 300 KB file gets one connection, however many the user selected). Ranges are
`{ start, end, pos }` with an exclusive `end`; `pos` is persisted so a resume knows exactly where
each worker stopped.

### 2.3 Workers and backpressure

Each range is fetched with its own request on its own socket (`http.Agent` with
`maxSockets = connections`, keep-alive enabled). Data is consumed with `for await (const chunk of
res)`, which applies natural backpressure: the socket pauses while the disk write is pending.
Writes are positioned (`fileHandle.write(buffer, 0, length, position)`), so workers never fight
over a file offset and no merge step is needed at the end.

A worker stops at `end`. If a server sends more than requested, the extra bytes are dropped. A
short read (connection closed early) raises an error that goes through the retry path.

### 2.4 Resume correctness

On a resume the request carries `Range: bytes=<pos>-<end-1>` plus `If-Range: <ETag>` when the
server gave a strong validator. If the file changed on the server, the server answers `200`
instead of `206`; the engine refuses to mix two versions and fails the download with a clear
message ("The server did not honour the resume request — restart the download"). A `200` on a
non-zero offset is always treated that way.

### 2.5 Retries

Any transient error (reset, timeout, short read, 5xx, 429) is retried with exponential backoff
`min(0.5s · 2^n, 15s)` plus jitter, resetting the counter whenever bytes arrive. After 8
consecutive failures **without progress** the download is marked `failed` with a human-readable
reason (`ENOSPC` → "Not enough disk space", `404` → "File not found (404)", …). Nothing restarts
from zero: the next attempt reuses the segment state.

### 2.6 Rate limiting

`RateLimiter` is a token bucket: capacity `max(rate/4, 64 KiB)`, refilled on demand. Every chunk
waits for its tokens before being written, which slows the socket through the existing
backpressure instead of buffering. The limit applies globally (`settings.speedLimit`) and can be
changed live from the Settings dialog.

### 2.7 Finishing safely

`finish()` verifies that every segment reached its `end`, `fsync`s the part file, optionally
streams it through `crypto.createHash()` for checksum verification, then **renames** it to the
final path (handling Windows' refusal to rename onto an existing file). The final filename
therefore never exists with partial content: a crash leaves a `.getwort.part` behind, which the
next start resumes.

### 2.8 Crash safety

`state.json` is written atomically (`state.json.tmp` → rename) and throttled to at most once per
1.5 s, plus forced writes on every status change. On boot, any record that was `downloading` or
`probing` is downgraded to `queued` (when `autoResume` is on) or `paused`, with speeds reset. If
the JSON is corrupt it is kept as `state.json.broken-<timestamp>` and the app starts clean.

## 3. API reference

All responses are JSON. Errors are `{ "error": "message" }` with a 4xx/5xx status.

| Method & path | Body / query | Response |
|---|---|---|
| `GET /api/health` | — | `{ ok, name, version }` |
| `GET /api/state` | — | `{ downloads, settings, system, stats }` |
| `GET /api/downloads` | — | `{ downloads, stats }` |
| `GET /api/downloads/:id` | — | a single download |
| `POST /api/downloads` | `{ url \| urls[], dir?, fileName?, connections?, checksum?, checksumType?, headers?, start? }` | `{ added, errors }` |
| `POST /api/downloads/:id/action` | `{ action }` — `pause` `resume` `retry` `start` `cancel` `open` `reveal` | `{ ok, download }` |
| `DELETE /api/downloads/:id` | `?file=1` deletes the finished file too | `{ ok }` |
| `POST /api/downloads/actions` | `{ action }` — `pause-all` `resume-all` `clear-completed` | `{ ok }` |
| `GET /api/settings` | — | settings |
| `PATCH /api/settings` | any subset of settings | settings |
| `GET /api/system` | — | platform, memory, disk, paths |
| `GET /api/browse` | `?path=` (empty = drives on Windows, `/` elsewhere) | `{ path, parent, dirs[] }` |
| `POST /api/open` | `{ path, reveal? }` | `{ ok }` |
| `GET /api/events` | — | `text/event-stream` |

### 3.1 Event stream

```
data: {"type":"hello","downloads":[…],"settings":{…},"system":{…}}
data: {"type":"download","download":{…},"reason":"progress"}
data: {"type":"removed","id":"…"}
data: {"type":"settings","settings":{…}}
data: {"type":"toast","level":"success","message":"ubuntu.iso finished downloading"}
```

The UI opens one `EventSource`, merges `download` events by id, and reconnects on its own
(`EventSource` retries; the server sends `retry: 2000`). A heartbeat comment every 15 s keeps
proxies from closing the stream. `GET /api/state` gives the same snapshot for the first paint or
a cold reconnect.

## 4. Frontend

- **State**: a tiny external store (`web/src/store.ts`) with `useSyncExternalStore`. Downloads are
  keyed by id; the stream patches single records instead of re-sending the list.
- **Rendering**: the list is a plain mapped list (fine into the thousands), rows animate in with a
  single keyframe, progress bars use `width` transitions so no layout thrash.
- **Details panel**: donut progress, per-segment map, and a speed sparkline sampled from the store
  every 500 ms (70 samples).
- **Styling**: hand-written CSS with design tokens (colours, radii, shadows), `data-theme` and
  `data-accent` on `<html>`. The theme follows the OS when set to `system`.
- **Commands**: every button calls the API and never mutates a download locally — the server is
  the single source of truth.

## 5. Desktop shell

`desktop/main.mjs`:

1. takes the single-instance lock (a second launch focuses the existing window),
2. builds the engine's data path from `app.getPath('userData')`,
3. imports `server/dist/index.js` and calls `startServer({ port: 0, host: '127.0.0.1', desktop: true })`,
4. subscribes to manager events for **native notifications** (completion, clipboard adds),
5. applies `launchAtLogin` (`app.setLoginItemSettings` on Windows, a `.desktop` file on Linux),
6. starts/stop a **clipboard watcher** when `clipboardWatch` is on,
7. opens a `BrowserWindow` with `contextIsolation`, `sandbox`, no node integration, and blocks
   in-app navigation (external links go to the system browser).

Packaging (`scripts/build-desktop.mjs`) stages a minimal app folder:

```
dist-desktop/app/
├── main.mjs
├── package.json        (type: module, main: main.mjs)
├── build/icon.png
├── server/dist/        compiled engine
└── web/dist/           compiled UI
```

and runs electron-builder with `desktop/electron-builder.yml` (`asar: false` so the ESM engine is
loaded straight from disk). Targets: `AppImage` + `deb` on Linux, `nsis` + `portable` on Windows.

## 6. Tests

`server/test/engine.test.ts` starts local HTTP servers that behave like real (and badly behaved)
CDNs:

| Scenario | Assertion |
|---|---|
| 3 MB file, ranges on | 4 segments, correct SHA-256, part file renamed |
| Server without range support | single stream, `resumable: false`, correct bytes |
| Throttled server, pause → resume | no byte movement while paused, `Range` resumes mid-file, checksum matches |
| Connection dropped mid-response | retried and completed, bytes intact |
| 404 | status `failed`, message contains the code |
| `maxConcurrent: 1` | second download stays `queued`, starts when the first is paused |

## 7. Limits and next steps

- HTTP(S) only — no FTP, HLS/DASH, torrents or `yt-dlp` integration yet.
- One URL = one file; no site grabber or batch patterns beyond a pasted list.
- No proxy/authentication UI (the API accepts custom `headers` for the engine, so auth is possible).
- Resuming is per app instance: two instances pointed at the same data folder would conflict
  (the desktop app prevents this with a single-instance lock).
- The event stream is permissive by design because the API is loopback-only; do not expose it.

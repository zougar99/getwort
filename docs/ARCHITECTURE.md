# GetWort — Architecture

GetWort is three thin layers around one idea: **a tiny Rust engine that does the
downloading, and a UI that only ever talks to it over local HTTP.**

```
┌────────────────────── webview window (Tauri) or browser ──────────────────────┐
│  React 19 UI (web/)                                                           │
│    REST  →  commands                     SSE  →  progress, toasts, removal    │
└───────────────┬───────────────────────────────────────────────▲───────────────┘
                │                                               │
┌───────────────▼──────────────────  engine/ (Rust)  ────────────┴───────────────┐
│  api/        axum router (mod.rs) + one file per responsibility:               │
│              guard (Host/Origin), auth, pairing, error, prelude,               │
│              handlers/* (one per feature), static_files (embedded UI)          │
│  manager.rs  Shared state: downloads, settings, queue, scheduler, events        │
│  job.rs      one download: probe → segments → workers → fsync → rename          │
│  probe.rs    1-byte Range probe (size, range support, filename)                 │
│  ratelimit.rs token bucket (global speed limit)                                 │
│  store.rs    `Store` trait: atomic, serialised, fallible persistence            │
│              (JsonStore today; SqliteStore planned)                             │
│  config.rs   paths, defaults, disk info                                         │
└────────────────────────────────────────────────────────────────────────────────┘
```

The API split and the `Store` contract are Stage 1 (#34); the reasoning, the
transaction boundary and the SQLite plan are in
[`docs/architecture/STAGE1-STORE.md`](architecture/STAGE1-STORE.md).

## 1. Process model

| Mode | How it runs | Where state lives |
|---|---|---|
| `cargo run -p getwort-engine` | one process: axum serves the UI, the API and the downloads on `127.0.0.1:5178` (`default-run = "getwort-server"`; the crate also holds the `getwort` CLI and `mz1-bench`) | `GETWORT_DATA_DIR`, else the OS config dir |
| `cargo run --release -p getwort-engine` | same, optimised binary | same |
| `cargo run -p getwort-app` | Tauri shell starts the engine in-process (binds 5178 first, walks to 5197), then opens a window on the **bundled** UI (`WebviewUrl::App`), which reaches the engine over loopback HTTP | OS config dir (`%APPDATA%\GetWort`, `~/.config/GetWort`) |
| `cargo tauri build` | the same binary, bundled into `.msi` / `.deb` / `.AppImage`; needs `tauri-cli`, the app does not | — |
| `npm run dev` (UI only) | Vite on `:5173`, proxying `/api` (and the SSE stream) to `:5178` | engine's |

The desktop shell embeds the engine as a library — there is no sidecar process
and no Node runtime. The React build is compiled into the binary with
`include_dir!`, so the engine is self-contained: one file that serves the UI,
the API and the downloads.

## 2. Download lifecycle

```
queued ─ probe ─ plan segments ─ downloading ─ fsync ─ rename ─ completed
   ▲                                  │  ▲
   └────────────── paused ◀───────────┘  └── retry (backoff + jitter)
```

`Shared::tick()` runs every 400 ms from a scheduler task. It starts queued
downloads while fewer than `maxConcurrent` are active, recomputes speed/ETA and
flushes dirty state. Every mutation also calls `tick()` immediately, so adding a
download starts it without waiting for the next beat.

### 2.1 Probing without downloading twice

`probe()` sends `GET` with `Range: bytes=0-0`:

- **206** → `Content-Range: bytes 0-0/17122494` gives the real size and proves
  ranges work → *resumable*.
- **200** → the server ignored the range; size comes from `Content-Length` and
  the download uses a single stream.
- **416** → we asked for bytes that do not exist; the total from `Content-Range`
  is still trustworthy (usually an empty file).

The filename comes from `Content-Disposition` (`filename*=` RFC 5987 first, then
`filename=`), falling back to the decoded last path segment, then the hostname.
Names are sanitised for the **stricter** platform (Windows): `\ / : * ? " < > |`
and control characters become `_`, trailing dots/spaces are trimmed, reserved
device names (`CON`, `NUL`, `COM1`…) get a `_` prefix, and the whole thing is
capped at 180 bytes. Collisions get ` (1)`, ` (2)`… like a browser.

### 2.2 Segmentation

`plan_segments(size, connections, resumable)`:

- unknown size or single-stream → one segment `{start: 0, end: 0}`
- otherwise `count = min(connections, size / 512 KiB, 32)`, `chunk = size / count`,
  the last segment absorbs the remainder.

The plan is persisted, so a resume reuses exactly the same ranges; each segment
tracks `{start, end, pos}` where `pos` is the next byte to write.

The plan is only the **starting** shape of the work. Ranges
live in a pool: `claim_from()` hands a worker the first range that nobody owns
and has not been touched yet; when every range is already streaming, the worker
**steals**: the largest remaining range is halved and the tail becomes new work
(`MIN_SEGMENT` = 512 KiB, so stealing stops before ranges get trivial). A fast
worker therefore finishes early and takes half of the slowest range instead of
idling, and the last byte still lands exactly once — the ranges always tile the
file without overlapping.

### 2.3 Workers and backpressure

A job spawns `connections` workers (each a `tokio` task) that repeatedly claim
work from the pool described above, so the number of tasks is fixed while the
number of ranges is free to grow. A claimed range loops: build a request for
`bytes=pos-(end-1)` → stream `resp.bytes_stream()` → for every chunk:

1. `limiter.consume(len)` (awaits until the token bucket allows it),
2. positioned write `write_at()` / `seek_write()` at absolute offset `pos`,
3. `pos += len`, update the shared record.

Writes are positioned (`FileExt::write_at` on Unix, `seek_write` on Windows)
because `seek` + `write` from several tasks would interleave garbage. The part
file is pre-allocated with `set_len(size)`, so offsets are always valid. After
each chunk the worker re-reads its range's `end`: if another worker stole the
tail, the stream is closed as soon as the new end is reached.

### 2.4 Resume correctness

Resuming re-reads `pos` from state and asks for `bytes=pos-…` again — nothing is
re-downloaded and nothing is skipped. When the validator is known, the request
carries `If-Range: <ETag>` (or `Last-Modified`): if the remote file changed, the
server answers **200** instead of **206** and the worker fails with a clear
"server ignored the resume request" message instead of writing mismatched bytes.

Pause is a `tokio::sync::watch` channel per job. The streaming loop is a
`select!` on `stop.changed()` and `stream.next()`, so a pause interrupts a stalled
connection immediately; already-written bytes stay on disk.

### 2.5 Retries

Every download carries `urls[]` (`url = urls[0]`) — extra mirror sources for the
same file. A retry rotates to the next source, so a dead mirror only costs one
attempt; the probe walks the same list, so a file whose first host is down still
downloads from the second.

A segment failure is retried while it keeps making progress, with exponential
backoff (`0.5 s · 2^n`, capped at 15 s, plus jitter) and a hard limit of `maxRetries`
consecutive failures without progress (8 by default, per download). HTTP status errors (404, 403, 5xx) surface
as friendly messages; transport errors are mapped through `describe_error()`
(disk full, permission denied, DNS, timeout, connection reset…).

The first worker to fail sets an `abort` flag; the others stop at their next
chunk, all workers are joined, and only then does the job report `failed`. That
ordering means no task can still hold the file when the state is written.

### 2.5b Streams (HLS and DASH)

A `.m3u8`/`.m3u`/`.mpd` URL is not a file, so `run_inner` branches off to
`run_hls` / `run_dash` before probing. Both end in the same place: a
`StreamPlan { label, init, segments[], keys }` handed to `run_plan`.

**HLS** (`job.rs::run_hls`):

1. fetch the playlist; if it is a **master** playlist, parse every
   `#EXT-X-STREAM-INF` line, read its `BANDWIDTH` and pick the biggest variant;
2. `parse_media_playlist` walks the media playlist once and returns, per segment,
   the resolved URL, the key that covers it (`#EXT-X-KEY`, `METHOD=NONE` turns it
   back off) and the media sequence number (`#EXT-X-MEDIA-SEQUENCE`, `+1` per
   line). `#EXT-X-MAP:URI="…"` becomes the init segment. `SAMPLE-AES` and
   `METHOD=…` anything else is refused with the method in the message;
3. every distinct key URL is fetched **once**, before any segment, and must be 16
   bytes;
4. `#EXT-X-KEY` with an explicit `IV=0x…` uses it; otherwise the IV is the
   segment's media sequence number as a 128-bit big-endian integer.

**DASH** (`dash.rs`): a deliberately small `.mpd` reader — one Period, the
highest-`bandwidth` `Representation`, `BaseURL` chaining (MPD → Period →
Representation), and then one of:

| Shape | Handling |
|---|---|
| `SegmentTemplate` + `SegmentTimeline` | `$Time$`/`$Number$` expanded per `<S d= r=>`, `r="-1"` filled up to the period duration |
| `SegmentTemplate` + `duration` | count = `ceil(period / (duration / timescale))`, numbering from `startNumber` |
| `SegmentList` | `SegmentURL@media` in order, `Initialization@sourceURL` as the init segment |
| single file (`SegmentBase`, plain `BaseURL`) | that one URL is the whole download |

`$RepresentationID$`, `$Bandwidth$`, `$Number%05d$` and `$$` are expanded;
`ContentProtection` (DRM) and `SegmentURL` without `media` (byte ranges inside
one file) fail with a sentence rather than a broken file.

**Downloading** (`run_plan`, shared by both):

- The window is `connections.clamp(1, MAX_HLS_WINDOW = 8)` segments in flight.
  Each future takes a slot in the per-host budget (`shared.hosts.acquire`), so a
  stream from one CDN obeys the same limit as a chunked download.
- Segments land in a `BTreeMap<index, bytes>` reorder buffer and
  `drain_in_order` writes only the contiguous prefix, so the part file is still a
  plain append — which is what makes resume possible.
- AES-128 segments are decrypted **inside the future** (in `aes.rs`, before the
  bytes are buffered), so decryption overlaps the network instead of serialising
  it.
- Progress has no known total: `size` is `average × segment count`, recomputed on
  every append, so the bar keeps moving forward without pretending to be exact.
- **Checkpointing**: `checkpoint_path(part_path)` is `<part>.hls.json`, holding
  `{playlist, sequence, next, written}` — the label identifies the rendition, and
  `sequence` is the first media sequence of the playlist. On start, a checkpoint
  whose label and sequence match lets the job `set_len(written)` and continue at
  segment `next`; anything else truncates the part file and starts over (two
  different renditions, or a live window that moved, must not be stitched
  together). The file is rewritten after each append (tmp + rename) and deleted
  on success, so a pause, a crash or a lost network leaves a resumable stream
  behind.

### 2.5c Per-host connection limits

A 32-connection file is only useful if the server tolerates 32 sockets, and three
such files must not add up to 96. `engine/src/hosts.rs` keeps one table for the
whole process:

```text
acquire(host) ─▶ entry.active < limit ? active += 1 → HostPermit
                                     └ otherwise wait on a Notify
HostPermit::drop ─▶ active -= 1, notify_waiters()
```

`limit` is the **minimum** of the configured `maxPerHost` (default 8, `0` = no
cap) and a **learned** limit. A request that fails at the transport level, or that
comes back `429`/`503`, while `N > 1` sockets are open records `N - 1` for that
host, and the learned value wins for 30 minutes (`LEARNED_TTL`) — a server that
quietly tolerates four connections teaches it once instead of on every retry. A
single refusal is treated as a dead host, not as crowding, so nothing is learned
from it.

The permit is held for exactly one chunk request in `fetch_segment`, so it also
covers HLS segment fetches, and it is released by `Drop` — a cancelled job cannot
leak a slot.

The learned number is not a life sentence: it is an **AIMD** loop.

```text
refusal            ─▶ learned = min(learned, active - 1), clean = 0   (multiplicative decrease)
clean answer       ─▶ clean += 1
clean ≥ 12 (PROBE_AFTER) and ≥ 60 s since the last raise (PROBE_INTERVAL)
                   ─▶ learned = min(learned + 1, maxPerHost), clean = 0  (additive increase)
```

`record_success()` is called from `fetch_segment` once the status line says the
request was served, and from the HLS/DASH segment future — so a host that
recovers climbs back one socket per minute instead of being stuck at the number
one bad minute taught us. Nothing is ever raised above `maxPerHost`, and a refused
request drops the counter to zero rather than resuming it, so the loop cannot
oscillate its way upward.

`GET /api/hosts` reports the table (`host`, `active`, `limit`, `learned`,
`learnedSeconds`, `clean`, `raisedSeconds`, `probeAfter` plus lifetime
`granted`/`waits` counters) and `POST /api/hosts/forget` deletes one learned limit
— or all of them — so a server that changed its mind gets the configured cap back
immediately. *Settings → Speed & queues → Servers in use* renders the same data
with a socket bar per host and a `↑7/12` badge while a capped host is earning its
next socket back.

### 2.5d Sound cues

Four `Settings` fields decide the audio, and all of them live in the engine so the
desktop app and a browser tab behave the same way:

| Setting | Default | Meaning |
|---|---|---|
| `soundEnabled` | `true` | Master switch |
| `soundPack` | `chime` | `chime`, `soft`, `blip` or `arcade` |
| `soundVolume` | `55` | 0-100; 0 mutes without switching the cues off |
| `soundOnComplete` / `soundOnError` / `soundOnAllDone` / `soundOnAdd` | on / on / on / off | Which moment plays which cue |

`web/src/sound.ts` turns each cue into a handful of oscillator notes (frequency,
start, length, waveform, envelope gain) and renders them through one master gain
node, so no audio file is bundled. The store mirrors `settings` into the cue
engine on every update and decides what to play from the SSE `download` events:
a download that was running and is now `completed` plays *complete* (or *allDone*
when nothing else is left running), `failed` plays *error*, and an accepted link
plays *add* when that switch is on. Audio starts only after the first click or key
press, because browsers and webviews both require a gesture; queues that finish
before that are silent rather than queued up.

### 2.5e Finishing a download

The engine finishes with `finish_download()` (atomic rename, checksum, hooks); what
the user *sees* is decided in `web/src/store.ts` from the SSE `download` events:

| Event | Store reaction |
|---|---|
| `downloading` → `completed` | `announceFinish()`: toast with `Open` / `Folder`, size + duration + average speed, `soundOnComplete` cue, `openFolderOnComplete` → `/api/open`, `notifyOnComplete` + window in background → system notification |
| last running file completes | `announceRun()`: one summary toast (`N files · bytes · transfer time · avg`) with *Open folder*, and the `allDone` cue instead of the single cue |
| `downloading` → `failed` | error toast with the engine's `error` text and the `error` cue |

Run counters (`runFiles`, `runBytes`, `runSeconds`) are reset by `announceRun()`, so
each stretch of work reports its own numbers; the transfer time is the sum of the
per-file durations, not wall-clock time, so a paused queue does not inflate it.

`web/src/notify.ts` owns the platform side: it exposes `requestNotificationPermission()`
(called only from the Settings switch, because the prompt needs a gesture),
`notifyDesktop()` (returns `false` when unsupported or denied — the in-app toast has
already happened) and `appIsInBackground()` (`document.hidden || !hasFocus()`), which
is what keeps notifications from firing while the user is already looking at the app.

### 2.5f What a finish leaves behind

`finish_download()` (in `job.rs`) is the single tail every successful download
runs through, so exactly one hook records the outcome:
`Shared::record_finished()` → `engine/src/history.rs`.

| Where | What |
|---|---|
| `history.entries` | newest first, capped at `CAP = 500`, each with size, duration, average speed, checksum state and host |
| `history.daily` | `YYYY-MM-DD` (UTC) → bytes, computed with the civil-from-days algorithm (no date crate), pruned to 400 keys |
| `history.hosts` | host → `{bytes, files}`, the Statistics panel |
| `history.json` | the three above, written atomically (temp file + rename) on every finish |

`GET /api/history` returns the lot, `DELETE /api/history` clears only the entry
list — the day and host counters are totals, not a log the user asked to delete.
`GET /api/stats/daily` is the small version the Statistics page polls.

Two more things are written by that same tail, in this order:

1. **File DNA** (`engine/src/dna.rs`) — `dna.record(&finished, now)` puts the file
   in the ledger, then `dna.save(&data_dir)` writes `dna.json`.
2. **AutoPilot** (`engine/src/pilot.rs`) — `pilot::dispatch()` starts one detached
   thread per matching pipeline, so a slow `extract` or `command` step cannot
   hold the download queue or the completion hook.

### 2.5k File DNA

`dna.json` is a flat list (newest first, `CAP = 1000`) of what each finished file
*is*:

| Field | Meaning |
|---|---|
| `id` | the download id, so a row in the Finished page can find its entry |
| `fileName`, `dir`, `path` | where the file actually lives (a pipeline can move it) |
| `url`, `host` | where it came from |
| `size` | bytes at the last check |
| `sha256` | the hash, once something asked for it |
| `state` | `unknown` (never hashed) · `ok` · `changed` · `missing` |
| `checkedAt`, `recordedAt` | when it was last verified and when it was first seen |
| `versions` | how many times the bytes changed under us |
| `expected` | the checksum the download asked for, when it had one |

`verify(id, at)` stats the path first: no file is `Missing` and stops there, so a
big file that was deleted is not hashed pointlessly. Otherwise it hashes with
`job::hash_file` and compares against `expected` (when set) and against the stored
`sha256`; a mismatch bumps `versions` and sets `Changed`. One file, one verdict —
a `Missing` file keeps its `versions` but stops being counted as `Changed`, so
`summary()` (total, missing, changed) never counts the same entry twice.

`POST /api/dna/verify` runs the hash inside `tokio::task::spawn_blocking`, because
hashing a multi-gigabyte ISO would otherwise stall the reactor that is also
streaming events. A pipeline that moves or renames a file calls
`Shared::relocate_download`, which updates the download record *and* the DNA entry
in one place, so the next verify checks the new path.

### 2.5l AutoPilot

A pipeline is `{id, name, enabled, extensions[], hosts[], minSize, steps[]}` and
lives in `Settings.pipelines` (so it survives a restart in `state.json` and is
editable through the normal `PATCH /api/settings`). A step is `{kind, value}`:

| Step | Value | What it does |
|---|---|---|
| `verify` | — | SHA-256 of the file, compared with the download's own checksum; logs `mismatch` on disagreement |
| `rename` | prefix | `prefix + name`, renamed in place |
| `move` | folder | moved (rename, or copy+delete across filesystems), creating the folder |
| `extract` | — | `unzip -o` / `tar -xf` into `stem/` (or `stem-2/`, … if it exists) |
| `notify` | text | a toast and a log line (`value`, or the file name when empty) |
| `command` | shell | `sh -c` / `cmd /C` with `GETWORT_FILE`, `GETWORT_NAME`, `GETWORT_DIR` |

`matches()` needs `enabled`, `size >= minSize`, an extension in `extensions`
(case-insensitive, the dot is optional) when the list is not empty, and a host in
`hosts` when that one is not empty. `run()` keeps a `Target {dir, name}` that each
step can change, and when it no longer equals the download's file name or folder
it calls `relocate_download`. Failures never abort the run: each one is a line in
the report, and the outcome is `ok` (no failures), `partial` (some) or `error`
(every step failed). Reports are pushed into `Shared::pilot_runs`, a
`VecDeque<Run>` capped at `RUN_CAP = 40`, and broadcast as a `pilot` event.

### 2.5m Mission Control

`GET /api/mission` is one request that aggregates what the rest of the API already
knows, so the screen can refresh every 2.5 seconds without six round-trips:

```json
{
  "queue":   {"active": 2, "queued": 1, "paused": 1, "failed": 1, "completed": 2, "total": 7},
  "speed":   {"now": 17500000.0, "limit": 0},
  "bytes":   {"session": 41300000000, "allTime": 512300000000, "today": 18700000000},
  "hosts":   [{"host": "cdn.example.org", "active": 4, "limit": 4, "learned": 4, "parkedSeconds": null}],
  "disk":    {"free": 268435456000, "total": 1000204886016, "floor": 2147483648},
  "dna":     {"entries": 4, "missing": 1, "changed": 1},
  "automation": {"pipelines": 3, "enabled": 2, "lastRun": {"pipelineName": "File the ISOs", "outcome": "ok"}},
  "alerts":  [{"level": "error", "text": "paper-draft.pdf — File not found on the server (404)"}],
  "uptime":  5400
}
```

The alert list is built, not stored: failed downloads, DNA entries that are
`missing`/`changed` (at most 20 are inspected), hosts currently parked by a
`Retry-After`, and the disk guard when free space is under the floor. The page
itself writes nothing — every action belongs to the list or to Settings — and the
*Link radar* under the cards is sampled client-side from `speed.now` and drawn as
an SVG polyline whose baseline is the quietest sample of the window, so a steady
link does not render as a flat block.

### 2.5g Webhook

`engine/src/webhook.rs` implements HMAC-SHA256 by hand on top of `sha2`
(`ipad`/`opad`, keys longer than the 64-byte block hashed first) so no new crate
enters the tree; three RFC 4231 vectors keep it honest. `deliver()` POSTs the
payload with `X-GetWort-Signature: sha256=<hex>`, retries twice with a growing
pause, stops immediately on a 4xx that is not `429`, and always returns a
`Delivery` instead of an error — `Shared::deliver_webhook()` runs it on a detached
task so a slow receiver never holds a finished download. Events: `finished`,
`failed`, and `test` from `POST /api/webhook/test`.

### 2.5h `Retry-After` and parked hosts

`HostLimits::park(host, wait)` stores a deadline (clamped to `MAX_PARK = 5 min`,
never shortened once set). `acquire()` checks it before the slot count: a parked
host hands out nothing, and the waiter sleeps until either the deadline or a
release, whichever comes first. `fetch_segment` parks the host when a `429`/`503`
carries `Retry-After`, and `/api/hosts` reports `parkedSeconds` so the UI can show
the wait next to the socket bars.

### 2.5i Inbox folder

`check_inbox()` runs from the same ticker as the watchers, at most once a minute:
every `.txt`/`.url`/`.list`/`.m3u`/`.m3u8` in the inbox is read line by line,
http(s) lines go through `Shared::add()`, and the file is renamed into
`inbox/.done/` either way (so a bad line cannot be re-imported forever). It is
disabled by default; `inboxDir` empty means `<downloadDir>/inbox`.

### 2.5j Pairing the browser extension

Port scanning alone cannot tell a GetWort engine from anything else listening on
a loopback port, and pasting a 32-character token by hand is exactly the kind of
step people skip. So:

- `Settings::pairing_code` is 8 characters from an unambiguous alphabet
  (`ABCDEFGHJKLMNPQRSTUVWXYZ23456789` — no `0/O/1/I`), generated on first start
  and editable in *Settings → Browser integration* (`PATCH /api/settings
  {"pairingCode": …}`, accepted only when 8 characters survive normalisation).
- `POST /api/pair {code}` normalises the input (case, dashes, spaces) and compares
  it with the stored code. A mismatch is `403` plus a warning log line; a match
  returns the API token — and **creates** one (`uuid::simple()`, 32 hex) when the
  engine did not have any, so pairing works on a freshly installed app.
- `GET /api/health` is unauthenticated (it is how a client finds the engine) and
  answers `{ok, app:"getwort", name, version, engine, desktop, tokenRequired,
  pairing}`. The **code itself is never in that response**: LAN mode binds
  `0.0.0.0`, so anything that could read the code could pair itself.
- The `require_token` middleware exempts `/api/health` and `/api/pair` and
  otherwise demands `Authorization: Bearer <token>` or `?token=`.
- In the extension, `probe()` only adopts a port whose health payload says
  `app === "getwort"` (older engines: `name`), `discoverPort()` caches
  `engineVersion`/`tokenRequired`, `pair(code)` stores `pairingToken`, and
  `engineFetch()` attaches it to every request. A `401` sets `unauthorized` in
  storage and throws "This engine needs pairing", which the popup and the options
  page both surface.

### 2.6 Automation

Everything here is optional and off by default:

| Setting | Behaviour |
|---|---|
| `proxy`, `userAgent` | The shared `reqwest` client is rebuilt the moment either changes (`Shared::rebuild_client`), so no restart is needed. |
| `maxRetries` | Default retry budget copied into new downloads. |
| `autoSort` | `add()` writes into `<downloadDir>/<Category>/` when the user did not pick a folder. |
| `duplicateCheck` | A URL already queued/probing/downloading/paused is refused with "Already in the list". |
| `scheduleEnabled` + `scheduleStart/End/Limit` | `tick()` recomputes the effective limit every 400 ms: inside the window (compared in local minutes using `utcOffsetMinutes`, which the UI sends once) the scheduled limit is used, otherwise the global one. |
| `onCompleteCommand` | After `finish()` the command runs through `sh -c` / `cmd /C` with `GETWORT_FILE`, `GETWORT_NAME`, `GETWORT_DIR`, `GETWORT_URL`, `GETWORT_SIZE` exported. |
| `closeToTray` | Read by the desktop shell, not the engine: `true` (default) makes the window's close button hide it to the tray; `false` quits. |
| `watchers[]` | Each entry is `{name, url, pattern, dir, enabled, seen[], lastCheck}`. `tick()` calls `check_watchers()` at most once a minute; a watcher is polled when ten minutes have passed since `lastCheck`. `poll_watcher` GETs the page, runs `extract_links` (RSS `<link>`, Atom `href=`, `<enclosure url=`, any `href=`, `http(s)` only, de-duplicated), keeps the links containing `pattern`, skips everything in `seen` and queues up to 20 new ones per poll. `seen` is capped so `state.json` cannot grow forever, and `POST /api/watchers/check` polls immediately. |
| `adaptiveConnections` | `measure_speeds()` (every second) compares the current total throughput of a download with the peak it already reached (`Shared::peaks`). Under 40 % of that peak for three consecutive samples, the job's connection count is halved (never below 1) — a busy origin gets fewer sockets instead of more. When the throughput comes back above 80 % of the peak, the count climbs back toward the configured value. |
| `uploadUrl` + `uploadUser` + `uploadPassword` | After `finish_download` the file is PUT to `<uploadUrl>/<file name>` with the shared client, adding basic auth when a user is set. Failures are logged and never roll back a completed download. |
| `shutdownWhenDone` | When the last queued download finishes and nothing else is pending, the machine is asked to power off — and the flag resets itself so the next run is normal. |

### 2.7 Rate limiting

`SpeedLimiter` is a token bucket: capacity `max(rate/4, 64 KiB)`, refilled by
elapsed time, and `consume(bytes)` sleeps the exact deficit when the bucket is
empty. The bucket can never hold more than its capacity, so a chunk larger than
that is paid in capacity-sized pieces — otherwise such a chunk could never be
afforded and the worker would wait forever.

Two limiters exist: one **global** (every worker of every download shares it) and
one **per download** created on demand by `limiter_for(id, limit)` when the record
carries its own `limit`. `0` disables a limiter;
changing a limit resets its bucket.

### 2.8 Finishing safely

When every segment reaches `pos == end`:

1. `file.sync_all()` — data is on disk before the name changes,
2. the checksum is verified if one was requested (`sha256`, `sha1`, `md5`,
   streamed in 1 MiB blocks on a blocking thread),
3. `rename(<name>.getwort.part → <name>)` — atomic on both target filesystems,
4. status becomes `completed`, and a toast/notification event is emitted;
5. `finish_download` then runs the automation hook and, when configured, the
   WebDAV upload — both after the rename, so a failed upload never touches the
   finished file.

If the checksum fails the part file is kept (`verified: false`) so the user can
see what happened and retry; nothing is renamed.

### 2.9 Crash safety

- `state.json` is written to `state.json.tmp` and renamed over the real file.
- A corrupt `state.json` is moved aside as `state.json.broken-<timestamp>`.
- On start, anything left `probing`/`downloading`/`queued` becomes `queued` when
  `autoResume` is on, else `paused` — segments and offsets are preserved, so the
  download continues from the exact byte.
- Removing a download signals its job, deletes the `.part` file after a short
  grace period (Windows keeps handles open), and optionally deletes the finished
  file.

## 3. API reference

All responses are JSON; errors are `{"error": "…"}` with a 4xx/5xx status.
Everything is bound to loopback by default. If `apiToken` is set, every `/api`
route except `/api/health` goes through the `require_token` middleware, which
accepts `Authorization: Bearer <token>` or `?token=` (for `EventSource`, which
cannot send headers) and answers `401 {"error": "unauthorized"}` otherwise.
`allowLan` only changes the bind address to `0.0.0.0` — the two switches are
independent, so you can open the port without a token if you insist.

| Method & path | Body | Result |
|---|---|---|
| `GET /api/health` | – | `{ok, name, version, engine}` |
| `GET /api/state` | – | `{downloads, settings, system, stats}` |
| `POST /api/downloads` mirrors | – | `mirrors[]` are extra sources, tried in order on retry |
| `GET /api/downloads` | – | `{downloads, stats}` |
| `POST /api/downloads` | `{url}` or `{urls: []}`, plus `dir`, `fileName`, `connections`, `checksum`, `checksumType`, `headers`, `start`, `mirrors[]`, `priority` (0-2), `limit` (bytes/s), `maxRetries` | `{added, errors, downloads}` |
| `GET /api/downloads/:id` | – | one download |
| `DELETE /api/downloads/:id?file=1` | – | `{ok, downloads}` |
| `POST /api/downloads/:id/action` | `{action}`: `pause` `resume` `retry` `start` `cancel` `open` `reveal`, plus `{action: "priority", value: 0-2}` and `{action: "limit", value: bytes/s}` | `{ok, download}` |
| `POST /api/downloads/actions` | `{action}`: `pause-all` `resume-all` `clear-completed` | `{ok, downloads}` |
| `GET` / `PATCH /api/settings` | patch of any setting: `downloadDir`, `maxConcurrent`, `connections`, `speedLimit`, `lowSpeedLimit`, `lowSpeedSeconds`, `lowSpeedAction`, `turboMinutes`, `schedule*`, `theme`, `accent`, … | `{settings, system}` |
| `GET /api/system` | – | system info |
| `GET /api/browse?path=` | – | `{path, parent, dirs[]}` (drives on Windows) |
| `POST /api/open` | `{target: "downloads" \| "data" \| "folder" \| "url", path?}` (a `url` target only accepts http/https) | `{ok}` |
| `GET /api/stats` | – | `{stats, history, uptime}` (counters + speed samples) |
| `GET /api/downloads/export` | – | portable `{format: "getwort", downloads: []}` |
| `POST /api/downloads/import` | `{data, format: "getwort" \| "aria2", start}` | `{added, errors, downloads}` |
| `GET /api/events` | – | SSE stream |
| `POST /api/turbo` | `{minutes}` | `{ok, until}` — 0 clears it |
| `GET /api/logs` | – | `{logs: [{at, level, message}]}`, newest last, capped at 300 |
| `GET /api/update` | – | `{ok, current, latest, url, newer, checkedAt}` or `{ok: false, error}` |
| `POST /api/tools/hash` | `{path, algorithm: "sha256" \| "sha1" \| "md5"}` | `{path, algorithm, hash}` |
| `POST /api/tools/check` | `{url}` | `{ok, status, size, resumable, contentType, ms}` |
| `POST /api/tools/cleanup` | – | `{ok, removed[], bytes}` |
| `GET /*` | – | the embedded React UI |

### 3.1 Download object

```jsonc
{
  "id": "…", "url": "…", "finalUrl": "…",
  "urls": ["https://mirror-1/…", "https://mirror-2/…"],   // url = urls[0]
  "category": "document",        // video audio image archive document program other
  "priority": 0,                  // 0 high, 1 normal, 2 low
  "limit": 0,                     // per-download bytes/s, 0 = global limit
  "maxRetries": 8,
  "fileName": "report final.pdf", "dir": "/home/me/Downloads/GetWort",
  "filePath": "…/report final.pdf", "partPath": "…/report final.pdf.getwort.part",
  "size": 17122494, "downloaded": 8192000,
  "status": "downloading",            // queued probing downloading paused completed failed canceled
  "createdAt": 1700000000000, "startedAt": 1700000001000,
  "speed": 2359296.0, "eta": 3.8,
  "connections": 8, "activeConnections": 8,
  "resumable": true, "etag": "\"abc\"", "lastModified": "…", "contentType": "application/pdf",
  "checksum": null, "checksumType": null, "verified": null, "error": null,
  "attempts": 1, "headers": null, "manualStart": false, "autoNamed": false,
  "segments": [{"start": 0, "end": 2140311, "pos": 1024000}]
}
```

### 3.2 Event stream

Rules ("packagizer") live in `Settings.rules`: each rule has a field (`url`,
`host`, `name`, `ext`), a case-insensitive pattern, and optional overrides for
the folder, priority, per-download limit and connection count. `Shared::add`
runs `match_rule` once, before the auto-sort step, and the first match wins per
field. The disk guard is the same idea for the filesystem: `min_free_disk` plus
a cached `fs2::available_space` check (at most once every three seconds) stops
`tick()` from starting new jobs and logs a warning instead.

The UI is two-way localised (`web/src/i18n.ts`): `document.documentElement.dir`
becomes `rtl` for Arabic, layout uses logical CSS properties (`padding-inline`,
`inset-inline-start`), and numbers, sizes and URLs get `unicode-bidi: plaintext`
so they never scramble inside right-to-left text.

`getwort` (`engine/src/bin/getwort.rs`) is a second binary in the engine crate:
a small CLI over the same REST API, so a headless box can be driven from a
shell script without the UI.

Turbo mode is a single `turbo_until: AtomicU64` in `Shared`: while it is in the
future, `effective_speed_limit()` returns 0 for every download, so both the
global limit and the scheduler window are bypassed without touching the saved
settings. The same field is shipped in `system`, which is how the toolbar knows
how many minutes are left. The slow-download watchdog keeps a `HashMap<id,
Instant>` of "has been below `lowSpeedLimit` since", updated by the same
half-second `measure_speeds` loop that feeds the speed graph; when the timer
passes `lowSpeedSeconds` the download is paused (bytes kept) or restarted from
zero, per `lowSpeedAction`.

`GET /api/events` is `text/event-stream`. The first message is `hello` with the
full state; after that, `download` events carry the whole updated download, so
the UI never needs a follow-up request.

```
data: {"type":"hello","downloads":[…],"settings":{…},"system":{…},"stats":{…}}

data: {"type":"download","download":{…},"reason":"progress"}   # progress | started | paused | status | completed | added
data: {"type":"removed","id":"…"}
data: {"type":"settings","settings":{…}}
data: {"type":"toast","level":"success","message":"…"}
data: {"type":"notify","title":"Download complete","body":"…"}
```

### 3.3 Browser extension bridge

`extension/` is a Manifest V3 add-on (no build step) that talks to the same REST
API. Two flows:

1. **Explicit** — context menu or popup → `POST /api/downloads`.
2. **Take-over** — `chrome.downloads.onCreated` cancels the browser download and
   re-adds the URL, but only when the option is on *and* `GET /api/health`
   answers, so a closed engine never costs you a file.

Pairing (§2.5j) sits on top of both: the options page trades the pairing code for
the API token once, and every later call carries it as a bearer token, so the
extension keeps working when the engine is locked down or listening on the LAN.

Because a normal web page must not be able to drive the engine, the API only
adds CORS headers for `chrome-extension://`, `moz-extension://` and
`safari-web-extension://` origins (plus a `OPTIONS` preflight short-circuit).

### 3.4 Capturing a download (extension)

`browser.downloads.onCreated` alone is not enough: in Chromium it fires while the
file is already being written and in Firefox there is no way to hold anything, so
a manager that only listens there loses races on small files. GetWort uses the
same three-stage split a native-messaging bridge does:

1. **`clickguard.js`** (content script, `document_start`, every page) intercepts a
   click whose anchor has `download` or whose URL ends in a known file extension,
   `preventDefault()`s it and asks the background worker. If the answer is
   `accepted` the engine has the download and nothing was written; otherwise the
   script replays the click, so the browser's own behaviour is preserved. A held
   modifier (`Alt`/`Ctrl`/`Shift`/`Cmd`) skips the guard.
2. **`downloads.onDeterminingFilename`** (Chromium only) fires between the
   response headers and the file being opened. Returning `true` holds the download
   until `suggest()` is called, which is the only race-free moment: the worker asks
   the engine with a 1.2 s watchdog, cancels the download when the engine accepts
   it, and always releases the hold so a slow or dead engine can never freeze the
   browser.
3. **`downloads.onCreated`** (Firefox; Chromium backstop) cancels first and decides
   second — the settings live in a memory snapshot refreshed through
   `storage.onChanged`, so the decision costs no `await`. If the engine refuses, the
   download is restored with `downloads.download()`. A shared `decided` map keeps
   the hooks from offering the same download twice.

Every path fails open: no engine, no engine answer, or a rule that says no, and the
browser keeps the file.

### 3.5 Native messaging host

Port scanning is a guess: the app may have moved, something may sit on 5178, or a
sandboxed page may make the API awkward to reach. Browsers solve this themselves
— an extension may ask the browser to *launch* a program and speak to it over
stdin/stdout with a 4-byte little-endian length followed by JSON.

That program is its own executable, `getwort-host`, in the `host/` crate, and the
mechanism lives in `engine/src/native.rs` as a library the app and the CLI share:

| Piece | Detail |
|---|---|
| `read_frame` / `write_frame` | The framing, with a 1 MiB cap (Chrome's own limit) and a clean EOF when the browser closes the pipe. Tested with hand-built bytes: short frame, truncated header, oversized frame, zero-length frame. |
| `find_engine` | Probes `127.0.0.1:5178-5197`, 400 ms each, and only accepts an answer whose `/api/health` says `app: "getwort"`. |
| `handle` | `{cmd:"ping"}` → port + version; `{cmd:"request", method, path, body, token}` → the same JSON the HTTP API would answer. Only `/api/*` paths are proxied, so the host is not a general-purpose proxy. The caller's token is used when it sends one (a paired browser from an older build); otherwise the host reads the engine's own `0600` token file. |
| `run_stdio` | The loop. `getwort-host` with no arguments runs it; the server binary no longer has this mode. |
| `install` | Writes `com.getwort.host.json` into every Chrome-likes `NativeMessagingHosts` directory on this OS plus Firefox's (`allowed_extensions: ["getwort@local"]`); on Windows it also writes one merged manifest under the data directory and the `HKCU\Software\<Browser>\NativeMessagingHosts\com.getwort.host` key. The `path` it writes is `host_binary()` — `GETWORT_HOST_BIN`, else this executable when it *is* the host, else `getwort-host(.exe)` next to it and in the installer's directories; never `PATH`, because a web page must not be able to choose the program. |
| `uninstall` | Removes those manifests and the registry keys. `--uninstall-native-host` on `getwort-host`, and the options page can ask the engine to do it, so an uninstall does not leave a manifest pointing at a deleted binary. |

The host starts the app when it is not running (`GETWORT_ENGINE_BIN`, then
`getwort(.exe)` next to the host and in the same installer directories), waits for
`/api/health` to answer, and keeps that child alive across calls; `--doctor`
prints the binary it would launch, the manifests it finds, and which port answers.

Chrome derives a native host's allowed origin from the extension **id**, and an
unpacked extension's id is a hash of its path — so the id cannot be guessed. The
app asks for it once (*Settings → Browser integration → Native messaging host*,
`POST /api/native/install {extensionId}`), validates that it looks like an id, and
reports which manifests exist (`GET /api/native`). `getwort-host
--install-native-host [id]`, `--uninstall-native-host` and `--doctor` do the same
from a terminal, and the installers run the first one so registration is not a
manual step.

On the extension side `engineFetch()` tries `chrome.runtime.connectNative(HOST)`
first and falls back to the port scan on the first failure, remembering that
(`nativeHost: false`) so the pipe is not retried on every request. A native call
carries **no token**: the browser already decided which extension may open the
pipe (the manifest's `allowed_origins`/`allowed_extensions`), and the host speaks
for the user who installed it. Pairing remains for the HTTP fallback only.

## 4. Frontend (`web/`)

- `store.ts` — a tiny store: `fetch('/api/state')` once, then an `EventSource` on
  `/api/events` applies events to the state. `EventSource` reconnects on its own;
  the UI shows "Reconnecting…" when the engine goes away.
- `App.tsx` — layout, drag & drop, paste, keyboard shortcuts.
- **Settings** is a two-pane dialog: a searchable section list
  (`SECTIONS` in `SettingsModal.tsx`, each with keywords so "proxy" finds
  *Connection*) on the left and grouped cards of rows on the right. Every control
  writes through `actions.updateSettings`, and sliders are debounced 320 ms so
  dragging one does not spam the engine.
- `components/` — `Sidebar` (status filters, totals, file-type filters, statistics
  entry), `Toolbar` (search, bulk actions), `DownloadList`/`DownloadRow`
  (progress, speed, priority/limit/mirror chips, actions), `DetailsPanel` (segment
  map, speed graph, queue & speed controls, metadata), `AddDownloadModal`
  (batch URLs, priority, per-file limit, mirrors), `StatsPage` (all-time and
  session totals, speed graph from `/api/stats`, type breakdown),
  `SettingsModal` (downloads, speed, network, automation, data import/export,
  appearance, about), `MissionControl` (the aggregate screen and its Link radar),
  `AutoPilotCard` (the pipeline editor inside *Settings → Automation*),
  `FolderPicker`, `Toast`.
- Two UI habits worth knowing: `App` sends `utcOffsetMinutes` once so the engine's
  night schedule matches the local clock, and — when enabled — polls the
  clipboard for links and opens the add dialog with the first URL it finds.
- The UI is a static single-page app: no server-side rendering, no globals, and
  all URLs are relative (`/api/...`) so the same build works in a browser, behind
  the Tauri window, or behind the dev proxy.
- `api.ts` keeps a token in `localStorage['getwort.token']`, sends it as a bearer
  header on every call (and as `?token=` for the `EventSource`, which cannot set
  headers), and on a `401` prompts once for the token and retries.
- `main.tsx` renders `MiniWidget` instead of `App` when the URL carries `?mini=1`:
  a 336×148 always-on-top window with the speed, the current file's progress and
  pause/resume, styled by the `.mini` rules in `styles.css`.

## 4b. Browser extension (`extension/`)

TypeScript in `src/`, bundled with esbuild by `scripts/build.mjs`, packaged for two
stores from one `manifest.json`.

| Piece | What it is |
|---|---|
| `src/background.ts` | The MV3 service worker (2.4k lines): click capture, download take-over, link grabber, media sniffer, badge, context menus, the message router. Bundled, because it imports the three modules below. |
| `src/lib/protocol.ts` | The contract with the host and the engine: `NATIVE_HOST`, the port window, the framed message shapes, `/api/health`'s fields, the disconnect classification. No browser, no network — a rename here is a compile error there. |
| `src/lib/settings.ts` | One typed `Settings` interface and one list of defaults, coerced on read. There used to be two hand-written lists that disagreed, so `paused`, `excludedSites`, `bypassKey`, `sniffMedia` and `preflight` were read out of a snapshot that never had them. |
| `src/lib/transport.ts` | How the engine is reached: native pipe first, then a scan of 5178…5197 that must answer `app: "getwort"`, one re-scan on failure, pairing, the health probe. Typed, shared by the worker and every page. |
| `src/{popup,options,media,clickguard,ask,welcome,diagnose,i18n}.ts` | Pages and content scripts. No imports, so they are transpiled in place and keep their top-level functions global, which is how the HTML loads them. |
| `scripts/zip.mjs` | The archive writer: entries sorted, every timestamp pinned to 1980-01-01, fixed attributes, deflate level 9. Two builds of one tree produce the same bytes, so a published SHA-256 can be reproduced. |

`npm run typecheck --workspace extension` is the strict project (`src/lib`); the
pages are held to `tsconfig.all.json`, which reports how many typing gaps remain
(202 today, from 251) — a ratchet, per file, printed by CI on every run.

The build is what is tested: `extension/test/run.mjs` builds first, then runs six
suites (sniffer 26, capture 57, pairing 24, diagnose 25, i18n 13, compat 24 — 169
assertions, 0 failed), three of
them against `dist/chrome/background.js` in a `vm` with a `chrome` stand-in. That
proves the logic and not the packaging.

The packaging is what the `windows-browser` CI job is for, and it asserts seven
things in a browser, not in a stand-in: the MV3 worker starts; `chrome.runtime.id`
read from inside the popup is the id the manifest `key` derives; the popup loads
and is screenshotted; `chrome.runtime.connectNative('com.getwort.host')` launches
the `getwort-host` built from the same commit and answers a `ping` with the engine's
port; a proxied `GET /api/state` answers 200 while the same request straight from
the page is 401 — because only the host holds the engine's token. Further up the
same job, the host is pinged by hand with a browser's argv and the registration is
read back out of the registry, so a failure says which of the four died.

It runs on `windows-latest` and with Playwright's Chromium rather than branded
Chrome. Both choices are forced. Branded Chrome stopped honouring
`--load-extension` in 2025, so it cannot load an unpacked build; and on Linux a
Chromium started with `--user-data-dir` resolves native hosts inside that profile,
where — with the manifest in six product directories *and* three system-wide ones
*and* the profile itself — the Playwright build still reported "Native host has
exited" without ever executing the manifest's `path` (the wrapper that logs its own
argv was never run, while the extension's own error changed from "not found" to
"has exited", so something was being read and it was not our file). Windows finds
hosts through the registry, which is a path this branch already proves by querying
it three times: install, runtime, uninstall.

`extension/test/browser/host-ping.mjs` is the same ping without a browser — a
framed `{"cmd":"ping"}` on stdin, the origin as the first argument, the reply
asserted — so a host that cannot start fails in seconds with a reason instead of
six minutes later as "Native host has exited".

## 5. Desktop shell (`src-tauri/`)

`main.rs` builds a Tokio runtime, starts the engine on **5178** — walking up to
5197 and only then falling back to port `0` — because the browser extension has
to be able to guess where the engine is,
and opens a `WebviewWindow` at `WebviewUrl::External(http://127.0.0.1:<port>)`.

- No IPC surface: the UI uses plain HTTP to the local engine, so there is no
  command allowlist to widen.
- The webview is the OS one (WebView2 on Windows, WebKitGTK on Linux) — nothing
  Chromium-shaped is bundled, which is where the RAM saving comes from.
- Icons live in `src-tauri/icons/` (generated from `build/icon.png`).
- **Close to tray.** `on_window_event(CloseRequested)` asks the engine's
  `Settings.close_to_tray` (default `true`): when it is on, `api.prevent_close()`
  plus `window.hide()` keep the process — and the downloads — alive; the tray
  menu's *Quit GetWort* calls `app.exit(0)`. With the setting off, the close
  button quits as usual.
- **Portable mode.** `portable_data_dir()` looks for a `getwort.portable` marker
  next to the executable (or `GETWORT_PORTABLE=1`) and passes
  `<exe dir>/data` as `StartOptions::data_dir`, so `state.json` travels with the
  folder instead of living in the OS config directory.
- The shell owns a **tray icon** (`TrayIconBuilder`, feature `tray-icon`): left
  click shows the main window, and the menu offers *Show*, *Mini speed widget*,
  *Pause all*, *Resume all* and *Quit*. Pause/resume call `Manager::pause_all` /
  `resume_all` on the engine handle the shell already owns, so the tray, the mini
  widget and the main window always see the same queue. The items carry
  `CmdOrCtrl+Shift+{G,M,P,R}` accelerators for when a window has focus (a truly
  global hotkey would need the `global-shortcut` plugin, which is not wired yet).
- The mini widget is a second window pointing at `{url}/?mini=1`, 336×148,
  always on top, no decorations; the webview renders the same React build.
- The tray is built with an explicit icon taken from `default_window_icon()`
  (the RGBA PNGs listed in `bundle.icon`); a tray without an icon registers on
  Windows/Linux but draws nothing, which is why setup fails loudly instead of
  building an invisible entry.
- `cargo tauri build` produces an AppImage + `.deb` on Linux and an NSIS
  installer on Windows.

## 6. Tests and CI

| Job | What it does |
|---|---|
| `Engine · tests` | `cargo test -p getwort-engine --all-targets` on Ubuntu |
| `App · compile` | `cargo check -p getwort-app` on Ubuntu **and** Windows (Tauri needs real system webview headers) |
| `UI · typecheck + build` | `npm ci`, `npm run typecheck`, `npm run build`, then fails if the committed `web/dist` is stale |
| `Installers` | on `v*` tags or `workflow_dispatch`: `cargo tauri build` on both OSes, the bundle uploaded as a workflow artifact **and** attached to the matching release (`gh release upload --clobber`), plus the portable `tar.gz` / `zip` |

Unit tests cover filename sanitising, `Content-Range`/`Content-Disposition`
parsing, percent decoding, byte formatting, segment planning (unknown size,
balanced splits, 512 KiB minimum, single-stream fallback), work stealing
(`claim_from` never overlaps, never goes below the floor, and still tiles the
file), categories, state persistence and hex encoding.

`engine/tests/engine.rs` is end-to-end: it starts a real `axum` source server on
a random port (ranges, ETag, redirects, a mirror that 500s) and drives the public
`Shared` API — multi-connection download with byte-for-byte verification,
pause/resume, checksum verification and mismatch, mirror fallback when the first
source dies, priority ordering under `maxConcurrent: 1`, a per-download limit that
only throttles that file, and a worker-pool run that proves every byte is written
exactly once.

When a job fails, CI posts the tail of the compiler output as a pull-request
comment, so the failure is readable from the PR instead of only in the logs.

## 7. Limits and next steps

- Segmentation starts from a fixed plan and grows by halving the largest range;
  it never merges two slow ranges back together, and stealing stops at 512 KiB.
- Mirrors must serve the same bytes (no per-chunk checksums yet), so a mirror
  that returns a different file is only caught by the final checksum.
- No FTP, no BitTorrent yet. DASH is one Period and one Representation (no
  multi-period switching, no `SegmentURL@mediaRange`), `SAMPLE-AES` and DRM are
  refused by name, and `#EXT-X-BYTERANGE` is not supported. There is no remux
  pass, so the output stays whatever the segments are (MPEG-TS or fMP4 with an
  init segment).
- A live playlist is finished as it was found: the job does not follow the
  window forward or wait for `#EXT-X-ENDLIST`, and a resume after the window
  moved starts the stream over rather than stitching two windows.
- Hand-rolled AES-128-CBC is decryption-only, constant-time nowhere, and tested
  against FIPS-197 vectors rather than audited; it exists so that a common
  stream shape works, not to protect a secret.
- Adaptive connections only ever shrink a job's socket count; they never raise it
  above what the download was configured with.
- Watchers remember at most a few thousand links per watcher, do not follow
  pagination, and rely on the pattern to filter rather than on a real feed reader.
- The API token is a shared secret in `state.json`; there is no per-client
  session, no rate limiting on auth attempts and no TLS. It is a LAN convenience.
- The native host needs an extension id to be installed for Chrome (Firefox only
  needs the gecko id), and it writes into the user's profile directories: a
  sandboxed install (`snap`, `flatpak`) cannot see them and has to fall back to
  the port scan. On Windows the registry is written with `reg.exe`, so a managed
  machine may refuse it — the report says which entries failed.
- Stream detection in the popup reads what the page itself already loaded
  (`<video>`/`<audio>`/`<source>` plus `performance.getEntriesByType('resource')`).
  A player that fetches its manifest from a worker, or a page that clears the
  resource timeline, shows nothing — that is why the port-scan/rules paths stay.
- AIMD is per process and in memory: restarting the engine forgets what a host
  taught it, and the loop only probes upward once a minute, so a host that
  recovers just after a refusal stays capped for a while.
- File DNA hashes on demand, never automatically: a 100 GB file would otherwise
  cost a full read the moment it lands, so a fresh entry says `unknown` until the
  user (or a `verify` step) asks. The ledger is a flat list of 1000 entries with
  no cross-file dedup — "these two files are identical" is a query the UI does not
  run yet.
- `dna.verify()` trusts the path it stored. A file moved by hand is `missing`
  until something relocates the entry; GetWort does not rescan the download
  folder looking for it.
- AutoPilot steps are deliberately small and sequential: there is no branching,
  no retry of a failed step, no per-step timeout, and `extract` shell-outs to
  `unzip`/`tar` instead of linking an archive crate. A pipeline that moves files
  across filesystems copies them (slow, no progress bar) and the outcome is only
  visible in the run log.
- Pipelines run in the order they are stored in `state.json`, and a run happens on
  a detached thread: nothing waits for it, so a `command` step can still be
  running when the next file finishes. Reports live in memory only (`RUN_CAP`
  40) — they are a feed, not a history file.
- Mission Control aggregates; it never acts. Mutating from that screen would need
  a per-card API, and mixing "look" and "do" is how dashboards start to lie.
- The Link radar keeps the last 72 samples (about three minutes) in component
  state, so it empties on reload — it reads the live number, not a stored series.
- `totalMemory`/`freeMemory` are reported as 0: reading it portably would need

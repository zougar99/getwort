# Ideas for the next rounds

A working list, not a wish list: every entry says what the feature does, where it
plugs into *this* codebase, the method (algorithm, data structure, protocol detail)
and how big the rock is. Effort is **S** (an afternoon), **M** (a round of its own),
**L** (a couple of rounds, touches more than one crate).

Nothing here is started unless it is picked; the roadmap in `README.md` stays the
short public version of this file.

**Shipped so far:** 1.1 DASH · 1.2 parallel stream segments · 1.3 AIMD per host ·
1.5 `Retry-After` + parked hosts · 1.8 stream checkpointing · 2.1 finished history
and the *Finished* page · 2.2 usage calendar and per-host totals · 3.1 signed
webhook · 3.2 inbox folder · 3.3 native messaging host · 3.5 pairing code · 4.1
stream detection in the popup · 6.1 property tests for the planners (+ AES-128 HLS,
which came with 1.1/1.2). Everything else below is still open.

---

## 1. Download core

### 1.1 DASH (`.mpd`) next to HLS — M · **shipped**
**What:** `SegmentTemplate`/`SegmentList` manifests play through the same path as
`.m3u8` today.

**How:** the HLS parser in `engine/src/job.rs` (`prepare_hls`, around the
`#EXT-X-MAP` / `BANDWIDTH` handling) becomes a small module with two front ends:
`parse_hls(text, base) -> Stream { init: Option<Url>, segments: Vec<SegmentRef> }` and
`parse_mpd(xml, base)`. MPD details that matter:

- `<Period>` → pick the first with a `<Representation>`; if a `Period` has
  `@duration` and the next starts at that time, concatenating periods is enough.
- `Representation` choice: highest `@bandwidth`, ties broken by `@height`.
- Addressing: `SegmentTemplate@media` + `$RepresentationID$`, `$Number$`,
  `$Time$`, `$Bandwidth$`, `%0Nd` padding from `@startNumber`/`@duration`/`@timescale`.
- Init segment: `<Initialization sourceURL=…>` or `@initialization`.
- Multi-file only — no `SegmentBase` byte ranges in the first version (they need a
  second offset layer in the writer).

An XML pull parser is not worth the dependency: MPD is regular enough to scan tags
with the same line-oriented approach the HLS parser uses, with a unit test per
addressing mode.

**Risk:** low. The writer already accepts "one init blob, then N byte runs".

### 1.2 Parallel HLS/DASH segments with a sliding window — S/M · **shipped**
**What:** streaming downloads stop being net-bound at one segment per round trip.

**How:** `fetch_hls_into_file` currently loops over segments. Instead:

1. build the full segment list with absolute output offsets (`offset[i] = sum(len[0..i])`)
   once the init segment is known — `#EXT-X-BYTERANGE` needs the same treatment;
2. run `min(settings.connections, 6)` futures over a shared `Vec<usize>` index using the
   existing `claim_from`-style atomic counter in `job.rs`;
3. each future writes with `pwrite`-style positioned writes (`std::os::unix::fs::FileExt`
   / `std::os::windows::fs::FileExt::seek_write`) so ordering does not matter;
4. each request still takes `shared.hosts.acquire(&host)` — the per-host budget already
   exists, so a stream cannot flood a CDN.

**Risk:** medium only on odd servers that stop serving out of order; keep a sequential
fallback behind `settings.connections == 1`.

### 1.3 Per-host congestion control (AIMD) instead of peak trimming — M · **shipped**
**What:** `adaptiveConnections` compares a job's throughput with its own best sample.
A real controller keeps a per-host window that grows while the host is happy and halves
on loss, which also helps *other* downloads to that host.

**How:** extend `engine/src/hosts.rs`:

```text
struct Cwnd { limit: f64, last_reduce: Instant }
on_ok(host):      limit += 1.0 / limit        // additive increase, once per RTT-ish
on_refusal(host): limit = (limit / 2).max(1.0) // multiplicative decrease, cool 30 s
effective = min(configured, learned, floor(limit))
```

The existing `record_refusal` already gets the signal (transport error, 429, 503).
Feed `on_ok` from `fetch_segment` after a successful response, and expose the window
in `/api/hosts` so the *Servers in use* panel shows `cwnd 6.4 → 8`.

**Risk:** low; it is additive to the current budget and can be disabled with `maxPerHost = 0`.

### 1.4 Hierarchical speed limits — M
**What:** a global limit, a per-group limit (video / archives / "night queue") and the
per-file limit, all respected at once.

**How:** `SpeedLimiter` is already a token bucket with `consume(bytes)`. Make it a tree:
`Group { bucket, children }`, `consume` takes from every ancestor before it returns.
Add `Settings.speedGroups: [{name, limit, categories[], dirs[]}]` and resolve the group
in `limiter_for(id, limit)` (`engine/src/manager.rs`), which today returns one limiter.

**Risk:** low, but the tick loop must not deadlock while holding a group lock — take the
tokens top-down with a fixed order.

### 1.5 Retry-After, jitter and per-status policy — S · **shipped**
**What:** `429` with `Retry-After: 120` should wait 120 s on that host, not retry in
200 ms; `503` should rotate the mirror; `404` should not retry at all.

**How:** in `fetch_segment`/the worker loop, map the status to a policy struct:

| Status | Action |
|---|---|
| `429`, `503` | honour `Retry-After` (seconds or HTTP-date), park the *host* for that long, rotate mirror |
| `5xx` other | exponential backoff `base * 2^attempt + jitter(0..250ms)` |
| `403`, `404`, `410` | mark the source dead, next mirror, no retry budget spent |
| transport error | backoff, count toward `maxRetries` |

Park the host in `HostLimits` (a `paused_until: Instant` per entry) so every worker
respects it at once — that is the piece that makes the policy visible.

### 1.6 Proxy pool with health scoring — M
**What:** a list of proxies, each with an EWMA success rate and a cooldown; a failing
proxy stops being used instead of failing every download.

**How:** `Shared::rebuild_client` builds one client today. Keep `Vec<Client>` (one per
proxy entry) and pick per request: highest `score = success_ewma - 2 * blocked_ewma`,
skip entries in cooldown. Update the score in `fetch_segment`. Settings shape:
`proxyPool: [{url, user, password, enabled}]`, UI table in *Settings → Connection*.

### 1.7 Validator cache for probes — S
**What:** repeated adds of the same URL skip the `HEAD` (and the surprise "size changed
since the part file").

**How:** a small `HashMap<url, {size, etag, last_modified, checked_at}>` in `Shared`,
TTL 10 min, written by `probe.rs` and read by `probe` before the network call. On a
resume, send `If-Range` with the cached validator and fall back to a full probe when the
server answers `200`.

### 1.8 Stream checkpointing — M · **shipped**
**What:** a paused/restarted HLS or DASH download resumes at the next missing segment
instead of from zero.

**How:** store the resolved segment list in the part-file **header** (magic + JSON
length + JSON), written once before the first byte. On resume: read the header, ask the
file size, derive `next_index = floor(size / average_segment)`, HEAD one segment to
confirm, continue. The atomic rename at the end already removes the header because the
final file starts at offset 0 of the payload.

---

## 2. Data and insight

### 2.1 A real Finished page — M · **shipped**
**What:** what the toast says, but for every file, and after a restart.

**How:** `engine/src/store.rs` grows `history.json` (capped, e.g. 500 entries:
`{id, fileName, size, dir, url, startedAt, completedAt, avgSpeed, checksum, verified,
uploaded}`), appended in `finish_download`. API: `GET /api/history?limit=`,
`DELETE /api/history`. UI: a *Finished* row under Library, columns for size, duration,
average, checksum, and buttons Open / Folder / Copy URL.

### 2.2 Usage calendar and per-host totals — S/M · **shipped**
**What:** *Statistics* gains a month grid (bytes per day) and a table of hosts with
bytes, sockets and average speed.

**How:** keep 366 daily buckets (`[u64; 366]` indexed by day-of-year, or a `Vec<(day,
bytes)>` pruned by age) plus a `HashMap<host, HostTotals>` updated in `finish_download`
and in the ticker. `/api/stats/daily`, and a small `<svg>` heatmap in the UI — no chart
library.

### 2.3 Content-duplicate detection — S · **next** (File DNA already stores one sha256 per finished file)
**What:** "you already downloaded this file, as `ubuntu-24.04.iso`" even when the URL
differs (mirrors, signed URLs).

**How:** after the rename, compute a cheap fingerprint: BLAKE3/SHA-256 of the first
64 KiB + the last 64 KiB + the size (the full hash is already optional via the checksum
tool). Keep `HashMap<fingerprint, path>` in `state.json`; compare before finishing and
raise an `info` toast with both paths. Full-file equality is only checked when the
fingerprint matches, so the cost is one read of 128 KiB per file.

### 2.4 File DNA — M · **shipped in 1.4.0**
**What:** every finished file gets a digital identity: path, size, source, the
SHA-256, a version count and one verdict (`unknown`, `ok`, `changed`, `missing`),
shown as a chip on the Finished page.

**How:** `engine/src/dna.rs` keeps `dna.json` (flat list, cap 1000) and is written
from `finish_download`. `POST /api/dna/verify` rehashes one entry (or the ones that
never had a hash) in `spawn_blocking`; a pipeline that moves a file calls
`Shared::relocate_download` so the entry follows it. `GET /api/dna` feeds the chips.

### 2.5 Mission Control — M · **shipped in 1.4.0**
**What:** one screen with the queue, the throughput, today/session/all-time bytes,
the disk guard, the busiest servers, the DNA verdicts, the last AutoPilot run and a
single *Needs attention* column — plus a Link radar of the last two minutes.

**How:** `GET /api/mission` returns the aggregate in one request; the page polls it
every 2.5 s and never writes. Alerts are computed (failed downloads, missing/changed
DNA entries, parked hosts, low disk), not stored.

---

## 3. Automation and integrations

### 3.1 Webhook with HMAC and retries — S · **shipped**
**What:** `POST https://…` with a JSON body when a download finishes, signed so the
receiver can trust it.

**How:** settings `webhookUrl`, `webhookSecret`, `webhookEvents: ["finished","failed","all_done"]`.
Body: `{event, file:{name,path,size,dir,url}, download:{id,checksum,verified}, at}`.
Header `X-GetWort-Signature: sha256=<hex hmac>` over the raw body. Send from a spawned
task with the shared client, 3 attempts with backoff, log one line per attempt. The
shell command hook already exists; this is its HTTP sibling.

### 3.2 Watch folder for link files — S · **shipped**
**What:** drop `links.txt` (or `.url`, `.metalink`, `.m3u`) into `~/Downloads/GetWort/inbox`
and it is queued, then the file is archived to `inbox/.done/`.

**How:** the watcher loop in `manager.rs` (`tick`, `check_watchers`) already runs every
minute; add `scan_inbox()`: read each new file, run the existing import path
(`import_downloads`: getwort JSON, aria2 input, metalink), then move it. Settings:
`inboxEnabled`, `inboxDir` (defaults to `<downloadDir>/inbox`).

### 3.5 Pairing code and engine identity — S · **shipped**
**What:** the extension proves it found *our* engine and trades a short code for the
API token, instead of trusting the first port that answers and making the user paste
32 hex characters.

**How (as built):** `Settings::pairing_code`, 8 chars from
`ABCDEFGHJKLMNPQRSTUVWXYZ23456789`; `POST /api/pair` normalises case/dashes and
returns the token (creating one if the engine had none); `/api/health` carries
`app`/`desktop`/`tokenRequired`/`pairing` but never the code; the extension's
`probe()` refuses unknown engines and `engineFetch()` sends the bearer token, flagging
a `401` as "needs pairing" in the popup and options page.

**Left for 3.3:** a native messaging pipe would still remove the port scan entirely.

### 3.3 Native messaging host instead of port probing — L · **shipped** (the identity half was 3.5)
**What:** the extension stops scanning 5178-5197 and talks to the engine over a pipe.

**How:**

1. the engine gets a `--native-messaging` mode: read a 4-byte LE length + JSON on stdin,
   answer the same way on stdout (messages: `{"cmd":"add","url":…}`, `{"cmd":"state"}`);
2. install a manifest per OS — Chrome: `~/.config/google-chrome/NativeMessagingHosts/<id>.json`
   (Linux), `HKCU\Software\Google\Chrome\NativeMessagingHosts\<id>` (Windows),
   `…/Application Support/…` (macOS), `"allowed_origins": ["chrome-extension://<id>/"]`
   (Firefox uses `allowed_extensions` with the gecko id);
3. the extension calls `chrome.runtime.connectNative(...)` and falls back to the HTTP
   scan when the port refuses (a dev build without the host installed).

The Tauri shell writes the manifest on first run, so the installer does not need a
separate step.

### 3.6 AutoPilot pipelines (post-download studio) — M · **shipped in 1.4.0**
**What:** named pipelines — a match (extensions, hosts, min size) plus ordered steps
(`verify`, `rename`, `move`, `extract`, `notify`, `command`) — that run when a file
finishes, with a run log and a *Run now* button. This is the "download → verify →
organize → extract → notify" chain from the MZ1 list.

**How:** `engine/src/pilot.rs`, stored in `Settings.pipelines` so `PATCH /api/settings`
edits it, dispatched from `finish_download` on a detached thread per matching
pipeline. The UI is `AutoPilotCard` inside *Settings → Automation*; three templates
ship with it.

### 3.4 Queue templates — S
**What:** "grab every `.iso` from this page, into `ISOs/`, at low priority" saved as a
named template, applied from the palette or the CLI.

**How:** persist `templates: [{name, kind: "urls"|"watcher"|"grab", dir, priority,
limit, connections, pattern}]`; `POST /api/templates/:name/apply` runs the existing add
path with the template's fields. The CLI gets `getwort apply <name> --url …`.

---

## 4. Browser extension

### 4.1 Sniff the playlist in the page — M · **shipped** (page-side: what the player already fetched)
**What:** sites that play HLS through `blob:` URLs never expose a download link; the
manifest URL does pass through the network.

**How:** an `onBeforeRequest`/`webRequest` (MV3: `chrome.webRequest` with host
permissions, or `declarativeNetRequest` for the redirect-only case) observer that
records `.m3u8`/`.mpd` URLs per tab, with the page's `Referer` and `Cookie` headers.
The floating button then sends the manifest URL plus the captured headers, and the
engine's `prepare_hls` does the rest. Firefox already has the blocking path in
`background.js`.

### 4.2 Per-site capture profiles — S
**What:** the extension stops guessing: a list of `{host, sizeFloorMb, extensions,
priority, dir, bypassKey}` evaluated before take-over.

**How:** `captureRules` in `extension/background.js` already composes `paused`,
`excludedSites`, `minSizeMb` and the extension filter. Replace the flat list with an
ordered array and `firstMatch(host)`; the options page gets a table (one row per site)
instead of a textarea. Keep the textarea import so existing settings keep working.

---

## 5. Desktop shell

### 5.1 Tray that tells you something — S
**What:** tray tooltip/menu with live speed and progress, instead of just a static icon.

**How:** in `src-tauri`, the existing tray setup already rebuilds the menu; drive it
from the engine's `/api/state` poll (already used for the mini widget): tooltip
`"12.4 MB/s · 3 active · 62%"`, and a `set_icon` with a progress ring drawn from a
`Vec<u8>` RGBA buffer every few seconds (canvas-free: draw the arc with integer math).

### 5.2 Global hotkey for the clipboard — S
**What:** one shortcut adds what is on the clipboard, from any app.

**How:** `tauri-plugin-global-shortcut` (or `global-hotkey` directly) registered in
`src-tauri/src/main.rs`, defaulting to `Alt+Shift+G`; on press read the clipboard,
validate `http(s)`, post to `/api/downloads`. Settings row with a key recorder.

### 5.3 Resume the queue on login, quietly — S
**What:** after a reboot, `autoResume` today wakes every paused download at once.

**How:** stagger by priority and host: on startup, sort `queued`/`paused` by priority
then size, start them at most one every 2 s, and let `HostLimits` throttle the rest.
Already needed to keep the per-host budget honest during boot storms.

---

## 6. Engineering hygiene

### 6.1 Property tests for the planners — S · **shipped**
`plan_segments(size, connections, resumable)` and the HLS/DASH parsers are pure
functions with sharp edges (size 0, connections > size, tiny segments, odd manifests).
Add `proptest` as a dev-dependency and assert invariants: segments are contiguous,
cover `0..size`, none smaller than `MIN_SEGMENT` unless it is the last, and the sum
equals the size.

### 6.2 Spans per download — S
`tracing` + `tracing-subscriber` with a per-download span (`id`, `host`, try index)
gives logs that can be filtered by download instead of a flat file. Keep the
`/api/logs` endpoint reading from a ring buffer layer so the UI does not change.

### 6.3 Fuzz the parsers — S
`cargo-fuzz` targets for `parse_hls`, `extract_links`, `import_downloads` and the
metalink reader; they eat attacker-controlled text today.

---

## Recommended next round

0. ~~1.5, 2.1, 2.2, 3.1, 3.2~~ — done in 1.1.0. ~~1.1, 1.2, 1.8, 3.5~~ — done in 1.2.0.
   ~~1.3, 3.3, 4.1, 6.1~~ — done in 1.3.0. ~~2.4, 2.5, 3.6~~ — done in 1.4.0 (the first
   three ideas from the MZ1 list: File DNA, Mission Control, AutoPilot).
1. **2.3 content-duplicate detection** — File DNA now stores one sha256 per finished
   file, so "you already downloaded this" is a query over data that already exists.
   A cheap 128 KiB fingerprint first keeps it honest on huge files.
2. **4.2 per-site capture profiles** — the popup now knows which manifests a page
   plays; a profile per site (folder, priority, quality) is the natural next step
   and it is all UI plus one settings array.
3. **Storage Galaxy (MZ1 #4)** — Mission Control already reports free space and DNA
   already knows sizes and paths, so a folder treemap is a view, not a new engine.
4. **Network Radar (MZ1 #5)** — the Link radar samples speed client-side today; the
   next step is to store a series in the engine and derive outages from it (worth it
   for the "adapt settings to link state" half of the idea).
5. **Hybrid acceleration (MZ1) — proposal only, `docs/HYBRID.md`.** A coordinator
   that splits a file between this machine and a VPS agent. The audit is written
   and gated on a benchmark (G1–G6): build nothing until a source-throttled origin
   proves that `T_hybrid ≤ 0.75 × T_direct` there *and* that a link-bound origin
   does not regress.
6. **1.4 hierarchical speed limits** — global / per-download / per-host buckets,
   the limiter is already a tree of one.
7. **6.3 fuzz the parsers** — `dash.rs`, the HLS playlist reader and
   `import_downloads` now eat attacker-controlled text and only have hand-written
   cases.

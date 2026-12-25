# GetWort against Prism — what is actually missing

[Prism](https://github.com/FortoGraphy/prism-download-manager) (`FortoGraphy/prism-download-manager`,
~6.2k stars, Rust + Tauri, MIT) is the closest thing on GitHub to what GetWort is
becoming: a modern, multi-connection downloader with a real UI. This document
compares the two **feature by feature against GetWort's source**, records what
was added as a result, and says plainly what is still missing and why it has not
been written yet.

Read on 2026-12-20. Prism's side comes from its README; GetWort's side comes from
this tree (`engine/src/…`, `web/src/…`), file by file.

## 1. Verdict in four lines

1. The transfer core is at parity: multiple connections, resume, checksums,
   mirrors, retries, speed limits, queueing, scheduling, clipboard, batch.
2. GetWort was **one whole feature behind** in the most visible way: a pasted
   video page. That gap is closed in this round (§3.1).
3. Two smaller parity gaps were real and are also closed: **remembered per-host
   limits survive a restart** (§3.2) and a video page can be queued from the
   **CLI** as well as the UI (§3.3).
4. Everything else in §4 is either a different product (BitTorrent), a
   different decision (shipping ffmpeg), or deliberately not made yet.

## 2. Feature by feature

Legend: **have** = in this tree today; **partial** = exists with a narrower
scope; **—** = not in GetWort; **added** = built in this round.

| Prism feature | GetWort | Evidence |
|---|---|---|
| Multi-connection segmented download | **have** — 1–32 connections per file, dynamic re-splitting of the slowest remainder | `engine/src/job.rs`, `engine/src/manager.rs:851` |
| Server-aware per-host connection limits | **have + added** — configured cap, learned cap (AIMD, refusal → `N-1`, 12 clean requests → probe up) and now **persisted** in `hosts.json` | `engine/src/hosts.rs` |
| Crash/sleep-safe resume, validator re-check | **have** — `.getwort.part` + `ETag`/`Last-Modified` comparison, refuses to append to a changed file | `engine/src/job.rs` |
| Dynamic segmentation (finisher takes half of the largest part) | **have** | `engine/src/job.rs` |
| Mirrors / alternative sources | **have** — tried in order | `AddInput.mirrors` |
| Retries with backoff | **have** (`maxRetries`, `Retry-After` honored) | `engine/src/job.rs` |
| Checksums | **have** — SHA-256 / SHA-1 / MD5, verified after the rename | `engine/src/job.rs` |
| Custom headers / auth | **have** — per-download headers, cookie jar, proxy, User-Agent | `job.rs` (~L590, L731) |
| Categories, queues, priority, scheduler, night window | **have** | `engine/src/manager.rs`, Settings → Schedule |
| Global / per-download speed limits, turbo | **have** | `engine/src/ratelimit.rs` |
| Clipboard monitor, batch add, list import | **have** (also aria2 list import) | `web/src/App.tsx`, `POST /api/downloads/import` |
| Browser extension | **have, self-distributed** — pairs with a code, no store listing; 1.8.0 adds cookies/Referer forwarding, a non-blocking media sniffer, MIME rules, "capture only with the key", all-images/all-videos/streams menus and a capture switch in the popup | `extension/`, [`extension/README.md`](../extension/README.md) |
| HLS + DASH | **have** — variant picking, parallel segments, AES-128 decryption, DASH `SegmentTemplate`/`List`/`Base` | `engine/src/job.rs` (`run_hls`), `engine/src/dash.rs`, `engine/src/aes.rs` |
| **Video/audio pages (yt-dlp, 1800+ sites)** | **added** — yt-dlp resolves a quality, the *engine* downloads it | `engine/src/video.rs`, `GET /api/video`, `POST /api/video/add` |
| **Per-host limits remembered across restarts** | **added** | `hosts.json`, `HostLimits::restore` |
| Site grabber | **have** (Site Grabber + Watchers) | Settings → Watchers |
| Localization | **have** (fewer languages than Prism's 17) | `web/src/i18n.ts` |
| Mini window | **have** | `web/src/components/MiniWidget.tsx` |
| BitTorrent / magnet | — | — |
| FTP / FTPS | — | `Manager::add` accepts only `http(s)` |
| Hugging Face downloads (name/link, per-file SHA-256, gated, mirrors) | **added** — the listing half of the browser, not an LM Studio folder | `engine/src/hf.rs`, `GET /api/hf` |
| Prism Send (LocalSend-compatible LAN transfer) | — | WebDAV *upload after finish* exists, receiving does not |
| MCP server + CLI for AI agents | **added** — `getwort mcp`, six tools over stdio JSON-RPC; the CLI existed already | `engine/src/mcp.rs`, [`AGENTS.md`](AGENTS.md) |
| Signed / notarized installers | — (Prism does not have them either) | — |
| Public benchmark page, live demo | — (GetWort measures with `mz1-bench` instead) | `engine/src/bin/mz1-bench.rs` |

## 3. What this round added

### 3.1 Video and audio pages, without a second downloader

Prism bundles yt-dlp's logic and downloads the media itself. GetWort does the
same split of labour, with one rule: **yt-dlp is a lookup tool, never the
downloader.**

- `video::probe` runs `yt-dlp -J` and returns a `VideoInfo` (title, uploader,
  duration, thumbnail, and the formats a person would actually pick).
- Formats are filtered to what this engine can fetch: plain HTTP(S) goes to the
  file path, `m3u8`/`m3u` to `run_hls`, `mpd` to `run_dash`. Storyboards,
  `rtmp` and DRM-only entries are dropped rather than offered.
- `video::resolve` picks the chosen format, takes the **direct CDN URL plus the
  headers that CDN expects** (`http_headers`, with a `Referer` fallback), and
  hands both to `Shared::add` as an ordinary download.
- Consequence, and the reason for the design: a video gets 32 connections,
  resume, checksum, the per-host budget, File DNA, AutoPilot and the history
  entry, because it *is* an ordinary download. There is no second data path to
  keep in sync.
- The binary is optional, never bundled. Missing it produces a sentence that
  says what to install and where to set the path (Settings → Automation →
  *yt-dlp path*, stored as `settings.ytDlpBin`).
- A fragmented quality is not refused: the manifest becomes a stream download
  named `.ts` (HLS) or `.mp4` (DASH), because the segment machinery already
  exists. Splitting is handled too: `crate::mux` runs `ffmpeg -c copy` over the
  pair (`getwort mux`, `POST /api/tools/mux`), so a page that offers only split
  video and audio produces one file. Prism *bundles* ffmpeg; this uses the one on
  the machine and names the gap when there is none — that difference is a
  licensing decision, not a capability one.

Surface: the add-download dialog grows a *Video or audio page* panel (probe →
pick a quality → download), `GET /api/video?url=…`, `POST /api/video/add`, and
`getwort video <page> [--format ID | --audio] [--dry]`.

### 3.2 A learned limit is not forgotten at shutdown

`hosts.rs` already learned "this server tolerates four sockets" and lowered the
per-host budget for 30 minutes. That memory died with the process, so the first
download after every restart re-taught the lesson the hard way — the thing
Prism's README calls out as "remembered".

Now `hosts.json` holds `{host, limit, saved_ms}` and `HostLimits::restore` puts
each lesson back **with its age**: a limit learned 20 minutes before the last
shutdown still has 10 minutes to live, and a lesson older than the TTL is
dropped instead of being treated as fresh. `Shared::save` rewrites the file only
when the set actually changed (fingerprint compare), so the write cost is paid
once per new lesson, not on every state flush.

### 3.3 The same thing from the terminal

`getwort video` resolves a page through the running engine and either lists the
qualities (`--dry`) or queues one (`--format 137`, `--audio`). It refuses an
unknown format id instead of silently downloading something else.

## 4. What was deliberately not added

- **BitTorrent / magnet.** Not a missing feature but a different protocol with
  its own peer state, choking algorithm, tracker traffic and legal surface. A
  half-version would be worse than none. If it ever lands, it is a separate
  worker process speaking the same API, not a branch inside `job.rs`.
- **FTP / FTPS.** `Manager::add` accepts only `http(s)` and the whole engine
  assumes `Range` + validators. FTP is its own client (`REST`, `SIZE`, `MDTM`)
  and a second resume path. Cost is high, and the audience overlap with
  torrents is larger than with GetWort's actual users.
- **Hugging Face model browser.** Tempting and cheap-ish (it is a listing API
  plus per-file SHA-256, which GetWort already verifies), but it is a *catalog*
  bolted onto a downloader. The honest way to do it here is an AutoPilot
  recipe plus a DNA verify, not a new screen. Worth revisiting.
- **Prism Send / LocalSend.** Receiving files over the LAN needs a server, a
  discovery protocol and a UI mode; GetWort already listens for its own API on
  the LAN. A "receive" mode is a real feature, and it is a product decision
  (GetWort is a downloader, not a transfer utility).
- **MCP server.** The positioning fits ("Download Intelligence Platform" with an
  agent surface), and `getwort` is already a complete CLI, so this is the single
  cheapest *differentiating* item left. It is also a new external contract that
  has to be designed rather than copied — hence a round of its own, not a
  corner of this one.
- **Chrome Web Store / AMO listing.** A distribution decision (review,
  publishing account, update channel), not code. The extension already pairs
  with a code and self-updates from the app.
- **Muxing split streams.** Needs an ffmpeg build in the installer (~60 MB) or
  a download-on-demand dance. Until then GetWort says so in the UI instead of
  pretending.

### 3.4 Second pass: the agent surface, and models

The two cheapest *differentiating* items from §6 were built rather than
promised, because both reuse what exists:

- **`getwort mcp`** — an MCP server over stdio, six tools, each one a REST call
  the UI already makes. A tool failure is `isError`, not a dropped connection;
  `paused: true` becomes `start: false`; a missing `url` is answered before the
  engine is touched. See [`AGENTS.md`](AGENTS.md).
- **`hf:owner/repo/file`** — the Hub's published SHA-256 for LFS files becomes
  the download's checksum, so weights are verified by the same finish path as
  everything else. Tokens are sent only to the Hub, mirrors are a setting, and
  the listing is best effort so an API outage never blocks a download.

### 3.5 Third pass: the two dialogs, not screenshots of them

Prism's two most visible surfaces are not features so much as *moments*: a link
arrives and it asks where to put it, and a file lands and it says so with three
buttons. GetWort had the data for both and neither dialog.

- **"Download file" (save dialog).** A capture is now a **record**, not a
  request: `POST /api/capture` creates the download *Paused*, marks it
  `needsTarget` so `tick()` will not start it, and spawns the one-byte probe
  (`size`, `Range` support, MIME, real name) *behind* the dialog: the extension
  only holds the browser's download for 1.2 s, so the HTTP answer cannot wait for
  a foreign server. The probe arrives as a second event and rewrites the row —
  including the filename, when `Content-Disposition` knows better than the URL
  did and the user has not typed over it. Prism's "✓ Resumable" and "64.0 MB"
  come from the same one-byte request. `GET /api/space?path=`
  answers the free-space line, walking up to the nearest parent that exists so a
  folder that is about to be created still shows numbers. The answer is
  `POST /api/downloads/:id/target`, which re-runs `unique_path_avoiding` — the
  dialog cannot overwrite a file it did not see. *Download later* is
  `start: false` (Paused, `manualStart`), *Cancel* removes the row.
- **"Remember this folder for …"** is a real setting, `Settings::category_dirs`,
  consulted by `add()` *before* the auto-sort subfolder and only when the caller
  passed no explicit folder. Editable in Settings → Downloads (with a *forget*
  button per entry), which is what makes the checkbox honest instead of a
  one-way ticket.
- **"Download complete" (sheet).** Rendered by the UI from the same SSE event
  that already raised the toast: name, `size · finished in Ns · average X MB/s`,
  the path with a copy button, *Open* and *Open folder* (both existing engine
  actions), and *Don't show again* → `doneDialog: false`.
- **The description field is stored**, not decorative: `Download::note`, shown
  in the details panel, capped at 500 characters.
- **Where the switch lives.** The app owns it: *Settings → Downloads → Ask where
  to save* (`askWhereToSave`), and the extension's *Sync from GetWort* copies it
  into its own storage so an extension that cannot ask still honours the answer.

What is still not copied: Prism's split "Download later ▾" (its menu is a
scheduler GetWort does not have — schedule *windows* are a speed limit here, not
a start time), and per-dialog translations for the 17 locales Prism ships.

Still missing from that list: BitTorrent, FTP, LocalSend — unchanged; muxing is
done (see above), with ffmpeg found on the machine rather than bundled,
and still for the reasons in §4.

## 5. Where GetWort is ahead, and should stay

- **Mission Control** — the whole queue as one screen, not a list.
- **AutoPilot Studio** — pipelines over finished files, with `relocate_download`
  as the only thing that can change a path.
- **File DNA** — hash identity, `versions`, verify later, the join key every
  other view uses.
- **Measurement, not claims** — `mz1-bench` proves what a hybrid can do before
  anything is built on it; Prism's numbers are a marketing table.
- **Resume that checks its own assumptions** — a changed `ETag` is refused, not
  appended to.

## 6. If the next round is about closing more of this

Cheapest-first, with the cost honestly stated:

1. ~~**MCP server**~~ — done in §3.4.
2. ~~**Hugging Face resolver**~~ — done in §3.4.
3. **FTP read path**: `REST`/`SIZE` resume in a `ftp.rs` behind the same
   `probe`/`job` interface. Days, not hours. This is now the largest real gap.
4. **LocalSend-compatible receive** (Prism Send): discovery plus an HTTP
   receiver; fits next to the existing `allow_lan` mode.
5. **Muxing**: only if GetWort starts shipping ffmpeg, i.e. accept the installer
   weight. Otherwise keep saying what it cannot do.

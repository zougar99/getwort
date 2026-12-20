# GetWort browser bridge

A Manifest V3 extension that hands downloads to the local GetWort engine.
Current version: **1.7.0**.

## Build the store packages

```bash
./extension/build.sh
```

`extension/dist/` then holds two archives, because the stores disagree about
background pages:

| File | For | Background |
|---|---|---|
| `GetWort-1.7.0-chrome.zip` | Chrome, Edge, Brave | `background.service_worker` (MV3) |
| `GetWort-1.7.0-firefox.zip` | Firefox / addons.mozilla.org | `background.scripts` (event page — Firefox has no MV3 service workers, and AMO rejects the `service_worker` key) |

`web-ext lint --source-dir extension/dist/firefox` reports **0 errors, 0 warnings**.

## Talking over a pipe (native messaging host)

Scanning `5178-5197` always works, but it is a guess. With the native host
installed the browser launches the engine itself and speaks framed JSON to it —
no port, no CORS, no stale scan.

1. In the app: **Settings → Browser integration → Native messaging host**, paste
   the extension ID from `chrome://extensions` (Firefox matches the gecko id
   `getwort@local`, no id needed) and press **Install host**.
2. That writes `com.getwort.host.json` into every browser profile directory on the
   machine and, on Windows, the `HKCU\…\NativeMessagingHosts` key. Restart the
   browser.
3. From a terminal the same thing is `getwort-server --install-native-host <id>`,
   and `--native-status` prints every path with what exists.

`engineFetch()` tries the pipe first, falls back to the port scan on the first
failure and remembers the answer in `chrome.storage.local` (`nativeHost`), which
the options page shows as *transport: native messaging host / HTTP on loopback*.

## Pairing with the engine

Port scanning alone cannot tell GetWort from anything else listening on
`127.0.0.1`, and pasting a 32-character token by hand is a step people skip. So:

1. the engine answers `/api/health` with `app: "getwort"`, `tokenRequired` and
   `pairing` — the extension only adopts a port whose answer says `getwort`
   (older engines: `name`), and never a stranger's HTTP server;
2. **GetWort → Settings → Browser integration** shows an 8-character **pairing
   code** (no `0/O/1/I`, readable out loud) with *Copy code* and *New code*;
3. paste it into **extension options → Pairing → Pair**: the extension calls
   `POST /api/pair` and stores the API token it gets back, then sends
   `Authorization: Bearer …` on every request. *Forget* drops the token.

A `401` from the engine sets an `unauthorized` flag: the popup then says
**“engine :5178 — needs pairing”** instead of showing a queue it cannot read, and
the options page says what to do. Nothing is written to disk on the extension
side beyond `chrome.storage.local`.

## Streams on the page

The popup lists the HLS/DASH manifests the page is already playing or has fetched:
`<video>`/`<audio>`/`<source>` plus `performance.getEntriesByType('resource')`,
filtered to `.m3u8`/`.mpd`. Each row is a button that queues the stream in the
engine; the engine picks the best variant and fetches the segments. This reads
what the page already loaded — it does not intercept network traffic, so no
`webRequest` permission is involved.

## Publish to addons.mozilla.org

**From GitHub (no local tooling):**

1. Get credentials at <https://addons.mozilla.org/developers/addon/api/key/>
   ("Generate new credentials" → JWT issuer + secret).
2. Add them to the repository as `AMO_JWT_ISSUER` and `AMO_JWT_SECRET`
   (Settings → Secrets and variables → Actions).
3. Actions → **extension** → *Run workflow* → channel `listed` (public update) or
   `unlisted` (self-hosted `.xpi`). The job builds both archives, lints the
   Firefox one and calls `web-ext sign`, which uploads it to your AMO listing.

**From your machine:** `./extension/sign.sh` (with `WEB_EXT_API_KEY` and
`WEB_EXT_API_SECRET` exported) runs the same `web-ext sign` locally; `CHANNEL=unlisted`
produces a self-hosted `.xpi` instead of a public version. The keys are read from
the environment only — **never** paste them into the repository, a workflow file or
a commit.

**By hand:** sign in to <https://addons.mozilla.org/en-US/developers/addons>,
open the add-on → **Upload New Version** → pick
`extension/dist/GetWort-1.7.0-firefox.zip`. AMO runs its own validation; the zip
has to keep the same `browser_specific_settings.gecko.id`
(`getwort@local`) as the published version, otherwise AMO treats it as a new
add-on.

## Install

**Chrome / Edge**

1. `chrome://extensions` → enable **Developer mode**.
2. **Load unpacked** → select this `extension/` folder.
3. Open the extension's **Options**, press **Find my engine**, then paste the
   pairing code from the app if the engine asks for one.

**Firefox**

1. `about:debugging#/runtime/this-firefox` → **Load Temporary Add-on**.
2. Pick `extension/manifest.json`.
3. Options → engine port.

## Point it at the engine (usually nothing to do)

The desktop app listens on **`127.0.0.1:5178`** and only walks upwards
(5178 → 5197) when another program owns that port; a random port is the last
resort. The extension **finds it by itself**: on the first call it probes the
saved port and then 5178…5197 in parallel, keeps the one that answers, stores it
and retries once if a request fails — so restarting the app on a different port
is invisible to you.

*Options → **Find my engine*** runs the same scan on demand and prints the port it
found. If it says *not found*, the app is not running (it lives in the tray — a
closed window is not a closed app) or another program is on 5178…5197.

Running the engine from a terminal instead: `GETWORT_PORT=5178 cargo run -p getwort-engine`.

## How a download is captured

Three paths, because the browsers differ — the same split a download manager with
a native helper uses:

| Path | When | What happens |
|---|---|---|
| **Click capture** (`clickguard.js`, all pages) | You click a link that looks like a file (or carries `download`) | The click is stopped **before** the browser starts anything, the URL goes to the engine; if the engine declines or is closed, the click is replayed as a normal navigation, so the browser saves it. Hold **Alt/Ctrl/Shift/Cmd** to skip the guard entirely. |
| **`downloads.onDeterminingFilename`** (Chromium) | The download bypassed the click guard (redirect, `Content-Disposition`, JS-initiated) | Its document is held after the response headers: the engine is asked, and an accepted download is cancelled; a refused one is released with `suggest()` and the browser keeps it. A 1.2 s watchdog releases everything if the engine stalls. |
| **`downloads.onCreated`** (Firefox, and Chromium as a backstop) | The download already exists | Cancelled immediately — the decision is made from an in-memory copy of the settings, so nothing is awaited first — then offered to the engine; if the engine says no, the download is handed back with `downloads.download()`. |

Both download hooks share one `decided` map, so a download that the filename hook
already handled is never offered twice.

## What it does

| | |
|---|---|
| Context menu | Right-click a link, image, video, audio, selection or page → **Download with GetWort**, **Download this page** or **Send every link on this page**. |
| Popup | Engine state (with a coloured dot), live speed, active and queued counts, an URL field with a priority picker, *Grab links · N*, pause-all / resume-all, and the last five downloads with progress. |
| Link grabber | Collects every `http(s)` anchor plus `video` / `audio` / `source` / `img` sources, de-duplicates them, filters by extension (see Options) and sends up to *links-per-grab* in one batched `POST /api/downloads`. |
| Badge | The toolbar icon shows how many downloads are running, refreshed every minute and after every action. |
| Keyboard | `Alt+Shift+D` sends the current page, `Alt+Shift+L` grabs every link on it. Rebind under `chrome://extensions/shortcuts`. |
| Take-over | Optional: GetWort takes the download instead of the browser — see *How a download is captured* below. Per-download rules: only while the engine answers, only above a size floor, only for the extensions you list. |
| Options | Engine port (*Find my engine*), default folder, priority, links per grab, notifications, take-over on/off, remove-the-browser-copy, minimum size in MB, extension allow-list, **pause capture**, **sites to leave alone**, and the **bypass key**. |

The extension calls the same REST API the app uses (`POST /api/downloads`,
`GET /api/health`, `GET /api/downloads`, `GET /api/stats`,
`POST /api/downloads/actions`). The engine only answers CORS for
`chrome-extension://` and `moz-extension://` origins, so ordinary web pages still
cannot reach it.

## Permissions

| Permission | Why |
|---|---|
| `contextMenus` | The right-click entry. |
| `downloads` | Detect (and optionally cancel) browser downloads for take-over. |
| `storage` | Remember the port, folder and priority. |
| `notifications` | Tell you when a link was handed over or the engine is down. |
| `activeTab` | Fill the popup with the current URL. |
| `scripting` | Read the links out of the active tab for the grabber (only when you ask). |
| `alarms` | Refresh the download-count badge every minute while the browser runs. |
| `host_permissions` (localhost) | Talk to the engine on loopback. |

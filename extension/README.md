# GetWort browser bridge

A Manifest V3 extension that hands downloads to the local GetWort engine.
Current version: **1.8.1**.

## Build the store packages

```bash
./extension/build.sh
```

`extension/dist/` then holds two archives, because the stores disagree about
background pages:

| File | For | Background |
|---|---|---|
| `GetWort-1.8.1-chrome.zip` | Chrome, Edge, Brave | `background.service_worker` (MV3) |
| `GetWort-1.8.1-firefox.zip` | Firefox / addons.mozilla.org | `background.scripts` (event page — Firefox has no MV3 service workers, and AMO rejects the `service_worker` key) |

`web-ext lint --source-dir extension/dist/firefox` reports **0 errors, 0 warnings**,
and CI now runs that plus `node --check` on every script on every push, so a
broken extension can no longer reach a release.

## What 1.8.1 added: the app asks where the file goes

Prism's *Download file* dialog, wired to the real engine instead of a mockup.
A capture is no longer queued behind your back: the extension posts it to
`POST /api/capture`, the engine creates the row **Paused** and fetches one byte
to learn the real name, size, MIME type and range support, and the app window
opens a dialog with the address, the name, a green **Resumable** chip, the
`host:port`, the size over the **free space behind the folder**, *Save to* +
*Browse…*, a *Category* select, **"Remember this folder for …"**, an optional
description and **Download later / Cancel / Start download**. Answering it is
`POST /api/downloads/:id/target`; a remembered folder is kept in
`settings.categoryDirs` and applied by every later download of that kind.

*Options → Ask where to save, in GetWort* is the extension's copy of the switch
and *Sync from GetWort* overwrites it from the app, so the app's
*Settings → Downloads → Ask where to save* is the one that counts. With it off,
capture behaves like 1.8.0: queued immediately, no questions.

The other half is the **Download complete** sheet — name,
`size · finished in Ns · average X MB/s`, the path, *Open* / *Open folder* /
copy path, and *Don't show again*.

## What 1.8.0 fixed (and why it looked like "the extension does not work")

1. **The capture path never sent the API token.** `POST /api/downloads` was a bare
   `fetch` with no `Authorization` header, so the moment the engine had a token —
   which is exactly what pairing creates — every take-over was answered `401` and
   silently declared "declined", while the popup (which used the token) looked fine.
   Every engine call now goes through `engineFetch`, which brings the native host,
   the bearer token and the port re-scan with it.
2. **`nativeMessaging` was missing from the manifest.** The native host could be
   installed from the app, and the extension could never open it: `connectNative`
   threw and the code fell back to HTTP forever. Permission added.
3. **The popup read the statistics one level too high.** `/api/stats` answers
   `{ stats: { active, queued, currentSpeed }, history, uptime }`; the popup read
   `summary.active`, so speed and both counters showed `0` while downloads ran.
4. **Progress used a field that does not exist.** The engine sends `size`, the
   popup read `total` — every row said `0%`.
5. **A capture that the engine refused was invisible.** It now flashes a red `!`
   on the toolbar for a minute, so "the app took it" and "nothing happened" look
   different.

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

## Media on the page (the sniffer)

Two sources, because the interesting media is the media the DOM never shows:

- **`webRequest.onHeadersReceived`, non-blocking.** It only watches responses:
  HLS/DASH manifests are always kept, progressive `video/*`+`audio/*` is kept when
  `Content-Length` says it is at least 64 KiB, and segments (`.ts`, `.m4s`) are
  dropped — a four-second chunk is not a download. `googlevideo.com` is ignored on
  purpose: YouTube is resolved by the app, not by guessing at chunks.
- **The page's own list** (`<video>`/`<audio>`/`<source>` and
  `performance.getEntriesByType('resource')`), used when the sniffer saw nothing.

The lists live in `chrome.storage.session`, keyed by tab, cleared when the tab
navigates, capped at 30 entries. The popup shows them with a `HLS` / `DASH` /
size button per row.

## Cookies, and the Referer that is actually sent

Half the files behind a login need the session's cookies, and a CDN that checks
`Referer` needs the header the page really sent. Prism calls this its correlator;
GetWort does it with two non-blocking sources:

- `webRequest.onSendHeaders` remembers, for a minute and for the whole URL,
  `Cookie` / `Referer` / `User-Agent` / `Origin` (`extraHeaders` in
  `extraInfoSpec` is what makes `Cookie` visible at all — Chromium accepts it,
  Firefox rejects it, so the listener is registered twice-catch);
- `chrome.cookies.getAll({url})` fills the cookies in when the first source never
  saw the request (a download started straight from a `Content-Disposition`).

They ride along as `headers` in `POST /api/downloads`, so the engine sends them
with **every** segment request, and they go to your own engine on loopback only.
Turn it off with *Send cookies and Referer* in the options.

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
`extension/dist/GetWort-1.8.1-firefox.zip`. AMO runs its own validation; the zip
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
| Context menu | Right-click a link, image, video, audio, selection or page → **Download with GetWort**, **Download this page**, **Send every link / every image / every video / the streams this page plays**. |
| Popup | Engine state (with a coloured dot), live speed, active and queued counts, an URL field with a priority picker, *Grab links · N*, pause-all / resume-all, **all images / all videos**, **Open GetWort**, a **take-over switch**, the page's media with a button per row, and the last five downloads with progress. |
| Link grabber | Collects every `http(s)` anchor plus `video` / `audio` / `source` / `img` sources, de-duplicates them, filters by extension (see Options) and sends up to *links-per-grab* in one batched `POST /api/downloads`. |
| Badge | The toolbar icon shows how many downloads are running, refreshed every minute and after every action. |
| Keyboard | `Alt+Shift+D` sends the current page, `Alt+Shift+L` grabs every link on it. Rebind under `chrome://extensions/shortcuts`. |
| Take-over | Optional: GetWort takes the download instead of the browser — see *How a download is captured* below. Per-download rules: only while the engine answers, only above a size floor, only for the extensions you list. |
| Options | Engine port (*Find my engine*), default folder (*Sync from GetWort* adopts the app's own), priority, links per grab, notifications, take-over on/off, remove-the-browser-copy, minimum size in MB, extension **and MIME** allow-lists, **pause capture**, **sites to leave alone**, the **bypass key**, **capture only with the key**, **send cookies and Referer**, and **watch the page for media**. |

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
| `nativeMessaging` | Speak to the app over the pipe instead of scanning ports. Without this permission the native host can never be opened — it was missing before 1.8.0. |
| `cookies` | Read the session's cookies for the URL being downloaded, so a logged-in file works. Only sent to your engine. |
| `webRequest` | Remember the request headers (`Cookie`, `Referer`, `User-Agent`, `Origin`) and spot HLS/DASH/progressive media. Non-blocking: it observes, it never alters or delays a request. |
| `tabs` | Clear a tab's media list when it navigates. |
| `host_permissions` (localhost) | Talk to the engine on loopback. |

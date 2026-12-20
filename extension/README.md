# GetWort browser bridge

A Manifest V3 extension that hands downloads to the local GetWort engine.

## Install

**Chrome / Edge**

1. `chrome://extensions` → enable **Developer mode**.
2. **Load unpacked** → select this `extension/` folder.
3. Open the extension's **Options** and set the engine port.

**Firefox**

1. `about:debugging#/runtime/this-firefox` → **Load Temporary Add-on**.
2. Pick `extension/manifest.json`.
3. Options → engine port.

## Point it at the engine

The engine listens on `127.0.0.1:5178` by default (`GETWORT_PORT` / `PORT`).
The desktop app starts the engine on a free random port, so either:

- run the engine yourself with a fixed port: `GETWORT_PORT=5178 cargo run -p getwort-engine`, or
- read the port from the app (Settings → About) and type it in the extension options.

## What it does

| | |
|---|---|
| Context menu | Right-click a link, image, video, audio, selection or page → **Download with GetWort**, **Download this page** or **Send every link on this page**. |
| Popup | Engine state (with a coloured dot), live speed, active and queued counts, an URL field with a priority picker, *Grab links · N*, pause-all / resume-all, and the last five downloads with progress. |
| Link grabber | Collects every `http(s)` anchor plus `video` / `audio` / `source` / `img` sources, de-duplicates them, filters by extension (see Options) and sends up to *links-per-grab* in one batched `POST /api/downloads`. |
| Badge | The toolbar icon shows how many downloads are running, refreshed every minute and after every action. |
| Keyboard | `Alt+Shift+D` sends the current page, `Alt+Shift+L` grabs every link on it. Rebind under `chrome://extensions/shortcuts`. |
| Take-over | Optional: cancels a download the browser just started and sends the same URL to GetWort — only while the engine answers, only above a size floor, and only for the extensions you list. |
| Options | Engine port, default folder, priority, links per grab, notifications, take-over on/off, remove-the-browser-copy, minimum size in MB, extension allow-list. |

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

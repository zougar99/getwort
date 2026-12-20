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
| Context menu | Right-click a link, image, video, audio or page → **Download with GetWort**. |
| Popup | Adds the current tab's URL with a priority, shows whether the engine is up, lists the last five downloads. |
| Take-over | Optional: cancels a download the browser just started and sends the same URL to GetWort. |
| Options | Engine port, default folder, priority, take-over on/off. |

The extension calls the same REST API the app uses (`POST /api/downloads`,
`GET /api/health`, `GET /api/downloads`). The engine only answers CORS for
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
| `host_permissions` (localhost) | Talk to the engine on loopback. |

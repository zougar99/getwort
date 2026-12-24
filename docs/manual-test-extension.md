# Manual test: the extension, without building the app

Everything here runs against **the app you already have installed** (v1.0.2).
No Rust, no compile, no CI. Ten checks, about five minutes.

Load the extension first:

1. `chrome://extensions` → **Developer mode** (top right)
2. **Load unpacked** → pick the `extension/` folder (or unzip
   `GetWort-1.9.0-chrome.zip` somewhere and pick that)
3. If an older copy is already installed, **remove it first** — two copies fight
   over the same port and the menus.

Keep the app **running** (tray icon). The popup should say
`engine :PORT · vX.Y.Z`.

---

## The ten checks

### 1. The app is found, and it says which version

Open the popup. Expected: `engine :5178 · v1.0.2` (port may differ).

- **"engine not found"** → the app is not running, or it is on a port the
  extension did not scan. Start the app.
- **"needs pairing"** → expected on a paired engine. Options → Pairing → paste
  the code from Settings → Browser integration.
- **No version after the port** → the app answered `/api/stats` but not
  `/api/health`, i.e. an older build. Everything else still works.

### 2. Click a download link — the extension must **ask you**

This is the check that was failing: the file stayed in the browser and nothing
asked anything.

Expected now: the browser download is taken away and a notification appears —
**GetWort — download now?** with three buttons:

| Button | What happens |
|---|---|
| **Download now** | the row starts; the file lands in the folder GetWort remembers |
| **Later** | the row stays paused; the app shows it and you start it whenever |
| **Cancel** | the row is deleted from GetWort; nothing is downloaded |

If the app is new enough to open its own "where do you want it?" window, that
window is the question and no notification appears — same three answers.

If **nothing** happens, open the popup: it now prints the last decision, e.g.
`Last capture 21:04:11: declined: HTTP 404` or `Last refusal: no answer`. That
line is the whole diagnosis.

**If the popup says `take-over is off`**, that is the cause: the switch is in the
popup and in Options, and it used to be off by default.

### 2b. A plain download is captured

Click any direct `.zip` or `.pdf` link. Expected: the app opens its save dialog
(or saves straight away, depending on your setting) and the download appears in
the list.

### 3. **Two identical clicks make one file, not two**

Click the same link twice in a row, slowly. Expected: **one** entry in the app.

This is the duplicate guard. If you get two files, tell me — it means the URL
identity check is not matching on your site.

### 4. A video page shows streams, with quality

Open a page with a player (YouTube, or any HLS test page). Open the popup →
**Media on this page**. Expected: stream rows, and where the URL names a
quality, the button reads `HLS · 1080p` instead of a bare `HLS`.

- **Empty list** → the sniffer saw nothing. Open `chrome://extensions` →
  service worker → Console, and run the diagnostics below (**check 9**).

### 5. **A player inside an iframe is found**

This is the change from this round. A page whose player lives in an embedded
frame (most news sites, many course sites) used to show **nothing**.

Expected: the streams appear anyway. Before this change the list was empty.

### 6. One film fetched in ranges is one row

On a site that streams video in byte ranges, the media list used to fill with
the same file twelve times, each 1 KB. Expected now: **one row**, with the real
total size (`520 MB`, not `1 KB`).

### 7. Old downloads do not come back

Right-click a link → **Download with GetWort**. Expected: a new entry.
Then right-click the *same* link again on a different page. Expected: it is
offered again (it is a new click), but check 3's duplicate rule still holds
inside one page.

### 8. Right-click menus are all there

Right-click on: a page background, a link, a selection, an image, a video.
Expected: GetWort entries for the ones that apply — page, link, selection,
images, videos, streams. A missing entry means `contextMenus` creation failed;
it is logged in the service worker console.

### 9. Diagnostics answer "why did it not take my download?"

Open the service worker console (`chrome://extensions` → **service worker**),
then:

```js
chrome.runtime.sendMessage({ type: 'diagnostics' }, (r) => console.log(r))
```

Expected: `{ port: 5178, capture: { askWhereToSave: true }, recent: [...] }`.

`recent` is the last 20 decisions, each with a reason:

| reason | meaning |
|---|---|
| `handed off` | it worked |
| `skipped: rules` | your own rules/settings said no |
| `declined or unreachable` | the app did not answer within the timeout |

If a download vanished and `recent` is empty, the extension never saw the
request — a `webRequest` permission problem, not a rule problem.

### 10. The pause switch pauses

Popup → the capture switch off. Click a download link. Expected: the browser's
own download bar appears and the app stays silent. Switch it back on and repeat:
expected: GetWort takes it again.

---

## What this cannot test

The app's side of every one of these. The extension sends a request; whether the
engine queues it, writes it, and shows it is the 106 commits that **have never
been compiled** — `cargo` does not exist in the sandbox I work in and CI is
blocked at the account level. So:

- the extension half is what you are testing here
- the engine half is still unverified, and stays unverified until someone
  compiles it on a machine that has Rust

If checks 1–10 pass and the app still does not write a file, the fault is on the
engine side, and the saved `/api/capture` response in the app's log is what I
would need.

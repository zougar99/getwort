# Capture protocol — what the extension sends today, and the decision that is missing

Written after comparing GetWort's extension with Prism Download Manager's
(`FortoGraphy/prism-download-manager`, MIT, architecture doc §6). Everything in
§1–§2 is quoted from this repository, with line numbers. §3–§6 is Prism's design,
restated, and §7 is what GetWort would have to add.

---

## 1. What happens on a click, today

Two hooks can see a download: a content script that stops the click before the
browser starts one (`extension/clickguard.js`), and `chrome.downloads.onCreated`
(`extension/background.js:1053`). The second one is the fallback, and it runs in
this order:

```
chrome.downloads.onCreated
  ├─ 1059  chrome.downloads.cancel(item.id)      ← the browser copy is killed FIRST
  ├─ 1060  markDecided(item.id)
  └─ 1063  offerToEngine({ url, referrer })       ← …then the app is asked
             │
             ├─ 111  GET  /api/health           (probe, 900 ms timeout)
             └─ 962  POST /api/capture   or   POST /api/downloads
```

The payload is one of exactly two shapes (`background.js:962-989`):

```jsonc
// askWhereToSave is on (default): create the row paused, let the app ask
{ "url": "https://…/file.zip", "start": false,
  "fileName": "file.zip",                 // optional
  "headers": { "Cookie": "…", "Referer": "…" } }   // when sendSession, :443-455

// askWhereToSave is off: queue it and start, no questions
{ "urls": ["https://…/file.zip"], "start": true, "priority": 1,
  "dir": "D:\\Downloads",
  "fileName": "file.zip",
  "headers": { … } }
```

`offerToEngine` returns a **boolean**: `Boolean(response && response.ok)`
(`:985`). That is the whole vocabulary.

* `true` → the browser copy is dropped (`dropBrowserCopy`, `:991`).
* `false` / timeout / connection refused → the extension hands the download back
  to the browser with `chrome.downloads.download()`.

## 2. What the app does with it

| Request | Handler | Effect |
|---|---|---|
| `POST /api/capture` | `engine/src/api.rs:1677` | `shared.add(AddInput{…})` creates the row **paused** and returns what a save dialog needs |
| `POST /api/downloads` | `create_download` | creates the row and starts it immediately |
| `POST /api/downloads/:id/action` | `download_action` | start / pause / cancel an existing row |
| `POST /api/video` · `/api/video/add` | `video_probe` / `video_add` | exists, **never called by the extension** |
| `POST /api/downloads/actions` | `bulk_action` | exists, **never called by the extension** |

The engine exposes ~40 routes (`engine/src/api.rs:23-68`). The extension uses
**three**: `/api/health`, `/api/pair`, and one of `/api/capture` or
`/api/downloads`.

## 3. Prism's protocol

Extension → native host → app, JSON objects with a `type` (`ARCHITECTURE.md` §6):

| type | what it carries |
|---|---|
| `hello` | version, browser, install type → app answers with capture settings |
| `download` | url, referrer, **cookies**, **userAgent**, filename, fileSize, mime, method, **postData**, headers |
| `batch` | many items + pageUrl → a selection dialog |
| `video` | pageUrl, title, sniffed streams (`hls`/`dash`/`direct`), cookies, ua |
| `probeVideo` | pageUrl → available formats, for an in-page button |
| `status` | health check |

The important part is not the list — it is what the app does with `download`:

> App shows the **Download File** dialog (or adds silently per settings).

## 4. The decision: now / later / cancel

| decision | Prism | GetWort today |
|---|---|---|
| **now** | dialog → OK | ✅ `/api/downloads` `start:true`, or `/api/capture` + save dialog |
| **later** | dialog → *Download Later* → queued, zero bytes | ❌ nothing ever puts a clicked link into `Queued`; the click either starts or is refused |
| **cancel** | dialog → *Cancel* → the extension keeps its own copy | ❌ no such answer exists; the extension killed the browser copy **before** asking (`:1059`) |

### The ordering defect this exposes

GetWort asks *after* cancelling. So every path where the app cannot answer —
not running, port blocked, 1.2 s timeout, dialog dismissed, user pressed Cancel —
ends with **both** copies gone: the browser's was cancelled at `:1059`, and the
app never created a row.

Prism asks first and cancels second. That single ordering choice is why
"download later / cancel" is even expressible there.

## 5. What the extension never sends, although the engine supports it

| capability | engine route | used by extension |
|---|---|---|
| video probe before downloading | `GET /api/video` | ❌ |
| add a sniffed stream | `POST /api/video/add` | ❌ |
| batch "download all links" | `POST /api/downloads/actions` | ❌ |
| settings handshake | `GET /api/settings` | partial (cached copy) |
| native-host launch | `GET /api/native` · `POST /api/native/install` | ❌ (the host never starts the app) |

## 6. Prism's algorithms worth taking, ranked by effect on "it works"

1. **The native host launches the app.** `prism --background`, wait ≤ 5 s, then
   send. GetWort's host (`engine/src/native.rs`) proxies to loopback and has no
   `Command::new` / spawn at all — if the app is closed, capture simply fails.
2. **Ask, then cancel.** Invert `:1059`/`:1063`.
3. **Per-install bearer token + `ipc.json` discovery**, instead of a port scan
   over 5178–5197 with an optional user-set token.
4. **A real database.** Prism uses SQLite (WAL, `synchronous=NORMAL`) for queues,
   history and segment state; GetWort writes JSON through `store.rs:66-86`
   (`fs::write` + `rename`, no `sync_all` — audit finding **F-25**).
5. **`batch` / `video` / `probeVideo`** messages, mapped onto the routes that
   already exist.
6. **Single-instance plugin**, so a second launch forwards to the running window
   instead of racing for the port.

## 7. The smallest change that gives the three decisions

Engine — return the decision the app actually made instead of a bare `ok`:

```jsonc
POST /api/capture  →
{
  "decision": "now" | "later" | "cancel",
  "id": "…", "dir": "D:\\Downloads", "name": "file.zip",
  "size": 1048576, "resumable": true
}
```

Extension — act on it (`background.js:1062-1070`):

```js
const verdict = await offerToEngine({ url, referrer: item.referrer });
if (verdict === 'cancel') {
  // we cancelled too early: give the download back to the browser
  chrome.downloads.download({ url: item.url, filename: item.filename });
}
```

and move the `chrome.downloads.cancel(item.id)` **after** a `now` verdict.

UI — three buttons in the capture dialog (Start / Later / Cancel). `Later` is
`Status::Queued`, which already exists; nothing new is needed in the state
machine.

---

**Status of this document:** a design note, not a fix. None of §7 is implemented.
It was written while the application could not be built or run in this
environment (no Rust toolchain, GitHub Actions blocked by account billing), so
nothing here has been executed.

# Capture protocol — what the extension sends today, and the decision that is missing

Written after comparing GetWort's extension with Prism Download Manager's
(`FortoGraphy/prism-download-manager`, MIT, architecture doc §6). Everything in
§1–§2 is quoted from this repository, with line numbers. §3–§6 is Prism's design,
restated, and §7 is what GetWort would have to add.

---

## 1. What happens on a click, today

Two hooks can see a download:

* **Chromium** — `chrome.downloads.onDeterminingFilename` holds the download
  (`suggest()` is delayed) and calls `onDetermining` (`background.js:1012`).
  This path already does the right thing: **ask, then cancel**.
* **Firefox** — no `onDeterminingFilename`, so `chrome.downloads.onCreated`
  (`background.js:1053`) reacts to a download that has already started. This
  path used to **cancel first, then ask**.

Both end in `offerToEngine` (`:962`), whose payload is one of two shapes:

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

`POST /api/capture` now answers with the decision it is about to take:

```jsonc
{ "download": { … }, "decision": "pending", "choices": ["now", "later", "cancel"],
  "dir": "D:\\Downloads", "free": 123, "total": 456, "remembered": null,
  "headers": true, "downloads": [ … ] }
```

`"pending"` means a row exists and the dialog has not answered yet. A plain
`"cancel"` means the engine refuses the link outright — the extension treats it
as not accepted and leaves the browser's own copy alone.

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

The three answers already exist — in the app, not on the wire
(`web/src/components/SaveDialog.tsx:139-155`):

| answer | button | what happens |
|---|---|---|
| **now** | *Start download* | `save(true)` → the row starts |
| **later** | *Download later* | `save(false)` → `Status::Queued`, zero bytes |
| **cancel** | *Cancel* | `cancelCapture(id)` → the row is dropped |

So the gap was never the vocabulary. It was **who owns the download while the
question is open**.

### The ordering defect (fixed in this branch)

The Firefox path cancelled the browser copy first and, if the engine did not
answer, re-issued `chrome.downloads.download(url)`. That round trip loses
**cookies, Referer and any POST body**, so a download behind a login failed on
the retry; and if the app was closed there was no copy left at all.

It now asks first and cancels second, inside the existing 1.2 s budget: no
answer means the browser's copy simply keeps running, untouched.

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
   instead of racing for the port. Not applied here: `tauri-plugin-single-instance`
   is a new dependency, which forces a `Cargo.lock` update that cannot be
   generated offline, and `ci.yml` builds with `--locked` — so adding it blind
   would break the next build. It is a three-line change once a toolchain can
   refresh the lock.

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

**Status of this document:** §7 is implemented only in the parts that live in
the extension and in the capture response — and none of it has been executed.
The environment has no Rust toolchain and GitHub Actions is blocked by account
billing, so `api.rs` is syntax-checked only (tree-sitter) and the extension is
`node --check`ed only. The native-host auto-launch (§6.1) and the discovery
change (§6.3) are not implemented.

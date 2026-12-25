# Firefox, from nothing to a captured download

This is the whole chain, in the order it fails. Every step prints what it did or
says what is missing — nothing here asks you to read a console.

## 0. The two halves have to agree on one id

Firefox does not use Chrome extension ids. It matches the native host's
`allowed_extensions` against the id in the add-on's own manifest.

Today that id is **`getwort@zougar99.github.io`** (set in `extension/build.sh` and
in `native.rs`). The host also lists the older `getwort@local`, because this build
has shipped both, and an id change must never be why a working install stops
talking to the app. `allowed_extensions` is a list for exactly this reason.

**If the id in the add-on matches none of the ids in the host manifest, Firefox
refuses to start the host and the add-on looks like it does nothing at all.**

Check what the engine expects:

```console
$ getwort-server --native-status
{
  "host": "com.getwort.host",
  "firefox_id": "getwort@local",
  ...
  "problems": []
}
```

`problems: []` is the only good answer. Each entry names one thing that would
stop the browser, e.g.

```
"~/.mozilla/native-messaging-hosts/com.getwort.host.json: allows [\"getwort@old\"], but this build of the add-on is getwort@local"
```

## 1. Write the host manifest

```console
$ getwort-server --install-native-host            # no argument: the ids this build ships
  2 manifest(s) written for com.getwort.host
  Firefox matches the add-on id: getwort@zougar99.github.io
  · ~/.mozilla/native-messaging-hosts/com.getwort.host.json
  · ~/.config/google-chrome/NativeMessagingHosts/com.getwort.host.json
  restart the browser to pick the host up
```

The Chrome manifest is written only if the id you pasted is a Chrome id (32
letters a–p). A Firefox id gets the Firefox manifest, which is the one that
matters here.

On Linux the Firefox path is `~/.mozilla/native-messaging-hosts/`; on macOS it is
`~/Library/Application Support/Mozilla/NativeMessagingHosts/`; on Windows it is
a registry key under
`HKCU\Software\Mozilla\NativeMessagingHosts\com.getwort.host`.

## 1b. Load the *right* folder — the mistake that looks like "the extension is dead"

`extension/manifest.json` is the Chromium source: it declares
`background.service_worker`. **Firefox never runs a service worker.** A build with
that key loads without an error, shows its icon, opens its popup — and does
nothing at all: no interception, no badge, no native host. Every download simply
goes to Firefox.

So the folder to load is `extension/dist/firefox` (written by `build.sh`, which
swaps `background.service_worker` for `background.scripts` and adds
`webRequestBlocking`). `build.sh` now fails when either manifest is wrong instead
of shipping it:

```console
$ cd extension && ./build.sh
manifests: chrome=service_worker, firefox=scripts+webRequestBlocking
```

From this build on, the popup cannot lie about it either: silence from the
background is reported as *"this build's background did not start"*, not as
"engine not found". `welcome.html` (opens itself once on install) shows the five
links in order and the first one broken:

| # | Link | Red means |
|---|------|-----------|
| 1 | Background | the Chromium build is loaded in Firefox |
| 2 | Site access | the `<all_urls>` grant was never given |
| 3 | App | the engine is not running, or answers 401 (unpaired) |
| 4 | Capture | take-over is switched off |
| 5 | Download hook | neither `webRequest` blocking nor `downloads.onCreated` exists |

## 2. Load the add-on

```console
$ cd extension && ./build.sh
$ ls dist/GetWort-*-firefox.zip
```

For a permanent install: `about:config` → `xpinstall.signatures.required = false`
→ `about:addons` → ⚙ → **Install Add-on From File** → the zip.

For a temporary one: `about:debugging#/runtime/this-firefox` → **Load Temporary
Add-on** → `dist/firefox/manifest.json`. A temporary add-on has no identity
across restarts, so its storage — the port, the settings, the pairing token —
does not survive closing the browser.

## 3. Give it site access

Firefox MV3 does not grant `<all_urls>` when the add-on is installed. Until it
is granted, `webRequest` and the content scripts are handed nothing, and every
capture path is blind. The popup says so in a banner with a
**Grant site access** button; `about:addons` → GetWort → **Permissions** does the
same thing.

## 4. Start the app

The extension talks to the engine two ways: the native host (a pipe, no port)
or loopback HTTP on 5178 and up. Either needs the app running. *Options →
Diagnosis* prints which one answered:

```
Browser:       Firefox
Site access:   granted
Capture path:  cancels before the first byte (webRequest blocking)
Engine:        reachable on 5178
Last response: cancelled — handed to the app
```

Any line that does not say what you expect is the answer to "why does nothing
happen".

## 5. What a capture looks like when it works

1. Click a download link.
2. Firefox's own copy is cancelled **before the first byte** (`webRequest`
   blocking, `{cancel: true}`), so nothing appears in the browser's Downloads.
3. A small window asks: **Download now** / **Later** / **Cancel**.
4. The row is in the app, with the file name, the size and the site.

If step 2's hook is not allowed the extension falls back to
`downloads.onCreated`, cancels after the browser starts it, and still asks. The
Diagnosis line tells you which one you are on.

## What is not here

- **Nobody has watched this happen in a real Firefox from this workspace.**
  Playwright and a real browser cannot be installed here. The Firefox path is
  covered by the harness: the blocking listener is registered, a response with
  `content-disposition: attachment` comes back `{cancel: true}`, one row is
  created, no notification is attempted, and one window carries the row id
  (`extension/test/capture.test.mjs`, the Firefox case).
- **AMO listing.** The build passes `web-ext lint` with 0 errors, 0 warnings,
  0 notices, which is the validator, not a review.
- **Automatic start of the app.** The native host never starts the app; it
  proxies to a running one.

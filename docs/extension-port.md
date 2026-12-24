# What came from Prism, and under what licence

`FortoGraphy/prism-download-manager` is **MIT**. Nothing was copied verbatim:
the behaviours below were re-implemented in this repository's own style, in plain
JS and Rust, against GetWort's API. The attribution is here so it stays that way.

If any text ever is copied, the MIT copyright notice has to travel with it:

```
MIT License — Copyright (c) Prism Download Manager contributors
```

---

## Behaviours adopted

| Prism | GetWort | Where |
|---|---|---|
| `capture.ts` — **ask first, cancel second** | Firefox path cancelled the browser copy before asking, then re-issued `downloads.download(url)`, losing cookies/POST body on the retry | `extension/background.js` (`onCreated`) |
| `capture.ts` — hand-off must be *answered*, not assumed | `offerToEngine` now reads the reply and treats `decision: "cancel"` as a refusal | `extension/background.js` |
| `cookies.ts` — `storeCookiesToAdd`: never re-add `SameSite=Strict` for a cross-site initiator | `cookieHeader(url, initiator)` filters Strict unless the referrer is the download's own scheme+host | `extension/background.js` |
| `cookies.ts` — path length first (§5.4) | already correct here | `extension/background.js` |
| `capture.ts` — `lastCapture` diagnostics | `recentCaptures` + `noteCapture()`, readable via the `diagnostics` message | `extension/background.js` |
| `sniffer.ts` + `media.ts` — `mediaKey` strips fragment and byte-range params | `mediaIdentity()`: one film fetched in ranges is one entry, not twelve; the bigger size wins | `extension/background.js` |
| `media.ts` — `totalSize` from `content-range` | `totalSizeOf()`: `bytes 0-1023/5242880` is a 5 MB film, not 1 KB | `extension/background.js` |
| `media.ts` — `classifyMedia` falls back to the extension | `.mp4` served as `application/octet-stream` was invisible to the sniffer | `extension/background.js` |
| `popup.ts` — connection chip carries the app version | popup shows `engine :5178 · v1.6.0`, so a stale app next to a new extension is visible | `extension/background.js`, `popup.js` |
| `collect.ts` — collect across frames, report how many answered | `collectInAllFrames()` + `frames` in the reply: a page with its player in an iframe is no longer empty | `extension/background.js`, `popup.js` |
| `sender.ts` — refuse a message from anyone else | `sender.id !== chrome.runtime.id` guard on `onMessage` | `extension/background.js` |
| `video.ts` — `videoOptions`, pick a stream by hand | clicking the pill opens a list of the sniffed streams instead of guessing that the `<video src>` is what the user wants — which for an HLS player is a `blob:` URL that names nothing fetchable | `extension/media.js` |
| `sniffer.ts` — clear on SPA navigation | 1.5 s address poll in the content script → `location-changed`; `tabs.onUpdated` never fires for a `pushState` | `extension/media.js`, `background.js` |
| `badge.ts` — `setTabCount` | `announceMedia()` sets a per-tab count, so a tab with seven streams does not make every tab read "7" | `extension/background.js` |
| `correlator.ts` — `classifyDisconnect` | five states with a hint that names the fix: "native host not registered" is not "the app is off" | `extension/background.js`, `popup.js` |
| `native.ts` — the host **starts the app** and waits | `find_or_start()`: launch next to the host, poll `/api/health` for 5 s | `engine/src/native.rs` |
| `ipc.json` discovery | `<data>/ipc.json` written at bind, read first, proved before trusted | `engine/src/lib.rs`, `native.rs` |
| plugin `single-instance` | `InstanceLock` on `<data>/engine.lock` — no new dependency, so no `Cargo.lock` change | `engine/src/lib.rs` |
| protocol `hello` | `/api/health` carries `capture.askWhereToSave`, so the app owns the setting | `engine/src/api.rs` |
| protocol `video` / `probeVideo` | context-menu entries calling `/api/video/add` (video, audio-only) | `extension/background.js` |

## Deliberately *not* adopted

| Prism | Why not |
|---|---|
| Firefox **blocking** `webRequest.onHeadersReceived` | would need `webRequestBlocking` in the manifest and a second decision path; the current path is already ask-then-cancel |
| TypeScript + `build.mjs` + vitest toolchain | this extension ships as plain JS and is loaded unpacked; converting it is a project, not a port |
| `content/video-button.ts` (36 KB in-page overlay) | an in-page UI with its own styling and lifecycle; needs a browser to test |
| `librqbit` torrent layer | designed here, not implemented — see `docs/torrents-design.md` |
| per-install bearer token from `ipc.json` | a second authentication channel, added while 27 audit findings are open. Not something to do blind |

## Verification

* `extension/background.js` — `node --check`, nothing executed.
* Rust side — `tree-sitter` parse only; no compiler has seen it.

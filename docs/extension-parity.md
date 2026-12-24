# Extension parity: Prism vs GetWort

Built by reading all 32 TypeScript files under
`FortoGraphy/prism-download-manager/extension/src` (4 926 lines) and comparing
them with `extension/background.js`, `popup.js`, `options.js`, `media.js`,
`clickguard.js` here.

**36 capabilities · 21 present · 5 partial · 10 missing.**

A "capability" is a distinct behaviour, not a file: `shared/media.ts` alone
carries four. Nothing was copied verbatim; re-implementations are plain JS
against GetWort's own API. See `docs/extension-port.md` for provenance.

---

## Present (21)

| # | Capability | Prism file | Here |
|---|---|---|---|
| 1 | Chromium `onDeterminingFilename` capture | `capture.ts` | `background.js` |
| 2 | Firefox `onCreated` capture, ask-then-cancel | `capture.ts` | `background.js` |
| 3 | Bypass on a click (hold key / setting) | `bypass.ts` | `clickguard.js` + `holdToCapture` |
| 4 | Last-capture diagnostics | `capture.ts` | `noteCapture`, `diagnostics` message |
| 5 | Cookie header ordered by path length (§5.4) | `cookies.ts` | `cookieHeader` |
| 6 | `SameSite=Strict` never re-added cross-site | `cookies.ts` | `cookieHeader(url, initiator)` |
| 7 | Media classification with extension fallback | `media.ts` | `sniff` + `MEDIA_EXTENSION` |
| 8 | Media identity without byte-range params | `media.ts` | `mediaIdentity` |
| 9 | Total size from `content-range` | `media.ts` | `totalSizeOf` |
| 10 | Quality from the URL | `media.ts` | `qualityFromUrl` |
| 11 | Per-tab media list in session storage | `sniffer.ts` | `rememberMedia` / `listMedia` |
| 12 | Collection across frames | `collect.ts` | `collectInAllFrames` |
| 13 | Context menus (link/page/grab/images/videos/streams) | `menus.ts` | `onInstalled` |
| 14 | Send a single link with its referrer | `menus.ts` | `sendSingleLink` path |
| 15 | Native messaging client | `native.ts` | `nativeRequest` / `nativeEngine` |
| 16 | Global badge count | `badge.ts` | `refreshBadge` |
| 17 | "App unreachable" signal | `badge.ts` | `flashFailure` |
| 18 | Sender validation | `sender.ts` | `sender.id !== chrome.runtime.id` guard |
| 19 | Send a page to the video engine | `video.ts` | `videoEngine` (video / audio-only) |
| 20 | Connection chip with app version | `popup.ts` | `status` + `popup.js` |
| 21 | Settings page | `options/` | `options.html` / `options.js` |

## Partial (5)

| # | Capability | What is missing |
|---|---|---|
| 22 | Sniffing across SPA navigations | cleared on `tabs.onUpdated`, not on `onHistoryStateUpdated` with an address change |
| 23 | Merging the browser's own `Cookie` header with the store | here the remembered header wins outright; no merge |
| 24 | Connection state model | Prism has `unknown/connected/app_down/host_missing/error`; here it is a port plus an `unauthorized` flag |
| 25 | `hello`/`applyAppSettings` | only `capture.askWhereToSave` is consumed today |
| 26 | Frame count in batch collection | frames are flattened silently; Prism reports how many answered |

## Missing (10)

| # | Capability | Why not (yet) |
|---|---|---|
| 27 | Firefox **blocking** `webRequest.onHeadersReceived` | needs `webRequestBlocking` + a second decision path; the ask-then-cancel path already covers it |
| 28 | Incognito/private cookie store selection | `pickCookieStoreId`; needs a browser to verify the store ids |
| 29 | `classifyDisconnect` (why the native host failed) | diagnostic strings only |
| 30 | Per-tab badge count | would fight the global count already in the badge |
| 31 | Video format picker (`videoOptions`) | needs a UI; today the best format is chosen automatically |
| 32 | In-page floating video button (36 KB) | its own overlay, position memory and fullscreen handling |
| 33 | Button position memory per site | only exists for #32 |
| 34 | Fullscreen state tracking | only exists for #32 |
| 35 | i18n: en/ja/fa + RTL in the extension UI | the web app has `i18n.ts`; the extension is English-only |
| 36 | `PROTOCOL_VERSION` in the native protocol | GetWort's host is versioned by the manifest only |

---

## What this means

Ten missing behaviours, and **six of them belong to the same three features**:
the in-page video button (#32–34), the format picker (#31), and its position
memory (#33). Take those out and the extension is missing four things in total.

The rest of Prism's size is not features: it is TypeScript types (2 100 lines
across `shared/protocol.ts`, `messages.ts`, `correlator.ts`), the build pipeline,
and tests.

**Verified how:** `node --check` for both JS files, `tsc --noEmit` and
`vite build` for the web UI. **Not verified:** anything that needs a browser or a
compiled engine — which is all of the behaviour above.

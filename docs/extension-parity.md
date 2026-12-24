# Extension parity: Prism vs GetWort

Built by reading all 32 TypeScript files under
`FortoGraphy/prism-download-manager/extension/src` (4 926 lines) and comparing
them with `extension/background.js`, `popup.js`, `options.js`, `media.js`,
`clickguard.js` here.

**36 capabilities · 28 present · 4 partial · 4 missing.**

> **Correction.** The first version of this table listed the in-page video
> button as missing. It is not: `media.js` has shipped one for a while — it
> finds the player under the pointer, avoids decorative loops, follows scroll and
> resize, and stays out of fullscreen. The row was wrong, and the work it would
> have caused was already done. Rows 31–34 below now say what is actually true.

A "capability" is a distinct behaviour, not a file: `shared/media.ts` alone
carries four. Nothing was copied verbatim; re-implementations are plain JS
against GetWort's own API. See `docs/extension-port.md` for provenance.

---

## Present (28)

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
| 22 | **Sniffing cleared on SPA navigation** | `sniffer.ts` | address poll in `media.js` → `location-changed` |
| 23 | **Connection state named, with the fix** | `state.ts` | `classifyDisconnect` → `state` + `hint` |
| 24 | **Frame count in a batch result** | `collect.ts` | `lastFrameCount` → `frames` in the reply |
| 25 | **In-page button over the player** | `video-button.ts` | `media.js` (already existed — see the correction) |
| 26 | **Stream chooser before sending** | `video.ts` `videoOptions` | the panel in `media.js` |
| 27 | **Per-tab media count in the badge** | `badge.ts` `setTabCount` | `announceMedia` |
| 28 | **"Why did it fail" classifier** | `correlator.ts` | `classifyDisconnect` |

## Partial (4)

| # | Capability | What is missing |
|---|---|---|
| 29 | Fullscreen handling | Prism follows the player into fullscreen; `media.js` hides there on purpose — the page is not drawing the UI any more |
| 30 | `hello` / `applyAppSettings` | only `capture.askWhereToSave` is consumed today |
| 31 | Remembered button position | Prism remembers a spot per site; here the pill sits on the player, which cannot drift away from the thing it acts on |
| 32 | Merging the browser's own `Cookie` header with the store | **deliberately not done** — `chrome.cookies.getAll` already sees every cookie the browser will send, so a merge adds nothing and would re-open the `SameSite=Strict` surface that was just closed |

## Missing (4)

| # | Capability | Why not |
|---|---|---|
| 33 | Firefox **blocking** `webRequest.onHeadersReceived` | needs `webRequestBlocking` + a second decision path; the ask-then-cancel path already covers it |
| 34 | Incognito/private cookie store selection | needs a real browser to verify that the store ids mean what the code assumes |
| 35 | i18n: en/ja/fa + RTL in the extension UI | the web app has `i18n.ts`; extension strings are English, and translating them means a human reviews the translations — I will not machine-translate a UI and call it done |
| 36 | `PROTOCOL_VERSION` in the native protocol | adding a field to messages the (uncompilable) Rust host parses is a guess until someone builds it |

---

## What this means

**Four capabilities are missing and none of them is a feature a user would
notice.** Three were closed this round (#22, #23, #24 in the list above), and
the biggest apparent gap — the in-page button — was a mistake in the first
version of this table.

The rest of Prism's size is not features: it is TypeScript types (2 100 lines
across `shared/protocol.ts`, `messages.ts`, `correlator.ts`), the build pipeline,
and tests.

**Verified how:** `node extension/test/sniffer.test.mjs` — 26 assertions against
the real functions in `background.js`, extracted at run time. `node --check` on
every JS file. `tsc --noEmit` and `vite build` for the web UI.

**Not verified:** anything that needs a browser or a compiled engine — which is
all of the behaviour above.

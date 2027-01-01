# Extension Architecture — Prism vs GetWort, and the target

The extension is where a download decision is made, so this file follows one request from the
browser's download manager to a file on disk, and stops at every seam to ask: **which side owns this,
and can the other side see it?**

---

## 1. Module maps

### Prism — `extension/src/` (TypeScript, 116 files, 14,958 lines, esbuild)

| Module | Lines | Owns |
|---|---|---|
| `background/index.ts` | 176 | wiring: installs listeners, dispatches to the modules below |
| `background/capture.ts` | 305 | the decision: `onHeadersReceived` (blocking on Firefox), `downloads.onCreated` as backstop |
| `background/sniffer.ts` | 158 | media URL detection from responses |
| `background/video.ts` | 178 | the page button, format resolution |
| `background/native.ts` | 145 | the **only** channel to the app: framed JSON over `connectNative` |
| `background/requests.ts` | 95 | header/cookie correlation for a request |
| `background/collect.ts` | 163 | gathering candidates into one handoff |
| `background/menus.ts` | 114 | context menus |
| `background/state.ts` | 106 | persisted state, one place |
| `background/badge.ts` | 25 | the toolbar count |
| `content/{bypass,fullscreen,video-button,styles,index}.ts` | — | page-side affordances |
| `options/options.ts`, `popup/popup.ts` | — | UI |
| `shared/api.ts` | — | the typed message contract |

### GetWort — `extension/` (plain JS, 9 files, 4,381 lines, no bundler)

| File | Lines | Owns |
|---|---|---|
| `background.js` | 2,307 | **everything**: request context (`:379`), media sniffer (`:538`), take-over (`:1135`), pairing, engine discovery, native bridge, notifications, options messaging |
| `media.js` | 505 | page-side media detection |
| `popup.js` | 435 | popup UI |
| `options.js` | 382 | options UI |
| `diagnose.js` | — | the self-check page |
| `clickguard.js` | — | "don't hand this to the browser" guard |
| `i18n.js`, `ask.js`, `welcome.js` | — | strings, save dialog, onboarding |

**First structural fact:** Prism's largest module is 305 lines; GetWort's is 2,307. The behaviour is
comparable; the *locality* is not, and every future capture change pays for it.

---

## 2. The channel to the app — the decisive difference

```
Prism                                   GetWort
─────                                   ───────
extension ──connectNative──▶ host       extension ──fetch(127.0.0.1:port)──▶ engine   (primary)
                             │          extension ──connectNative──▶ host ──HTTP──▶ engine (fallback,
                             │ POST /v1/message         forwards {cmd:'request', path, token})
                             ▼          and the extension must know the port AND hold the token
                        app (bearer from ipc.json)
```

Prism's extension **never learns a port and never holds a token** — the host reads `ipc.json`
(owner-only, 256-bit) and authenticates. That single decision is why Prism has no pairing UI and no
token storage in the browser.

GetWort's extension stores `pairingToken` in `chrome.storage.local` (`background.js:207-208,319`),
learns the port by scanning 5178–5197 (`engine/src/native.rs:50-51`), and can bypass the host
entirely. Consequences, all of them already recorded as findings:

* the extension must be paired (S4: permanent 40-bit code),
* the token must be readable by the extension (S3: `/api/state` returns it),
* a compromised extension holds the desktop's credential (chain C4),
* there are four credential paths instead of one (R4).

**Nothing about this needs MV3 to change.** It is an architecture choice, and the target in
`TARGET-ARCHITECTURE.md` reverses it: the host owns the token, the extension owns nothing.

---

## 3. The workflow, step by step, both sides

| Step | Prism | GetWort | Verdict |
|---|---|---|---|
| 1. Browser starts a download | `downloads.onCreated` (`capture.ts:302`) | `downloads.onCreated` (`background.js:1146`) | same |
| 2. Before bytes: inspect headers | `webRequest.onHeadersReceived`, **blocking** on Firefox (`capture.ts:238-300`), observational on Chromium | same split (FF build ships `webRequestBlocking`) | same |
| 3. Decide: ours or the browser's? | MIME/extensions/rules (`options`), then cancel + hand off | same rules in `background.js`, settings in `options.js` | same |
| 4. Collect cookies / referer | `requests.ts` + `cookies` permission | `background.js:385-467` (60 s, in memory) | same |
| 5. Hand off | `connectNative({id,type,...})` → host → `POST /v1/message` | `POST /api/capture` (or `/api/downloads`) | **different channel** |
| 6. App confirms ("where to save?") | app-side dialog | app-side native dialog (`askWhereToSave`) | same intent |
| 7. App downloads | engine | engine | same |
| 8. Progress back to the UI | host → extension message | SSE `/api/events` + poll | GetWort is closer to real-time |
| 9. Failure path | host error codes (`bad_json`, `app_unreachable`, `unauthorized`, `timeout`, …) surfaced in the badge | `nativeUsable=false` + HTTP fallback + `diagnose.js` | **Prism's is machine-readable; GetWort's is a human page** |

### 3.1 The seams where GetWort is incomplete

| Seam | Status | Evidence |
|---|---|---|
| Extension → app without a port or token | **absent by design** | this is the root of pairing |
| Host registered automatically | **BROKEN for the user**, works when the command is run | `main.rs:13-26`; installer does not call it |
| Typed error contract | **absent** — errors are strings | `native.rs:264-296` returns `{ok:false,error:"..."}` |
| Media overlay parity | partial | `media.js` vs Prism's `video.ts` + `video-button.ts` with 2 test files |
| e2e proof the handoff completes | **absent** | no Playwright harness in `extension/` |

---

## 4. Manifests, side by side

| Field | Prism (chromium / firefox) | GetWort (chrome / firefox) |
|---|---|---|
| Built from | one `build.mjs`, esbuild | one `build.sh`, `node -` + `zip` |
| MV | 3 / 3 | 3 / 3 |
| Background | `service_worker` / `scripts` + `webRequestBlocking` | same split |
| Permissions | 9 / 10 | 12 / 13 |
| Host permissions | `<all_urls>` | `<all_urls>` (+ `optional_host_permissions` on FF) |
| Stable id | `key` → `mmcdeiglkbfbicdjboocmhehodogilfl` / gecko `prism@prismdl.site` | `key` → `elejdlbdkkmokmoppaegakokkejkkgbb` (verified by derivation) / gecko `getwort@zougar99.github.io` (+ `getwort@local` in the host's `GECKO_IDS`) |
| `strict_min_version` | 140.0 | 128.0 |
| `side_panel` | none | none |
| Options | `options_ui.open_in_tab` | `options_ui` page |
| CSP key | absent (MV3 default) | absent (MV3 default) |

Neither declares a CSP. That is not a hole in either project — MV3's default (`script-src 'self'`)
applies — and `STAGE2A-SECURITY.md` was careful to say so.

---

## 5. Target extension architecture (Option B)

```
extension/
├─ src/
│  ├─ background/
│  │   ├─ index.ts        wiring only
│  │   ├─ capture.ts      the decision (onHeadersReceived + downloads.onCreated)
│  │   ├─ sniffer.ts      media URLs
│  │   ├─ video.ts        page button + formats
│  │   ├─ host.ts         the ONLY channel: connectNative, typed messages, error codes
│  │   ├─ state.ts        one storage facade (settings, badge, lastError)
│  │   └─ ui.ts           popup/options messaging
│  ├─ content/{media,bypass,fullscreen}.ts
│  ├─ options/, popup/
│  └─ shared/protocol.ts  message types + error codes, imported by tests
├─ test/                  vitest, ported from today's 121 assertions
├─ e2e/                   Playwright: a site + a mock engine + the real engine
└─ build.mjs              esbuild → dist/{chromium,firefox}/ + zips (fixed mtime, reproducible)
```

**Changes that matter, in order:**

1. **One channel.** The extension talks to the host only; the host holds the token. The port scan and
   `pairingToken` storage disappear from the extension.
2. **Typed protocol.** `shared/protocol.ts` mirrors the host's error codes
   (`bad_json`, `bad_request`, `app_not_running`, `app_unreachable`, `unauthorized`, `app_error`,
   `bad_reply`, `reply_too_large`, `timeout`, `too_large`) — the same set Prism already defines, so
   the two apps' failure vocabulary is the same shape.
3. **Module boundaries that match the behaviour** (`capture`, `sniffer`, `video`, `host`, `state`),
   each small enough to unit-test without a browser.
4. **Fallbacks preserved:** if the host is absent, the extension still falls back to HTTP exactly as
   today — removing the fallback before the host is installer-registered would break existing users.
5. **Permissions down to 9** where the feature can live without them (`tabs`, `notifications`,
   `activeTab` — see `ROOT-CAUSE-ANALYSIS.md` R11).

**Not in this target:** a side panel (neither project ships one; adding one is a product decision,
not an architecture requirement), and any switch of browser APIs — MV3 stays MV3.

# Options page: control by control

Read from `FortoGraphy/prism-download-manager` at
`extension/src/options/options.html` (98 lines, 12 controls) and compared with
`extension/options.html` here.

**Prism has 12 controls. All 12 are here. This page has 14 more.**

> **The first column is Prism's wording, not ours.** Both options pages carry
> the same three headings — *File types to capture*, *MIME types to capture*,
> *Bypass key* — so a page that says "File types to capture / Extensions
> separated by spaces. Wildcards allowed (e.g. `R0*`)" is **Prism's**
> (`extension/src/options/options.html:51-57` in their tree). GetWort's says
> "Only these extensions (comma separated)" and "MIME types" (`extension/options.html`).
> Editing the wrong one is silent: it has no effect on the other extension.
> GetWort's options page now prints its own id at the top for exactly this reason.

| # | Prism control | Prism id | Here | Ours |
|---|---|---|---|---|
| 1 | Capture downloads | `captureEnabled` | ✅ | `takeover` |
| 2 | Show “Download” button on videos | `showVideoButton` | ✅ | `mediaButton` |
| 3 | Small button | `compactVideoButton` | ✅ | `smallButton` |
| 4 | Bypass key | `bypassKey` | ✅ | `bypassKey` |
| 5 | Capture only with the key | `holdToCapture` | ✅ | `holdToCapture` |
| 6 | File types to capture | `extensions` | ✅ | `extensions` |
| 7 | MIME types to capture | `mimeTypes` | ✅ | `mimeTypes` |
| 8 | Minimum size | `minSize` (KB) | ✅ | `minSizeMb` (MB) |
| 9 | Never capture on these sites | `excludedSites` | ✅ | `excludedSites` |
| 10 | Sites resolved by Prism (quality picker) | `videoSites` | ✅ | `qualitySites` |
| 11 | Let me move the video button | `movableButton` | ✅ | `movableButton` |
| 12 | Saved button places (list + remove) | `sites` | ✅ | `spots` |
| — | Reset to defaults | `reset` | ✅ | `reset` |
| — | Sync from the app | `sync` | ✅ | `sync` |

## What this page has that Prism's does not (14)

| Ours | What it is |
|---|---|
| `port` + Find my engine | the port the app listens on |
| `dir` | the folder, defaulting to the app's |
| `priority` | queue priority for captured downloads |
| `batchLimit` | how many links one grab may queue |
| `interrupt` | remove the finished download from the browser's list |
| `sendSession` | send the session's cookies and Referer |
| `askWhereToSave` | ask before starting (the app's dialog) |
| `sniffMedia` | remember HLS/DASH manifests per tab |
| `notify` | a notification when a grab starts |
| `paused` | the capture pause switch |
| `pairing` (code, Pair, Forget) | the bearer token, which Prism does not have |
| `transport` | native messaging vs HTTP |
| `sync` status line | what the app said it changed |
| `spots` count | how many dragged places are stored |

## What Prism has that is not a control

- `_locales/en`, `_locales/ja`, `_locales/fa` — the interface in three
  languages. This page is English only, and translating it means a person
  reading the translations; a machine pass would be worse than English.
- A TypeScript build (`esbuild`), `vitest` unit tests and a `playwright` e2e
  harness. This extension ships as plain JS, tested by `extension/test/*.mjs`,
  which run the real files rather than a copy of them.

**Verified how:** the two HTML files read side by side; `node --check` on every
script; 54 behaviour tests. **Not verified:** the page drawn in a browser.

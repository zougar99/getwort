# The two extensions, side by side

Same job — take a download away from the browser and give it to the app — built
two different ways. This page compares the **extensions only**, by source, on
2026-12-25. GetWort's is 2.2.0; Prism's is 1.4.0.

## Shape

| | GetWort | Prism |
|---|---|---|
| Language | plain JS, **no build step** | TypeScript, `build.mjs` (esbuild) **source** |
| Files | 8 (`background.js` 2151, `media.js` 505, `popup.js` 351, `options.js` 339, `i18n.js` 263, `clickguard.js` 121, `ask.js` 22, 2 HTML) | `src/` split by concern: `background/` 9 files, `content/` 4, `options/`, `popup/`, `shared/` 14 — `background/capture.ts` alone is 305 lines **source** |
| Manifest | static `manifest.json`, `build.sh` rewrites it per browser | generated in `build.mjs` **source** |
| Tests | 83 cases in 3 hand-rolled harness files that load the real files (`node extension/test/*.mjs`) | `vitest` units + `playwright` e2e with a mock app (`e2e/mock-app.mjs`, `real-app.mjs`, `site.mjs`, `video-overlay.mjs`) **source** |

Prism's tooling is better. Its e2e suite drives a real browser against a fake
app; ours drives the files against a fake `chrome` object. Both catch real bugs —
ours caught the double-`windows` key and the sender guard — but a browser is a
browser.

## The capture path — and where the two agree

| | Chromium | Firefox |
|---|---|---|
| GetWort | `downloads.onDeterminingFilename`, cancel + hand off **source** | blocking `webRequest.onHeadersReceived` → `{cancel: true}` **source**, **run** (44 cases) |
| Prism | `downloads.onDeterminingFilename` — `capture.ts:185` **source** | blocking `webRequest.onHeadersReceived` — `capture.ts:297` **source** |

Both landed on the same answer for Firefox, for the same reason:
`onDeterminingFilename` does not exist there, and cancelling after the browser
has started writing is a different, worse behaviour.

## Identity — where Prism is ahead, and now we match it

Prism embeds the public half of a key pair in the Chromium manifest
(`extension/keys/public-key.txt`, id `mmcdeiglkbfbicdjboocmhehodogilfl`), so an
unpacked reload keeps the same extension id and the native host's
`allowed_origins` never goes stale.

GetWort now does the same (`extension/build.sh`) and the Chromium id is
**`elejdlbdkkmokmoppaegakokkejkkgbb`**. Only the public half is committed, and
none is needed to load unpacked. Firefox keeps a domain-form gecko id,
`getwort@zougar99.github.io`, and the native host lists both that and the older
`getwort@local` so a previously installed copy keeps working.

## Options page

| | GetWort | Prism |
|---|---|---|
| Controls | **23** | **12** (`options.html`, 98 lines) **source** |
| Missing from theirs | port, folder, priority, batch, interrupt, session cookies, ask-where, sniffer, notify, pause, pairing (code/pair/forget), transport | — |
| Missing from ours | — | — |

The three Prism had and we did not — small button, movable button, and the list
of sites where the button asks which stream — are in since 1.9.8, and the saved
positions list plus *Reset to defaults* since 1.9.9. See
`docs/options-parity.md`.

## Languages

| | GetWort | Prism |
|---|---|---|
| Interface | 3 — English, العربية (RTL), Français — `i18n.js`, 66 strings each **source**, **run** (`extension/test/i18n.test.mjs`, 13 cases) | `shared/i18n.ts` + a locale directory **source**; the app ships 20 locales, the extension's set was not counted here |

## Firefox: site access, said out loud

Firefox MV3 does not grant `<all_urls>` at install. Until it is granted the
extension is blind, and no error is raised anywhere. GetWort's popup shows a
banner with the grant button, its options page has a **Diagnosis** block, and a
**self-test** does the four steps rather than describing them:

```
✓ Site access · ✓ Engine · ✓ Capture path · ✓ Round trip (a real row, created
  and deleted again)
```

Prism does not do this. When Firefox gives it nothing, it looks like a download
manager that silently stopped working — which is the exact failure the user of
this repository hit for four rounds.

## Native messaging

Both install a stdio host that launches the app if it is not running
(Prism: `background/native.ts`, 145 lines; GetWort: `engine/src/native.rs` plus
`--install-native-host` and `--doctor`). Difference: GetWort's `--doctor` prints
the whole chain — host, binary, add-on id, app, port, manifests, `problems[]` —
so a broken link is named rather than guessed at.

## Store distribution

Neither claim was verified: no AMO or Web Store listing page was opened for
either extension. What can be said is mechanical: Prism's build signs nothing and
publishes no `.xpi`; GetWort's `amo.yml` workflow produces one and attaches it to
a release. Signing (the part a store listing needs) needs a key only the
publisher has.

## What neither has shown

No extension of either has been driven by a real browser **from this workspace**
— Playwright cannot be installed here. Every number above is a file, a line
count, or a test that loads the real source in a fake environment. That is a
weaker claim than "it works in Firefox", and it is the strongest one available.

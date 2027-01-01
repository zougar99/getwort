# "1.6.0" must mean something: the extension compatibility ledger

A version number is a promise. For an extension that ships separately from the
engine, the promise is threefold: the **manifest** still grants what the previous
release relied on, the **native host** still matches, and every **backend** route
the extension calls still exists. `extension/test/compat.test.mjs` checks all
three against a baseline captured from the last release before this branch
(`v1.0.2`, extension 1.3.1) and runs in CI (24 cases).

## What was compared

`extension/test/compat-baseline.json` was written from
`git show v1.0.2:extension/manifest.json`, not from the current file — a baseline
taken from today would only prove that today equals today.

| Seam | Promise | Result |
| --- | --- | --- |
| manifest version | still Manifest V3 | 3 → 3 ✔ |
| background entry | still `background.js` as the service worker | ✔ |
| permissions 1.3.1 had | all still granted | 7/7 ✔ |
| loopback hosts | `http://127.0.0.1/*`, `http://localhost/*` reachable | via `<all_urls>` ✔ |
| Gecko add-on id | `getwort@local`, unchanged (re-adding an add-on under a new id loses storage and pairing) | ✔ |
| Firefox floor | `strict_min_version` did not rise | 121.0 → 121.0 ✔ |
| native host name | `extension/background.js` `NATIVE_HOST` == `engine/src/native.rs` `HOST_NAME` | `com.getwort.host` ✔ |
| backend routes | every `/api/…` the extension calls is a route in `engine/src/api/mod.rs` | 9/9 ✔ |
| versions | manifest == workspace == `tauri.conf.json` | 1.6.0 ✔ |

## The part that is not flattering

Compatibility went **up**; privilege went up too, and the ledger says so
explicitly rather than burying it in a diff:

| Added in this line of releases | Why |
| --- | --- |
| `nativeMessaging` | the token comes from the native host instead of `localStorage` (#50, #51) — this is what made the credential move possible at all |
| `cookies` | click capture of a logged-in URL; read-only, sent only to the engine |
| `webRequest` | take-over of the browser downloader (Firefox uses the blocking form, Chrome the observational one) |
| `tabs` | the popup reads the active tab — **#61 wants this removed** |
| `webNavigation` | the media button on single-page-app navigations, which `tabs.onUpdated` does not report |
| `<all_urls>` host permission | content scripts already ran everywhere in 1.3.1; this widens what `fetch()` may reach |

A privilege that appears **without** a line in `compat-baseline.json` fails the
test. So does one that disappears: the assertion is the exact reviewed list, which
is also #61's third acceptance criterion — the cutting itself (#61's first two
items) is still open and is a design change, not a deletion.

## What this test cannot prove

- That a real Chrome and a real Firefox **install** the two archives. CI lint
  (`web-ext lint`) checks the Firefox manifest, and nothing here has a browser
  profile, so installation stays **Blocked**.
- That the native host **registers** on a real machine (registry key on Windows,
  `~/.config/.../NativeMessagingHosts` on Linux). `native::ensure()` writes the
  files and its own tests cover the JSON shape; the browser's acceptance of them
  is runtime-verified only by a human.
- That the pairing round-trip works against a live engine in a browser. The
  harnesses (`pairing.test.mjs`, `capture.test.mjs`) run `background.js` in a VM
  against a real local server, which is the strongest form available without a
  browser — and not the same thing.

Stated as a summary: **manifest, native host and backend compatibility are
Tested; browser installation and end-to-end pairing are Blocked.**

## Reproducing

```bash
node extension/test/compat.test.mjs        # 24 cases
git show v1.0.2:extension/manifest.json     # where the baseline came from
```

The negative case was checked by hand while writing this: removing
`webNavigation` from the manifest makes the test fail with
`the permission list is exactly the reviewed one`, and restoring it passes again.
A test that cannot fail is not evidence.

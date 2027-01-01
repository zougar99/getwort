# The desktop bridge: the initialisation script, and what guards it

Date 2026-12-20. Applies to the current shell (`src-tauri/src/main.rs`) and the
UI's reader (`web/src/desktop.ts`).

## The window no longer loads the engine

Until this change the desktop app was a webview pointed at
`http://127.0.0.1:<port>`: the "desktop UI" and "a browser tab on loopback" were
literally the same document, served by the same router. The window now loads the
bundle Tauri builds from `web/dist` (`WebviewUrl::App("index.html")`), and the
engine's address travels to the page as `window.__GETWORT_ENGINE__`, which
`web/src/api.ts` prefixes onto every request. Same-origin is still the default
elsewhere: a browser, the Vite dev proxy and the smoke tests see `engineBase()`
return an empty string and nothing changes for them.

The engine keeps serving its own UI over HTTP — a browser tab, the CLI's
`--open` path and the tests all use it. What changed is who *hosts* the desktop
interface, which is the difference between a server with a window and an
application.

## The shape, and why it is transitional

The engine stopped publishing the API token and the pairing code over HTTP
(audit S3/C4): any page on the machine — or on the LAN once `allowLan` is on —
could read them off `/api/state`. The desktop shell therefore hands its own
webview the values **in-process**:

- `getwort_engine::desktop::shell_init_script` builds a one-line script that
  assigns `window.__GETWORT_SHELL__` before the page loads;
- `web/src/desktop.ts` reads it synchronously, so the very first HTTP request
  already carries the token header;
- for a value that changed *after* the script was built (token rotation, a new
  pairing code), the page asks the shell instead: `pairing_secrets`, a Tauri
  command registered in `main.rs`, returning the same struct the script renders.

That second path is the direction of travel. **The script is transitional**: when
the IPC path has been runtime-verified on all three platforms, the script can go
away and the shell can expose the values only over IPC (Stage 4 of the rebuild,
#37). Until then both exist, and both read one struct
(`desktop::ShellCredentials`), so they cannot drift apart.

## The hazard, stated plainly

An initialisation script is injected into **every document the webview loads**,
not only the first one. A window that can navigate to `https://evil.example`
would hand that page the API token — the exact thing the move off HTTP was meant
to prevent.

`desktop::navigation_allowed(target, engine_base)` is the answer: only the
engine's own origin (plus its `localhost` spelling on the same port),
`about:blank` and `tauri://localhost` may load. Everything else is refused, and
the refusal is written to `getwort-startup.log`. It is a pure function, tested in
the engine's suite — including the `http://127.0.0.1:5178@evil.example` spelling
that *reads* as loopback and is not.

## The five scenarios, one by one

Status here means exactly what it says; the environment that wrote this has no
display, no browser and no Windows host, so "Tested" means a unit test in CI and
"Blocked" means nobody has seen it work.

### 1. Startup with the shell object present

- **Implemented:** `main.rs` builds the script from the live settings *and the
  engine's address* (`desktop::bootstrap_script`) and passes it to
  `WebviewWindowBuilder::initialization_script` before `.build()`; the window
  itself loads `WebviewUrl::App("index.html")`, i.e. the bundled UI.
- **Tested:** the script's content and escaping (`engine/src/desktop.rs` tests):
  the object is `Object.freeze`d, carries `apiToken`, `pairingCode`,
  `pairingExpiresAt`, `shell: true`, and the IPC shape is `camelCase` — the field
  names `web/src/desktop.ts` reads.
- **Blocked:** that a real webview delivers the object before the page's first
  script runs. Nothing here can prove that.

### 2. Injection failure, or a page with no shell object

- **Implemented:** the UI never assumes the object exists. `shellGlobal()` returns
  `null` for anything that is not an object, `coerce()` tolerates missing or
  wrongly-typed fields, `desktopCredentials()` falls back to the `pairing_secrets`
  command and returns `null` when that is unavailable or fails.
- **Tested:** the fallback behaviour is in the web bundle's smoke tests and the
  TS types are checked by `tsc -b`.
- **Consequence, stated because it is user-visible:** in a plain browser tab the
  UI shows the token as "hidden" rather than a blank field. That is correct, not
  a bug.
- **Blocked:** an actual failure injection inside the webview.

### 3. Reload, and window recreation

- **Implemented:** the script is injected on every load, so a reload gets the
  values as they were **when the process started**. After a rotation inside the
  app the script is stale by design; `desktopCredentials()` asks
  `pairing_secrets` instead, which reads the live settings.
- **Tested:** the command and the script render the same struct
  (`the_ipc_shape_and_the_script_shape_agree`), so a stale script is a stale
  *value*, never a different *shape*.
- **Verified in this session:** the command did not exist before this change —
  `web/src/desktop.ts` invoked `pairing_secrets` and the shell had no such
  handler, and `withGlobalTauri` was not set, so `window.__TAURI__` was absent
  too. Both are now wired.
- **Blocked:** an actual reload with a rotated token.

### 4. The token is not in a URL, an HTTP request line, or a log

- **Implemented:** the script contains no URL and no query string at all; the
  token is an object literal in a document the shell already owns. The engine's
  HTTP API reports `security.tokenRequired` and the pairing countdown only.
- **Tested:** `the_script_carries_the_values_and_nothing_url_shaped` asserts the
  script contains no `?token=`, no `#token` and no `http://`; the audit's existing
  redaction tests cover the API side.
- **Residual risk, not hidden:** the token is in the webview's memory and in the
  DOM-free JS heap of a page the engine serves. That is the same trust boundary
  as the engine's own process, which is why the navigation guard matters.

### 5. Remote, untrusted pages blocked from the bridge

- **Implemented:** `on_navigation` on the main window calls
  `desktop::navigation_allowed` and refuses anything that is not the engine;
  refusals are logged.
- **Tested:** six refusal cases and six allowance cases in
  `engine/src/desktop.rs`, including userinfo tricks, `file:`, `javascript:`,
  `data:` and a different port on loopback.
- **Blocked:** what the webview does with a **popup** or a `target="_blank"`
  navigation. Tauri's behaviour there differs per platform, and only a running
  app can show it. This is a real, named gap — not an oversight: the UI should
  open external links through the OS browser, and that call is not verified.

## The trade-off in `withGlobalTauri`

Turning the Tauri global on gives the page an IPC surface it did not have before;
before this change `window.__TAURI__` was absent, so `pairing_secrets` was
unreachable *and* nothing else was either. That is a real widening, and the reason
it is acceptable is the guard above: IPC is reachable only from a document the
webview may load, and the webview may load only the engine. If the guard were
removed, this flag would have to go with it — they are one decision, not two.

The alternative — keep IPC off and let the init script's values go stale after a
token rotation — was rejected because a stale token means a UI that silently 401s
until the app restarts, which is the class of bug this stage exists to remove.

## What is deliberately not changed

The CSP is now set (`src-tauri/tauri.conf.json`), because the window no longer
loads remote content and the policy can therefore be written without an origin
list that grows with the internet:

```
default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline';
img-src 'self' data: blob:; connect-src 'self' ipc: http://ipc.localhost
http://127.0.0.1:* http://localhost:*; object-src 'none'; form-action 'none';
frame-ancestors 'none'
```

`style-src 'unsafe-inline'` is there because React writes inline `style=`
attributes; `connect-src` is loopback plus Tauri's IPC. **This has not been seen
working in a running window** — no display here — and a CSP that is wrong is a
blank window, which is why `docs/app-wont-open.md` exists. The next run with a
desktop gets to confirm it; until then it is Implemented, not verified.

`src-tauri/capabilities/default.json` grants `core:default` to the `main` window
only. The restriction that matters is smaller than a permission list: no
filesystem, shell, dialog or HTTP plugin is compiled into the app at all, so the
UI's only way out is the engine's HTTP API, which the CSP limits to loopback.

## Evidence

| Claim | Where |
| --- | --- |
| escaping, frozen object, no URL, camelCase agreement | `engine/src/desktop.rs` tests (run by `Engine · tests`) |
| navigation decision table | same file, `every_other_page_is_refused`, `the_window_may_load_only_the_engine` |
| the shell wires both | `src-tauri/src/main.rs` (`initialization_script`, `on_navigation`, `pairing_secrets`, `manage`) |
| the UI tolerates absence | `web/src/desktop.ts`, web smoke tests |
| runtime behaviour | `Desktop · the real window, driven` — the window, the transport, the events and the file, driven over WebView2's DevTools protocol in CI |

## The API transport: `api_request`, and what is still HTTP

The bridge used to carry a token *into* a page so the page could authenticate its
own `fetch` calls. That is one credential in one document too many, and it is why
the navigation guard exists. The transport moved instead:

1. the shell injects `window.__GETWORT_IPC__ = true` next to the engine origin
   (`bootstrap_script` in `engine/src/desktop.rs`);
2. `web/src/api.ts` then sends every `/api/...` call through
   `invoke('api_request', { method, path, body })` and builds **no headers at all**;
3. the command (`src-tauri/src/main.rs`) hands that to
   `getwort_engine::desktop::proxied_request`, which resolves the origin, adds the
   engine's own token from the settings the shell owns, and returns
   `{ status, body }` — a 401 stays a 401, because it is a fact the page has to show;
4. the policy lives in the engine, where tests can reach it: loopback origins only,
   `GET`/`POST`/`PATCH`/`DELETE` only, and a path that is a path — no scheme, no
   authority, no `..`, no control characters.

**Status 0 is the shell's own failure.** If `api_request` throws or the global has
vanished, `web/src/ipc.ts` answers status 0, `api.ts` sets a session flag and falls
back to HTTP — once, not once per request. That is what keeps a half-deployed shell
from white-screening the app, and `web/test/ipc.mjs` runs both phases: over IPC (the
fixture server must see nothing but the event stream, and no token may appear in
the arguments) and against a shell that throws (the app must still draw its data,
over HTTP).

**The event stream moved too.** `EventSource` cannot send a header, so the page
used to open `/api/events?token=…` itself — the last thing in the document that
needed the token. Now the shell reads that stream in process
(`getwort_engine::desktop::relay_events`, one SSE frame at a time) and re-emits each
frame on a Tauri event channel (`getwort-event`); `web/src/stream.ts` listens for it
when IPC is available and keeps the `EventSource` path only for a browser tab. The
shell reconnects every two seconds, quietly: an engine that restarted is not an
error the user should have to see.

**And so the token left the document.** `shell_init_script` no longer emits
`apiToken` at all — only the pairing code and its deadline, which are shown to the
user and are not this credential. That is the claim Phase A asked for, and it is
asserted in `the_token_never_reaches_the_document`: whatever the settings hold, the
script contains neither the field nor the value.

The consequence is deliberate: in a shell whose IPC fails, the page's fallback to
HTTP now has **no** token and reports a 401 rather than quietly carrying a
credential. A shell that cannot proxy is a shell to restart, and saying so is
better than leaking.

| Claim | Where |
| --- | --- |
| the page makes no HTTP request on the desktop path, and passes no token | `web/test/ipc.mjs` (9 assertions, run by `UI · renders`) |
| the page listens on the shell's channel, opens no SSE stream of its own, and a frame from the shell changes the interface | same file |
| a shell that throws falls back instead of white-screening, and moves to the engine's own stream | same file (4 assertions) |
| the token is not in the injected script | `engine/src/desktop.rs`, `the_token_never_reaches_the_document` |
| a frame reaches the shell as the browser would have seen it, and a keep-alive is not an event | same file, `the_shell_is_handed_the_same_frames_a_browser_would_see`, `a_keep_alive_is_not_an_event` |
| the token the shell holds is the one that arrives; a stale one is 401 | `engine/src/desktop.rs` tests, `the_shell_sends_the_token_the_page_never_held` |
| three refusals happen before a socket is opened | same file, `the_path_has_to_be_a_path`, `only_the_four_methods_the_interface_uses`, `the_origin_has_to_be_the_engines_own_loopback` |
| the shell compiles and wires the command | `src-tauri/src/main.rs` (`api_request`, `generate_handler!`, `manage(EngineOrigin)`) |
| **a real window using it** | `Desktop · the real window, driven` (run `52047291575`): the window loads the bundle, `window.__GETWORT_IPC__` is true, `window.__GETWORT_SHELL__` has keys `pairingCode, pairingExpiresAt, shell` and **no `apiToken`**, a download added through `api_request` answers 200, the row appears **because an event arrived**, and the file is on disk — 7 assertions, plus `desktop-window.png`, `desktop-after.png` and a screenshot of the desktop |
| the tray menu, a notification banner, high DPI | **still Blocked** — the CDP window is a window; the tray is not |

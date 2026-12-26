# The desktop bridge: the initialisation script, and what guards it

Date 2026-12-20. Applies to the current shell (`src-tauri/src/main.rs`) and the
UI's reader (`web/src/desktop.ts`).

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

- **Implemented:** `main.rs` builds the script from the live settings and passes
  it to `WebviewWindowBuilder::initialization_script` before `.build()`.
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

`src-tauri/tauri.conf.json` still has `"csp": null`. A Content-Security-Policy is
the right long-term belt, but a wrong one produces a blank window — the exact
failure mode `docs/app-wont-open.md` exists for. Writing a CSP without a display
to test it against would be guessing; it stays a documented follow-up that needs
a runtime check.

## Evidence

| Claim | Where |
| --- | --- |
| escaping, frozen object, no URL, camelCase agreement | `engine/src/desktop.rs` tests (run by `Engine · tests`) |
| navigation decision table | same file, `every_other_page_is_refused`, `the_window_may_load_only_the_engine` |
| the shell wires both | `src-tauri/src/main.rs` (`initialization_script`, `on_navigation`, `pairing_secrets`, `manage`) |
| the UI tolerates absence | `web/src/desktop.ts`, web smoke tests |
| runtime behaviour | **Blocked** — no display in this environment |

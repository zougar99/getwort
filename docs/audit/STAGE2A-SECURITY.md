# Stage 2A — Security Architecture Review (read-only)

**Date:** 2026-12-20 · **Branch:** `arena/8bc443ee-getwort` · **Base:** `df685016ec7fa0a60976776505aa804e040d5782`
**Mode:** read-only. No source file was changed for this stage. Every claim below is a
`file:line` read from the working tree at that commit.
**Vocabulary:** `PASS` / `FAIL` / `BLOCKED` / `INCONCLUSIVE` — and nothing is graded `PASS` on
the strength of a grep alone.

> **No claim in this document says GetWort is secure.** It says where the boundary is drawn
> today, what crosses it, and in which order it can be moved — with the compatibility work that
> has to happen *before* any auth is made mandatory.

---

## 1. What the system is (the five surfaces)

| # | Surface | Process | Talks to engine over |
|---|---|---|---|
| A | Desktop UI (`web/`, React) | inside the Tauri shell | HTTP `127.0.0.1:<port>` |
| B | Browser extension (`extension/`, MV3) | Firefox/Chrome | HTTP to the port found by a scan |
| C | Download engine (`engine/`, Rust, axum) | own process | — (owns 49 routes) |
| D | Native messaging host | spawned by the browser | HTTP to the port in `ipc.json` |
| E | CLI + MCP (`getwort mcp`) | stdio | HTTP `127.0.0.1:<port>` |
| F | LAN receiver (`localsend.rs`) | own listener | plain HTTP on the LAN |

Five surfaces, **four different ways of proving who you are** — that asymmetry is the finding
that matters more than any single line item, because it is what makes "turn auth on" unsafe
today.

---

## 2. Findings

Severity is about *this* code as it ships, not about a hypothetical hardening wish-list.
`INCONCLUSIVE` means the environment cannot settle it (no Windows, no browser, no `cargo`).

### S1 — The engine is open by default · **Critical**
`engine/src/types.rs:329` declares `#[serde(default)] pub api_token: String` and the default is
`String::new()` (`types.rs:417`). `engine/src/api.rs:1050-1053`:

```rust
let token = shared.settings().api_token;
if token.trim().is_empty() {
    return next.run(request).await;      // every one of the 49 routes
}
```

An empty token is not "unpaired", it is **"no authentication at all"**, on every route including
`capture_download` (≈`api.rs:1886`), `tool_check` (≈`api.rs:1329`) and `/api/state`
(`api.rs:238`). This is the documented, shipped default (`types.rs:417`, `store.rs:55-58` load
path). It is a deliberate trade — "first run just works" — but it means the desktop's HTTP
surface is an unauthenticated local API until a human sets a token.

### S2 — No `Host` / `Origin` validation anywhere · **High**
`grep` over `engine/src/api.rs` for the `Host` header returns only *download* hosts
(`hosts.rs`, `hf::DEFAULT_HOST`) — never the HTTP `Host`. There is no `Origin` check either.
Combined with S1 this is the classic DNS-rebinding shape: a web page the user visits can
resolve its own domain to `127.0.0.1`, call `GET /api/state` and `POST /api/download`, and the
engine answers because it asks no question about the authority it was addressed with.
This is the chain the earlier audit flagged as an exploit path; it is unchanged.

### S3 — `/api/state` hands out the engine's credentials · **High**
`engine/src/types.rs:329-334` (`api_token`, `pairing_code`) carry **no**
`skip_serializing`, and `engine/src/api.rs:238-243` returns the whole object:

```rust
async fn state(...) -> Json<Value> { json!({ ..., "settings": shared.settings(), ... }) }
```

So `GET /api/state` returns `apiToken` and `pairingCode` in clear. Consequences:

* with no token (S1) → **anonymous** read of both credentials;
* with a token → the paired extension (or any bearer holder) can read the desktop's token and
  the pairing code, i.e. the credential that outlives every rotation attempt.

The desktop UI genuinely needs the token (`SettingsModal.tsx:107,1339,1352,1363` render and
edit it), so the fix is not "delete the field" — it is "give the desktop a channel that is not
the shared HTTP API" (§5, step 2).

### S4 — The pairing code is permanent, 40-bit and unmetered · **High**
* generated once, when empty, at startup: `engine/src/lib.rs:112-113`;
* never cleared on success: `api.rs:202-234` logs `browser extension paired` and returns;
* alphabet 32 chars × 8 (`manager.rs:1953-1962`) — `byte % 32` is **uniform** here (256 mod 32 = 0),
  so no modulo bias, but the entropy is exactly **40 bits**;
* `/api/pair` is exempt from auth (`api.rs:1057`) with **no rate limit** — `engine/src/ratelimit.rs`
  exists but is not wired to it;
* and it **returns the existing token** if one is set (`api.rs:219-228`).

So the 8-char code is a *permanent* password to the bearer token, not a one-shot pairing nonce.
As long as `pairing_code` is non-empty, `/api/health` advertises `pairing: true` (`api.rs:187`),
which is honest — but it also tells a LAN scanner the door is there.

### S5 — Non-constant-time token comparison · **Medium** (honest grade)
`api.rs:1068` (`rest.trim() == token.trim()`) and `api.rs:1076` (query value `==`) are `==` on
`String`. A timing attacker needs many precise measurements; over loopback the noise makes this
practically weak, and it is **not** demonstrated here — hence `INCONCLUSIVE` as an exploit and
Medium as a defect. It costs nothing to compare in constant time once a token store exists.

### S6 — The token is accepted in the query string · **Medium**
`api.rs:1072-1079` accepts `?token=` on **any** `/api/*` path. Query strings land in logs, in the
extension's own diagnostics, in `Referer` on any navigated asset, and in shell history when a
human curls it. Bearer-only would cost one line.

### S7 — The desktop's credential UX is a `window.prompt` + `localStorage` · **Medium (blocks mandatory auth)**
`web/src/api.ts:22,43-57`:

```ts
const TOKEN_KEY = 'getwort.token';               // localStorage
if (res.status === 401 && retry) { const token = window.prompt('... needs its API token:'); ... }
```

This is the reason auth cannot simply be switched on: the desktop would greet its own user with a
raw prompt, and any script in that window could read the token from `localStorage`. The Tauri
window is the same document as the UI, so this is also where a future CSP has to land.

### S8 — Tauri shell has no CSP and no capability file · **Medium**
`src-tauri/tauri.conf.json`: `app.windows: []` (window built at runtime), `app.security.csp: null`,
and there is **no `src-tauri/capabilities/` directory** (only `Cargo.toml build.rs icons src
tauri.conf.json`). Under Tauri v2 the absence of a capability file is not "everything is allowed
since v2 defaults to deny at the IPC layer" — it is *unasserted*: nothing in the repo states
which shell commands the UI may invoke. This is a hardening gap in the shell, not a claim that
the shell is open. Whether a command set is actually reachable is `INCONCLUSIVE` here (needs the
built app + a capability audit at runtime).

### S9 — Extension: broad permissions, token with no TTL · **Medium**
`extension/manifest.json`: 12 permissions — `contextMenus, storage, activeTab, scripting, downloads,
notifications, alarms, nativeMessaging, cookies, webRequest, tabs, webNavigation` — plus
`host_permissions: ["<all_urls>"]`, and **no explicit `content_security_policy` key** (MV3's
default CSP applies; this is a missing *hardening* declaration, not an absent protection).
`background.js:207-208` reads `pairingToken`, `:319` writes it — into `chrome.storage.local`,
with **no expiry, no rotation, no per-site scoping** in the code. The standing requirement
"extension token TTL ≤ 30 days" is therefore `FAIL` today (nothing implements it).

`cookies` + `webRequest` + `<all_urls>` is the widest set in the product and needs a
per-permission justification before any store submission (`docs/extension-port.md` is where the
MIT/Prism provenance lives; permissions are GetWort's own).

### S10 — LAN receiver: plain HTTP, PIN in the query, `==` compare · **Medium (latent)**
`engine/src/localsend.rs:195-197` compares `?pin=` with `!=` on `&str`; `:293` compares a
per-upload token the same way; `:125`/`:142` mint PIN and tokens; no TLS anywhere. This is
consistent with the frozen decision **O-2 "LAN blocked until TLS"** — and it is *latent*, not
live: `grep` over `web/src` finds **zero** call sites for the LAN feature, so nothing in the
shipped UI can turn it on. It stays `BLOCKED` until TLS + a handshake that does not put the PIN
in a URL.

### S11 — Credentials at rest in plaintext `state.json` · **Low/Medium**
`engine/src/store.rs:33` (`state.json`) and `:63-80` (atomic write) persist the whole `Settings`,
including `api_token` and `pairing_code`. The UI already says so honestly
(`SettingsModal.tsx:1370-1373`: *"Stored in state.json in clear text — it is a local-network
convenience, not a vault."*). Correct as documentation; the upgrade path is an OS keychain or a
file-mode-restricted secret, not a doc change.

### S12 — Native host trusts the token the page gives it · **Low**
`engine/src/native.rs:308-310` forwards whatever `request["token"]` carries as
`Authorization: Bearer`. The real boundary is the native-messaging manifest's allowed extension
IDs plus Chrome's own dispatch — the token is not what authenticates here. Worth stating so that
nobody later "fixes" it by adding a check that proves nothing.

### S13 — CLI/MCP is a fourth credential path · **Info**
`engine/src/bin/getwort.rs:58-62`: `GETWORT_TOKEN` env var, `GETWORT_HOST`/port for the base.
Environment variables leak to child processes and into `ps e`. It works; it has nothing in common
with the other three.

### Not findings (checked, and deliberately *not* called holes)
* The extension's missing CSP key (S9) — MV3 defaults apply. Not "no protection".
* `ipc.json` exposing the port (`lib.rs:226-234`) — a port is not a secret; it also carries
  `tokenRequired`, which is useful and not sensitive.
* `state.json.broken-*` recovery rename (`store.rs:55`) — durability, not security.

---

## 3. Attack chains (what the individual lines add up to)

**C1 — any local process → full control.** S1 alone. `POST /api/download` with an arbitrary URL,
`POST /api/open` to open a path, `GET /api/state` for everything else. No credentials needed.

**C2 — any web page → full control (drive-by).** S1 + S2. A page on `evil.example` rebinds to
`127.0.0.1`, GETs `/api/state`, POSTs a download. No user interaction beyond loading the page.
**This is the one that has to die first**, and it dies with a `Host`/`Origin` allowlist that does
not need a single token to be enabled — which is why it is step 1 in §5.

**C3 — LAN peer → token, permanently.** S4 + (user turns on `allowLan`,
`SettingsModal.tsx:1375-1385` → `manager.rs:1139-1141` → `lib.rs:213-215` binds `0.0.0.0`).
40 bits, no rate limit, no rotation, and the answer is the token. Today the row's help text says
*"so a phone or another machine can open the UI"* without saying that, with no token set, it opens
all 49 routes — a settings row promising less than it grants, which is the acceptable direction,
but it should say it.

**C4 — compromised extension → the desktop's credential.** S3 + S9. The extension can read
`apiToken` from `/api/state`, so revoking "the extension" and rotating nothing leaves the same
token in the wild; and there is no TTL to force it out.

**C5 — shoulder-surfed pairing code → the token, forever.** S4 + S3. The code is displayed in
Settings (`SettingsModal.tsx:1744`) and copied with a button (`:1754`).

---

## 4. What is `BLOCKED` in this review

| Check | Status | Why |
|---|---|---|
| Runtime capability audit of the Tauri shell | `BLOCKED` | needs the built app + a GUI session |
| Whether `csp: null` permits an actual injection in the shell | `BLOCKED` | needs a browser/GUI; no HTML sink was found by reading, but reading is not a proof |
| Timing exploitability of S5 over loopback | `INCONCLUSIVE` | needs an instrumented engine build; `cargo` unavailable here |
| DNS-rebinding PoC against a live engine | `BLOCKED` | no browser, and the engine cannot be built here |
| Windows ACL / file mode of `state.json` | `BLOCKED` | no Windows |

---

## 5. The auth architecture to build *before* anything is mandatory

The rule the user set: **do not enable mandatory auth blindly.** The reason is now concrete —
S7. Turning `api_token` on today gives the desktop a `window.prompt`, the extension a dead
`pairingToken`, the CLI an unset env var, and the native host nothing. So credentials get a
home first, then a policy, then a default.

### 5.1 Target model

```
                        ┌──────────────────────────── engine (127.0.0.1) ────────────────────────────┐
  Desktop UI ─── IPC ──▶│ Tauri command  ──▶ in-process Shared ──▶  no HTTP, no token at all        │
                        │                                                                          │
  Extension  ─ HTTP ───▶│ require(method,path) → Allowlist(Host/Origin) → Bearer(token, kid) → route │
  Native host─ HTTP ───▶│ same                                                                       │
  CLI / MCP  ─ HTTP ───▶│ Bearer from file (0600) then env                                             │
                        │                                                                          │
  LAN peer   ─ HTTPS ──▶│ mTLS-or-PIN-over-TLS handshake, TLS-only, off by default                    │
                        └──────────────────────────────────────────────────────────────────────────┘
```

* **One credential type** (`Bearer`, `kid`-tagged) with **three ways to obtain it**: the desktop
  gets it from the shell (no HTTP), the extension from `/api/pair` (code → token, single use,
  rotating), the CLI from a `0600` file. Everyone *spends* it the same way.
* **`Host` + `Origin` allowlist first** — it protects the engine even when the token is empty,
  so it can ship before any default changes.
* **`localhost` is not an identity.** The allowlist is `127.0.0.1:<port>`, `localhost:<port>`,
  and the extension origin (`moz-extension://…` / `chrome-extension://…`), matched exactly.

### 5.2 Client-by-client migration (compatibility is the whole point)

| Client | Today | New path | Must keep working |
|---|---|---|---|
| Desktop UI | `window.prompt` → `localStorage['getwort.token']` (`api.ts:22,43-57`) | Tauri command returns a session token from the engine at launch; UI keeps it in memory | the HTTP API shape; a UI that cannot reach IPC (dev in a plain browser) falls back to the prompt |
| Extension | `pairingToken` in `chrome.storage.local`, no TTL (`background.js:319`) | same key, plus `pairingTokenExpiresAt`; refresh via `/api/pair` with a **new** code | already-paired browsers must not be logged out on upgrade: accept a token with no expiry once, stamp a TTL |
| CLI / MCP | `GETWORT_TOKEN` env (`bin/getwort.rs:58-62`) | `$XDG_DATA_HOME/getwort/token` (0600) **then** env; env still wins if set | `GETWORT_HOST/PORT` unchanged |
| Native host | forwards page token (`native.rs:308-310`) | unchanged | — |
| LAN | plain HTTP, `?pin=` | TLS mandatory; PIN exchanged in the handshake, never in a URL | stays off and UI-less until then (O-2) |

### 5.3 Ordered implementation plan (each step is independently shippable and testable)

| Step | Change | Why it is safe without auth | Proof it works |
|---|---|---|---|
| **P1** | `Host`/`Origin` allowlist middleware in `api.rs`, before `require_token` — **implemented, compiled on CI run 51972948315, 3 unit tests pass** | pure rejection of foreign authorities; loopback clients are unaffected | unit tests done (`api::tests::host_header_splits_name_from_port`, `loopback_hosts_pass_and_rebinding_hosts_fail`, `origins_are_the_extension_the_shell_or_loopback`); the live-socket matrix (`Host: evil.example` → 403) is still **to write** |
| **P2** | `/api/state` stops returning `api_token`/`pairing_code` (move them behind a desktop-only path) | the desktop is the only legitimate reader | engine test asserting the keys are absent; a web test asserting Settings still renders via the new path |
| **P3** | Pairing: single-use, rotate on success, 10-minute expiry, rate-limited via `ratelimit.rs` | worst case is a re-pair | engine test: pair twice with one code → second is `403`; expiry → `403`; 20 wrong codes → `429` |
| **P4** | Extension: `pairingTokenExpiresAt` ≤ 30 days, refresh flow, "re-pair" UI | a stale token fails closed, and the UI says how to fix it | `extension/test/*.test.mjs` case: expired token ⇒ capture stops with the existing "needs pairing" message, not a silent drop |
| **P5** | Desktop: IPC-obtained session token; `localStorage` path demoted to fallback | UI keeps talking the same HTTP API | smoke test still 18/18; the modal's token field becomes read-only status |
| **P6** | CLI/MCP: token file (0600) + `GETWORT_TOKEN` precedence | same requests | a CLI test that reads the file, then one that overrides with env |
| **P7** | **Only now**: `api_token` default-on for new installs, with a one-time migration for existing `state.json` | all four clients have a path; the allowlist already covers the empty-token window | full matrix: fresh install, upgraded install, extension already paired, CLI, MCP |

Backward compatibility is a hard requirement at every step: **no route removed or renamed**, no
response field that a client reads removed without a replacement, and an explicit "unauthenticated
loopback" mode retained behind a setting for users who run the UI in a plain browser (with the
allowlist still on).

### 5.4 Ordering relative to 2B

2B (modularisation) does **not** change any of the above — but P1–P7 all touch `api.rs`, which
stays a monolith until 2B's route-module split lands. Do 2B's `api/` split *before* P1 so the new
middleware has one obvious home; the settings extraction (already done, §2B report) does not
interact with auth at all.

---

## 6. Summary table

| id | finding | severity | status |
|---|---|---|---|
| S1 | engine open by default (`api_token` empty) | Critical | open, by design |
| S2 | no `Host`/`Origin` validation | High | **P1 written, compiled, unit-tested; not yet enabled end-to-end verified** |
| S3 | `/api/state` returns token + pairing code | High | **fixed** — §7.1 |
| S4 | pairing code permanent / 40-bit / unmetered / returns existing token | High | **fixed** — §7.2 |
| S5 | non-constant-time compare | Medium | open (exploit `INCONCLUSIVE`) |
| S6 | token accepted in query string | Medium | open |
| S7 | desktop credential = `window.prompt` + `localStorage` | Medium | **fixed for the desktop** — §7.4; the browser prompt remains as the dev path |
| S8 | Tauri `csp: null`, no `capabilities/` | Medium | open (runtime audit `BLOCKED`) |
| S9 | 12 broad permissions; token with no TTL | Medium | **token TTL fixed** — §7.6; the permission list is #61 |
| S10 | LAN plain HTTP, PIN in query | Medium | latent (zero UI call sites), `BLOCKED` until TLS (O-2) |
| S11 | credentials in plaintext `state.json` | Low/Medium | documented in UI |
| S12 | native host forwards page-supplied token | Low | by design |
| S13 | CLI/MCP token via env | Info | **fixed** — §7.5; env still wins as the override |

Nothing was fixed *in this stage*. Fixes are P1–P7 above, and each one lands with a raw run log or
it does not land. What has landed since is recorded in §7, with the run that proves it.

---

## 7. What has landed since

Every item below names the commit and the CI run that executed the tests. Runtime verification of
anything that needs a screen — the desktop webview, the extension in a real browser — is marked
**Blocked**: this environment has no display and no browser, so nothing about appearance is claimed.

### 7.1 S3 — the credentials stop leaving the engine over HTTP · P2 (#48)

* commits `21bb4e2`, `fb3e8f4`
* `types::settings_for_client` removes `apiToken` and `pairingCode` from the JSON instead of
  blanking them — `""` would read as "no token set", which is a different and worse statement;
* four doors, not one: `/api/state`, `/api/settings` (GET and PATCH response), the SSE `hello`
  frame, and every `settings` event;
* what a browser may know is `security: { tokenRequired, pairing, pairingExpiresIn }`;
* the desktop shell hands its own window the live values **in-process**, through
  `WebviewWindowBuilder::initialization_script` (`shell_credentials` in `src-tauri/src/main.rs`).
  A plain browser tab shows "hidden — open the desktop app" and its token field refuses to send an
  empty value;
* tested: `engine/tests/engine.rs` asserts both keys are absent from `/api/state` and
  `/api/settings`, and that `security.tokenRequired` flips to `true` after pairing.

Deviation from the acceptance text, recorded rather than glossed: the issue asked for a Tauri IPC
command. The window loads `WebviewUrl::External(http://127.0.0.1:port)`, and Tauri 2 gates IPC from
a remote URL behind a capability `remote.urls` allowlist that cannot be runtime-verified here; a
silently failing bridge would have left the desktop unable to read its own credentials. An
initialisation script gives the same guarantee without an ACL, and `web/src/desktop.ts` still tries
`pairing_secrets` first if a bridge ever exists.

Known limit: the injected values are a snapshot from window creation. A value rotated *inside* the
app is remembered by the page; a value changed elsewhere while the window is open stays stale until
the window is recreated.

### 7.2 S4 — the pairing code expires, is single use, and cannot be guessed · P3 (#49)

* commit `e79c71b`; `pairingExpiresAt` in `Settings`, ten minutes (`PAIR_WINDOW_MS`), refreshed when
  a code is generated or typed in Settings, and set at startup for a code inherited from an older
  build;
* `/api/pair` replaces the code on success (`Shared::rotate_pairing_code`), so a spent code pairs
  nobody;
* wrong codes are counted per window (`Shared::note_pair_attempt`) and the count is checked **before**
  the comparison: the twentieth wrong code is `403`, the twenty-first is `429` — the answer never
  hints whether a guess was close;
* `/api/health` publishes `pairingExpiresIn` and reports `pairing: false` once the window is shut;
* tested: 5 unit tests (`manager::pairing_tests`) + 2 HTTP integration tests (single use and replay,
  and the 429 after twenty).

### 7.3 Verification status for 7.1 and 7.2

| what | status |
|---|---|
| engine behaviour | **Tested** — run `51982789657` on `fb3e8f4`: `Engine · tests: success`, 8/8 jobs |
| the desktop reading its own code | **Implemented**, runtime **Blocked** (no display, no webview) |
| the "hidden in a browser" path | **Implemented**, browser runtime **Blocked**; the page builds and the render smoke test passes |
| pairing countdown in Settings | **Implemented**, runtime **Blocked** |

### 7.4 S7 — the desktop authenticates with the token it was given · P5 (#51)

* commit `3170e03`;
* the shell's token is read synchronously at module load, so the first request already carries it;
  memory before `localStorage`, and in the shell a `401` explains itself instead of prompting;
* the settings field is a *replace* field — the current token is shown as a status, never rendered
  into an input where a screenshot would pick it up; an empty field no longer means "remove the
  token" (that is a button), so authentication cannot be switched off by accident;
* `window.prompt` + `localStorage` survive for a plain browser tab only, and are labelled as the dev
  path.

### 7.5 S13 — the CLI reads the token from a 0600 file · P6 (#52)

* commit `5607e92` (plus the `PermissionsExt` import fixed in `3170e03`);
* the engine writes `<data dir>/api_token` with mode `0600` — created *with* the mode, not chmod-ed
  after — whenever the token changes, and removes it when the token is cleared;
* `GETWORT_TOKEN` still wins; a blank variable falls through to the file instead of shadowing it;
* tested: `store::tests::the_token_file_round_trips_and_is_owner_only` (round trip, mode, removal)
  and three tests over the pure `resolve_token` order in `engine/src/bin/getwort.rs`;
* verification: run `51983348821` on `3170e03`: `Engine · tests: success`, 8/8 jobs.

### 7.6 S9 — the extension token expires and re-pairs loudly · P4 (#50)

* commit `4976c22`;
* `pairingTokenExpiresAt` is stamped thirty days out on every pairing
  (`PAIRING_TTL_MS`); a token from an older build, with no expiry, is accepted once
  and stamped then, so an upgrade does not log every browser out;
* an expired token is dropped, `unauthorized` is set so the popup and the diagnose
  page say "pair again", and the next call goes out with no `Authorization` header
  — the engine's 401 then raises the message the user already knows. Never a
  silent drop;
* a refused (401) token is dropped for the same reason;
* tested: `extension/test/pairing.test.mjs`, 24 cases in a VM with a `chrome`
  stand-in against a local server that demands a bearer token — asserted on the
  wire as well as in storage. Now a CI step; the five extension harnesses total
  145 cases.

### 7.7 The default itself is not flipped — P7 (#53) stays open

Every part of the chain is in place, and the last step is deliberately not taken:
flipping `api_token` on by default would ship a change whose failure mode — the
extension silently stops capturing, or the desktop greets its user with a prompt —
cannot be observed from this environment (no display, no browser, no extension
install). The acceptance asks for a four-client matrix green, so the issue stays
open with its remaining items listed. This is a **Blocked** verification, not a
missing implementation.

### 7.8 Still open after §7

S1 (open by default — the default itself, #53), S2 (Host/Origin validation: written and unit-tested,
not enabled end-to-end), S5 (constant-time compare), S6 (token in the query string), S8 (`csp: null`,
no `capabilities/`), S9 (extension token with no TTL, #50), S10 (LAN without TLS), S11 (plaintext
`state.json`), S12 (native host forwards a page-supplied token).

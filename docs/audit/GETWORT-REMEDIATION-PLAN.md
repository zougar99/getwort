# GETWORT — REMEDIATION PLAN

**Phase** design only · **Execution** HOLD · **Approval** none yet · Companion to `GETWORT-COMPLETE-AUDIT.md`

Nothing in this file is implemented. Each remediation is a design that must be reviewed and
approved before a line is written. IDs `R-xx` map to findings `F-xx`.

---

## 0. Global invariants every remediation must satisfy

1. **Engine-side enforcement.** No policy is enforced only in the webview or the extension.
2. **Fail closed.** A missing, empty, unparsable or unknown value denies; it never allows.
3. **Separate consents.** Capture, start, destination, open, execute, install are distinct
   permissions. One never implies the next.
4. **No shell.** No remediation may introduce a `sh -c` / `cmd /C` path fed by data.
5. **Truthful status.** An operation that did not happen must not return success.
6. **Every allow must be logged** with principal, decision, timestamp and the policy that allowed it.

---

## R-01 — API authentication · fixes F-01, F-07b · **P0**

**Root cause.** `require_token` treats an empty token as "auth disabled" (`api.rs:979-981`) rather
than as a configuration error. Authentication is therefore opt-in by absence.

**Architecture.**
- `Settings.auth_mode: Enabled | Disabled` — explicit, defaults to `Enabled`. There is no implicit
  mode. If the token cannot be loaded, the server refuses to start (exit 4) rather than serving open.
- Token: 32 bytes from the OS CSPRNG, base64url, generated on first run.
- Storage: OS credential store (`keyring`: DPAPI / Keychain / Secret Service). Fallback file
  `auth/token` with `0600` (POSIX) or a DACL granting only the current user (Windows), never inside
  `state.json`, never returned by any endpoint.
- Clients carry **scoped** tokens: `download:read`, `download:write`, `settings:read`,
  `settings:write`, `open:path`, `exec:run`. A client object `{id, kind, scopes, createdAt, lastUsed}`.
- Transport: `Authorization: Bearer`. `?token=` is removed (F-07b) — a token in a query string is a
  token in the history file, the logs and the `Referer`.
- Rotation: `POST /api/clients/:id/rotate` issues a new secret and revokes the old one after a grace
  window of one in-flight request. Revocation is immediate and logged.

**Components.** `engine/src/api.rs` (middleware, routes), `engine/src/types.rs` (settings, client
registry), `engine/src/store.rs` (persistence), `engine/src/manager.rs` (auth state), `web/src/api.ts`
(header), `extension/background.js` (header), `engine/src/main.rs` (CLI token), `engine/src/mcp.rs`.

**Compatibility.** Existing installs have no token. Migration generates one and marks every browser
integration as *unpaired*; the extension re-pairs with the pairing code. `GETWORT_ALLOW_LEGACY_OPEN=1`
is an escape hatch for one release, printed as a warning at startup and recorded in the log.

**Migration.** Version the settings blob (`schema_version`). On load: if `api_token` is empty and
`auth_mode` is absent ⇒ generate, write, set `auth_mode=Enabled`, emit a `auth.migrated` event.

**Tests.**
*Unit* — empty token ⇒ startup error; scope matrix allows/denies correctly; rotation invalidates old.
*Integration* — every `/api/*` route returns 401 without a header; 401 with a wrong scope; 200 with the
right one; `?token=` returns 401 always.
*GUI* — first-run screen shows the pairing code and a "copy token" button that never renders the
token in the DOM after 60 s.
*Windows* — token file ACL readable only by the current user; DPAPI round-trip after a reboot.
*Linux* — `0600`; Secret Service present and absent.

**Acceptance.** No route reachable without a valid scoped credential except `GET /api/health` and
`POST /api/pair` (which are themselves restricted, R-11). `?token=` gone. Token never in `/api/settings`.

**Rollback.** `auth_mode=Disabled` is a setting, not a downgrade; reverting the release keeps the
token file, which older builds ignore.

**Depends on.** Nothing. **Blocks.** R-03, R-09, R-14 (they need an identity to authorize).

---

## R-02 — Network boundary: `Host` + origin · fixes F-02, F-03 · **P0**

**Root cause.** The middleware inspects `Origin` only, and only to echo CORS headers
(`api.rs:83-118`). `Host` is never read. Binding to loopback is treated as the whole boundary.

**Architecture.**
- **Bind:** `127.0.0.1` by default; `allow_lan` is the only way to change it, and enabling it
  requires `auth_mode=Enabled` — the server refuses to start otherwise.
- **Host allowlist:** exactly `127.0.0.1:<port>`, `localhost:<port>`, `[::1]:<port>`. Anything else
  ⇒ `421 Misdirected Request`, logged with the offending value. Reject ambiguous forms
  (`0.0.0.0`, decimal/octal IP literals, trailing dot, mixed case) rather than normalising them.
- **Origin:** validated independently of `Host`, against an explicit set: the Tauri origin, and the
  exact extension origins registered at pair time (`chrome-extension://<id>`). No scheme-prefix
  matching (F-03).
- **CORS is not authentication.** A request with no `Origin` (curl, MCP, CLI) is allowed to *proceed
  to authentication*; it is not allowed to skip it.
- **Forwarded headers** (`X-Forwarded-Host`, `Forwarded`) are ignored unless `trusted_proxy` is
  configured, and `trusted_proxy` is off by default.
- **IPv4-mapped IPv6** (`::ffff:127.0.0.1`) is rejected rather than mapped, because mapping is where
  this class of bug lives.

**Components.** `engine/src/api.rs:40-120`, `engine/src/config.rs`, `engine/src/main.rs` (bind),
`extension/background.js` (origin), `web/src/api.ts`.

**Compatibility.** Users who set a hostname in `GETWORT_HOST` lose that ability unless it is in the
allowlist; documented as a breaking change with a startup warning.

**Tests.** *Integration* — forged `Host: evil.test` ⇒ 421; `Host: 127.0.0.1.nip.io` ⇒ 421; correct
host ⇒ 200; `Origin: chrome-extension://aaaaaaaa...` (not paired) ⇒ rejected; paired ⇒ accepted.
*Unit* — parser table for every ambiguous form. *Windows/Linux* — IPv6 loopback matrix.
**Acceptance.** No combination of `Host`/`Origin` reaches a handler without passing both checks.
**Rollback.** Allowlist is config; a bad release ships a permissive default only with an explicit
`insecure_boundary=1` flag that logs loudly.

---

## R-03 — Execution consent · fixes F-20, F-04, F-21 (trigger) · **P0**

**Root cause.** Two data-driven shell paths exist and neither is modelled as a privileged operation:

- `on_complete_command` → `run_completion_command` → `sh -c` (`manager.rs:1984-1999`)
- pipeline step `kind:"command"` → `run_command` → `sh -c` (`pilot.rs:358-380`)

**Architecture.**
- **Remove the shell.** A command becomes `{program: <absolute path or allowlisted name>, args: [..]}`
  executed via `Command::new(program).args(args)` — never through an interpreter.
- **Allowlist, not denylist.** Programs must be approved once per path, with the approval stored as
  `{path, sha256, approvedAt, principalId, decidedBy}`. A changed binary invalidates the approval.
- **Scope.** Installing or changing an execution hook requires the `exec:run` scope **and** an
  interactive approval through `ApprovalService` (R-06), which shows the exact argv.
- **Default.** `on_complete_command` is empty and the field is *not settable* without `exec:run`;
  pipelines ship with no `command` steps and the editor marks them as privileged.
- **Audit.** Every execution emits `exec.started` / `exec.finished` with argv, exit code, principal
  and the approving decision.
- **Pipeline `extract`** becomes a first-class operation with its own policy (R-08), not a step that
  shells out.

**Components.** `engine/src/manager.rs`, `engine/src/pilot.rs`, `engine/src/job.rs`,
`engine/src/api.rs`, `engine/src/types.rs`, `web/src/components/*` (pipeline editor).

**Compatibility.** Existing installs with a non-empty `on_complete_command` are migrated to
`legacy_command_quarantined`: the string is preserved, disabled, and shown in Settings with a
"re-approve as argv" button. Nothing runs until the user acts. Existing pipelines with `command`
steps are disabled the same way.

**Tests.** *Unit* — argv with spaces/metacharacters reaches the child verbatim; no `sh` in the
process tree. *Integration* — `PATCH /api/settings` with `onCompleteCommand` ⇒ 403 without
`exec:run`; with it ⇒ 202 + pending approval, and nothing executes until approved. *GUI* — approval
dialog lists program, args, hash. *Windows* — `Command::new` with `&|>"` in an argument does not
reach `cmd`. *Linux* — same with `;$(...)`.
**Acceptance.** No API input can cause a shell to be spawned. `grep -rn '"sh"\|"cmd"' engine/src`
returns only the documented, non-data-driven Windows `start` path in R-04.
**Rollback.** The argv executor is additive; the shell path is deleted in the same commit, so a
revert is a whole-feature revert.

---

## R-04 — External open policy · fixes F-04 · **P0**

**Root cause.** `/api/open` passes a caller-supplied `folder` to `open_external`
(`api.rs:1940-1957`), which on Windows runs `cmd /c start "" <path>` (`manager.rs:2024-2037`). `cmd`
interprets `&`, `|`, `^`, `%VAR%`; quoting in `launch()` covers only space/tab/quote.

**Architecture.**
- **No shell.** Folders: platform call (`ShellExecuteW` with `explorer.exe`, `xdg-open`, `open`).
  Files: `ShellExecuteW` with the registered handler — and never for a type in the executable class
  without an explicit per-file consent.
- **Confine.** The path must canonicalise inside a permitted root: the download directory, a
  user-approved destination (R-05), or the quarantine directory.
- **Distinguish.** `POST /api/open {kind: "folder"|"file", id}` — by **download id**, not by path.
  A raw path is not accepted. The engine resolves the id to its recorded path; no caller-supplied
  path reaches the OS.
- **Truthful result.** `open_external` returns `Result`; the endpoint returns 502 with the OS error
  instead of 200 when nothing was launched.
- **Scheme allowlist.** For URL opening, `https` only, never `file:`, `smb:`, `ms-msdt:`, `search-ms:`.

**Components.** `engine/src/api.rs`, `engine/src/manager.rs`, `web/src/components/SaveDialog.tsx`,
`web/src/components/DoneDialog.tsx`.

**Compatibility.** Extension and UI must switch from `path` to `id`. Old clients get 400 with a
migration hint for one release.

**Tests.** *Integration* — `/api/open {path:"C:\\Windows\\System32\\calc.exe"}` ⇒ 400 (unknown
field rejected); `{id}` for a completed download ⇒ 200 and the opener receives the recorded path.
*Windows* — a file named `a&calc.exe` is opened by the handler, `calc` is not launched; verified by
the PATH-recorder technique already in `verify.sh` T-D. *Linux* — same with `a;touch /tmp/pwn`.
**Acceptance.** No shell is spawned; no caller-supplied path reaches the OS; failure is reported.
**Rollback.** Endpoint keeps working by id for new clients only.

---

## R-05 — Destination policy · fixes F-05, F-22 · **P0**

**Root cause.** `dir` is read from the request body and used as-is (`api.rs:1518-1521, 1629-1633`);
finalisation deletes an existing file when `rename` fails (`job.rs:655-658`).

**Architecture.**
- **Roots.** `download_dir` plus a list of `approved_roots`, each granted by the user through a
  native folder picker and stored with `{path, grantedAt, principalId}`.
- **Resolution.** `canonicalize` the requested directory, then require
  `canonical.starts_with(root_canonical)`. Reject `..`, empty, relative, UNC unless the root is UNC,
  and reserved Windows names (`CON`, `NUL`, `COM1..9`, `LPT1..9`).
- **Symlink/junction.** Resolve the *final* path and compare with the requested one; refuse when a
  component inside the root resolves outside it. On Windows use a handle-based check
  (`GetFinalPathNameByHandleW`) rather than string comparison.
- **Filename** is sanitised separately (`util.rs:15-45` already does most of this) and never allowed
  to contain separators.
- **Collision.** `policy: Fail | Suffix | Ask`, default **Suffix** (`name (1).ext`). **Never delete
  the destination.** The `remove_file` fallback in `job.rs:656` is removed outright.
- **Pre-allocate** the destination with `create_new` before the transfer, so a collision is detected
  before 4 GB are downloaded, not after.

**Components.** `engine/src/api.rs`, `engine/src/manager.rs`, `engine/src/job.rs`,
`engine/src/util.rs`, `engine/src/config.rs`.

**Compatibility.** Clients that send `dir` outside a root now get 403. The web UI already picks
folders through `/api/browse`, which becomes root-confined — a visible behaviour change.

**Tests.** *Unit* — traversal table (`../`, `..\\`, `%2e%2e`, UTF-8 overlong, `C:`, `\\\\?\\`,
alternate data streams `file.txt:stream`). *Integration* — `dir: "/etc"` ⇒ 403; `dir` inside root ⇒
201; existing file ⇒ suffixed, original untouched (hash compared before/after). *Windows* — junction
inside root pointing outside ⇒ 403. *Linux* — symlinked subdir ⇒ 403.
**Acceptance.** No write outside a root; no deletion of a pre-existing file under any path.
**Rollback.** `collision_policy` is config; removing the policy is a revert of one module.

---

## R-06 — Capture → approval · fixes F-08 · **P0** (severity P1, shipped with P0)

**Root cause.** The engine creates a paused record and emits an event (`api.rs:1653`); the webview
renders the dialog **only if a window is visible**, and nothing raises it (`main.rs:35-40,96-103`).
The extension abandons the capture after 1200 ms (`background.js:889,982`).

**Architecture.**
- **Durable pending state.** `Status::AwaitingApproval` with `approval: {id, createdAt, expiresAt: null}`
  persisted in `state.json`. A restart re-emits every pending approval. No timeout starts a download,
  ever.
- **Event delivery with acknowledgement.** Engine keeps `pending_approvals` as the source of truth;
  the UI subscribes (`GET /api/approvals` for state, `POST /api/approvals/:id/ack` to acknowledge).
  Missing an event is therefore not losing the request.
- **Window raise.** On a new pending approval the desktop shell calls
  `show() + unminimize() + set_focus()` and flashes the taskbar entry. If the window cannot be
  raised (session locked, headless), fall back to a native notification with actions (R-07) and a
  tray badge.
- **Extension timeout.** Replace the 1200 ms abort with: send capture → receive `{approvalId}` →
  stop tracking. The decision arrives later through the engine; the extension polls
  `GET /api/approvals/:id` with backoff, or listens on the existing port.
- **Dedupe.** Key = `(final_url, size, etag)` hashed; a second capture of the same key within 60 s
  returns the existing `approvalId` (already the case for URL, `decided` map — extend to size/etag).
- **Cancel** sets `Status::Cancelled`, keeps the record for the history with a `cancelledBy` field,
  and never deletes the part file without recording it.

**Components.** `engine/src/api.rs`, `engine/src/manager.rs`, `engine/src/types.rs`,
`src-tauri/src/main.rs`, `web/src/App.tsx`, `web/src/components/SaveDialog.tsx`,
`extension/background.js`.

**Tests.** *Integration* — capture with no UI attached ⇒ record persists ⇒ restart ⇒ still pending ⇒
approval by id works. *GUI* — window hidden in tray, capture arrives, window raises within 1 s and
the dialog is focused. *Windows* — raise from tray with the app minimised; focus-stealing rules.
*Linux* — same under Wayland, where `set_focus` may be refused (documented fallback: notification).
**Acceptance.** A capture while hidden always produces a visible or notified prompt; no download
starts without an explicit approval; no duplicate prompts for the same file.
**Rollback.** `AwaitingApproval` is additive to the state enum; old records load as `Paused`.

---

## R-07 — Native notifications · fixes F-19 · **P2**

`tauri-plugin-notification` (or native per-OS) with actions `Open`, `Open folder`, `Details`,
`Dismiss`. Emitted only after finalisation (`job.rs:631+`) and only for `Completed | Failed |
NeedsAttention`. Dedupe key `(download_id, event)`. A failure to notify is logged and must not
change the download's status. Windows: toast with buttons; Linux: `libnotify` actions; macOS: none
beyond the standard click. Web `Notification` stays as a fallback for the browser build only.

---

## R-08 — Archive safety · fixes F-21 · **P1**

Extraction moves from `unzip`/`tar` CLI to an in-process library with an entry visitor:
reject absolute paths, `..`, entries whose canonical target escapes the destination, symlinks and
hardlinks pointing outside, device files, and total size > `max_extract_bytes` (default 2 GiB) or
entries > `max_extract_entries` (default 10 000). Extract into `quarantine/extract-<id>/`, verify,
then move. Never `-o`: an existing file aborts the extraction. Requires an explicit user action per
archive; no automatic extraction on completion.

---

## R-09 — Secrets at rest · fixes F-06, F-07 · **P1**

Move `api_token`, `pairing_code`, cookies and `hf_token` out of `state.json` into the OS store
(`keyring`). If the store is unavailable, use an encrypted blob with a key held in the store; if
neither is available, refuse to start rather than write plaintext. `GET /api/settings` returns
`hasToken: true` and `pairingCodeMasked: "•••• 7F2A"` — never the value. Cookie scope: only for the
origin being downloaded, TTL bounded, `send_session` default **false** with an explicit per-site
opt-in. Log redaction: a `Secret` newtype whose `Debug`/`Display` prints `[redacted]`.

---

## R-10 — Risk classification and quarantine · fixes F-28 · **P1**

Content-based identification (magic bytes + parser sniff) → class `Unknown | PotentiallyDangerous |
Suspicious | MaliciousByTrustedSource`. Downloads with `PotentiallyDangerous` or above land in
`quarantine/` and require an explicit release action; release records `{principalId, decidedAt}`.
Evidence is kept as a report, never as a silent block. Antivirus is optional and its absence is a
distinct state (`Unscanned`), never reported as `Clean`. **A hash is not a verdict; a signature is
not a verdict; the absence of detection is not safety.**

---

## R-11 — Pairing protocol · fixes F-16 · **P1**

Short-lived code (TTL 10 min, single use), 8 characters from an unambiguous alphabet, 5 attempts per
10 min per source then exponential backoff, `POST /api/pair` never returns a token for a wrong code
and never reveals whether a code exists. The code is delivered to the user by the UI only, never by
an API that any caller can read.

---

## R-12 — Durable state · fixes F-25, F-12 · **P2**

Write `state.json` to a temp file, `sync_all`, `rename`, then **`fsync` the directory** (POSIX) or
`FlushFileBuffers` on the file plus the documented Windows equivalent. Same for the part→final rename
in `job.rs`. Keep one previous generation (`state.json.1`) so a crash between rename and fsync leaves
a readable file.

---

## R-13 — Tauri hardening · fixes F-23 · **P1**

Add `capabilities/default.json` granting only `core:default` plus the specific commands the app
uses. Set a CSP: `default-src 'self'; connect-src 'self' http://127.0.0.1:5178; img-src 'self' data:;
script-src 'self'; style-src 'self' 'unsafe-inline'`. Disable external navigation, disable devtools
in release, keep `createUpdaterArtifacts` off until signatures exist.

---

## R-14 — Unified authorization for automation · fixes F-20 (root), F-30 · **P1**

CLI, MCP, AutoPilot, webhooks and the API share one `Principal` model and one `Policy::decide()`.
`PRINCIPAL=automation` is distinct from `DECIDED_BY=user` — an automation principal may *request*
`exec:run` but may not *grant* it. Every decision writes `{subject, action, resource, decision,
policy, principalId, decidedAt}` to an append-only audit log (`audit/YYYY-MM.jsonl`).

---

## Roadmap

| Order | Remediation | Depends on | Ships with |
|---|---|---|---|
| 1 | R-01 auth | — | migration + first-run UX |
| 2 | R-02 boundary | R-01 | — |
| 3 | R-03 execution consent | R-01 | R-04 |
| 4 | R-05 destination | R-01 | R-06 |
| 5 | R-06 approval workflow | R-05 (ids) | — |
| 6 | R-13 Tauri CSP/capabilities | — | can go first as a hardening |
| 7 | R-08 archives, R-10 risk, R-11 pairing, R-09 secrets | R-01 | P1 batch |
| 8 | R-07 notifications, R-12 durability, R-14 authorization | R-06, R-01 | P2 batch |

**Do not split P0 across releases.** Shipping R-01 alone leaves F-20 executable by any client that
holds a token — including the extension, which has one by design.

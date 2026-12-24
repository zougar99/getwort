# GETWORT — AUTHORIZATION MATRIX

**Status** target policy · **Execution** HOLD · Companion to `GETWORT-SECURITY-ARCHITECTURE.md`

Six actions, six entry points, one policy. No entry point may be a shortcut.

- **Permission** — the scope that must be present on the principal.
- **Approval** — what the *human* must do. `—` means none; `dialog` means an interactive consent
  that names the exact resource; `gesture` means a deliberate UI action on that specific object.
- **Enforcement** — where the engine checks it. The UI check, if any, is not counted.
- **Audit** — the event written before the action starts.
- **Failure** — the response when the check fails.

Two rules underneath the whole table:

1. **A captured link is not authorization.** Capture creates a request; it grants nothing.
2. **`principal=automation` ≠ `decidedBy=user`.** Automation can request; only a human decision
   appears as `decidedBy`.

---

## A1 — Capture (create a pending record)

| Entry point | Permission | Approval | Enforcement | Audit | Failure |
|---|---|---|---|---|---|
| Extension | `download:write` | — (capture is a request, not a start) | `POST /api/capture` → principal scope check | `download.capture` | 401 / 403 |
| Desktop UI | session | — | Tauri IPC + scope | `download.capture` | toast + no record |
| CLI | `download:write` | — | same handler | `download.capture` | exit 3 |
| MCP | `download:write` | — | same handler | `download.capture` | JSON-RPC error |
| AutoPilot | **forbidden** | — | no route; automation cannot originate a capture | `policy.denied` | not applicable |
| Raw API | `download:write` | — | same handler | `download.capture` | 401 / 403 |

**Today:** no scope, no auth by default (F-01); the record is created `Paused` with a caller-supplied
`dir` (F-05).

---

## A2 — Queue / start (turn a record into bytes on disk)

| Entry point | Permission | Approval | Enforcement | Audit | Failure |
|---|---|---|---|---|---|
| Extension | `download:write` | **dialog** (`Download`) | `POST /api/approvals/:id/approve`; start only via that transition | `approval.granted` + `download.start` | 409 while awaiting approval |
| Desktop UI | session | **dialog** | same transition | same | dialog stays open |
| CLI | `download:write` | **dialog in the app**, or `--yes` which is itself an approval with `decidedBy=user` | same transition | same | exit 4 |
| MCP | `download:write` | **dialog**; MCP may never self-approve | same transition | same | JSON-RPC error |
| AutoPilot | `download:write` + `automation:start` | policy may pre-approve **only** for a rule the user authored, recorded as `decidedBy=user` | same transition | same | stays pending |
| Raw API | `download:write` | **dialog** | same transition | same | 409 |

**Today:** `start` defaults to `true` on create (`api.rs` create path); capture sets `start:false`,
and the dialog lives in a window that may be hidden (F-08).

---

## A3 — Change destination (`dir` / path)

| Entry point | Permission | Approval | Enforcement | Audit | Failure |
|---|---|---|---|---|---|
| Extension | `download:write` | **dialog** (folder picker) | `R-05` root check; extension cannot name an absolute path | `download.retarget` | 403 outside roots |
| Desktop UI | session | **dialog** | same | same | picker disabled |
| CLI | `download:write` | — if inside an approved root; **dialog** otherwise | same | same | exit 3 |
| MCP | `download:write` | **dialog** | same | same | error |
| AutoPilot | `download:write` | — only to roots already granted | same | same | step fails, run logged |
| Raw API | `download:write` | **dialog** | same | same | 403 |

**Today:** `dir` is taken verbatim (`api.rs:1518-1521, 1629-1633`), with no root concept.

---

## A4 — Open (hand a path to the OS handler)

| Entry point | Permission | Approval | Enforcement | Audit | Failure |
|---|---|---|---|---|---|
| Extension | `open:path` | **gesture** on that download | resolve id → path; root check; no shell | `open.path` | 403 / 400 |
| Desktop UI | session | **gesture** | same | same | button disabled |
| CLI | `open:path` | **gesture** equivalent (`--yes` counts only with a TTY) | same | same | exit 3 |
| MCP | **forbidden** | — | no route | `policy.denied` | error |
| AutoPilot | `open:path` + policy | — only for `open_folder` after completion, user-authored rule | same | same | step fails |
| Raw API | `open:path` | **gesture** token issued by the UI for that id | same | same | 403 |

**Today:** `POST /api/open {folder}` → `open_external` → `cmd /c start` (F-04). Any caller, any path.

---

## A5 — Execute a command (completion hook, pipeline step, shell)

| Entry point | Permission | Approval | Enforcement | Audit | Failure |
|---|---|---|---|---|---|
| Extension | **never** | — | no scope exists for extensions | `policy.denied` | 403 |
| Desktop UI | `exec:run` | **dialog** showing argv + binary hash | `R-03` allowlist + approval | `exec.started` | nothing runs |
| CLI | `exec:run` | **dialog** (cannot be granted headless) | same | same | exit 4 |
| MCP | **never** by default | — | scope absent unless the user created a client with it | `policy.denied` | error |
| AutoPilot | `exec:run` **requested**, granted per-run by a human | **dialog every time**, no standing approval | same | same | run aborts, recorded |
| Raw API | `exec:run` | **dialog** | same | same | 403 |

**Today:** both hooks run `sh -c` with no scope, no approval, no audit (F-20).

---

## A6 — Install / update (extension, native host, app)

| Entry point | Permission | Approval | Enforcement | Audit | Failure |
|---|---|---|---|---|---|
| Extension | **never** | — | native-host manifests written only from the UI | `policy.denied` | 403 |
| Desktop UI | session | **dialog** naming the origin/id and the file written | `native.rs` path fixed, origin pinned | `native.install` | nothing written |
| CLI | session | **dialog** | same | same | exit 4 |
| MCP | **never** | — | no route | `policy.denied` | error |
| AutoPilot | **never** | — | no step kind exists | `policy.denied` | step fails |
| Raw API | session + `settings:write` | **dialog** | same | same | 403 |

**Today:** `POST /api/native/install` takes a caller-supplied extension id (`api.rs:52` route;
`native.rs:221-244` writes manifests). The frame is validated, but the *decision to install* is not
a user decision.

---

## 7. Cross-cutting rules

1. **One enforcement point per action.** Every entry point calls the same handler and the same
   `Policy::decide`. A second code path is a bypass by construction.
2. **Approval binds to a resource.** An approval names `(action, resourceId, argv-hash)`; it cannot be
   replayed for a different resource.
3. **Approvals expire** (default 5 min) and are single-use.
4. **Denied is loud.** `policy.denied` is logged with the principal and the missing scope, and the
   UI shows *why* rather than a silent no-op.
5. **The matrix is the test plan.** Every cell becomes an integration test; a cell without a test is
   an unimplemented cell.

## 8. Current state vs target

| Action | Today | Target |
|---|---|---|
| A1 capture | works, no auth, caller-chosen dir | scoped, dir policy |
| A2 start | defaults to start immediately | approval-gated transition |
| A3 destination | verbatim from body | roots + picker |
| A4 open | any path, via shell | id-based, confined, no shell |
| A5 execute | `sh -c`, unauthenticated, unaudited | argv, allowlist, per-run dialog |
| A6 install | caller-supplied id | user-picked, logged |

Six actions. Four of them are currently executable by an unauthenticated caller.

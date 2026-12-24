# GETWORT — COMPLETE AUDIT (read-only)

**Repo** `zougar99/getwort` · **Branch** `arena/8bc443ee-getwort` · **Commit** `fcec54d`
**Phase** read-only audit + remediation design · **Execution** HOLD · **Code changes** none
**Companions** `GETWORT-REMEDIATION-PLAN.md` · `GETWORT-SECURITY-ARCHITECTURE.md` · `GETWORT-AUTHORIZATION-MATRIX.md` · `GETWORT-TEST-STRATEGY.md`

---

## 1. Method and its limits

Every claim below was produced by reading this branch at `fcec54d`. Nothing was compiled, because
this environment has no `cargo`/`rustc` and no registry access; `docs/audit/verify.sh` returns
`BLOCKED` for that reason. **No finding in this document is dynamic.**

Evidence vocabulary, used in every table:

| Tag | Meaning |
|---|---|
| **SC** | Static confirmed — the code path is fully readable and unambiguous |
| **SP** | Static partial — the path is visible, but a runtime detail decides severity |
| **DY** | Dynamic confirmed — requires an executed test. **Zero of these exist today** |
| **BL** | Blocked — the environment cannot execute it |

Severity is about *impact if reachable*, not about whether reachability was demonstrated.

---

## 2. Corrections to `AUDIT-2026-12-20.md`

Three claims in the earlier report were wrong or imprecise. They are corrected here, because a
report that keeps a wrong "positive" is worse than one that keeps a wrong "negative".

| # | Earlier claim | Correct position | Evidence |
|---|---|---|---|
| C-1 | "No archive extraction at all" | **False.** The AutoPilot `extract` step shells out to `unzip -o` / `tar -xf` into a folder chosen by the pipeline | `pilot.rs:330-357` |
| C-2 | "No auto-execute" (listed as a positive) | **Misleading.** Two independent hooks run arbitrary shell on completion: `on_complete_command` and pipeline `command` steps | `job.rs:691-694`; `manager.rs:1984-1999`; `pilot.rs:358-380` |
| C-3 | F-16 "`/api/pair` unauthenticated, no limiter" | **Imprecise.** It is *token-exempt by design* (`api.rs:984`) and **code-gated** (`api.rs:195-200`). The real defects are: no rate limit, and the code is readable from `GET /api/settings` (F-07) | `api.rs:186-215, 984, 1823-1825` |

C-2 is the important one: the previous report's "no auto-execute" was read as a control. It is not
a control, it is an unimplemented consent boundary — see **F-20**.

---

## 3. New findings

### F-20 — `P0` — Unauthenticated arbitrary command execution via settings + pipelines · **SC**

Two independent primitives, each one request, each reachable with an empty token (the default).

**Primitive A — completion hook**

```
PATCH /api/settings  {"onCompleteCommand": "<anything>"}     api.rs:1827-1833 → manager.rs:1115
  → any download completes
  → job.rs:693  run_completion_command(&settings.on_complete_command, &finished)
  → manager.rs:1992-1997  Command::new("cmd").arg("/C").arg(command)   (Windows)
                          Command::new("sh").arg("-c").arg(command)    (unix)
```

**Primitive B — pipeline command step**

```
PATCH /api/settings  {"pipelines":[{"id":"p","steps":[{"kind":"command","value":"<anything>"}]}]}
                     manager.rs:1215-1217
POST  /api/pipelines/run  {"pipelineId":"p"}          api.rs:780-812
  → pilot::run → run_command → sh -c / cmd /C        pilot.rs:358-380
```

Primitive B needs no download to finish: it reuses the most recent completed record
(`api.rs:800-810`).

**Impact.** Full code execution as the user, with no authentication and no host check, from any
origin that can send two HTTP requests to `127.0.0.1:5178`. This is strictly stronger than the
`/api/open` path (F-04), which needs a shell metacharacter to survive `cmd /c start`.

**Why it was missed.** `on_complete_command` is described in the UI as a convenience hook, and
pipelines are described as "small and boring" steps. Neither is presented as a security boundary,
and neither has an approval step. `AUTHORIZATION-MATRIX.md` treats both as first-class execution
surfaces.

**Not proven.** That a browser page can reach the port (needs DNS rebinding, not tested — see
`TEST-STRATEGY.md` T-RB). The API-side chain needs no browser assumption: `curl` is enough.

---

### F-21 — `P1` — Archive extraction with no path or link policy · **SC**

`pilot.rs:330-357` runs `unzip -o` or `tar -xf` into `folder`, which the pipeline step supplies.
There is no Zip Slip rejection, no symlink policy, no entry-count or size cap, and no post-extract
containment check. The `-o` flag silently overwrites.

Combined with F-20 (an attacker can install a pipeline) or with a user-authored pipeline over an
attacker-supplied archive, this is a write-anywhere primitive with no consent step.

---

### F-22 — `P1` — Finalisation silently deletes an existing destination file · **SC**

```rust
if std::fs::rename(&record.part_path, &record.file_path).is_err() {
    let _ = std::fs::remove_file(&record.file_path);      // job.rs:656
    std::fs::rename(&record.part_path, &record.file_path)?;
}
```

On Windows `rename` fails when the destination exists, so the fallback **deletes the user's existing
file** and then moves the new one into place. There is no prompt, no `.bak`, no policy switch, no
record of the deletion in history. This violates the standing rule "never silently overwrite,
delete or move".

---

### F-23 — `P1` — No CSP, no capability manifest · **SP**

`src-tauri/tauri.conf.json` sets `"security": { "csp": null }`, and `src-tauri/` contains no
`capabilities/` directory. The webview therefore runs without a content-security policy, and the
IPC surface is bounded only by Tauri's defaults for this version. Whether a given Tauri build grants
anything beyond `core` cannot be settled by reading this repo (BL).

---

### F-24 — `P1` — `shutdown_machine()` is a detached side effect with no consent record · **SP**

`manager.rs:2009-2020` powers the machine off (`shutdown /s /t 60`, `systemctl poweroff`). The
trigger condition ("empty queue") is decided elsewhere; the function itself asks nothing. Whether an
API call can reach it was not established in this pass — **needs verification before severity is
final** (`TEST-STRATEGY.md` T-SD).

---

### F-25 — `P2` — `rename` durability gap · **SC**

`job.rs:623` `file.sync_all()` then `job.rs:655` `fs::rename`, with no `fsync` on the containing
directory afterwards. The file's *content* is durable; the *name* is not. A crash between the two
can leave the part file with no final name, or the final name with stale metadata, on filesystems
that reorder. Same gap in `store.rs:82-93` for `state.json`.

---

### F-26 — `P2` — Resumption trusts `ETag` but not `Last-Modified` · **SP**

`job.rs:599-604` sends `IF_RANGE` with the stored ETag. When a server supplies no ETag, resume
falls back to byte offsets without a validator. Not a vulnerability; a correctness risk that can
silently produce a spliced file.

---

### F-27 — `P2` — Native-messaging manifest installer shells out to `reg` · **SC**

`native.rs:371` runs `reg` to register the host manifest on Windows. Arguments are built from a
derived path, not from request input, so this is not currently injectable — it is listed because it
is one of the four places the process starts another program, and `Security-Architecture.md` §6
requires all four to be enumerated and owned.

---

### F-28 — `P1` — Risk classification, quarantine and verification do not exist · **SC**

There is no content-based type identification, no risk class, no quarantine directory, and no
verification state beyond an optional user-supplied checksum (`job.rs:637-654`). Files land in the
destination folder directly. `GETWORT-SECURITY-ARCHITECTURE.md` §7 specifies the missing layer; note
that the `verify` pipeline step is a hash comparison, **not** a safety assessment.

---

### F-29 — `P2` — Extension bundle provenance is unverified · **BL**

`extension/dist/{chrome,firefox}` and `dist/GetWort-1.8.1-*.zip` are committed. Whether they match
`extension/*.js` at this commit is a build-reproducibility question; CI does run a
`Extension · syntax + lint` job, which is not the same thing.

---

### F-30 — `P3` — Settings surface is broader than the UI can express · **SP**

`update_settings` (`manager.rs:1029`) accepts a large key set, including the execution hooks in
F-20. The UI exposes a fraction of them. Anything the UI does not show is nevertheless settable
over HTTP.

---

## 4. Consolidated register

Severity · evidence · one-line statement. Existing IDs are kept from the previous report.

| ID | Sev | Ev | Finding | Evidence |
|---|---|---|---|---|
| F-20 | **P0** | SC | Two unauthenticated requests ⇒ arbitrary shell (`onCompleteCommand`, pipeline `command`) | `manager.rs:1115,1215,1984-1999`; `job.rs:693`; `pilot.rs:358-380`; `api.rs:780-812` |
| F-01 | **P0** | SC | Empty token disables auth for every route | `types.rs:417`; `api.rs:979-981` |
| F-02 | **P0** | SC | No `Host` validation ⇒ DNS-rebinding precondition | `api.rs:83-118` |
| F-03 | **P0** | SC | CORS accepts any extension-scheme origin | `api.rs:89-91` |
| F-04 | **P0** | SC | `/api/open` ⇒ `cmd /c start "" <path>` | `api.rs:1940-1957`; `manager.rs:2024-2037` |
| F-05 | **P0** | SC | `dir` accepted verbatim (capture + create) | `api.rs:1629-1633,1518-1521` |
| F-21 | P1 | SC | Archive extraction, no Zip Slip/symlink/size policy, `unzip -o` overwrites | `pilot.rs:330-357` |
| F-22 | P1 | SC | Finalisation deletes an existing destination file silently | `job.rs:655-658` |
| F-23 | P1 | SP | No CSP (`csp: null`), no capabilities manifest | `tauri.conf.json:9-13` |
| F-24 | P1 | SP | Machine power-off as a detached side effect | `manager.rs:2009-2020` |
| F-28 | P1 | SC | No risk classification, quarantine or verification layer | absent; `job.rs:637-654` is a hash only |
| F-07 | P1 | SC | `GET /api/settings` returns `apiToken` + `pairingCode` | `api.rs:1823-1825` |
| F-07b | P1 | SC | Token accepted via `?token=` | `api.rs:997-1007` |
| F-13 | P1 | SC | `browse`/`space`/`tools/hash` expose arbitrary FS | `api.rs:1857,1836,1029` |
| F-16 | P1 | SC | `/api/pair` token-exempt, code-gated, **no rate limit** | `api.rs:186-215,984` |
| F-08 | **P1** | SC | Approval dialog renders in a hidden window; nothing raises it | `main.rs:35-40,96-103`; `background.js:889` |
| F-06 | P1 | SC | Cookies/Referer stored plaintext; `sendSession` default on | `types.rs:206`; `store.rs`; `background.js:70-110` |
| F-25 | P2 | SC | No directory `fsync` after rename (file and state) | `job.rs:623-655`; `store.rs:82-93` |
| F-26 | P2 | SP | Resume without a validator when ETag is absent | `job.rs:599-604` |
| F-29 | P2 | BL | `dist` bundles vs source unverified | `extension/dist/*` |
| F-30 | P3 | SP | Settings settable over HTTP beyond what the UI shows | `manager.rs:1029-1230` |
| F-19 | P2 | SC | Notifications are web-only, no actions, nothing from tray/engine | `web/src/notify.ts` |
| F-09 | P2 | SC | Extension permissions broad; content scripts on `<all_urls>` | `extension/manifest.json` |
| F-15 | P3 | SC | Firefox fallback loses cookies/Referer | `extension/background.js` |
| F-12 | P3 | SC | `state.json` remove-then-rename window | `store.rs:82-93` |
| F-27 | P3 | SC | Manifest installer invokes `reg` | `native.rs:371` |

Counts: **6 P0 · 11 P1 · 6 P2 · 3 P3** (some rows carry two IDs where they share a root cause).

---

## 5. Chains, stated as preconditions

A chain is written here as an ordered list of *verified preconditions*, never as an exploit.

**CH-1 — local API to code execution (all API-side, no browser needed)**

1. Server binds `127.0.0.1:5178` by default — by design. **SC** `engine/src/main.rs`
2. `api_token` defaults to `""` ⇒ `require_token` returns early. **SC** `types.rs:417`, `api.rs:979-981`
3. `PATCH /api/settings` accepts `onCompleteCommand`. **SC** `manager.rs:1115`
4. A finished download invokes it through `sh -c`. **SC** `job.rs:693`, `manager.rs:1992-1997`

What is **not** shown: that a remote party can reach step 1. That requires CH-2.

**CH-2 — web page to local API (unproven)**

1. No `Host` validation. **SC** F-02
2. CORS is the only origin gate, and it is not authentication. **SC** F-03
3. DNS rebinding would make the browser treat the attacker origin and the engine as same-origin.
   **Not tested. BL.** `TEST-STRATEGY.md` T-RB.

**CH-3 — silent download (proven statically, not observed)**

1. Capture creates a paused record. **SC** `api.rs:1653`
2. The dialog renders only in a visible window; nothing raises it. **SC** F-08
3. The extension aborts its capture request after 1200 ms. **SC** `background.js:889,982`
4. ⇒ the approval prompt is produced into a window the user is not looking at.
   Whether the user ever sees it is a **GUI question — BL, needs a desktop session.**

---

## 6. Maturity

| Area | State | Basis |
|---|---|---|
| Download engine core (segments, resume, ETag, part→final, checksum) | **Mature** | `job.rs:242-660`; fsync of file, validator, atomic rename |
| API authentication | **Absent by default** | F-01 |
| Network boundary (`Host`, origin) | **Absent** | F-02, F-03 |
| Execution consent | **Absent** | F-20, F-04, F-21 |
| Destination policy | **Absent** | F-05, F-22 |
| Risk / quarantine / verification | **Absent** | F-28 |
| Approval UX | **Broken** | F-08 |
| Secrets at rest | **Plaintext** | F-06, F-07 |
| Native notifications | **Web-only** | F-19 |
| Test coverage of security properties | **Zero E2E, zero HTTP-auth tests** | ~100 unit tests, none touching F-01..F-05 |
| CI | Green, and does not test any of the above | run `50784263234`: engine tests, compiles, UI build, extension lint |

---

## 7. Blocked and inconclusive

| Item | State | Why |
|---|---|---|
| T-A/T-B/T-C/T-D dynamic runs | **BL** | no toolchain, no registry |
| Windows `cmd` metacharacter behaviour (F-04) | **BL** | needs Windows |
| Approval dialog visibility (F-08) | **BL** | needs a desktop session |
| DNS rebinding (CH-2 step 3) | **BL** | needs a browser + a controlled DNS name |
| Tauri IPC default grants (F-23) | **BL** | needs a built app |
| `dist` reproducibility (F-29) | **BL** | needs a reproducible build |
| `shutdown_machine` reachability (F-24) | **IC** | not traced in this pass |

---

## 8. Final decision gate

| Metric | Value |
|---|---|
| Total findings | 26 rows (30 IDs after merges) |
| Static confirmed | 21 |
| Static partial | 4 |
| Dynamic confirmed | **0** |
| Inconclusive | 1 (`F-24`) |
| Blocked | 4 |
| P0 / P1 / P2 / P3 | 6 / 11 / 6 / 3 |

**Order.** P0 as a single unit — a fix to one of them leaves the others load-bearing. Within P0:
auth (F-01) → `Host`+origin (F-02, F-03) → execution consent (F-20, F-04) → destination (F-05).
F-08 is P1 by severity but is the reason users lose files, so it ships alongside P0.

**Dependencies.** F-20's fix depends on F-01 (a permission model needs an identity). F-05 depends on
the destination policy in `SECURITY-ARCHITECTURE.md` §4, which also fixes F-22. F-28 depends on
nothing and can proceed in parallel.

**Implementation risk.** Highest: F-01 + F-08 together — they change first-run behaviour for every
existing install, and a bad migration locks users out of their own engine. Mitigation: the
`GETWORT_ALLOW_LEGACY_OPEN=1` escape hatch in `REMEDIATION-PLAN.md` R-01, plus a one-release
deprecation window.

**Cannot be verified yet.** Every security claim in this document is static. Nothing here says
GetWort *is* exploitable end-to-end, and nothing says it is safe after a fix. Both require the
`TEST-STRATEGY.md` suite to actually run.

---

**FINAL STATUS: READ-ONLY AUDIT · REMEDIATION DESIGN PENDING APPROVAL · EXECUTION HOLD.**
No application file was modified. No commit, no push, no build.

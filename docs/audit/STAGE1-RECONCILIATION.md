# GETWORT — STAGE 1 (SECURITY FOUNDATION) RECONCILIATION

**Authorization:** Option A approved — WP1–WP7, GetWort only, no push without separate
authorization, no Stage 2 until explicit acceptance.
**Date:** 2026-12-27 · **Branch:** `arena/8bc443ee-getwort` · **HEAD at reconciliation:** `3776ed3`

This document is step 1 of the Stage 1 authorization: read and reconcile the five Stage 0
reports and their WP1–WP7 definitions. It exists because the authorization's identifiers
(`SEC-01`–`SEC-15`, `WP1`–`WP7`) do not appear anywhere in the repository, Drive or Gmail.
The repository's own scheme is `F-xx` (findings) and `R-xx` (remediations). The mapping below
is the reconciliation; from here on, `SEC-` and `WP` mean exactly what this table says.

---

## 1. The five Stage 0 reports

| # | File | Role |
|---|---|---|
| 1 | `GETWORT-COMPLETE-AUDIT.md` | Findings `F-01`–`F-30`, consolidated register, chains |
| 2 | `GETWORT-REMEDIATION-PLAN.md` | Remediations `R-01`–`R-14`, roadmap, global invariants |
| 3 | `GETWORT-SECURITY-ARCHITECTURE.md` | Target boundary (A/B/C), principals, invariants |
| 4 | `GETWORT-TEST-STRATEGY.md` | Evidence levels: Implemented / Connected / Tested / Runtime verified |
| 5 | `GETWORT-AUTHORIZATION-MATRIX.md` | Six actions × six entry points, one policy |

Durable backup: Google Drive folder **"GetWort — Stage 0 reports (backup 2026-12-27)"**,
with a SHA-256 manifest (see §7). No existing backup was overwritten.

**Naming collision, resolved.** GitHub issue #34 "Stage 1 — Foundation: split api/, extract
native host, store trait, one credential channel" is a *different* Stage 1 and is already
CLOSED (verified: `engine/src/api/` is split into `auth.rs`, `guard.rs`, `pairing.rs`,
`handlers/`; `native.rs`, `store.rs`, `sqlite_store.rs` exist). This authorization's
"Stage 1" is the **Security Foundation** program: GitHub #40 (Stage 7 — Communication +
security) and #46–#53 (P1–P7, S1). The two are not the same stage.

**Stale references, flagged.** The audit was written at `fcec54d`. The code has moved on:
`api.rs` is now `api/`, the extension lives in `extension/src/` (not `extension/background.js`),
and several findings are already fixed. Every `F-xx` below was re-verified against the code
at `3776ed3`, not against the audit's line numbers.

---

## 2. SEC-01–SEC-15 ↔ F-xx

The fifteen findings in the Security Foundation scope (P0/P1 remediations R-01–R-06,
R-08–R-11, R-13, R-14; `F-07b` is counted with `F-07`).

| SEC | Finding | Title | Current state at `3776ed3` |
|---|---|---|---|
| SEC-01 | F-01 | Empty token disables auth | **OPEN by design.** `api/auth.rs:27` returns early on an empty token. Gate: do not enable mandatory auth prematurely. Issues #47 (OPEN), #53 (OPEN/blocked). |
| SEC-02 | F-02 | No `Host` validation | **FIXED.** `api/guard.rs` `require_local_authority` refuses foreign authorities (issue #46, valid closure). |
| SEC-03 | F-03 | CORS accepts any extension origin | **PARTIAL.** `guard.rs` `origin_ok` still matches by scheme prefix (`chrome-extension://…`), not by exact paired origin. R-02 wants exact origins. |
| SEC-04 | F-04 | `/api/open` → `cmd /c start` | **OPEN.** `manager.rs:2223` `open_external` still uses `cmd /c start "" <path>` on Windows. Path is a separate argv element, but `cmd` still parses it. |
| SEC-05 | F-05 | `dir` accepted verbatim | **OPEN.** No canonicalise/root check found in `api/handlers/` or `manager.rs`. |
| SEC-06 | F-06 | Cookies/`Referer` plaintext, `sendSession` default on | **OPEN.** `types.rs` still carries credentials in the settings blob. |
| SEC-07 | F-07 (+F-07b) | `GET /api/settings` returns token; `?token=` | **PARTIAL.** Values are redacted (`redacted_settings`, `security_summary`); `?token=` is still accepted for EventSource (`auth.rs` `query_ok`). |
| SEC-08 | F-08 | Approval dialog in a hidden window | **OPEN.** No `AwaitingApproval` state exists in `types.rs` or handlers. |
| SEC-09 | F-13 | `browse`/`space`/`hash` expose arbitrary FS | **OPEN.** `/api/browse`, `/api/space` exist (`api/mod.rs:93`); no root confinement found. |
| SEC-10 | F-16 | `/api/pair` no rate limit | **FIXED.** Pairing attempt tracking in `manager.rs:91` (failed attempts + window). Issue #49, valid closure. |
| SEC-11 | F-20 | Unauthenticated shell via settings + pipelines | **OPEN.** `manager.rs:2109` (`cmd /C`, `sh`) and `pilot.rs:368` still shell out. The P0. |
| SEC-12 | F-21 | Archive extraction, no policy | **OPEN.** `pilot.rs` still uses `unzip`/`tar` CLI. |
| SEC-13 | F-22 | Finalisation deletes existing destination | **OPEN.** `job.rs:785` `remove_file` fallback still present. Surgical fix available (see §6). |
| SEC-14 | F-23 | No CSP, no capability manifest | **FIXED.** `tauri.conf.json` carries a CSP; `src-tauri/capabilities/default.json` grants only `core:default`. R-13 done. |
| SEC-15 | F-28 | No risk classification / quarantine | **PARTIAL.** `antivirus.rs` hook exists (marks, never deletes); no content classification or quarantine directory. Issue #56 closed while `verification:blocked` — invalid closure. |

Out of the fifteen (P2/P3, later stages): F-24 (power-off consent), F-25/F-12 (durability —
**fixed** in `store.rs:414` `sync_all` + dir fsync), F-26 (resume validator), F-29 (extension
provenance — **addressed**, `extension/dist/SHA256SUMS.txt` verifies OK), F-30 (settings
surface), F-19 (native notifications), F-09 (extension permissions — issue #61 OPEN), F-15
(Firefox cookies), F-27 (`reg` in `native.rs:584,793,888` — fixed paths, not data-driven).

---

## 3. WP1–WP7 ↔ R-xx (dependency order)

From the remediation roadmap, grouped into seven work packages:

| WP | Remediations | Depends on | Current state |
|---|---|---|---|
| WP1 | R-01 auth, R-09 secrets, R-11 pairing | — | PARTIAL. Token auth + Bearer + redaction + pairing limits done. Scoped tokens, OS-store secrets, default-on: not done (default-on gated). |
| WP2 | R-02 network boundary | WP1 | PARTIAL. Host/Origin gate done. Exact paired origins, `allow_lan`+TLS gate: partial (LAN gated on TLS by O-2). |
| WP3 | R-03 execution consent, R-04 open policy | WP1 | NOT DONE. Shell paths remain (SEC-04, SEC-11). |
| WP4 | R-05 destination, R-06 approval | WP1 | NOT DONE. `dir` verbatim, no approval workflow (SEC-05, SEC-08, SEC-13). |
| WP5 | R-13 Tauri hardening | — | **DONE.** CSP + minimal capabilities verified. |
| WP6 | R-08 archives, R-10 risk, R-11 pairing, R-09 secrets | WP1 | PARTIAL. Pairing + AV hook done. Archives, quarantine, OS-store secrets: not done. |
| WP7 | R-07 notifications, R-12 durability, R-14 authorization | WP1, WP4 | PARTIAL. Durability done. Notifications, unified `Policy::decide`: not done. |

---

## 4. Non-negotiable gates, applied

- **No mandatory auth by default.** SEC-01 stays opt-in. R-01's default-on is deferred until
  the migration path is proven (issue #53, `verification:blocked`). The mechanism ships; the
  default does not flip.
- **LAN stays blocked.** `allow_lan` requires TLS (decision O-2); until then the Host gate
  only allows loopback names and private literals in LAN mode.
- **No auth bypasses for tests.** None added. `?token=` (SEC-07) is a documented EventSource
  constraint, not a test bypass — and it is logged as residual risk.
- **No secrets in logs/URLs/reports.** `redacted_settings` + `security_summary` verified;
  `?token=` remains the one URL-carried credential (residual risk, see §6).
- **Host/Origin enforcement.** Verified in `guard.rs` (SEC-02 fixed, SEC-03 partial).
- **Browser↔desktop trust boundary.** The desktop UI reaches the engine over Tauri IPC for
  the shell path and HTTP+Bearer for the browser path (`web/src/api.ts:81`). The extension
  holds a paired token. Native-host manifests are written from the UI (`native.rs`), but the
  install decision is not yet a user decision (A6 in the matrix).
- **Stop on critical regression.** None introduced: the only code change in this stage is a
  deletion of a delete-fallback (SEC-13), which is a security improvement.

---

## 5. Environment constraint (why Rust is patch-only here)

This sandbox has **no `cargo`/`rustc`/`rustup`** and no registry access (egress is limited to
GitHub/npm/PyPI). Rust changes cannot be compiled or tested here. Therefore:

- Verifiable work (config, JS/TS, docs, analysis) is committed to the branch and tested.
- Rust corrections are delivered as **patches** in an isolated worktree, clearly labelled
  UNCOMPILED, with regression tests written but not executed.
- Nothing is labelled "runtime verified" unless the actual runtime was exercised. The Rust
  engine has not been exercised in this stage.

Unblocking: a machine with the Rust toolchain runs `cargo test -p getwort-engine` and the
CI desktop job. The exact commands are in the Stage 1 report.

---

## 6. What this stage implements

1. **SEC-13 (F-22)** — remove the `remove_file` fallback in `job.rs` finalisation. Per R-05:
   "Never delete the destination. The `remove_file` fallback is removed outright." A
   three-line deletion; fail-closed on collision. Patch + written regression test (uncompiled).
2. **WP5 (R-13)** — verified already implemented (CSP + `core:default` capabilities). No change.
3. **Issue reconciliation** (§8) — evidence-based reopen/supersede recommendations.
4. **Version/CI/artifact reconciliation** (§9) — verified, no change needed.

Everything else in WP1–WP7 is either already done (SEC-02, SEC-10, SEC-14, durability,
provenance) or blocked on the Rust toolchain (SEC-04, SEC-05, SEC-08, SEC-09, SEC-11, SEC-12,
SEC-15-quarantine, SEC-06-OS-store, SEC-03-exact-origins) or gated (SEC-01 default-on).

---

## 7. Protected baseline

- **Repository:** `zougar99/getwort`
- **Branch:** `arena/8bc443ee-getwort` (PR #32, base `6e18e48`)
- **HEAD at reconciliation:** `3776ed3` ("A skip link in front of the toolbar")
- **Working tree:** clean at reconciliation; the only changes since are this document and
  the Stage 1 report.
- **Isolated worktree:** `git worktree add --detach` from HEAD for patch verification; the
  original checkout is never overwritten.
- **Checksums:** SHA-256 of the five Stage 0 reports in the Drive backup manifest; SHA-256
  of the cumulative patch in the Stage 1 report.

---

## 8. Issue reconciliation (step 8)

Closed issues investigated against the code at `3776ed3`:

| Issue | Title | Closure | Verdict |
|---|---|---|---|
| #33 | Stage 0 audit | closed, tested + runtime-verified | **VALID.** The five reports exist and are the basis of this reconciliation. |
| #34 | Stage 1 Foundation | closed, implemented | **VALID.** `api/` split, native host extracted, store trait present. |
| #46 | P1 Host/Origin | closed, tested | **VALID.** `guard.rs` implements the gate (SEC-02). |
| #48 | P2 stop returning token | closed | **VALID.** `redacted_settings` + `security_summary` (SEC-07 values). |
| #49 | P3 pairing limits | closed, implemented | **VALID.** Attempt tracking in `manager.rs:91` (SEC-10). |
| #50 | P4 extension token TTL | closed | **NEEDS CHECK.** TTL/re-pair path not verified in this stage. |
| #51 | P5 desktop token over IPC | closed | **NEEDS CHECK.** `web/src/api.ts` still has a `localStorage` browser path (line 54). |
| #52 | P6 CLI/MCP token file | closed | **NEEDS CHECK.** `0600` file path not verified in this stage. |
| #56 | Antivirus hook | closed, `verification:blocked` | **INVALID.** Closed while blocked; the hook exists but quarantine (SEC-15) does not. Recommend **reopen** or supersede with a quarantine issue. |
| #62 | One version | closed, `verification:blocked` | **VALID NOW.** All versions are `1.6.0` and `scripts/check-version.py` runs in CI. The `blocked` label is stale. |
| #63 | Event stream `?token=` | closed | **PARTIAL.** `?token=` remains for EventSource (SEC-07). Recommend supersede with an SSE-auth issue. |

Open and correctly open: #47 (S1 umbrella), #53 (P7 default-on, blocked), #61 (extension
permissions), #40 (Stage 7), #35–#45 (Stages 2–12).

---

## 9. Version / CI / artifact reconciliation (step 9)

- **Versions:** `package.json`, `web/package.json`, `extension/package.json`,
  `src-tauri/tauri.conf.json`, `extension/manifest.json` all `1.6.0`; `engine/Cargo.toml`
  and `src-tauri/Cargo.toml` use `version.workspace = true`. **One version. ✓**
- **CI:** `.github/workflows/ci.yml` runs `scripts/check-version.py` ("One version, or no
  build", line 190). The extension job runs `web-ext lint`. **Annotations present. ✓**
- **Artifact integrity:** `cd extension && sha256sum -c dist/SHA256SUMS.txt` → both zips
  **OK**. ✓ (The manifest's paths are relative to `extension/`, not `extension/dist/`.)

---

## 10. Residual risks (stated, not hidden)

1. `?token=` (SEC-07) puts a credential in a URL for the event stream. Removing it needs an
   SSE auth redesign (e.g. a short-lived ticket endpoint). Not done here.
2. CORS still grants by extension scheme prefix (SEC-03), not by exact paired origin.
3. The engine is unauthenticated by default (SEC-01) until P7. The Host/Origin gate is the
   only boundary, and it does not stop a page that fetches `http://127.0.0.1` directly.
4. Shell execution (SEC-11) and archive extraction (SEC-12) remain the highest-risk open
   items. They are P0 and blocked on the Rust toolchain, not on design.
5. No Rust in this stage has been compiled. Every Rust claim above is by code reading.

---

## 11. Step 2 — Durable backup (executed 2026-12-27)

**Drive folder:** https://drive.google.com/drive/folders/1XW6kbSKXdemyvjFUQQIY88dnxr8gWz5O
("GetWort — Stage 0 reports (backup 2026-12-27)", created fresh; no existing backup deleted
or overwritten — name and fullText searches for existing backups returned 0)

| File | Drive ID | Size | MD5 (Drive = local) |
|---|---|---|---|
| GETWORT-COMPLETE-AUDIT.md | 1oIstNilgRw2HYlUJFpNsDkEAdNJKiCWR | 15809 | 529d9bff382a6c5ff2e07e2a9387b59a ✓ |
| GETWORT-REMEDIATION-PLAN.md | 1LV-VGb0MAqO8hn2Rk23hlTHYAQS4VOtl | 20616 | 635591ea5e3dcb1121294ba4d716614f ✓ |
| GETWORT-SECURITY-ARCHITECTURE.md | 1Oluj3jOoE2gEDj83KQsQ4nAFj8conW8X | 9907 | d9e4442460443ece219093c33da8c04f ✓ |
| GETWORT-TEST-STRATEGY.md | 1s6A9_Olaxbf5t27ua1UChTepOgay1pat | 8193 | d5fa5589b62a1809c1c9aa057309a64f ✓ |
| GETWORT-AUTHORIZATION-MATRIX.md | 1jSo1417edMcR3kldg7WAFGzgMLdY6bmZ | 7652 | d7ca28fdbfdeaefacf7e71ed28a6dcf7 ✓ |
| STAGE1-RECONCILIATION.md | 1WdYJ6DNtXWqtq-9guM8TGTofyTOCXN0B | 13440 | ac5e31840f1497927d2513272bf51414 ✓ |
| SHA256-STAGE1-2026-12-27.txt | 1puxeX-1kbv6Ga6xUMqb1dLaA0vjgBz7q | 631 | 59fec1196892bf48effeac7dffc60811 ✓ |

Every uploaded file's Drive-reported `md5Checksum` equals the locally computed MD5
(byte sizes match too), binding each Drive object to the exact local bytes whose SHA-256 is
in `SHA256-STAGE1-2026-12-27.txt`. That manifest was subsequently corrected to bare
filenames (`sha256sum -c` must run from inside the folder); the Drive copy was updated to
the same corrected bytes (Drive md5 `ac45fde594aa44e9d9fe9aaaab6b146b` = local md5, 474 B,
verified 2026-12-27T14:35Z). Verification: `cd docs/audit && sha256sum -c
SHA256-STAGE1-2026-12-27.txt` → 5 × OK, exit 0. `STAGE1-RECONCILIATION.md` is covered by the
Stage 1 cumulative manifest instead (it was appended after the initial snapshot).

**Recovery:** open the folder link above; files are stored as Markdown/plain text, not
converted to Google Docs. Restore with `sha256sum -c SHA256-STAGE1-2026-12-27.txt` after
download.

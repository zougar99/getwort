# GETWORT — STAGE 1 (SECURITY FOUNDATION) IMPLEMENTATION REPORT

**Decision:** Option A approved — WP1–WP7 · GetWort only · No push/release/Stage 2 without separate explicit authorization.
**Date:** 2026-12-27 · **Branch:** `arena/8bc443ee-getwort` (PR #32, base `6e18e48`) · **Baseline HEAD:** `3776ed31226cc67105c88ceeacf8b403af1bdc19`
**Store:** this report + register + matrix + patch live on the branch and in the Drive backup folder `GetWort — Stage 0 reports (backup 2026-12-27)` (`1XW6kbSKXdemyvjFUQQIY88dnxr8gWz5O`).

> **Read this first — what Stage 1 is and is not.**
> Stage 1 authorizes implementation, local builds, tests, debugging and isolated artifact
> creation. It does not authorize remote commits, pushes, merges, releases, deployments, or
> Stage 2. **Stage 1 is NOT accepted.** Every WP verdict below is partial or failed except
> WP5 (config-level pass). **The Rust engine has not been compiled or executed in this
> stage** — this sandbox has no `cargo`/`rustc`/`rustup` and no registry access. All engine
> claims are code-reading unless explicitly marked runtime. The one code change produced
> (SEC-13) ships as an **uncompiled patch**, labelled as such wherever it appears.

---

## 1. What was executed, in the authorized order

| # | Authorization step | Status | Where |
|---|---|---|---|
| 1 | Read and reconcile five Stage 0 reports + WP1–WP7 | **Done** | `STAGE1-RECONCILIATION.md` (SEC↔F, WP↔R map, 11 findings re-verified against code at `3776ed3`) |
| 2 | Durable backup of the five reports, SHA-256 verified | **Done** | Drive folder above; MD5 of every Drive object == local MD5; manifest corrected to folder-relative paths and re-verified byte-exact (`sha256sum -c` → 5× OK, exit 0); existing backups: none found, none overwritten |
| 3 | Protected baseline | **Done** | Repo `zougar99/getwort`, branch `arena/8bc443ee-getwort`, HEAD `3776ed3`, two untracked Stage-1 docs, no tracked modifications — captured in `/tmp/protected-baseline.txt` and §7 |
| 4 | Isolated working tree, original untouched | **Done** | `git worktree add --detach /tmp/getwort-stage1 3776ed3` — clean HEAD; original checkout never modified for code |
| 5 | Execute WP1–WP7 in dependency order | **Executed as far as the environment permits** — see matrix | `STAGE1-ACCEPTANCE-MATRIX.md` |
| 6 | Address SEC-01–SEC-15 with ownership + closure criteria | **Done (register updated; 3 closed, 4 partial, 8 open)** | `STAGE1-SEC-REGISTER.md` |
| 7 | Regression tests for every security correction | **Done for SEC-13 only (2 tests, written, unrun — no toolchain); no other correction was coded** | `docs/audit/patches/STAGE1-WP4-SEC-13.patch` |
| 8 | Investigate the ten invalid issue closures → evidence-based recommendations | **Done** — result contradicts the premise: 8 substantiated, 1 stale label (#62), 2 invalid (#56, #63) | §8 |
| 9 | Reconcile version metadata, CI annotations, artifact integrity | **Done — all clean** | §9 |

---

## 2. Stage 0 reports — reconciliation outcome

The authorization's identifiers `SEC-01…SEC-15` and `WP1…WP7` **do not exist anywhere in the
repository, Drive or Gmail.** The repository's scheme is `F-xx` (30 findings) and `R-xx`
(14 remediations). The five corrected Stage 0 reports, reconciled to the authorization's
namespace:

| # | Report (Drive ID) | Role |
|---|---|---|
| 1 | `GETWORT-COMPLETE-AUDIT.md` (1oIstNilgRw2HYlUJFpNsDkEAdNJKiCWR) | Findings F-01–F-30 |
| 2 | `GETWORT-REMEDIATION-PLAN.md` (1LV-VGb0MAqO8hn2Rk23hlTHYAQS4VOtl) | R-01–R-14 + roadmap |
| 3 | `GETWORT-SECURITY-ARCHITECTURE.md` (1Oluj3jOoE2gEDj83KQsQ4nAFj8conW8X) | Target boundaries A/B/C |
| 4 | `GETWORT-TEST-STRATEGY.md` (1s6A9_Olaxbf5t27ua1UChTepOgay1pat) | Evidence ladder |
| 5 | `GETWORT-AUTHORIZATION-MATRIX.md` (1jSo1417edMcR3kldg7WAFGzgMLdY6bmZ) | A1–A6 × 6 entry points |

Also flagged: GitHub issue #34 "Stage 1 — Foundation" is a **different** stage (already
CLOSED, engine API split + native host + store trait verified present) and is not this
authorization. Stale audit line references (`api.rs`, `extension/background.js`) were
corrected against the current tree in the reconciliation doc §1.

---

## 3. WP-by-WP execution record (see matrix for acceptance)

- **WP1 (R-01/09/11):** verified pre-existing work — redacted settings, `security_summary`, Bearer auth, pairing attempt limiter; `?token=` residual documented (SEC-07). OS-store migration and default-on auth **not done (gate)**. No Rust test run (no toolchain).
- **WP2 (R-02):** Host/Origin gate verified in `guard.rs` (SEC-02 closed); SEC-03 exact-paired-origins **open** (prefix match remains).
- **WP3 (R-03/04):** **nothing built — P0.** `cmd /C`/`sh -c` remain (`manager.rs:2109`, `pilot.rs:368`); `cmd /c start` (`manager.rs:2223`). Blocked on toolchain + SEC-08 design.
- **WP4 (R-05/06):** **SEC-13 implemented (uncompiled patch):** `finalize_rename` fails closed; `remove_file` destination-delete fallback removed (`job.rs`). SEC-05 `dir` confinement and SEC-08 approval workflow **not built**.
- **WP5 (R-13):** verified CSP + `core:default` capabilities (SEC-14 closed, config-level). Residuals documented.
- **WP6 (R-08/10/09):** pairing limiter code-verified; archives, quarantine, OS store **not done**. Issue #56 closure flagged invalid.
- **WP7 (R-07/12/14):** durability pre-existing (code-evidence); notifications and unified `Policy::decide` **not done**.

### The one code change (SEC-13 / F-22)

`engine/src/job.rs` — before finalisation, the engine could **delete a pre-existing file at
the destination** when `rename` failed (Windows: destination exists), then retry the rename.
The patch replaces that with `finalize_rename`: refuse if the destination exists; otherwise
rename; on any I/O error, bail with a message naming both the destination and the preserved
`.getwort.part` path. Two regression tests written (`finalize_rename_refuses_to_delete_an_existing_destination`,
`finalize_rename_moves_when_destination_is_absent`). **Neither has been compiled or run** —
the environment has no Rust toolchain. Delivered as `docs/audit/patches/STAGE1-WP4-SEC-13.patch`.
Residual, documented: on Linux/macOS `rename(2)` atomically replaces a destination that
appears between the existence check and the rename; full no-replace semantics need
`renameat2(RENAME_NOREPLACE)`/`renamex_np`/`MoveFileEx` and is scoped to Stage 1.1.

---

## 4. Validation — commands, exit codes, evidence levels

Fresh this stage (all executed, none mocked):

```
npm run build --workspace web                      → exit 0   (web build, not engine)
npm run test --workspace web                       → smoke 46 passed/0 failed; IPC 14 passed/0 failed (exit 0)
npm run test --workspace extension                 → 6/6 suites, 169 assertions, 0 failed (exit 0)
cd extension && sha256sum -c dist/SHA256SUMS.txt   → 2/2 OK (exit 0)
sha256sum -c docs/audit/SHA256-STAGE1-2026-12-27.txt (from docs/audit/) → 5× OK (exit 0)
```

Engine (Rust): **no command could be executed.** `which cargo rustc rustup` → not found.
No `cargo test -p getwort-engine` has ever been run in this stage. The bracket-balance
check on the patched `job.rs` passed; **it is not a compiler.**

| Marker | Meaning here |
|---|---|
| Runtime verified | Not claimed anywhere. Web/extension suites are runtime-executed but cover UI/extension, not the SEC-* engine findings. |
| Tested (automated) | Web 46+14, extension 169, and the two SEC-13 unit tests are **written, not run**. |
| Code-read | All SEC-* engine statuses in the register. |
| Config-read | SEC-14 (CSP, capabilities), §9 (versions, CI). |

---

## 5. Remaining risks and blockers (exact, in order of danger)

1. **SEC-11 (P0, F-20)** — unauthenticated `cmd /C`/`sh -c` reachable via settings/pipelines. Highest-risk open item; needs Rust toolchain and a user-approval step (SEC-08).
2. **SEC-01 (P0, F-01)** — engine is unauthenticated by default. Gate: default-on flip needs P7 migration proof and explicit authorization. The mechanism ships; the default does not.
3. **SEC-04, SEC-05, SEC-09, SEC-12** — `cmd /c start`, `dir` verbatim, fs browsing, archive CLI. All Rust; all blocked on toolchain.
4. **SEC-13** — patch uncompiled; until `cargo test -p getwort-engine finalize_rename` passes on a Rust machine, F-22 remains open in fact.
5. **SEC-03** — CORS/Origin by extension scheme prefix, not exact paired origin; a hostile extension id with the same scheme is indistinguishable.
6. **SEC-07 (F-07b)** — `?token=` in URLs for the event stream (EventSource cannot set headers). Needs a short-lived-ticket SSE redesign; not a test bypass, disclosed.
7. **SEC-08** — approvals don't exist; every matrix row A1–A6 is currently executable by an unauthenticated caller.
8. **SEC-15** — antivirus hook marks, never quarantines; #56 closed invalid.
9. **Environment** — no Rust toolchain blocks WP1/2/3/4/6/7 completion. Provide one (or run CI's desktop job) to finish Stage 1.

---

## 6. Cumulative SHA-256 manifest

Generated at the end of the stage; see `STAGE1-SHA256-CUMULATIVE-2026-12-27.txt` (repo root of `docs/audit/`). Contents: the five Stage 0 reports, reconciliation, register, matrix, this report, the patch, and the initial backup manifest. Verification:

```
cd docs/audit && sha256sum -c STAGE1-SHA256-CUMULATIVE-2026-12-27.txt
```

---

## 7. Protected-checkout integrity report

Baseline captured 2026-12-27 14:30 UTC (before any Stage 1 write):

```
repo=zougar99/getwort   branch=arena/8bc443ee-getwort   head=3776ed31226cc67105c88ceeacf8b403af1bdc19
base=6e18e483d0da94105e81f559b3a1cc05aaac208d   (branched from main)
status=## arena/8bc443ee-getwort   untracked: docs/audit/STAGE1-RECONCILIATION.md, docs/audit/SHA256-STAGE1-2026-12-27.txt
tracked-modifications=0
```

Integrity checks after Stage 1 writes:

- `git status --porcelain` shows **only** new files under `docs/audit/` (this report, register, matrix, cumulative manifest, patches/, updated reconciliation + backup manifest). **No tracked source file was modified. No engine/web/extension/src-tauri file was committed.**
- `git rev-parse HEAD` unchanged at `3776ed3` (Stage 1 commits the docs **on top of** the baseline; the baseline itself is untouched).
- `git diff HEAD` (pre-commit) lists only `docs/audit/**` additions.
- Isolated worktree `/tmp/getwort-stage1` (detached at `3776ed3`) holds the one code change uncommitted; the original checkout was never used to build or patch the engine.
- `extension/dist` untouched this stage (verified `sha256sum -c` OK; previous session's restoration left intact).

**Expected end-state after this turn's local commit:** HEAD advances by one or two commits touching only `docs/audit/**`; the five Stage 0 reports remain byte-identical (their SHA-256s are pinned in both Drive manifests).

---

## 8. Issue reconciliation — the ten closures, evidence-based

Premise check: the ten security/process closures excluding Stage 0 (#33, which is valid) are
#34, #46, #48, #49, #50, #51, #52, #56, #62, #63. Verdicts against the code at `3776ed3`:

| # | Closure label | Verified evidence | Verdict | Recommendation |
|---|---|---|---|---|
| #34 | `verification:implemented` (Stage 1 Foundation) | `engine/src/api/` split present (`auth.rs`, `guard.rs`, `pairing.rs`, `handlers/`), `native.rs`, `store.rs` trait + `sqlite_store.rs` | **Substantiated** | Keep closed. Stale label cosmetic only. |
| #46 | `verification:tested` (P1 Host/Origin) | `guard.rs` `require_local_authority` refuses foreign authorities | **Substantiated** (tested-level; not runtime-verified) | Keep closed. Note residual SEC-03 (prefix-based Origin). |
| #48 | `verification:implemented` (P2 token) | `auth.rs` `redacted_settings`; `security_summary`; `handlers/system.rs` exposes `tokenRequired` only | **Substantiated** | Keep closed; F-07b residual tracked in SEC-07 / #63. |
| #49 | `verification:implemented` (P3 pairing) | attempt tracking + window in `manager.rs:91` | **Substantiated (code-read)** | Keep closed. |
| #50 | `verification:implemented` (P4 extension TTL) | `PAIRING_TTL_MS = 30d` (`protocol.ts:23`); expiry tracked/stored, `expired` state, re-pair path (`transport.ts:187-209,349`) | **Substantiated** | Keep closed. Accurate at `implemented` level; runtime not exercised. |
| #51 | `verification:implemented` (P5 IPC token) | desktop uses `invoke('api_request')`, shell injects token in-process; `localStorage` remains only for the plain-browser path (`web/src/api.ts:44-57`) | **Substantiated** | Keep closed. |
| #52 | `verification:implemented` (P6 CLI/MCP 0600) | engine writes 0600 token file (`store.rs:334,432`), `GETWORT_TOKEN` wins (`bin/getwort.rs:55-74`), native host reads file (`native.rs:328`) | **Substantiated** | Keep closed. |
| #56 | `verification:blocked` (antivirus hook) | `antivirus.rs` hook exists (detached, marks only) but **no risk classification, no quarantine directory**; SEC-15 partial | **INVALID — closed while blocked** | **Reopen**, or close-as-superseded by a new "content quarantine + classification" issue. |
| #62 | `verification:blocked` (one version) | All six version sites read `1.6.0`; CI `scripts/check-version.py` enforces it; extension sums OK | **Substantiated — label stale** (the `blocked` label, not the work) | Keep closed. Remove `verification:blocked` label (cosmetic; needs issue edit authorization). |
| #63 | *(no label)* (`?token=`) | `query_ok` still accepts `?token=` (`auth.rs`); closure claim of finality not met | **INVALID for the residual scope** | **Supersede** with a new issue: "SSE event stream must not carry `?token=` — short-lived ticket endpoint" (SEC-07/F-07b). |

**Net:** 8 of 10 substantiated (#34, #46, #48, #49, #50, #51, #52, #62-minus-stale-label); 2 of 10 invalid (#56, #63). I did **not** edit any issue — recommendations only, per the no-remote-actions boundary. Note the honest split: none of these is runtime-verified; several are `implemented`-level only.

---

## 9. Version metadata, CI annotations, artifact integrity

- **Versions:** `package.json`, `web/package.json`, `extension/package.json`, `src-tauri/tauri.conf.json`, `extension/manifest.json`, workspace `Cargo.toml` → all **1.6.0**. Single version holds.
- **CI annotations:** `.github/workflows/ci.yml` line ~190 runs `scripts/check-version.py` ("One version, or no build"); ~813 derives `VERSION` from `GITHUB_REF_NAME` for packaging; extension job runs `web-ext lint` (and it **was** already configured — no CI change made).
- **Artifacts:** `cd extension && sha256sum -c dist/SHA256SUMS.txt` → chrome + firefox 1.6.0 zips **OK**.
- **No version drift found. Nothing changed.**

---

## 10. Deliverables — where everything lives

| Deliverable | Location |
|---|---|
| Stage 1 reconciliation (SEC↔F, WP↔R) | `docs/audit/STAGE1-RECONCILIATION.md` |
| Updated SEC-01–SEC-15 register | `docs/audit/STAGE1-SEC-REGISTER.md` |
| WP1–WP7 acceptance matrix | `docs/audit/STAGE1-ACCEPTANCE-MATRIX.md` |
| Incremental + cumulative patch (SEC-13) | `docs/audit/patches/STAGE1-WP4-SEC-13.patch` |
| Initial SHA-256 manifest (5 reports) | `docs/audit/SHA256-STAGE1-2026-12-27.txt` |
| Cumulative SHA-256 manifest | `docs/audit/STAGE1-SHA256-CUMULATIVE-2026-12-27.txt` |
| This implementation report | `docs/audit/STAGE1-IMPLEMENTATION-REPORT.md` |
| Protected-checkout integrity report | §7 of this report |
| Durable backup (5 reports + Stage 1 evidence) | Drive folder `1XW6kbSKXdemyvjFUQQIY88dnxr8gWz5O` (7 initial objects verified by MD5; Stage 1 evidence uploaded at stage end) |
| Isolated working tree (uncompiled patch) | `/tmp/getwort-stage1` (detached @ `3776ed3`, uncommitted) |

---

## 11. Explicit non-claims and boundaries held

- Stage 2 **not begun**. Download Engine and Browser Integration untouched.
- No remote commit, push, merge, release, deployment, issue edit, or CI change was made. The one local commit series touches `docs/audit/**` only.
- No authentication bypass was added for tests. `?token=` remains, disclosed.
- LAN remains blocked (`allow_lan` gated on TLS). Default-on auth not flipped (gate).
- No credential, token or secret appears in this report, the patch, logs or the manifest.
- No test is labelled runtime-verified. Engine findings are code-read until a Rust toolchain runs.
- Werlist99 OS untouched (PAUSED). No unrelated repository was read or modified.

**Stage 1 is not accepted by this report.** What the user must do before acceptance: install
a Rust toolchain and run `cargo test -p getwort-engine`; review the patch, the register and
the matrix; then decide accept / Stage 1.1 / reject.

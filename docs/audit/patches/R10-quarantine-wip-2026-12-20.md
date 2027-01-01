# R-10 quarantine WIP — parked, reverted per Option A (2026-12-20)

**Status:** NOT merged, NOT part of Stage 1. Parked as a standalone patch for
the future R-10 work package (risk classification + quarantine directory +
explicit release action, per `docs/audit/GETWORT-REMEDIATION-PLAN.md` R-10 and
`docs/audit/STAGE1-ACCEPTANCE-MATRIX.md` WP6).

## What this is

`R10-quarantine-wip-2026-12-20.patch` — the complete, uncommitted WIP that was
sitting in `engine/src/antivirus.rs` on top of `ac943af`:

- a new `quarantine()` helper moving a *positively infected* finished file into
  `{data_dir}/quarantine/` (rename, or cross-device copy → verify length →
  remove original), writing a `.json` sidecar;
- a call in `dispatch()` on `ScanVerdict::Infected` only (never on `Error`).

## Why it was reverted (Option A — committed contract kept)

- The committed M9 contract (Prism §M9): scan via external command, verdict on
  the row, **nothing is moved or deleted** — the user decides. Anchored in
  `engine/tests/engine.rs` (`a_finished_file_is_scanned_and_its_verdict_kept`,
  unmodified), committed UI copy in `web/src/components/SettingsModal.tsx`, and
  `docs/audit/FEATURE-PARITY.md` (M9: "never deletes").
- The WIP moved the file but never re-pointed the row's `file_path` — the row
  would reference a path where the file no longer exists; `originalPath`
  survived only inside the sidecar JSON.
- No restore/release flow existed anywhere (no engine entry point, no API
  route, no UI) — irrecoverable in-product, contradicting "left for you to
  decide about".
- Audit ground truth: quarantine is **not done** — WP6 **FAIL**, SEC-15
  **PARTIAL**, R-10/F-28 **open**. The WIP had no risk-classification layer and
  no explicit release action with an audit record.
- Stage 1 scope: quarantine remains deferred to its approved R-10 work
  package. SEC-15 stays PARTIAL, WP6 incomplete, R-10 open.

## What R-10 must still deliver (not in this patch's acceptance)

1. Risk-classification input (or equivalent explicit signal), not a bare AV
   exit code.
2. Quarantine directory + sidecar with full provenance.
3. Row re-pointed at the quarantine location (or an explicit
   "quarantined at" path field) — no dangling `file_path`.
4. An explicit **release** action with an audit record (`{principalId,
   decidedAt}` per R-10), plus a user-facing restore path in the UI.
5. An opt-in decision on whether quarantine ever happens automatically —
   default-off unless the user approves that product behaviour.

## Integrity

SHA-256 of the patch (also in
`R10-quarantine-wip-2026-12-20.patch.sha256`):

    b5696018f5c9a9620ee524573b9a69f02bda7f1cb6fc8f6913ef3d5b743a2df1

Verify: `sha256sum -c R10-quarantine-wip-2026-12-20.patch.sha256`
Apply (review only, onto ac943af or later): `git apply R10-quarantine-wip-2026-12-20.patch`

This file records a decision; it does not change the roadmap.

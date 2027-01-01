# ECC Skills — which ones informed which decision

**Repository:** `affaan-m/ECC` · **Licence:** MIT · **Pin verified earlier:** `88e768f5966094ce7ee163d205ce61c0a566ae31`
**Re-verified today (2026-12-26):** MIT, `skills/` holds **329** entries, last push `2026-12-23T12:51:01Z`.
**Every skill name below was checked against that listing** — a name that is not in it is not cited.

**What was *not* done:** no hook, no script and no `install.sh` was executed or installed. `SKILL.md`
text is used as an engineering reference only, which is the standing rule for this project.

| Skill | Verified | Where it informed a decision |
|---|---|---|
| `security-review` | ✅ | Stage 2A findings S1–S13; the "no claim of security, only evidence" framing |
| `web-perimeter-owasp-2025-audit` | ✅ | the Host/Origin gate (P1) and the CSRF/rebinding analysis in `RESTRICTIONS.md` F2 |
| `api-design` | ✅ | keeping all 49 routes and their shapes through the `api/` split; the rule that no response field may disappear without a replacement |
| `backend-patterns` | ✅ | the store trait → SQLite migration path (`TARGET-ARCHITECTURE.md` B2) |
| `rust-patterns` | ✅ | P1 written as middleware with state, not as a per-handler check; `?? override`-free decision table with unit tests |
| `coding-standards` | ✅ | one behaviour per module in the target extension layout |
| `typescript-patterns` | ✅ | `shared/protocol.ts` as the single home of message types and error codes |
| `tdd-workflow` | ✅ | every roadmap stage's gate is a failing test first, then the code |
| `verification-loop` | ✅ | "a green test is not a green download"; the evidence ladder in `PRISM-COMPARISON.md` |
| `react-patterns` | ✅ | the incremental settings extraction (slice 1) instead of a rewrite |
| `react-performance` | ✅ | constrained the claim: the bundle moved 6 bytes, so no performance claim was made |
| `design-system` | ✅ | recommendation to document tokens rather than replace `styles.css` |
| `frontend-design-direction` | ✅ | Stage 6 scope (popup/options/overlay parity), explicitly deferred |
| `accessibility` / `frontend-a11y` | ✅ | the note that jsdom smoke proves mounting, not focus order or contrast |
| `browser-qa` | ✅ | `BLOCKED` classification of Stage 11 instead of a fabricated pass |
| `click-path-audit` | ✅ | the workflow trace in `EXTENSION-ARCHITECTURE.md` §3, step by step |
| `e2e-testing` | ✅ | the missing harness named as capability X9 / roadmap Stage 11 |
| `i18n-sync` | ✅ | the 17+ languages item kept as a product gap, not an architecture one |
| `windows-desktop-e2e` | ✅ | installer-registers-the-host (R5) and the Windows-only verification gates |

## Skills that do **not** exist (do not cite them again)

Checked against the listing and absent: *Browser Extension Development*, *Cross-Browser Compatibility*,
*Performance Engineering*, *Desktop Application Development*. These are fields of work, not skill
names — the nearest real skills are the rows above (`browser-qa`, `click-path-audit`,
`windows-desktop-e2e`).

## How the skills changed conclusions, concretely

1. **`verification-loop`** turned "Prism works better" into "Prism's *design* is better documented;
   neither was run here", which is why `FEATURE-PARITY.md` has no Prism `RT` column.
2. **`web-perimeter-owasp-2025-audit`** produced the specific order of the security steps (allowlist
   before credentials), because the allowlist protects an engine that still has no token.
3. **`rust-patterns` + `tdd-workflow`** produced P1 as pure functions with a table of tests — which is
   what made it possible to verify the logic in Python and then have CI compile it unchanged.
4. **`api-design`** is the reason the architecture options all preserve the 49 routes rather than
   proposing a cleaner protocol.

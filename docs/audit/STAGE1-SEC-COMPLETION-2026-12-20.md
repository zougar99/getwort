# Stage 1 — Security Completion Report (2026-12-20)

**Branch** `arena/8bc443ee-getwort` · **Base for this round** `4790ed5` · **HEAD after this report's commits** `HEAD` (see `git log`) · **Cargo.lock:** byte-identical, SHA-256 `e804ae94f2f5e992a808bd130ab8ff9b267224faf03627d1ff51e3a3f8e7d2d2` — **unchanged, no dependency substitution, no new deps.**

**Scope executed:** authentication first, then desktop-runtime verification groundwork. No new features. Push/merge/release/deploy: **not approved, not done. LAN: blocked. Stage 2: BLOCKED.** The `authRequired` default is **not flipped** — see §4. Stage 1 is **not accepted** (§9).

Scratch toolchain: Rust 1.101.0 (`/tmp/rustvenv`), `--locked --offline`, scratch copy at `/tmp/gw-engine-check` (sources copied from the working tree; `target/` excluded), ZIG cc-as-linker workaround (`/tmp/zigcc`). F-20/P7 flipped-default probe build: `/tmp/gw-flip` (throwaway, **not** committed, sources = the committed ones with exactly one constant changed, `types.rs` `auth_required: false → true`).

---

## 1. What landed (commits this round)

| Commit | Subject |
|---|---|
| `76ca177` | Engine security: SEC-08 approval workflow, SEC-11 shell-free exec, SEC-01/P7 candidate |
| `67351bf` | Web: desktop shell single-invoke fallback, approvals dock, tickets |
| `d4d0ffb` | Extension: transport token lifecycle (expiry-stamped pairing, native-host proxy first) |
| `09f21da` | Build: offline vendor tooling, CI cache, checksum-verified import path |
| `2a0be68` | Register: Stage 1 security-completion addendum |

Engine before this round had **never been compiled or executed** in this environment; it now has, and `tests/` proves the paths below.

### SEC-01 / P7 — mandatory authentication (candidate only; gate held)

`authRequired` settings flag, **default `false`, committed default unchanged**. When `true`:

- Discovery surface stays open (all modes): `/api/health`, `/api/pair`, redacted `GET /api/settings` — the F-20 baseline for unpaired installs is preserved, credentials never ride in responses (`apiToken`, `pairingCode` stripped in `settings_for_client`; `authRequired` itself is not a secret and is visible).
- Every other `/api` call requires `Authorization: Bearer <api_token>`; an empty/absent token never satisfies `header_ok`.
- A ticket is accepted **only** for `GET /api/events` (stream-only) — never a mutation, never another method (this tightening applies to mandatory and legacy modes alike; it is the F-07b follow-through).
- `PATCH /api/settings {authRequired:true}` mints a token atomically in the same call when none exists (safe migration); an install with a persisted `authRequired:true` and no token mints one at startup. Flip-off requires a credential: the caller must already be authenticated.
- Unauthenticated callers receive redacted settings and 401/403 on everything else; 409 on replay.

### SEC-11 — no caller-influenced string ever reaches a shell

Every exec site in the engine is argv-array. `shelltok.rs` tokenizes command strings (no shell), and completion/AutoPilot command steps queue an explicit approval instead of executing. Exec happens only **after** an approved approval, using the exact argv that was hashed at approval time.

### SEC-08 — approvals, real

`approval.rs`: explicit; bound `(action, resource, argv-hash)`; single-use; 5-minute expiry; cap 10; in-memory (fail-closed across restarts). `GET /api/approvals` lists pending; `POST /api/approvals/:id/approve|deny` decides; replay/double-decision → 409. **Concurrent decisions resolve exactly once** (200|409), proven by test. UI: `ApprovalsDock.tsx` renders argv/resource; approve/deny go through the desktop shell (or paired credential path).

### SEC-03/04/07

Exact paired-origin match in `guard.rs` (prefix fallback only until first pairing). `open_external` argv-array only. Tickets stream-only (above).

### Route-table coverage (Section C, first half)

`tests/engine.rs` now registers `GET /api/approvals`, `POST /api/approvals/:id/approve`, `POST /api/approvals/:id/deny` semantics (22/22 green, control 404 still refused).

---

## 2. Test evidence (fresh, this round, exit codes)

**Engine** — `cd /tmp/gw-engine-check && cargo test --locked --offline` (ZIG-linker): **11 test binaries, every `test result: ok`, 0 failed**:

| Binary | Result |
|---|---|
| lib unit (`src/lib.rs`) | 225 passed, 0 failed |
| `getwort` bin | 3 passed, 0 failed |
| mz1-bench | 12 passed, 0 failed |
| `tests/approvals.rs` | 2 passed, 0 failed |
| `tests/engine.rs` (route table, incl. new approval routes) | 22 passed, 0 failed |
| `tests/f20_tripwire.rs` | 0 run by default (opt-in) — see §3 |
| `tests/mandatory_auth.rs` (**new**) | 5 passed, 0 failed |
| `tests/recovery.rs` | 2 passed, 0 failed |
| getwort-host unit | 2 passed, 0 failed |
| main | 0 passed, 0 failed |

Sum: **273 passed, 0 failed. Exit code 0.** New tests added this round: 5 (mandatory_auth) + 2 route-table probes folded into `tests/engine.rs` counts.

**Web** — `node test/smoke.mjs` → **48 passed, 0 failed (exit 0)**; `node test/ipc.mjs` → **15 passed, 0 failed (exit 0)**.
**Extension** — `node test/run.mjs` → **6/6 suites, 169 assertions, failed: 0 (exit 0)** (compat suite included: every extension-called path exists in the engine route table; host name agrees; zips rebuilt).
**Vendor** — `tools/vendor/vendor.sh verify` → **rc=1** (four crates unreachable); `--allow-unavailable` → rc=0 for 455 crates — **never presented as strict verification.**

---

## 3. F-20 (SEC-01/SEC-11 acceptance tripwire) — honest result

`tests/f20_tripwire.rs` (opt-in, `--features open-test -- --ignored --nocapture`):

- **Shipped default (this commit state, gate held):** `PATCH /api/settings {onCompleteCommand: SENTINEL}` → **accepted; sentinel persisted=true → F-20 REPRODUCES → RESULT: FAIL.** This is the documented, deliberate state — the finding is **open by design** until the default flips, and the assertions were **not weakened** (the test was not modified).
- **Flipped-default throwaway build (`/tmp/gw-flip`, `auth_required: true`):** same probe → **"sentinel persisted -> false", "RESULT: PASS (refused, nothing landed)", exit 0.**

Writing that PASS into the shipped default is exactly what the P7 gate forbids before the compatibility matrix in §4 passes with explicit user authorization.

---

## 4. P7 gate — the compatibility matrix does NOT pass today (exact blocker)

Forcing `auth_required: true` in the throwaway build (`/tmp/gw-flip`) fails the committed suite — the tests encode the open-loopback baseline and must be migrated to authenticate before any flip is even a candidate:

| Suite (flipped build) | Failing tests |
|---|---|
| `tests/approvals.rs` | `a_completion_command_runs_only_after_an_explicit_approval`, `a_denied_completion_command_never_runs` |
| `tests/engine.rs` | `a_pair_code_is_single_use_and_guesses_are_capped`, `every_route_in_the_table_is_still_registered`, `mission_control_dna_and_autopilot_follow_a_finished_file`, `reports_http_errors_without_crashing`, `the_api_serves_state_and_the_embedded_ui`, `the_probe_carries_the_session_it_was_given` |
| `tests/recovery.rs` | `a_file_that_changed_while_the_app_was_closed_is_taken_from_the_start`, `a_download_survives_the_process_being_killed` |
| `tests/mandatory_auth.rs` | `flipping_auth_on_mints_a_token_and_locks_the_api`, `the_completion_command_flow_holds_in_mandatory_mode`, `unauthenticated_arming_is_refused_and_nothing_persists`, `concurrent_decisions_resolve_exactly_once` |
| Total | **14 failing tests / 4 files** (unit suites unaffected: 225 green) |

**Exact blocker for the default flip (all required, none met yet):**
1. The 14 failing tests are migrated so the engine's loopback test harness authenticates (token mint/inject), and the flipped build runs **fully green**, including F-20 = PASS.
2. This compatibility matrix (below) is verified **end-to-end on real desktop builds** — the Tauri shell has never been built here (vendor blocker, §6), so desktop runtime behavior under mandatory auth is code-evidence only, not verified.
3. Explicit user authorization to flip the persisted default.

Until all three: **the gate is preserved, `authRequired` ships defaulting to `false`, and this is reported, not silently flipped.**

### Authentication compatibility matrix (evidence level, not opinion)

| Client surface | Mechanism today | Under `authRequired=true` (analysis of committed code) | Evidence |
|---|---|---|---|
| **Desktop Tauri shell ↔ engine** | Page holds no token; `api_request` IPC → shell adds `Bearer` in-process; SSE rides the shell channel (`getwort-event`) or a single-use ticket; fallback HTTP path holds no standing credential | **Works** (shell injects credential in-process, page never sees it) | **Code evidence only — shell never built here (vendor blocker). R: not verified.** |
| **Native messaging host (`getwort-server --native-messaging`)** | Browser ↔ host over stdio; host finds engine (port file / `5178…5197` scan / launches app); proxy adds `Authorization` from the 0600 token file; a caller-supplied token (paired browser) wins when present | **Works** (host injects in-process; browser never holds a standing credential) | Code + unit tests (`read_frame`/`write_frame`, host unit tests green). Windows/macOS runtime: **not verified** |
| **Browser extension (native-host path)** | `connectNative`; host proxies; zero tokens in extension storage on this path | **Works** | Extension suites green (169/169); browser runtime: **not verified** |
| **Browser extension (paired HTTP fallback)** | Pairing flow (`/api/pair` → expiry-stamped 30-day token stored locally); port scan fallback; refused/401 token dropped and pairing expired is surfaced | **Works with a credential** — the browser holds a TTL'd token by design (F-10-shaped residual, documented) | Extension pairing/diagnose suites green; runtime: **not verified** |
| **CLI (`getwort` bin)** | `GETWORT_TOKEN` env > 0600 token file; `Authorization: Bearer` on every request; resolution unit-tested | **Works** | Unit tests (`resolve_token` trimming/precedence/file) green |
| **MCP (`mcp::Rest`)** | Token passed to `Rest::new` | **Works when configured with token** | Code evidence |
| **Embedded UI in plain browser over loopback** | Discovery + redacted settings open; everything else 401; page prompts the user for the token (`window.prompt`) and adopts it in memory | **Works, degraded** (user pastes token once per browser) | Code evidence; not exercised against a live browser |
| **Embedded UI in Tauri webview** | Tokenless (see desktop shell) | **Works** | Not runtime-verified |
| **`curl`/REST scripting (stateless)** | Discovery only until a token is presented; must read the 0600 token file or `GETWORT_TOKEN` | **Works with token** | Covered implicitly by mandatory-auth suite (Bearer paths) |
| **SSE consumers** | Ticket (`POST /api/events/ticket` minted via authenticated call) | **Works — GET `/api/events` only** | **T** (`tests/mandatory_auth.rs` stream case) |
| **Unauthenticated anything else** | — | **401/403; nothing persists** | **T** (5/5 mandatory-auth tests) |

---

## 5. Approval endpoints in the route table (Section C)

`tests/engine.rs::every_route_in_the_table_is_still_registered` now includes `GET /api/approvals`, `POST /api/approvals/route-table-probe/approve`, `POST /api/approvals/route-table-probe/deny`; control route still 404. 22/22 green. **Desktop-UI approve/deny round-trip: NOT runtime-verified** (shell never built). Replay (409) and concurrent-decision (200|409 exactly once): **T** via `tests/approvals.rs` + `tests/mandatory_auth.rs`. Unauthorized approve/deny: **T** in mandatory mode.

## 6. Vendor status (Section D) — unchanged, blocker stands

`tools/vendor/vendor.sh verify` (strict): **rc=1** — four crates cannot be fetched from this environment (`cargo_toml 1.0.1`, `dunce 1.0.5`, `soup3 0.9.0`, `soup3-sys 0.9.0`; `OpenSSL SSL_ERROR_SYSCALL`). `--allow-unavailable`: rc=0 for 455 crates — recorded, **not** a substitute. No reproducibility or desktop-build claim is made. `build-out/vendor-drop/` is empty and git-ignored; `vendor.sh import-crates <dir>` SHA-256-verifies each `.crate` against `Cargo.lock` before import (all-or-nothing); `docs/offline-vendor.md` documents the path. **Import is pending on a crates.io-reachable machine.** `Cargo.lock` byte-identical (`e804ae94…`).

## 7. Deliverables / Section E

- Register updated with the 2026-12-20 addendum (`docs/audit/STAGE1-SEC-REGISTER.md`).
- WP1–WP7 acceptance matrix rewritten with honest tiers and the exact flip blockers (`docs/audit/STAGE1-ACCEPTANCE-MATRIX.md`).
- This report. Incremental patch = commits `76ca177`…`2a0be68`; **cumulative** patch `docs/audit/patches/STAGE1-CUMULATIVE.patch` (diff `4790ed5..HEAD`, SHA-256 in the manifest).
- R-10 preserved untouched: `R10-quarantine-wip-2026-12-20.patch` (SHA-256 `b5696018f5c9a9620ee524573b9a69f02bda7f1cb6fc8f6913ef3d5b743a2df1`) — quarantine stays parked; no quarantine setting; SEC-15 PARTIAL.
- SHA-256 manifest: `docs/audit/SHA256-STAGE1-2026-12-20.txt`.
- Durable backup: `git bundle` of all refs at `build-out/getwort-stage1-2026-12-20.bundle` (outside Git; verify with `git bundle verify`).
- SEC-13 (WP4) — **not accepted**; parked via Option A as above.

## 8. Not done (explicit)

OS-store secrets (WP1/WP6) · SEC-05 `dir` confinement · SEC-06 login-state secrets path · SEC-09 (Windows shell opener — `cmd`-free path audited, runtime unverified) · SEC-12 in-process archive extraction · SEC-14 runtime CSP · SEC-15 quarantine (parked) · R-07 notifications · R-14 unified `Policy::decide` · SEC-03/02 runtime pairing exercise · Desktop shell runtime · default flip (P7, §4) · strict vendor verify · push/merge/release/deploy · LAN.

## 9. Verdict

**Stage 1: NOT ACCEPTED.** SEC-08/SEC-11 and the SEC-01 candidate are implemented, connected and tested at the engine level in this environment; the committed product remains the documented open-loopback default behind the P7 gate, F-20 stays open by design, and every desktop-runtime claim is explicitly unverified. Acceptance requires §4's three conditions, the vendor import (or reachable hosts) for a real desktop build, and the remaining WP items in §8.

---

## 10. Round 2 addendum (2026-12-20, HEAD `487d37a`) — SEC-06, SEC-05, SEC-12, R-07, R-14

Scope this round: the remaining Stage 1 items that did not need the vendor crates — secret storage (SEC-06), destination confinement (SEC-05), in-process archive extraction (SEC-12), security notifications (R-07) and the unified `Policy::decide` (R-14). **Not done / not claimed:** SEC-09 (browse/space/hash confinement), SEC-15 quarantine (parked, Option A), SEC-14 webview-runtime verification, A2/A6 enforcement, desktop shell runtime, default flip (P7 — compatibility matrix still vendor-blocked), push/merge/release/deploy, LAN.

### Commits (local, unpushed)

| Commit | Subject |
|---|---|
| `a35aa38` | Engine SEC-12: in-process archive extraction with traversal checks |
| `5734b82` | Engine SEC-06: OS-backed secret storage for the Hugging Face token |
| `487d37a` | Engine SEC-05 + unified Policy::decide + SEC-14 security notifications *(R-07 — see register note; commit message uses the plan's shorthand)* |

### Toolchain and evidence method (changed this round — read this first)

`/tmp/gw-engine-check` and `/tmp/gw-flip` are re-created from the working tree each run. **The full workspace no longer resolves offline**: `src-tauri`'s locked dependency set includes four crates unreachable from this environment (documented: `cargo_toml 1.0.1`, `dunce 1.0.5`, `soup3 0.9.0`, `soup3-sys 0.9.0`). As of this round the scratch trees therefore contain only `engine/`, `host/`, a pruned `members = ["engine", "host"]` root `Cargo.toml`, a **locally pruned copy of `Cargo.lock`** (so the four unreachable crates and their dependents — nothing the engine needs — drop out), `.cargo/config.toml` pointing at a **symlink** to the workspace `vendor/` (1.3 GB, not copied), and `web/dist/` (the `include_dir!` build requirement). **The repository's `Cargo.lock` is byte-identical** (SHA-256 `e804ae94f2f5e992a808bd130ab8ff9b267224faf03627d1ff51e3a3f8e7d2d2`) — the prune exists only in the throwaway trees. Earlier scratch evidence in this report was produced against a full-workspace tree; this round's evidence is the pruned one. Both trees' tests were run in **both configurations** (default `authRequired: false`; and a flip of exactly `types.rs` `auth_required: false` → `true`).

Command: `cd /tmp/gw-engine-check && PATH=/tmp/rustvenv/bin:$PATH RUSTFLAGS="-C linker=/tmp/zigcc -C linker-flavor=gcc -C link-self-contained=no" cargo test --offline` (default) and the same in `/tmp/gw-flip` (candidate). **`--locked` cannot be used with the pruned tree** (the lock legitimately differs); the repo lock is untouched and CI exercises the full workspace with network. Exit 0 both trees.

**Results, both configurations, repeated runs (counts listed exactly as the harness reported them):** lib **258 passed / 0 failed**; `getwort` bin unit tests **3/0**; `getwort_server` bin **0/0**; `mz1-bench` **12/0**; integration: `approvals.rs` **2/2**, `engine.rs` **22/22**, `mandatory_auth.rs` **5/5**, `recovery.rs` **2/2**, `roots_gate.rs` **1/1**, `f20_tripwire.rs` 0/0 (opt-in); `getwort-host` unit tests **2/0**. **Total = 307 tests, 0 failed, in each configuration** (default and flipped-default). The mandatory-auth candidate suite runs fully green — the 14 tests migrated in `15b1fa0` authenticate via the engine's token file, and F-20 behaves as documented in both configurations.

An earlier flake appeared in this round (`archive::tests::duplicate_entries_are_refused`, `traversal_in_a_zip_is_refused`): root-caused to `temp_dir` allocating dirs with millisecond resolution shared across parallel tests; fixed by monotonic nanos + atomic counter (committed with SEC-12/this round). Archive suite then green across repeated runs in both trees.

### SEC-06 — secret storage (honest tiers)

`engine/src/secrets.rs`: `SecretStore` trait (`get`/`set`/`delete`); `FileSecretStore` (atomic temp+rename; temp explicitly chmod 0600 before rename; `secrets.json` in `data_dir`); Windows backend via `advapi32` FFI (`CredWriteW`/`CredReadW`/`CredDeleteW`, `CRED_TYPE_GENERIC`, `CRED_PERSIST_LOCAL_MACHINE`, target `com.getwort.hf_token`, `ERROR_NOT_FOUND=1168`). `default_store()`: Windows → Credential Manager; everything else → the 0600 file. One-way startup migration moves a persisted `hf_token` into the store and blanks it; on failure the token stays in `state.json` with a **loud** log line and a **loud toast** (never silent). `PATCH hfToken` writes the store (loud fallback); the client-facing settings payload **strips `hfToken`** (`settings_for_client`) so even a legacy leak path is closed. Settings UI: write-only field, re-enter to rotate.

**Not claimed:** the Windows backend has never executed on this machine (rustvenv targets only `x86_64-unknown-linux-gnu`); it is compile-checked by CI's `windows-latest` job only. Linux Secret Service and macOS Keychain are **not built** — the 0600 file is **not** OS-backed and is documented as a residual. `api_token`/`pairing_code` intentionally remain in `state.json` + the 0600 `api_token` file: the CLI and the native messaging host authenticate with them, and moving them requires a channel redesign (recorded as an open decision, not solved silently).

### SEC-05 — destination confinement (honest tiers)

New `approvedDownloadRoots` setting (default empty = disarmed, P7-style). Persisted as absolute paths only; NULs, relative entries, >32 entries or duplicates → the whole list update is refused (previous list kept) with a loud toast. Enforcement through `Policy::decide` at two points: `POST /api/downloads` (refusal happens **before** a download record is created; dot-dot escapes resolved lexically) and `POST /api/open` (`folder` targets). Disarming is an authenticated settings write and restores open behaviour — proven by test step 6.

**Not claimed:** lexical confinement only — **symlink-based escapes are not detected** (no filesystem canonicalization, because destinations may not exist yet); the armed gate has never run on a real desktop; the UI textarea is untested in a browser (web smoke/ipc green only: 48/0, 15/0).

### SEC-12 — in-process archives

Extraction is in-process (`archive.rs` + `inflate.rs`, no inflate dependency). Path escapes and duplicate entries are refused **before** bytes are written. The external `unzip`/`tar` invocation path is eliminated from the engine. By design refused: tar.xz, encrypted archives, multi-volume sets, symlinks, hardlinks, devices, absolute paths, `..`. These refusals are features, recorded in the register — they are not silent failures.

### R-07 — security notifications

Refusals (Bearer/ticket) are logged and, rate-limited to **≤ 1 toast per minute per process**, surfaced in the UI (a scanner must not weaponize the toast area). A3/A4 policy denials toast the reason. Security-relevant settings writes toast their meaning: `apiToken` set/removed, `authRequired` on/off, `approvedDownloadRoots` armed/emptied/junk, `hfToken` stored/refused — including the plaintext-fallback case, which is always an error-level toast.

### R-14 — unified `Policy::decide` (partial matrix)

`engine/src/policy.rs` implements one decision function for the six matrix actions with `Allow{decidedBy} | RequireApproval{reason} | Deny{reason}`. Enforced: **A3** (retarget) and **A4** (open path). Always-`RequireApproval`: **A5** (execution — the SEC-08 argv-hash-bound approval store is the only exit). Automation denied: **A1** (capture). **A2** (start) and **A6** (native install) return verdicts only — **not enforced**; the module doc says so explicitly. This is deliberately not "the matrix is done"; it is the matrix as one function, with the unenforced cells marked as such.

### Evidence summary for this round

| Item | Level | Notes |
|---|---|---|
| SEC-05 | **T** | new `tests/roots_gate.rs` 1/1 ×2 configs; unit (policy) 7/7 |
| SEC-06 | **T (engine), U** | secrets 3 unit tests; payload redaction covered by mandatory_auth suite; Windows FFI **not executed** |
| SEC-12 | **T** | archive unit tests green ×2 configs; run repeatedly |
| R-07 | **T** | toast/log paths exercised in the running engine via HTTP flows; desktop shell **unverified** |
| R-14 | **T (unit) + enforced A3/A4** | 7 unit tests; integration via roots_gate |
| Web | **R-ish (manual)** | tsc clean; vite build ok; smoke 48/0; ipc 15/0; browser/desktop runtime not exercised |
| F-20 | unchanged | committed default FAIL (by design) / mandatory candidate PASS |

### Stage 1 remains NOT ACCEPTED

Blockers unchanged in kind, reduced in count: vendor import for strict verification + real desktop build (4 crates) · mandatory-auth compatibility matrix on real desktop builds · explicit user authorization for the default flip · SEC-09 · SEC-15 (parked, Option A) · SEC-14 webview runtime · A2/A6 enforcement · SEC-05 symlink residual · SEC-06 Linux/macOS OS-store backend. Push/merge/release/deploy not approved. LAN blocked. Stage 2 blocked.

---

## 11. Round 3 addendum (2026-12-20, HEAD `2f24279`) — A2/A6 enforcement, kernel-style SEC-05, SEC-09 armed gate, SEC-06 OS stores, SEC-12 no-overwrite

Scope this round: the remaining enforcement cells and the confinement rewrite — no new features, and nothing is accepted because it is built. Push/merge/release/deploy: **not approved, not done. LAN: blocked. Stage 2: BLOCKED. The `authRequired` default is NOT flipped** (§4 unchanged, gate held). Stage 1 remains **NOT ACCEPTED**.

### Commits (local, unpushed)

| Commit | Subject |
|---|---|
| `2f24279` | Engine security (round 3): A2/A6 enforcement, kernel-style confinement, SEC-06/09/12 follow-through |

Web rebuilt (`tsc -b && vite build`, `tsc --noEmit` clean) and `web/dist/` committed in the same commit; bundle renamed `index-zElxnWHq.js`.

### Toolchain and evidence method (unchanged in kind)

Same pruned scratch (`/tmp/gw-engine-check`, engine+host, pruned lock copy, symlinked `vendor/`), `--offline`, ZIG linker workaround. **Repo `Cargo.lock` byte-identical** (`e804ae94…d2d2`); `git status` of `Cargo.lock` clean; no dependency added or substituted. The full unpruned workspace still does **not** resolve offline — four crates remain unreachable (`cargo_toml 1.0.1`, `dunce 1.0.5`, `soup3 0.9.0`, `soup3-sys 0.9.0`) — unchanged in kind from round 2; CI with network remains the place full verification happens.

**Results (default configuration):** lib **265 passed / 0 failed**; `getwort` bin unit tests **3/0**; `mz1-bench` **12/0**; integration: `approvals.rs` **2/2**, `engine.rs` **22/22**, `mandatory_auth.rs` **5/5**, `recovery.rs` **2/2**, `roots_gate.rs` **1/1**, `f20_tripwire.rs` 0/0 (opt-in), **`native_install_gate.rs` 1/1**; `getwort-host` **2/0**. Web: `npm run typecheck` clean; `npm run build` green; `node test/smoke.mjs` + `test/ipc.mjs` were **not re-run this round** (only `tsc` + vite build) — the web suite counts remain the round-2 numbers and are labeled as such.

### What landed, and what is deliberately not claimed

**A2 — start enforcement (R-14 / SEC-08).** Every start flows through `Shared::add` (used by `/api/downloads/add`, import, the inbox scan and the watchers). `add` now consults `Policy::decide(Action::Start)` **before** any record exists: `Principal::User` → `Allow{user}` (the click/bearer is the consent, P7 — a bearer-holding caller is indistinguishable from the user at this boundary, which is the documented design); `Principal::Unauthenticated` → `Deny` (`policy.denied` logged, error returned); `Principal::Automation` → `Allow{user-rule}` only with `automation_rule_ok`, else `RequireApproval` (no caller exercises the RequireApproval arm yet — recorded, not implied). The automation path passes `automation_rule_ok=true` because the inbox/watchers act on user-authored rules. **Not claimed:** desktop runtime; a bearer-holding remote caller still indistinguishable from the user (P7's documented trade-off); no live approval flow for the RequireApproval arm.

**A6 — native install (SEC-08 / matrix A6).** `POST /api/native/install` previously validated the id and wrote manifests inline — the *decision to install* was not a user decision. Now: validates the extension id (`looks_like_chrome_id` / `looks_like_gecko_id`, empty = repo ids), **writes nothing**, queues a single-use, expiring (5 min), `native-install` approval bound to that exact id and resource; `ApprovalsDock` lists it with its own label (“Browser extension — native messaging host”); on approve, `native::install(argv[1])` runs in a detached thread — argv is never the caller's; on deny/replay, nothing is ever written. `tests/native_install_gate.rs` proves queue → list (id and `argvDisplay` bound) → deny → 409 replay, and that nothing was written. **Not claimed:** an actual `native::install` run (it writes into the real browser profile directories of this machine; approving in a test would do that — the test stops at the boundary by design); desktop runtime; macOS/Windows install targets.

**SEC-05 — confinement, kernel-style.** Round 2's lexical confinement was blind to `root/link/../x` (a symlink followed by `..`): the lexical tail made such a path look inside the root while the kernel resolves the `..` against the symlink's target. Round 3 rewrites `confine` to resolve the candidate **component-by-component, left to right, applying `..` to the resolved prefix** (`resolve_kernel_style`) — no component-wise `..` ever cancels a component it should not, because every existing prefix is collapsed through `canonicalize` as it is built. Unit tests (unix): symlink doorway refused; symlinked ancestor caught mid-walk; `inside/sub/../x` allowed; non-existent root still confines lexically; NUL/relative refused; `a_root_that_does_not_exist_never_confines_anything`. **Residual, documented:** confinement resolves at check time; the `open()` that follows is a separate moment (TOCTOU). No userspace string check closes this; it needs openat2/RESOLVE_BENEATH-class handles (Linux) or handle-based opens (Windows). **`roots_gate.rs` extended:** armed browse/space/hash refuse `/etc` (403) and allow inside paths (200); armed refusal is toasted on the event stream; disarm restores the open gate.

**SEC-09 — armed gate for `browse`/`space`/`hash`.** All three previously accepted arbitrary absolute paths. Now: `browse` confined like the others (armed+empty target returns the first usable approved root; armed+non-empty confined or 403; page still works — no home-dir listing when armed); `folder_space` → `Result` (armed+no-param = first usable approved root, confined or 403); `tool_hash` confined or 403. **Open:** confined browsing when the gate is disarmed (documented open gate); desktop runtime.

**SEC-06 — OS-backed secret stores, honestly scoped.** `default_store()` is per-OS: Windows → Credential Manager FFI (unchanged; **never executed here**); **macOS → Security.framework generic-password store**, hand-declared CoreFoundation/Security FFI — written blind on a Linux host, **never compiled, linked, or executed on any macOS** (the `kSec*`/`kCFBoolean*` constants are never `CFRelease`d; only module-created objects are, exactly once); **Linux/Unix → Secret Service via the `secret-tool` CLI** (password over stdin, never argv/env/temp; `lookup`/`store --label`/`clear`) — **never executed** (no D-Bus/Secret Service in this environment); **0600 file fallback retained but loud** (`log::warn!` when no OS store exists). No path silently downgrades. `hf_token` migration and HTTP-payload stripping unchanged from round 2. **Not claimed:** any OS backend has executed anywhere in this stage; all three are compile/review-only (macOS: not even compiled).

**SEC-12 — no-overwrite, empty-destination, device names.** Destination must pre-exist and be **empty**; refusal occurs before the failure path that removes `folder`, so a non-owned folder can never be deleted; files are created with `OpenOptions::create_new` (atomic refuse at the OS); Windows device names (CON/PRN/AUX/NUL/COM1–9/LPT1–9, COM/LPT + digit) and components with trailing dots/spaces are refused. New unit tests all green. **Residual, documented:** an attacker-controlled local process racing the extraction could still swap a just-created parent for a symlink between `create_parent_dir`'s canonicalize and the `create_new` — mitigated by the empty-destination precondition (only this process writes into a freshly-emptied folder during extraction) and by `create_new` (it can refuse, never overwrite) — but not eliminated without dirfd-relative opens.

### Stage 1 remains NOT ACCEPTED

Blockers in kind, further reduced: vendor import for strict verification + real desktop build (4 crates) · mandatory-auth compatibility matrix on real desktop builds · explicit user authorization for the default flip · **strict vendor verification (`tools/vendor/vendor.sh verify` rc=1** — unchanged, never substituted) · SEC-14 webview runtime · SEC-15 (parked, Option A) · SEC-05 check-time/open-time TOCTOU · **SEC-06 OS backends (none executed)** · desktop Tauri runtime (never built here) · A2/A6 desktop runtime (enforced at code+test level only). Push/merge/release/deploy not approved. LAN blocked. Stage 2 blocked. **Nothing flips.**

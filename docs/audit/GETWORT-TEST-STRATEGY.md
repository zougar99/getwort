# GETWORT — TEST STRATEGY

**Status** proposal · **Execution** HOLD · Companion to `GETWORT-AUTHORIZATION-MATRIX.md`

The purpose of this file is to make one sentence impossible: *"the tests pass, so it is fixed."*
A test proves exactly one assertion, on one platform, in one build, at one commit.

---

## 1. Result vocabulary (only these four)

| Result | Meaning | Never means |
|---|---|---|
| `PASS` | the assertion as written was observed | "secure" |
| `FAIL` | the assertion as written was not observed | "nothing else is broken" |
| `BLOCKED` | the environment prevented execution | "the vulnerability is absent" |
| `INCONCLUSIVE` | it ran, the evidence cannot decide | a soft pass |

Each result carries: **polarity** (`finding` = asserting the insecure state; `control` = asserting a
safe boundary), the **HTTP status**, the **raw payload**, and **what it is allowed to prove**. This is
the convention already implemented in `docs/audit/verify.sh`; the suite below extends it.

---

## 2. Layers

| Layer | Runs where | Proves | Cannot prove |
|---|---|---|---|
| L1 unit | `cargo test -p getwort-engine` | parser/policy tables | any wiring |
| L2 integration | engine binary + `curl` | route behaviour, auth, CORS, dir | GUI, OS dialogs |
| L3 GUI | desktop session | window raise, dialog focus | headless CI |
| L4 OS-behaviour | Windows / Linux separately | `cmd` metacharacters, junctions, toasts | the other OS |
| L5 browser | Chrome / Edge / Firefox | interception, duplication, fallback | the engine internals |
| L6 adversarial | manual, documented | chains | repeatability unless scripted |

**Rule:** a claim is only as strong as the lowest layer that observed it. "Compiles on
windows-latest" (the current CI job) is L0 and proves nothing about behaviour.

---

## 3. Environment matrix

| Environment | Needed for | Available today |
|---|---|---|
| Linux + cargo + crates.io | L1, L2 | **No** — this sandbox is `BLOCKED` |
| Windows 10/11 desktop | L4-Windows, L3 partially | No |
| Linux desktop (X11 + Wayland) | L3, L4-Linux | No |
| Chrome / Edge / Firefox with unpacked extension | L5 | No |
| macOS | L4 when supported | No |

Any row marked "No" means every test in it is `BLOCKED`, which is not a result.

---

## 4. The 30 required tests

Grouped by the boundary they test. `A` = action from the authorization matrix.

### Group I — Interception and duplication (L5)

| ID | Assertion | Pass criterion |
|---|---|---|
| T-01 | A click on a direct link produces exactly one pending capture | exactly 1 record, 1 prompt |
| T-02 | `webRequest` + `downloads.onCreated` double-fire does not duplicate | 1 record after 5 s |
| T-03 | Re-capturing the same URL within 60 s returns the same `approvalId` | same id |
| T-04 | Cancel removes the browser's fallback and leaves no active download | no bytes moved |
| T-05 | Firefox fallback (`downloads.download` after cancel) preserves cookies/Referer | headers match the original request |
| T-06 | Extension disconnect mid-capture leaves a durable pending record | record survives reconnect |

### Group II — Approval workflow (L2 + L3)

| ID | Assertion | Pass criterion |
|---|---|---|
| T-07 | Capture while the window is hidden raises it | visible + focused ≤ 1 s |
| T-08 | Capture while hidden on a headless session notifies instead | notification with actions |
| T-09 | No download starts on timeout — ever | 0 bytes after 10 min |
| T-10 | Restart with a pending approval re-prompts | prompt after restart |
| T-11 | Two captures of different files produce two distinct prompts | 2 prompts, no merge |
| T-12 | The engine is the source of truth: killing the UI loses nothing | prompt after UI restart |

### Group III — Authentication (L2)

| ID | Assertion | Pass criterion |
|---|---|---|
| T-13 | Every `/api/*` route except health+pair returns 401 without a token | N routes × 401, zero 200 |
| T-14 | `?token=` is rejected | 401 |
| T-15 | A read-scoped token cannot write | 403 |
| T-16 | An empty token configuration refuses to start | exit code 4, no listener |
| T-17 | `GET /api/settings` never contains a token or a raw pairing code | grep finds neither |

### Group IV — Network boundary (L2)

| ID | Assertion | Pass criterion |
|---|---|---|
| T-18 | `Host: evil.test` ⇒ 421 | 421 on every route |
| T-19 | `Host: 127.0.0.1.nip.io` ⇒ 421 | 421 |
| T-20 | Foreign extension origin is rejected even though it has the right scheme | no `Access-Control-Allow-Origin` |
| T-21 | Paired extension origin is accepted | 200 with the exact origin echoed |
| **T-RB** | DNS rebinding from a controlled name to the engine | **BLOCKED everywhere today.** Needs a browser + a controlled DNS name; do not report as pass/fail from a `curl` test |

### Group V — Destination and open (L2 + L4)

| ID | Assertion | Pass criterion |
|---|---|---|
| T-22 | `dir` outside every root ⇒ 403 | 403, nothing written |
| T-23 | Traversal table (`..`, `..\\`, `%2e%2e`, `C:`, `\\\\?\\`, `file:stream`) ⇒ 403 on all | 6/6 |
| T-24 | Existing destination file is never deleted | hash unchanged after a colliding download |
| T-25 | `/api/open` by id works; by arbitrary path is rejected | 200 vs 400 |
| T-26 | Windows: file named `a&calc.exe` opens the file, not `calc` | PATH recorder shows one argv, no `calc` process |
| T-27 | Linux: file named `a;touch /tmp/pwn` creates no `/tmp/pwn` | file absent |

### Group VI — Execution and archives (L1 + L2)

| ID | Assertion | Pass criterion |
|---|---|---|
| T-28 | `PATCH /api/settings` with `onCompleteCommand` is refused without `exec:run` | 403 |
| T-29 | With `exec:run`, nothing executes before an approval | 0 spawns until approved |
| T-30 | Zip Slip archive is rejected entry-by-entry, nothing written outside the target | `../evil` absent |
| **T-SD** | Whether `/api/*` can reach `shutdown_machine` (F-24) | **INCONCLUSIVE today** — trace first |

---

## 5. Preconditions vs exploits — the rule that keeps this honest

Every test above is written as an **assertion about one observable**, not about a chain. The chain
`unauth → settings → shell` is not a test; it is T-28 + T-29 + a separate chain test that must
record each hop's raw response.

When a chain test is written, it reports the hops it completed:

```
CH-1: hop1 PASS · hop2 PASS · hop3 PASS · hop4 NOT RUN (no demo payload)
⇒ result: PRECONDITIONS CONFIRMED, EXPLOIT NOT DEMONSTRATED
```

That string is the only acceptable form for a partially executed chain.

---

## 6. CI gating (proposed)

Current CI (run `50784263234`, all green) runs: engine unit tests, app compile on Ubuntu and Windows,
UI typecheck+build, extension syntax+lint. It runs **none** of T-01..T-30.

Proposal, in order of cost:

1. **L2 smoke** — start the engine on a free port in CI, run T-13, T-17, T-18, T-22. These need no
   GUI and no browser; they are the cheapest real security tests in the repo.
2. **L1 policy tables** — traversal, Host parser, scope matrix. Pure functions, fast.
3. **Windows L4** — the `cmd` metacharacter test (T-26). Needs a Windows runner with the app; the
   existing `windows-latest` job already compiles, so add a run step.
4. **L3/L5** — out of CI; documented manual runs with recorded output, one per browser, one per OS.

A security test that exists but is not wired into CI is documentation, not a control.

---

## 7. Evidence capture

- Every run writes `docs/audit/results/<suite>-<UTC>-<pid>.log`; never overwrite.
- Raw artefacts kept beside it: response bodies, server log, argv recordings.
- A run is valid only with: commit SHA, OS, browser version, engine binary hash.
- Static observations are labelled `SC` and never counted as test results.

---

## 8. Exit criteria per remediation

A remediation is closed only when:

1. Its assertions are `PASS` on the platform it targets.
2. The negative case (the insecure state) now produces `FAIL` — e.g. after R-01, T-13 must go from
   `PASS (finding)` to `FAIL`.
3. No previously passing control turned red.
4. The residual limitation is written down, including what was not run.

Until then the remediation is *implemented*, not *verified* — and the audit stays open.

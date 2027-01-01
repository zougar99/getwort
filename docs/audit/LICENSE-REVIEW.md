# Licence & Source-Reuse Review

**Question:** what from Prism may legally enter GetWort, in what form, with what notice — and what
may not, regardless of how convenient it would be.

Everything below was read from the two trees. Nothing here is legal advice; it is a reading of the
licence texts that both projects ship.

---

## 1. The two licences

| | Prism | GetWort |
|---|---|---|
| File | `LICENSE` | `LICENSE` |
| Type | MIT | MIT |
| Copyright line (verbatim) | `Copyright (c) 2026 Jan Sechovec and Prism contributors` | `Copyright (c) 2026 GetWort contributors` |
| Permissions | use, copy, modify, merge, publish, distribute, sublicense, sell | same |
| Condition | *"The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software"* | same |
| Warranty | none, "AS IS" | none |

### 1.1 A fact that changes the framing

The Prism `LICENSE` names **Jan Sechovec and Prism contributors**, not this repository's owner. Two
consequences, both practical:

1. GetWort's maintainer cannot relicense Prism's code, cannot claim authorship of it, and cannot
   describe it as "my code" in a legal sense — whatever the working relationship is, the licence
   says who holds copyright.
2. It does not matter for reuse: MIT already grants everyone the right to use, modify and ship the
   code, **provided the notice travels**. Permission comes from the licence, not from authorship.

This is why the plan below is "reuse where it saves real work, with the notice — and reimplement
where the work is the point".

---

## 2. What MIT permits here, concretely

| Act | Allowed? | Condition |
|---|---|---|
| Read Prism's source to learn its design | **yes** | none |
| Copy a function or module into GetWort | **yes** | keep the MIT notice; state the file's origin |
| Adapt Prism code and improve it | **yes** | same, plus say it was modified |
| Reimplement the same behaviour independently | **yes** | none — ideas and protocols are not copyrightable |
| Translate Prism Rust line-by-line into Go/C#/Python to avoid the notice | **no** | that is a derivative work; the notice still applies |
| Rename identifiers and claim the result is original | **no** | same reason |
| Use the "Prism" name, icon or store listing | **no** | trademark, not covered by MIT |
| Copy Prism's `ARCHITECTURE.md` prose into GetWort docs | **no** (as a copy) | paraphrase instead |

**The line this audit draws:** architecture, protocol shapes, file layouts and *decisions* are
copied freely as ideas. Code is copied only where it is small, isolated, and worth the notice.
Nothing is translated to dodge attribution — a renamed derivative is still a derivative, and it
would poison the provenance of the whole repository.

---

## 3. What is worth reusing, and how

| Prism artefact | Value | Recommendation |
|---|---|---|
| `crates/prism-core/src/ipc.rs` (trust model: owner-only `ipc.json`, 256-bit token, constant-time compare, HMAC challenge) | high — it is the fix for GetWort S1–S4 | **reimplement in GetWort's own `ipc.rs`**, same decisions, our code. It is ~400 lines; copying it would drag Prism's `Core` types along with it |
| `packaging/windows/native-host.wxs`, `installer-hooks.nsh` | high — GetWort's host is installed by a CLI command today | **adapt** (WiX/NSIS fragments are small, and installer logic is where a copied file is genuinely cheaper than a rewritten one). Keep the notice in the file header |
| `extension/build.mjs` (one source → two manifests, stable ids) | high | **reimplement** as `extension/build.mjs` for GetWort — GetWort's `build.sh` already does the manifest rewrite, so this is a 200-line move, not a port |
| `crates/prism-torrent` | medium — would remove GetWort's Node sidecar | **do not copy**: it is 1,997 lines tied to Prism's engine types. Either depend on the same upstream crates (they are MIT/Apache) or accept the sidecar for now |
| `extension/e2e/{mock-app,real-app}.mjs` | high — the missing verification | **reimplement**: the harness must drive *GetWort's* engine protocol, which differs |
| `db.rs` schema (categories/queues/downloads/grabber tables) | high | **reimplement**: schema shape is an idea, and GetWort's columns differ |
| Prism's `design/` tokens and `docs/design-system.md` prose | medium | **do not copy prose**; adopt the *practice* of documenting tokens |

**The disclosed dependency question.** Prism's `THIRD_PARTY.md` (856 lines) records runtime tools
that are **not linked**: `yt-dlp` (Unlicense) and `FFmpeg` (GPL-3.0 for the gpl build / LGPL-2.1),
both "downloaded on demand, checksum-verified, run as a separate process, never linked". If GetWort
adds site extraction the same way, the same boundary applies: a separate process is not a derivative
work, but the notices must ship and the GPL binary must not be bundled into GetWort's installer.

---

## 4. GetWort's own obligations today

| Item | Status | Gap |
|---|---|---|
| `LICENSE` | present (MIT) | — |
| `THIRD_PARTY.md` | **absent** | ~40 direct dependencies in `engine/Cargo.toml` + npm packages + the bundled `web/dist`; none are listed. Prism generates its file from a script (`node scripts/third-party.mjs`); GetWort has no equivalent |
| Extension licence header | absent | the zips ship `LICENSE`? **no** — `extension/dist/*.zip` contains no licence file (19 entries, listed in `BUILD-REPORT-2026-12-20.md` §2.1) |
| Prism attribution | `docs/extension-port.md` records the MIT provenance | must survive any refactor of that area |
| Security advisory reference | `GHSA-p4jr-mgjh-7vfr` is cited in Prism's source as the motive for the health challenge | our P1/P2 work should cite it as **prior art**, not copy its implementation blindly |

**Actions this creates (roadmap Stage 1, not this stage):**

1. Generate `THIRD_PARTY.md` from `Cargo.lock` + `package-lock.json`.
2. Put `LICENSE` into both extension archives.
3. Keep a `NOTICE` section that names Prism as the architectural reference, with its copyright line,
   only if any Prism code or installer fragment is actually reused.

---

## 5. Why not simply fork Prism

Because the licence allows it and it still would not be the right move:

* GetWort's engine is a different design (49 REST routes, MCP, webhooks, learned host caps) and
  Prism's is message-based; a fork would delete GetWort's GetWort-specific strengths.
* A fork inherits Prism's issue tracker, its 66 KB of third-party obligations and its release
  cadence — none of which the GetWort maintainer controls (see §1.1).
* The defects GetWort has are in *its own* seams (`TARGET-ARCHITECTURE.md`), and Prism's code would
  not remove them; it would replace them with Prism's seams.

**Conclusion:** take the *design decisions*, reimplement the code, obey the notice wherever anything
is copied, and never present a renamed derivative as original work.

---

## 6. Checksums of the reference tree (for reproducibility of this review)

| Item | Value |
|---|---|
| Source | `https://codeload.github.com/FortoGraphy/prism-download-manager/tar.gz/refs/heads/main` |
| Fetched | 2026-12-26 |
| Archive size | 110,571,443 B |
| Workspace version inside | `1.4.4` |
| Files read for this audit | `Cargo.toml`, `LICENSE`, `THIRD_PARTY.md`, `ARCHITECTURE.md`, `app/src-tauri/{tauri.conf.json,capabilities/default.json,Cargo.toml,src/*.rs}`, `crates/prism-core/src/{ipc.rs,db.rs}`, `crates/prism-engine/src/**`, `extension/{build.mjs,src/**}`, `packaging/**` |

No checksum of the tarball itself was recorded before extraction — that is a gap in this review,
noted rather than papered over. A re-audit should record `sha256sum` of the archive first.

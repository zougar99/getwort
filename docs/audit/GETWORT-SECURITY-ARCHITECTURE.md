# GETWORT — TARGET SECURITY ARCHITECTURE

**Status** proposal · **Execution** HOLD · **Nothing implemented**

This document describes the security boundary GetWort *should* have, so that each remediation in
`GETWORT-REMEDIATION-PLAN.md` has a target to aim at. It is not a description of the current build.

---

## 1. What GetWort is, in security terms

A local service that can **write files, launch programs and open paths on behalf of a browser
extension**. That is a privileged position: it sits between an unprivileged, frequently hostile
context (a web page) and the user's filesystem and process table.

The correct mental model is not "a UI with an API". It is **a local privileged agent with a network
listener**, and it must be designed like one.

Assets, in order of value:

1. Arbitrary code execution as the user.
2. The contents of the filesystem (read, write, delete).
3. Session cookies and credentials (they unlock the account, not just the download).
4. The download history (what the user fetches, when).
5. Integrity of what is installed on disk.

---

## 2. Trust boundaries

```
   [ web page ]  --untrusted-->  [ browser ]  --untrusted-->  [ extension ]
                                                                   |
                                       (HTTP, loopback, authenticated)  <-- boundary A
                                                                   v
                                                              [ engine ]
                                                                   |
                                       (policy: dirs, exec, open)  <-- boundary B
                                                                   v
                                              [ filesystem · processes · OS shell ]
   [ webview/UI ] <--- IPC, capabilities ---> [ tauri shell ]   <-- boundary C
```

- **Boundary A** is the one that is missing today: loopback is not a trust boundary, and neither is
  a `192.168.x.x` address.
- **Boundary B** is the one that decides what the user has actually consented to. Today it is
  absent: `dir`, `path` and `command` are all taken from the request.
- **Boundary C** is the webview. It is as privileged as the code it can reach.

---

## 3. Identity and permissions

Every request carries a `Principal`:

| Principal | How it authenticates | Default scopes |
|---|---|---|
| `extension:<id>` | bearer token, issued at pair time, bound to the exact extension origin | `download:read`, `download:write`, `approval:read` |
| `desktop-ui` | Tauri IPC, no network token, and a loopback token for HTTP calls | full UI set **minus** `exec:run` |
| `cli` | token from the data dir, `0600` | `download:read`, `download:write` |
| `mcp` | token from a file the MCP host is told to read | `download:read`, `check:link`, `hash:file` |
| `automation` | token minted by `desktop-ui` on the user's behalf, with an explicit scope list | minimal, never `exec:run` by default |

Rules:

1. **Scopes are additive and explicit.** No scope is implied by another.
2. **`exec:run` is never held by a non-interactive principal.** Automation may *request*; only a
   human decision grants.
3. **Scope escalation is a user action**, recorded with `decidedAt` and `principalId`.
4. **A token identifies a client, not a person.** `principalId` (who decided) is separate from
   `extensionId`/`clientId` (who asked).
5. **Revocation is immediate** and does not require a restart.

---

## 4. Network boundary

| Control | Rule |
|---|---|
| Bind address | `127.0.0.1` unless `allow_lan` **and** auth enabled |
| `Host` | exact allowlist: `127.0.0.1:<port>`, `localhost:<port>`, `[::1]:<port>`; else `421` |
| `Origin` | exact match against paired origins; no prefix, no wildcard |
| CORS | response headers only; **never** an authorization decision |
| Forwarded headers | ignored unless a trusted proxy is configured; off by default |
| IPv4-mapped IPv6 | rejected, not normalised |
| Unknown query token | removed; `?token=` is always 401 |

**Explicit non-claim.** Validating `Host` removes the *rebinding primitive that depends on the
header*. It does not by itself prevent every rebinding technique, and it does not protect a user who
runs GetWort with `allow_lan` on an untrusted network. Both are stated as residual risk.

---

## 5. Filesystem boundary

1. **Roots are granted, not passed.** A destination must be inside `download_dir` or in
   `approved_roots`, each granted through a native picker.
2. **Paths are resolved, then compared.** Canonicalise, then `starts_with(root_canonical)`.
3. **Links are resolved to their final target** and compared again (handle-based on Windows).
4. **Filenames are sanitised separately** from directories, with reserved-name and separator checks.
5. **Collisions never destroy.** `Fail | Suffix | Ask`; the default is `Suffix`. Deleting the
   destination to make room is removed from the codebase, not made conditional.
6. **Reads are scoped too.** `browse`, `space` and `hash` are confined to the same roots; a hash tool
   that hashes `/etc/shadow` on request is an oracle, not a feature.

---

## 6. Execution boundary

Four places start another program. All four must be enumerated, owned and policy-checked:

| # | Site | Today | Target |
|---|---|---|---|
| 1 | `open_external` | `cmd /c start "" <path>` on Windows | OS shell API, path by download id, confined root, no interpreter |
| 2 | `run_completion_command` | `sh -c <string>` | argv only, allowlisted binary + hash, `exec:run`, interactive approval |
| 3 | pipeline `command` step | `sh -c <string>` | same as #2 |
| 4 | pipeline `extract` | `unzip -o` / `tar -xf` | in-process, entry-by-entry, contained, capped |

Additional sites that must be **owned** even though they are not currently injectable:
`native.rs:371` (`reg`), `manager.rs:2009-2020` (power off), `video.rs` (`ffmpeg`/`yt-dlp` probes).

Invariants:

- No data reaches a shell. If a fix needs a shell, the fix is wrong.
- An argv is approved as a whole; a binary that changes hash loses its approval.
- Execution is a separate consent from download completion. Finishing a file is not permission to
  run anything.
- Every execution is logged before it starts, not after it succeeds.

---

## 7. Content risk

Downloads are classified by **content**, not extension:

```
Unknown · PotentiallyDangerous · Suspicious · MaliciousByTrustedSource
```

- `Unknown` is the default and is not a good state — it means "not identified", not "safe".
- `Clean` is only ever produced by a named scanner with a version and a timestamp, and it is scoped
  to that scanner. "Not detected" ≠ "clean".
- A SHA-256 proves *content identity against a known digest*. It says nothing about safety.
- A valid code signature proves *who signed it* and *that the bytes are unmodified since signing*.
  It says nothing about whether the signer is trustworthy.
- Anything above `Unknown` goes to quarantine and requires an explicit release.
- **No automatic execution. No automatic installation. No automatic extraction.**

---

## 8. Data at rest

| Data | Where | Protection |
|---|---|---|
| API tokens, pairing code | OS credential store | never in `state.json`, never in a response |
| Cookies / `Referer` | OS store, per-origin, TTL-bounded | opt-in per site; default off |
| Hugging Face token | OS store | never logged |
| Download history | `state.json` | redacted paths in logs; no tokens |

If no secure store is available, the correct behaviour is a clear refusal, not a plaintext fallback.
"Encrypted" is not claimed unless key management is specified: where the key lives, who can read it,
what happens when it is lost, and what an attacker with the same user privileges can still do.

---

## 9. Webview boundary

- CSP as specified in R-13; `connect-src` limited to the engine origin.
- Capabilities file listing each command the UI actually calls.
- No remote content in the webview; external links open in the system browser, not in-app.
- Devtools off in release.
- The UI is **not** a security boundary: every rule it enforces must also exist in the engine.
  A UI-only check is a suggestion.

---

## 10. Extension boundary

- Least privilege: `downloads` + the specific hosts the user captures, not `<all_urls>` by default.
- `cookies` and `webRequest` are the two permissions that make the extension dangerous; use the
  narrowest form (`webRequest` observation only, no blocking, no request bodies).
- Messages from the engine are validated as untrusted input (schema, length, type).
- The extension may *request* a capture. It may never choose a destination, start a download, open a
  path or execute anything.
- `dist` bundles must be reproducible from source, or the provenance claim is dropped from the docs.

---

## 11. Observability

Append-only audit log, one JSON object per decision:

```json
{"ts":"...","principalId":"extension:...","action":"open:path","resource":"<id>",
 "decision":"allow","policy":"R-04","scope":"open:path","decidedBy":"user"}
```

Logged events: `auth.*`, `pair.*`, `settings.write`, `download.create`, `download.start`,
`approval.*`, `open.*`, `exec.*`, `extract.*`, `quarantine.*`. **Never** logged: tokens, cookies,
`Referer` values, full URLs with credentials.

---

## 12. What this architecture does not claim

1. It does not make GetWort safe for a user who enables LAN mode on a hostile network.
2. It does not make downloaded files safe. It makes their risk *visible and consented to*.
3. It does not protect against an attacker who already runs code as the same user — they can read the
   credential store through the same APIs.
4. It does not claim that Host validation equals rebinding immunity.
5. It does not claim that quarantine is a sandbox: a quarantined file is still a file on disk.
6. It does not claim the extension is trustworthy; it bounds what a compromised extension can do.

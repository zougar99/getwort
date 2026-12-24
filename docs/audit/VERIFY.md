# Verification Kit — confirming the `[T]` items before any code change

**Purpose:** turn the three unverified claims in `AUDIT-2026-12-20.md` into facts (or refute them),
**without modifying a single source file**.
**Rule:** every step below is read-only w.r.t. the repository. Nothing is deleted, nothing is written
outside the scratch directories named here.

---

## 0. Why this kit exists

The audit environment had **no Rust toolchain and no access to crates.io**, and it is a headless
Linux box. Therefore:

| Claim | Can it be verified here? | Why |
|---|---|---|
| T1 — `cmd /c start` metacharacter injection | **No** | Windows-only behaviour |
| T2 — approval dialog invisible while hidden in tray | **Partly** | needs a GUI session |
| T3 — unsafe overwrite on Windows | **No** | Windows-only |
| Exploit chain (no token + no Host check + `/api/open`) | **No** | needs the engine built and running |

This kit is the exact procedure for a machine that *can* run it.

---

## 1. Build and start (no repo changes)

```bash
# from the repo root
cargo build -p getwort-engine --bin getwort-server

# isolated scratch state, so the real profile is never touched
export GETWORT_DATA_DIR=/tmp/gw-verify/data
export GETWORT_DOWNLOAD_DIR=/tmp/gw-verify/dl
mkdir -p /tmp/gw-verify/data /tmp/gw-verify/dl

./target/debug/getwort-server --port 5199
```

Expected: the server prints the bound URL. Note the port.

---

## 2. T-A — API is unauthenticated out of the box  (backs F-01)

```bash
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:5199/api/settings
```

- **Expected today:** `200`
- **Pass criterion for the fix:** `401`

```bash
curl -s http://127.0.0.1:5199/api/settings | python3 -m json.tool | grep -i -E 'apiToken|pairingCode'
```

- **If this prints a token or a pairing code, F-07 is confirmed** (secrets readable by any caller).

---

## 3. T-B — no `Host` validation  (backs F-02, the DNS-rebinding premise)

```bash
curl -s -o /dev/null -w '%{http_code}\n' -H 'Host: attacker.example' http://127.0.0.1:5199/api/settings
```

- **Expected today:** `200`  ← the engine does not care what `Host` says
- **Pass criterion for the fix:** `403`

```bash
curl -s -o /dev/null -w '%{http_code}\n' -H 'Origin: chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' \
     http://127.0.0.1:5199/api/settings
```

- **Expected today:** `200` + `Access-Control-Allow-Origin` echoing that origin  ← **F-03**
- **Pass criterion:** `403` for any extension id that is not GetWort's own.

> A `200` on both of the above is what makes a DNS-rebinding page same-origin with the engine.
> It is *not* by itself proof of the full browser exploit; that needs step 5.

---

## 4. T-C — arbitrary write root  (backs F-05)

```bash
curl -s -X POST http://127.0.0.1:5199/api/downloads \
  -H 'content-type: application/json' \
  -d '{"urls":["https://example.com/",""],"start":false,"dir":"/tmp/gw-verify/escaped"}'
ls -d /tmp/gw-verify/escaped 2>/dev/null && echo "CONFIRMED: dir honoured outside the configured root"
```

- **Expected today:** the directory is created / the row carries it
- **Pass criterion:** `400` — directory rejected because it is not under `GETWORT_DOWNLOAD_DIR`

Repeat with `"dir":"/tmp/gw-verify/dl/../../etc"` and `"dir":"/proc"`; all must be rejected.

---

## 5. T-D — `/api/open` reaches the OS opener with an attacker path  (backs F-04)

**Harmless payload only.** Create a marker file and confirm the opener is invoked with it:

```bash
printf 'marker\n' > /tmp/gw-verify/marker.txt
curl -s -X POST http://127.0.0.1:5199/api/open \
  -H 'content-type: application/json' \
  -d '{"target":"folder","path":"/tmp/gw-verify/marker.txt"}'
# then, on Linux:
pgrep -a xdg-open || pgrep -a gio
```

- **Expected today:** `{"ok":true}` and an opener process spawned for an arbitrary path
- **Pass criterion:** `400` — only paths belonging to a known download row are accepted

**Windows variant (this is the RCE claim — run on Windows only):**
create `C:\gw-verify\marker.txt`, repeat the call with that path, and check that a process was
spawned. Then, and only then, test the metacharacter question:

```powershell
# safe: `calc.exe` is not launched as a side effect; we only check whether cmd would split the argument
curl.exe -s -X POST http://127.0.0.1:5199/api/open -H "content-type: application/json" `
  -d '{\"target\":\"folder\",\"path\":\"C:\\gw-verify\\x^&echo SPLIT\"}'
```

- If a console window prints `SPLIT`, **T1 is confirmed**.
- Reasoning behind the hypothesis (static, needs this test): `manager.rs:1939-1948` runs
  `Command::new("cmd").args(["/c","start","",path])`; Rust quotes an argument **only** when it
  contains a space, tab or quote, so a path with `&` and no spaces reaches `cmd` unquoted, where
  `&` is a command separator.

---

## 6. T-E — approval dialog while hidden in the tray  (backs F-08)

Requires a desktop session. Two sub-claims, only the second needs a human:

**(a) No raise path exists — verifiable statically, already conclusive.**
`src-tauri/src/main.rs` calls `window.show()/unminimize()/set_focus()` only from the tray menu
(`:132-133`) and from the single-instance handler (`:35-39`). No code listens for a capture event
and raises the window. Nothing to test — the path does not exist.

**(b) What the user actually sees — needs a human.**
1. Start the app, close the window so it hides to the tray (`close_to_tray` is on by default).
2. In the browser, click a download link that the extension captures.
3. Record: does a window appear? does an OS notification appear? does the row sit silently in
   `pending_user_approval`?

Pass criterion for the fix: a window is raised **or** an OS notification with Review/Cancel appears.

---

## 7. T-F — unsafe overwrite on Windows  (backs F-12)

Static basis: `engine/src/store.rs:82-93` writes `state.json.tmp`, then `fs::rename`; on failure it
**removes `state.json`** and renames again — a window with no state file at all.

Test on Windows:
1. Start the engine, let it create `%APPDATA%\GetWort\state.json`.
2. Open `state.json` with an exclusive lock (`[System.IO.File]::Open($p,'Open','Read','None')`).
3. Trigger a settings change so `save()` runs.
4. Release the lock and inspect:
   - file gone ⇒ **T3 confirmed**;
   - file intact and updated ⇒ refuted.

---

## 8. What counts as "P0 may proceed"

| Gate | Requirement |
|---|---|
| G-1 | T-A and T-B produce `200` today ⇒ F-01/F-02/F-03 confirmed |
| G-2 | T-C creates the escaped directory ⇒ F-05 confirmed |
| G-3 | T-D spawns the opener for a foreign path ⇒ F-04 confirmed |
| G-4 | T1/T2/T3 recorded on Windows/desktop, whichever way they land |
| G-5 | Every fix is written against a **reproduced** finding, and each reproduction is re-run after the fix and must fail |

Until G-1..G-3 are recorded, P0 changes are written against a hypothesis, not a fact.
G-4 does not block P0 items 1-3 (they do not depend on Windows behaviour).

---

**No source file was modified to produce this kit. No build was run. Nothing was pushed.**

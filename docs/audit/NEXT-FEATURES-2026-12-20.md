# The three parity gaps — an audit, not an implementation

Date: 2026-12-20. Scope: **#55 FTP**, **#56 antivirus** (landed earlier; reviewed
here against its own acceptance list) and **#57 site extraction**. Written after
Stage 1 (#34) so the foundation is not being designed around features that do
not exist yet.

Vocabulary: **Implemented / Connected / Tested / Runtime-verified / Blocked /
Unknown**. Nothing below was implemented in this session.

---

## #55 — FTP downloads

### What exists

Nothing. `grep -ri ftp engine/src` returns no code, and `net.rs` builds a
`reqwest` client, which speaks HTTP(S) only. An `ftp://` link today fails at the
probe step with a transport error, which is at least honest: no half-download.

### What the acceptance list requires

1. a test against a local FTP fixture server in CI;
2. a UI path that lets a user add an `ftp://` link;
3. resume and checksum behave as they do for HTTP.

### The security problem nobody lists first

An FTP URL carries its credentials **in the URL**:
`ftp://user:pass@host/file.iso`. That URL is the worst possible place for a
secret in this codebase, because it is:

- stored verbatim in `state.json` (`Download.url`),
- returned by `GET /api/state`, `GET /api/downloads`, `/api/history`,
  `/api/downloads/export`,
- written into the history and DNA ledgers,
- echoed in logs, and shown in the UI row.

So FTP cannot be added as "just another scheme" without answering: **where do
the credentials live?** The rule that already governs Stage 7 applies — no new
credential channels, and credentials never in serialized app state or
browser-facing responses. The only shape that satisfies it:

- `Download.url` stores the URL **without** userinfo (`ftp://host/file.iso`);
- the username and password go to a separate, `0600` file keyed by the download
  id (the same pattern as the token file), deleted with the row;
- `redacted_settings`-style redaction applies to every response path, and the
  export/import format carries a placeholder rather than the secret (an export
  is a file users share).

That is a bigger change than the FTP client itself, and it is the reason this
issue is not a two-day task.

### Architecture

Two candidate shapes:

| Shape | Cost | Risk |
| --- | --- | --- |
| a dependency (`suppaftp` or similar) | needs crates.io egress and a security review of a new dependency | a new attack surface inside the process |
| a hand-written passive-mode client | ~400 lines: `USER`/`PASS`, `TYPE I`, `PASV`, `SIZE`, `REST` for resume, `RETR` into the segment writer | TLS (FTPS) is another 200 lines and a certificate policy decision |

Either way the downloader in `job.rs` must stop assuming HTTP:
`probe.rs` is a Range request, resume is `Range: bytes=N-`, and mirror
fallback is a list of URLs. FTP has `REST` for resume and no mirrors. The job
should not grow a second code path inside itself; the right seam is a small
`Source` trait next to `probe` — which is exactly the kind of interface Stage 1
exists to make safe to add.

**FTPS is not optional-if-asked.** Plain FTP sends the password in clear text on
every `PASS`. If FTP ships without TLS, the UI must say so in the row, not in a
tooltip nobody reads.

### Real acceptance tests (none of which exist yet)

- a local FTP fixture (a real server: `pyftpdlib` in the CI job, not a mock) that
  serves a 4 MiB file; assert the bytes and the sha256;
- kill the transfer at 50 % and resume: assert the file is byte-identical and no
  segment is fetched twice (the fixture logs commands; assert exactly one
  `REST`);
- an infected-path test for the credential rule: add `ftp://u:p@host/x`, then
  assert `p` appears **nowhere** in `state.json`, in `GET /api/state`, in
  `/api/downloads/export` or in the log buffer;
- FTPS: a fixture with a self-signed cert must be refused unless the user pins
  it, and the refusal must be visible in the row.

**Verdict:** not started; **Blocked** on the credential-storage decision above
and on crates.io egress for a client library. The credential rule comes first.

---

## #56 — antivirus hook (landed; reviewed here)

### What exists

`engine/src/antivirus.rs` (M9): a scanner is an **external command**, exit code
is the verdict, a missing or crashing scanner is `Error` and never `Clean`, and
nothing is ever deleted. Settings: `scanOnComplete` (default false),
`scanCommand` (empty = auto: Defender on Windows, else `clamscan`, else `Error`),
`scanExtensions`. The verdict lands on the download row as `{result, detail}`.

### Against its own acceptance list

| Criterion | State | Evidence |
| --- | --- | --- |
| scan through the OS scanner, result on the download row | **Implemented · Connected** on Windows (Defender args `-Scan -ScanType 3 -File {file} -DisableRemediation`, exit 0 clean / 2 threat) | `antivirus.rs`; `Download.scan` |
| a failure does not delete the file silently | **Implemented · Tested** | the code never calls a delete; `ScanVerdict::Error` carries the reason |
| a test with a stub scanner | **Tested** | `a_finished_file_is_scanned_and_its_verdict_kept` (`engine/tests/engine.rs`), stub script, exit 2 |

**Not runtime-verified.** No Windows host and no Defender in CI, so the Defender
argument line has been *compiled* on `windows-latest` but never *executed*.
ClamAV is likewise absent from the runner, so the auto-detect fallback order is
proven only by unit tests over `scanner()`. The stub test proves the plumbing,
not the scanners.

Remaining honest gap: `scanExtensions` and per-verdict UI copy are Tested only
through the API shape; nobody has clicked them.

---

## #57 — site extraction / a yt-dlp-class resolver

### What exists

More than the issue implies. `engine/src/video.rs` already uses `yt-dlp` as a
**lookup tool**: `yt-dlp -J` returns the direct URL and the headers the CDN
expects, and the engine downloads the bytes itself with the normal paths
(connections, resume, checksum, DNA). `POST /api/video`, `POST /api/video/add`
and `getwort video` are wired; `GET /api/video` reports whether the tool is
present and which version.

So criterion 1 — *resolution runs as a separate process, never linked* — is
**Implemented and Connected**: `Command::new(bin).arg("-J")`, no FFI, no linking.

### Against its acceptance list

| Criterion | State |
| --- | --- |
| resolution as a separate process (GPL boundary) | **Implemented · Connected** — `yt-dlp` is spawned, never linked; the issue cites `LICENSE-REVIEW.md` §3, and **that document does not exist** in the repository, so the boundary is a rule in a module comment (`video.rs:1-19`), not a reviewed record |
| checksum-verified download of the tool, notices shipped | **Missing.** No code downloads `yt-dlp` or `ffmpeg` at all: `native.rs` installs the *native messaging host*, and `POST /api/tools/hash` only hashes a file the user points at. The user installs both tools themselves, which is why nothing needs verifying today — but the criterion assumes a download that does not exist |
| a fixture test that resolves a fixed manifest without network | **Missing.** `video::probe` runs the real binary and parses real JSON; no test feeds a fixed manifest |

### Security

- The tool is looked up by **name on `PATH`** (`DEFAULT_BIN = "yt-dlp"`). On a
  machine where an attacker can drop a binary earlier on `PATH`, the engine
  executes it. Options: pin an absolute path, or verify a hash before executing.
  Today the app trusts `PATH`, which is normal for a CLI and worth stating.
- Resolution output is untrusted input: `yt-dlp -J` returns titles, URLs and
  headers that end up in the UI and in `state.json`. The URL scheme check
  (`video.rs:366`, http(s) only) is the main guard; the headers pass through to
  the download request and must never be able to override `Host`/`Origin` on the
  engine's own API (they cannot — they go to the remote server).
- ffmpeg is invoked with `-c copy`; the argument list is built by `mux.rs`, and no
  shell is involved.

### What to build (if #57 is ever unblocked)

1. write `LICENSE-REVIEW.md` with the GPL boundary actually argued, including
   "we spawn, we do not link, we do not bundle";
2. a fixture test: a fake `yt-dlp` script (like the stub scanner) that emits a
   fixed JSON manifest, asserting `video::probe` parses it and that the add path
   downloads a fixture file from a local HTTP server;
3. if tool download is ever added: sha256 pinned per release, verified before
   execution, notices shipped in the installer and in `docs/`;
4. the `PATH` trust decision written down.

**Verdict:** partially Implemented (#1 of 3 criteria), **Blocked** on the
license record and the fixture harness; not touched in this session.

---

## Order of work

1. **#56** — nothing left but a Windows machine: run the Defender path once and
   record the exit codes.
2. **#57** — cheap and honest: the fixture test and the license record; the
   code already does the right thing.
3. **#55** — last, because it forces a credential-storage decision that touches
   the security model, and paying that cost with a design on paper first is the
   whole point of doing Stage 1 before it.

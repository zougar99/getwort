# Stage 1 — the `Store` trait and the API decomposition

Tracking issue: **#34**. This document is the contract the code refers to
(`store.rs`, `manager.rs`, `lib.rs`, `api/mod.rs` all point here), so it states
what exists, what is proven, and what is still a plan.

Status vocabulary throughout: **Implemented** (code is in the tree),
**Connected** (wired into the running app), **Tested** (a test would fail if the
behaviour regressed), **Runtime-verified** (a human or a headless run saw it
work), **Blocked** (cannot be checked in this environment), **Unknown**.

---

## 1. Why this came before FTP, antivirus or site extraction

The engine began as one `api.rs` of roughly 3 000 lines with persistence
written inline as free functions (`save_state(&dir, …) -> ()`). Three
consequences mattered more than any missing feature:

1. **Errors were dropped.** A full disk produced a log line and a lie: the UI
   said "saved". Nothing above the write could react, because nothing above it
   was told.
2. **The write was not atomic.** `fs::write` on the live `state.json` means a
   crash mid-write leaves a truncated file, which the next start parses as
   "first run" — silent loss of the download list.
3. **Every responsibility lived in one file.** Auth, routing, the Host/Origin
   gate, forty handlers and the static file server shared one namespace, so a
   change to a handler could not be reviewed without reading the auth code.

Stage 1 fixes those three, and only those three. It adds no user-visible
feature; the API surface before and after is byte-for-byte compatible
(no route, request or response shape changed).

---

## 2. The `Store` contract

```rust
pub trait Store: Send + Sync {
    fn root(&self) -> &Path;
    fn load(&self) -> Result<Snapshot, StoreError>;
    fn load_history(&self) -> crate::history::History;
    fn load_dna(&self) -> crate::dna::Dna;
    fn load_hosts(&self) -> Vec<(String, usize, std::time::Duration)>;
    fn save_state(&self, settings: &Settings, downloads: &[Download], all_time: u64) -> Result<(), StoreError>;
    fn save_history(&self, history: &crate::history::History) -> Result<(), StoreError>;
    fn save_dna(&self, dna: &crate::dna::Dna) -> Result<(), StoreError>;
    fn save_hosts(&self, learned: &[(String, usize)]) -> Result<(), StoreError>;
    fn save_token(&self, token: &str) -> Result<(), StoreError>;
    fn read_token(&self) -> Option<String>;
}
```

Reads of the auxiliary files (`history.json`, `dna.json`, `hosts.json`) are
infallible on purpose: a log that cannot be read is an empty log, and a lost
history must never stop a download from starting. `load()` — the one read the
engine cannot do without — returns `Result`, and startup says so in the log
(`state could not be read (...); starting from an empty profile`).

The trait is deliberately **narrow and coarse**: one call per document, whole
documents in, whole documents out. It is not a repository of per-row CRUD,
because the current backend is a set of JSON files and a per-row API would be a
fiction the JSON backend cannot honour. When SQLite arrives it will honour the
same coarse calls with one transaction each (§4); the interface stays, the
implementation changes.

Errors are typed, not stringly:

```rust
pub enum StoreError {
    Io { path: PathBuf, source: std::io::Error },
    Encode(String),
}
```

`Io` carries the path because "cannot save" without a path is the sentence every
support thread begins with. There is deliberately no `anyhow` in the trait: a
caller must be able to distinguish "disk full" from "this value cannot be
serialised" without matching on message text.

### The three properties

| Property | How | Test |
| --- | --- | --- |
| **Recoverable** | write to `name.tmp`, flush, `rename` over the target, then sync the directory; a file that will not parse is kept as `state.json.broken-<ms>` instead of being overwritten | `store.rs` quarantine test, contract test |
| **Serialised** | every write takes one process-wide `Mutex<()>` write gate on the store instance | 8 threads × 10 saves concurrency test |
| **Explicit** | every method returns `Result`; the manager logs `could not save state: {error}` and keeps the in-memory state | `StoreError` Display test |
| **One boundary** | history, DNA and host lessons are read *and* written through the trait; `lib.rs` no longer calls `history::load` / `dna::load` / `hosts::load_remembered` directly | startup integration test, contract test |
| **Not a secret leak** | the token file is written `0600`; `save_token("")` removes the file rather than writing a blank one | owner-only mode test |

### One backend, chosen in one line

`lib.rs`:

```rust
let store: Arc<dyn store::Store> = Arc::new(store::JsonStore::new(data_dir.clone()));
```

That is the **only** place a concrete backend is named. `Shared.store` is
`Arc<dyn Store>`, and every call site (`manager.rs`, `api/`, `job.rs`) goes
through it. Swapping in `SqliteStore` is a one-line change plus the adapter.

`MemoryStore` exists for exactly one reason: the contract test is written once
(`fn contract(store: &dyn Store)`) and runs against **both** backends, so the
trait is proven to be satisfiable by something that is not a filesystem. A
`MemoryStore` is not used in production and is not a stub that makes a test
pass — it is the second data point that shows the trait is real.

### What is proven, and what is not

- **Tested**: the contract on both backends, atomic replace, quarantine of a
  corrupt file, the write gate under 8 concurrent writers, file mode `0600`,
  and that the manager survives a failing store.
- **Not runtime-verified**: a real crash *during* `rename` (power loss) cannot
  be produced here. The guarantee is the standard POSIX one — `rename` within a
  directory is atomic — and the code is written to rely on nothing more.
- **Not covered**: Windows `ReplaceFile` semantics. CI compiles and tests on
  `windows-latest`, which exercises `fs::rename` over an existing file; it does
  not simulate a crash.

---

## 3. The API decomposition

`engine/src/api/` after the split. One row = one file = one responsibility.

| File | Owns |
| --- | --- |
| `mod.rs` | the route table and the layer order. It names handlers; it does not implement them. |
| `prelude.rs` | the shared vocabulary (axum, `serde_json`, `Arc`, `Path`, `ApiError`, `Shared`). Re-exports only — no new abstraction. |
| `guard.rs` | who a request is addressed to: the `Host`/`Origin` gate (finding S2), the extension-only CORS grant, the scheme allow-list. |
| `auth.rs` | the optional bearer token, `redacted_settings`, `security_summary`, and the pairing countdown. |
| `pairing.rs` | `POST /api/pair` — one browser hands one token to one engine. |
| `error.rs` | `ApiError`: a status and a message, the only error type a handler returns. |
| `handlers/system.rs` | health, state, system, logs, stats, native tools, update check. |
| `handlers/downloads.rs` | the collection: create, read, act, delete, import, export. |
| `handlers/ingest.rs` | the three input parsers (aria2, GetWort export, Metalink) — pure functions. |
| `handlers/settings.rs` | settings, free space, folder picker, open-in-file-manager. |
| `handlers/{history,dna,hosts,hf,video,mission,pipelines,lan,torrent,events,webhook}.rs` | one feature each. |
| `static_files.rs` | the embedded `web/dist` and its MIME/CSP headers. |
| `tests.rs` | the pure-function tests that used to sit at the bottom of `mod.rs`. |

### The rules the split follows

1. **A module owns the state it reads and the errors it returns.** A handler
   reaches `Shared` (the manager) and `ApiError`; it does not reach another
   handler.
2. **`mod.rs` only wires.** If a line in `mod.rs` is not a `route`, a `layer` or
   a `mod`, it does not belong there. Reviewing "what can this app do over
   HTTP" is now one screen.
3. **Layer order is load-bearing, and is commented as such.** The `Host`/`Origin`
   gate is added last so it is outermost: it runs before routing, before CORS,
   before the token check. A request for a foreign hostname never reaches a
   handler. Moving that `.layer()` inward would silently reopen S2.
4. **No behaviour change.** Same routes, same JSON, same status codes, same
   layer order. The 156 engine unit tests and 16 integration tests were the
   regression net; they were not edited to make the move pass.
5. **Adding a handler** = one function in the owning `handlers/*.rs`, one
   `pub(crate)` re-export if the file is new, one `.route(...)` line in
   `mod.rs`. Nothing else.

### What went wrong, and the rule it produced

The first attempt at this split (`9a9f1d4`) was cut by a script that removed
four blocks from `mod.rs` and re-emitted only one. Three functions and two
imports vanished; CI (`51996193668`) reported four errors. The repair was
`e402c0d`. The rule now: **after any scripted move, reconcile by name** — every
moved function must be counted once in its new file and once in the router,
before committing. The split script does that reconciliation and refuses to
write if the counts disagree; the second attempt moved 72 functions with zero
losses.

---

## 4. The SQLite plan (design, not code)

The JSON backend is correct but the wrong shape at scale: every save rewrites
the whole download list, and two processes cannot share it. SQLite replaces the
*implementation*, not the trait.

**Schema sketch**

```sql
CREATE TABLE meta      (key TEXT PRIMARY KEY, value TEXT NOT NULL);          -- schema_version, all_time_downloaded
CREATE TABLE settings  (key TEXT PRIMARY KEY, value TEXT NOT NULL);          -- one row per setting; secrets stay out
CREATE TABLE downloads (id TEXT PRIMARY KEY, url TEXT NOT NULL, position INTEGER NOT NULL,
                        created_ms INTEGER NOT NULL, json TEXT NOT NULL);     -- typed columns for what we query, JSON for the rest
CREATE TABLE history   (id TEXT PRIMARY KEY, finished_ms INTEGER NOT NULL, json TEXT NOT NULL);
CREATE TABLE dna       (id TEXT PRIMARY KEY, json TEXT NOT NULL);
CREATE TABLE hosts     (host TEXT PRIMARY KEY, sockets INTEGER NOT NULL);
```

**Transaction boundary.** One trait call = one transaction. `save_state` opens a
transaction, replaces the `downloads` rows and the `settings` rows, updates
`meta.all_time_downloaded`, and commits. There is no API for a partial save,
because a download list that reflects half an operation is the bug the atomic
rename prevents today.

**Concurrency.** `PRAGMA journal_mode=WAL`, `PRAGMA busy_timeout=5000`,
`PRAGMA synchronous=NORMAL`. One `rusqlite::Connection` behind the same
`Mutex<()>` write gate `JsonStore` already uses; readers use a second
connection. The trait's `Send + Sync` bound does not change.

**Secrets.** The token keeps its own file with mode `0600` in **both**
backends. It does not move into the database: a database is copied, backed up
and attached to bug reports, and a token file with an explicit permission is
easier to audit than a row inside a file the user is told to share. Same for
host tokens — they stay out of `state.json` today and out of the database after.

**Migration.** `meta.schema_version` starts at 1. A new version runs
`ALTER`/`CREATE` steps inside one transaction; a failure rolls back to the
previous version and the adapter reports `StoreError::Io`. The JSON → SQLite
step is a one-time import: read `state.json` through `JsonStore`, write through
`SqliteStore`, and keep the JSON file as `state.json.migrated-<ms>` rather than
deleting it. `GETWORT_DATA_DIR` points both backends at the same directory, so a
user can hold two builds side by side during the transition.

**Not done.** No `rusqlite` dependency is added yet: the sandbox cannot reach
crates.io (no TLS egress to the registry from here), so a dependency added
blindly cannot be compiled or tested in this session, and shipping an untested
persistence path is exactly the kind of change Stage 1 exists to prevent. The
adapter lands with the environment that can build and test it.

---

## 5. Verification ledger

Concrete, with IDs, so the claims can be checked rather than believed.

| Check | Command | Result |
| --- | --- | --- |
| Engine unit + integration tests | `cargo test` (CI, `Engine · tests`) | 156 unit + 16 integration, run `51988074324` green |
| Store tests | included above, `store.rs` | 7 tests (contract × 2 backends — state, history, DNA, hosts, token — concurrency, mode, quarantine) |
| Split boundaries | `engine/tests/engine.rs` | route table still registered, foreign `Host`/`Origin` refused before routing, download list survives a restart, a broken `state.json` does not stop startup |
| API regression after the split | same suite | run `51996686981` green, all jobs success |
| UI | `npx tsc -b --noEmit && npm run build && node test/smoke.mjs` | 18 passed, 0 failed |
| Extension harnesses | `node extension/test/*.test.mjs` | 145 passed, 0 failed |
| Workflow shell blocks | CI job `Workflows · every shell block parses` | success |

**Honest gaps.** No desktop app, installer, browser extension install or
Windows runtime was exercised in this environment (no display, no browser, no
Wine): those stay **Blocked**, and nothing in this stage is claimed as
runtime-verified beyond CI. A green build is not a working app; it is the
absence of the failures CI can see.

# Torrents — design, not code

The one capability Prism has that GetWort does not. This is a design note: no
`torrent.rs` exists, and nothing here has been compiled or run. It is written
so that the security decisions are taken **before** the first line of code,
because several of them are not reversible later.

Ground rule for this document: a torrent client is not "downloading with extra
steps". It opens a listening socket, joins a public network, writes file names
chosen by strangers, and talks to trackers chosen by the magnet link.

---

## 1. Scope

**In:** magnets and `.torrent` files, multi-file torrents, pause/resume, per-torrent
speed limits, sequential download for streaming, ratio and peer display.

**Out (deliberately):**

* **Seeding by default.** After a download finishes the torrent stops. Seeding is
  a separate opt-in with its own upload limit, because it turns the app into a
  distributor and changes the legal picture.
* **DHT on by default.** See §5.3.
* **Magnet links from the network.** Only a user gesture (paste, click, file) may
  add one — never a captured link from a page, and never an `onCompleteCommand`.

## 2. Crate

`librqbit` (Apache-2.0) — the same choice Prism made. Pure Rust, no daemon, embeds
as a library, supports DHT/trackers/magnet, and has its own HTTP API we do not
need. Alternative `transmission` via FFI is rejected: a C daemon in the TCB.

Cost: `librqbit` is a **large** dependency tree (`tokio`, `rustls`, `sha1`, …).
It must be added as an **optional** cargo feature (`features = ["torrent"]`) so
the default build does not grow, and so a broken or unmaintained release can be
dropped without touching the rest.

## 3. Layout

```
engine/src/torrent/
  mod.rs        session lifecycle, the only place that talks to librqbit
  add.rs        magnet/`.torrent` parsing and validation  (pure, testable)
  paths.rs      swarm-supplied file names -> safe absolute paths (pure, testable)
  limits.rs     per-torrent rate limits, connection caps
```

Everything that can be pure is pure, on purpose: `add.rs` and `paths.rs` are the
two places where a security bug is likely, and both can be tested without a
network, a swarm, or a running session.

## 4. Data model

Torrents do **not** reuse `types::Download`: the fields diverge (peers, ratio,
piece map, files) and merging them would make every existing download path carry
torrent state.

```rust
pub struct TorrentRecord {
    pub id: String,
    pub info_hash: String,          // 40 hex chars, lowercase
    pub name: String,               // from the swarm — display only, never a path
    pub dir: String,
    pub files: Vec<TorrentFile>,    // relative, already validated
    pub size: u64,
    pub downloaded: u64,
    pub uploaded: u64,
    pub status: TorrentStatus,      // Added|Checking|Downloading|Paused|Seeding|Completed|Failed
    pub ratio: f64,
    pub peers: u32,
    pub error: Option<String>,
}
```

Persisted beside the existing state, in its own file (`torrents.json`), written
through `store`'s durability path (fsync file + directory) rather than a second
home-grown writer.

## 5. Security decisions (the part that must be right first)

### 5.1 Swarm-supplied names are hostile input

A `.torrent` may contain `../../../../home/user/.ssh/authorized_keys` or
`C:\Windows\System32\drivers\etc\hosts` or a Windows reserved name.

`paths.rs` must, for **every** file entry, before any byte is written:

1. reject empty, absolute (`/`, `\`, `C:`), UNC (`\\`), and any component that is
   `.` or `..`;
2. reject components containing NUL, and any component longer than 255 bytes;
3. reject Windows-reserved device names (`CON`, `NUL`, `COM1`…) — settled after
   `trim_end_matches([' ', '.'])`, not before;
4. join to `dir`, then **re-verify** the result is still under `dir` using the
   same root-identity check the HTTP path uses — `starts_with(root)` is not one;
5. write through a directory handle opened relative to `dir` (`openat`-style on
   Linux), not through a path that can be swapped between check and write.

A torrent where **any** entry fails 1–4 is refused as a whole. No partial
extraction, no silent skip: a skipped file is a corrupted torrent the user will
not understand.

### 5.2 Trackers are an SSRF surface

Tracker URLs come from the magnet. They must go through the same HTTP client as
everything else — same user agent, same proxy setting, and **blocked from
loopback, link-local and RFC1918 addresses** when the user has not explicitly
allowed it. A magnet that points its tracker at `http://127.0.0.1:5178/` is an
attempt to make the engine call its own API.

### 5.3 One listening socket, off by default

librqbit wants to listen for incoming peers. That is a **new inbound surface** on
a product whose default posture is "loopback only":

* no listening socket unless the user enables it;
* when enabled, bind `0.0.0.0` only if `allow_lan` is already on — and `allow_lan`
  is itself blocked until TLS (`O-3`), so in practice: DHT and incoming peers
  stay disabled until that decision is taken;
* outbound-only torrenting (trackers + peers we connect to) works without any
  listener, which is enough to download.

### 5.4 No execution

No new `Command::new`. Torrent files are written, never opened. If a
`onCompleteCommand` is configured it runs under the existing rules unchanged, so
`B-04` gains no site.

### 5.5 Resource limits

Global caps enforced before the session is created: max active torrents,
max connections per torrent, max download rate, and a minimum free disk check
reusing `min_free_disk` — a torrent's size is known up front, so the check can
happen **before** anything is allocated.

## 6. API

```
GET    /api/torrents                 list
POST   /api/torrents                 { magnet } or { file: base64/plain .torrent }
POST   /api/torrents/:id/action      pause | resume | verify | remove | remove-with-data
GET    /api/torrents/:id             detail: files, peers, piece map
```

Every route is behind the same authz gate as `/api/downloads`, and
`remove-with-data` requires the same care as removing a download's file: it
deletes only paths that §5.1 produced and that still resolve under `dir`.

## 7. Phases and acceptance

| Phase | Deliverable | Accepted when |
|---|---|---|
| 1 | `paths.rs` + `add.rs`, no network | table of hostile names from §5.1 all refused; fuzz corpus clean; no session code yet |
| 2 | add a `.torrent`, download outbound-only, no DHT | single-file torrent completes; state file survives a kill -9 and resumes |
| 3 | magnets via trackers | magnet resolves; SSRF probe against `127.0.0.1` refused |
| 4 | multi-file + §5.1 end-to-end | traversal attempts refused at add time **and** at write time |
| 5 | UI: list, pause, per-torrent limits | — |

Phase 1 is pure and testable today. Phases 2+ need a compiling build loop — the
same one this repository is currently missing.

---

**Status:** design only. No module, no dependency, no feature flag yet. Written
after comparing with `FortoGraphy/prism-download-manager` (MIT), whose torrent
layer is `librqbit` behind `prism-core::torrent`.

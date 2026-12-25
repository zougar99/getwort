# BitTorrent, in another language

The gap the comparison table names — Prism's `crates/prism-torrent`, 1215 lines
over `librqbit` — is not closed here by writing Rust. It is closed by delegating:

```
engine (Rust)  ──spawn──▶  node sidecar/torrent.mjs  ──torrent-stream──▶  swarm
      ▲                              │
      └──── one JSON line per event ─┘
```

```console
$ getwort torrent "magnet:?xt=urn:btih:…" --dir ~/Downloads
{ "started": true, "magnet": true }

$ getwort torrent status
{
  "running": true, "name": "some.iso", "pieces": 40, "totalPieces": 812,
  "bytes": 8123456, "totalBytes": 2147483648, "percent": 4.9, "node": true
}

$ getwort torrent stop
```

## Why another language

`librqbit` is not in `Cargo.lock`. `cargo add` rewrites `Cargo.toml` **and**
`Cargo.lock`, and CI builds with `--locked`, which refuses a lock file that does
not match the manifests. This workspace has no compiler to regenerate that lock,
and hand-writing it is not possible: the crate brings its own tree of transitive
dependencies with checksums.

So the protocol runs where a library already exists. The alternative — write
BitTorrent from the wire up — is weeks, not a commit, and every part of it
(peer wire protocol, DHT, trackers, piece verification) would be code nobody
reviewed.

## What the two halves agree on

Four line shapes, and nothing else on the sidecar's stdout:

| Line | Meaning |
|---|---|
| `{"type":"ready","name":…,"pieces":N,"bytes":N,"files":[…]}` | metadata arrived |
| `{"type":"progress","pieces":n,"total":N,"bytes":n}` | a piece landed |
| `{"type":"done","bytes":N}` | the swarm went quiet |
| `{"type":"error","message":"…"}` | give up, with the reason |

`engine/src/torrent.rs` parses exactly these. A fifth shape is ignored, and a
malformed line is ignored; both are tested, so a sidecar that changes its output
fails `cargo test` instead of going silent.

## What this needs, and what it does not

* **Node.js on the machine.** Not bundled. `--doctor` prints which node it found
  and whether `sidecar/torrent.mjs` is reachable, before a magnet link is tried.
* **`npm install` in `sidecar/`** once, for `torrent-stream` (109 packages, no
  native builds — `webtorrent` was tried first and its WebRTC dependency failed
  to build here, which is why the smaller library is used).
* **The magnet is data.** The program is fixed (`node`), its path comes from
  `GETWORT_NODE` or the ordinary name, and neither comes from the link (B-01).
* **`stop` kills the sidecar.** Pieces already written stay on disk; torrents are
  resumable by design, but this does not verify them afterwards the way the HTTP
  path verifies a checksum.

## What was actually run here

```
node sidecar/torrent.mjs                       → usage error, exit 2      (ran)
node sidecar/torrent.mjs "magnet:?xt=urn:btih:0123…" /tmp/bt-test
                                               → silent for 12 s, no crash (ran)
cargo test -p getwort-engine torrent            → 5 tests                  (CI)
```

A well-formed magnet with no peers produces nothing, which is the correct
behaviour and also the honest limit of this sandbox: **no torrent has ever
finished here.** The shapes and the parsing are proven; the swarm is not.

## What it would take to remove the sidecar

`cargo add librqbit --features torrent` in an environment with a compiler, then a
module that maps a magnet to `Session::add_torrent` and reports progress into the
same queue as everything else. That is the real version; this is the one that
runs today.

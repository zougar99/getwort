# MZ1 Hybrid Download Acceleration — technical audit and design

**Status: proposal, with phases 0 and 1 built.** No download path was changed and
there is no coordinator and no setting. What *does* exist is `mz1-bench`, a separate binary in
`engine/src/bin/mz1-bench.rs`: phase 0 measures both machines (§7.1), phase 1 adds
a relay agent and the PC side that drives it (§7.2). It opens its own requests and
never touches the download path; the engine never calls it.

This document is the audit that has to come *before* more code: what the idea is,
whether it can actually be faster, how it fits the engine that exists today, and
the benchmark that has to pass before anyone writes a coordinator.

The proposal: a **Coordinator** in the GetWort engine splits a file into segments
and hands some of them to a **local worker** (your PC) and some to a **remote
worker** (a VPS), which fetch their ranges directly from the origin — no proxy —
and the coordinator assembles and verifies the result.

That shape is sound and it is implementable. Two things in it need to be sharpened
before it is worth building: the gain only exists in one of the three bandwidth
regimes, and there is a much simpler design that reaches the same speed for a
static file.

## 1. The honest bandwidth model

Let

- `B_link` — your downlink (what the ISP sells you), roughly constant
- `B_origin_pc` — what the origin actually gives your PC (per-connection caps,
  geo distance, QoS to your ASN, congestion at the CDN edge)
- `B_origin_vps` — what the same origin gives the VPS
- `B_vps_uplink` — what the VPS can send to you
- `R` — file size

**Direct download:** `T_direct = R / min(B_link, B_origin_pc)`

**Hybrid:** both legs share your last mile, so the file still arrives through
`B_link`:

```
PC side receives:   min(B_link, B_origin_pc) + min(B_link_remaining, B_origin_vps_to_pc)
                    where B_origin_vps_to_pc = min(B_vps_uplink, B_origin_vps)
ceiling:            min(B_link, B_origin_pc + B_vps_uplink_effective)
```

So there are three regimes, and only the second one gains anything:

| Regime | Condition | Result |
|---|---|---|
| **Last mile is the bottleneck** | `B_origin_pc ≈ B_link` (fast origin, slow line) | **No gain.** The VPS's bytes queue behind the same pipe. You pay egress and get the same file a few seconds later. |
| **Origin is the bottleneck** | `B_origin_pc ≪ B_link` and `B_vps_uplink ≳ B_link − B_origin_pc` | **Real gain**, up to `B_link / B_origin_pc`. This is the case the design is for: per-connection caps, per-IP throttles, distant or congested origins. |
| **Both are wide** | `B_origin_pc ≈ B_link ≈ B_vps_uplink` | Gain bounded by `B_link`; the VPS contributes ~0 for a *static* file (see §2). |

The proposal's §4 says this correctly. The consequence for engineering is that
**the feature is worth exactly `min(1, (B_origin_pc + B_vps_effective)/B_link) −
B_origin_pc/B_link`**, which is zero on a fast origin. A coordinator shipped
without measuring that ratio on the user's own link will look like a bug half the
time.

## 2. Two designs that reach the same place

| | **A. Relay** (VPS fetches whole file, PC pulls it) | **B. Split coordinator** (the proposal) |
|---|---|---|
| Speed on a source-throttled origin | `T ≈ max(R/B_origin_vps, R/B_link)` — the win | same, asymptotically |
| Speed on a link-throttled origin | no change (correctly) | no change |
| Coordination | none: one job, one download, one transfer | segment leases, per-segment hashes, assembly |
| VPS disk | `R` bytes needed | none |
| VPS egress | `R` bytes | `R_pc_share` bytes |
| Duplicate bytes fetched | none | possibly some (retries, leases, validator drift) |
| Resume after a crash | trivially (two independent downloads) | per-segment state, on two machines |
| Time to first byte on the PC | after the VPS finishes (or stream while it fetches) | immediately |
| Failure modes | VPS disk full, VPS eviction | everything in A, plus coordination |

Read the table honestly: for a **static file** relay and split are the same
download in a different order, and the relay is a few hundred lines instead of a
few thousand. The split design earns its complexity in exactly two cases:

1. **You cannot store the file twice** (VPS disk is small or expensive) — split
   streams segments straight through.
2. **Not one remote machine, but many** (multi-VPS, the proposal's §5 last step):
   at that point "fetch and forward" no longer fits through one uplink, and the
   segment view is the only one that scales.

Recommendation: **build the relay first as the reference implementation of the
speed claim** (it proves the origin really gives the VPS more than it gives you),
then decide whether the split coordinator is worth it on the merits, with the
multi-VPS case as the target.

## 3. Capability check (must pass before any byte is requested)

The proposal lists the right checks. Sharpened, in the order a coordinator would
run them, all of which are cheap HEAD/GET probes:

| # | Check | Pass condition | Fail → |
|---|---|---|---|
| 1 | `Range` support | `HEAD` → `Accept-Ranges: bytes`, or a `GET bytes=0-0` → `206` | fall back, no distribution |
| 2 | `Content-Range` honesty | the returned `bytes a-b/R` matches what was asked, and `R` agrees across the PC and the VPS | fall back |
| 3 | Validator | `ETag` (strong) or `Last-Modified` present, and **identical on both machines** | fall back — this is the one that bites |
| 4 | Per-client URL | the URL is not bound to a session cookie / signed token / client IP (`?Expires=`, `X-Amz-Signature`, `?token=`) | fall back: only the PC can fetch it |
| 5 | `Content-Encoding` | no `Content-Encoding: gzip/br` on the ranged response (an encoding makes byte offsets meaningless and can differ per `Accept-Encoding`) | fall back |
| 6 | Size floor | `R ≥ 4 × MIN_SEGMENT` (`engine/src/job.rs`, `MIN_SEGMENT = 512 KiB`), else the coordination costs more than the file | direct |
| 7 | Reachability from the agent | the agent completes check 1 from *its* side too (geo-blocked, captive portal, IPv6-only origin) | fall back |
| 8 | Budget | the sum of assigned agents' sockets stays inside the per-host budget (§5.1) | allocate fewer |

Rules that make the fallback safe rather than lossy:

- Checks 1–3 run **before** any segment is assigned. A failure means "download
  it the way it works today", never "download part of it and hope".
- Every ranged request from an agent carries `If-Range: <validator>`; a `200`
  answer instead of `206` means the file changed → the agent aborts the segment,
  reports it, and the coordinator restarts or falls back. GetWort already does
  this locally (`job.rs` sends `If-Range` at `record.etag`).
- Assembly is verified per segment (hash of the bytes) **and** over the whole file
  (existing `hash_file` + checksum verification), in that order, so a corrupted
  segment is named before the file is renamed.

## 4. Wire protocol sketch (the part that decides whether it is safe)

Line-delimited JSON over TLS (mutual token) or over an SSH tunnel; no new port
needs to be opened publicly if the agent dials *out* to nothing and the
coordinator dials *in* — pick one and document it. Sketch:

```jsonc
// coordinator → agent (HTTP: GET /job, Authorization: Bearer <agent token>)
{ "job": "j_7f3a", "url": "https://…/file.iso",
  "validator": { "etag": "\"abc123\"", "lastModified": null },
  "size": 4865392640, "segment": { "id": 4, "start": 2405181440, "end": 2986344448 },
  "lease": 120000, "sha256": null }

// agent → coordinator (streaming body, or POST when the segment is done)
{ "job": "j_7f3a", "segment": 4, "received": 581160008, "sha256": "…",
  "status": "complete" }   // complete | aborted | changed-validator | refused (429)

// coordinator → agent
{ "job": "j_7f3a", "segment": 4, "status": "accepted" }   // or "takeover" → another agent
```

Invariants the implementation must hold:

- **Idempotent leases.** A lease expires (say 120 s without progress); the
  coordinator may re-issue the same segment to another agent, so the receiving
  side must overwrite, not append twice. `(job, segmentId, offset)` is the key.
- **Progress is the agent's responsibility**, not a heartbeat: an agent that has
  received `n` bytes says so, and the coordinator moves its `pos` — this is the
  same `segments[].pos` the engine already persists in `state.json`.
- **The coordinator never becomes an open proxy.** A job names one URL, signed by
  the coordinator, and the agent refuses anything outside `http(s)`, anything on
  loopback/private ranges, and anything whose host is not the one the job names.
  Otherwise a stolen agent token is an SSRF anycast — the same reason the engine
  binds `127.0.0.1` unless `allowLan` is on (`config.rs` / `lib.rs`).
- **Both sides hash.** The agent hashes each segment; the coordinator verifies
  before writing it into the part file, and again over the whole file at the end.
  A mismatch is a re-run of that segment, not a corrupted ISO.
- **Bytes on the PC's side are counted once**, in the same `add_finished_bytes`
  path, so statistics and the disk guard stay honest.

## 5. What the engine already has (and the four places it would fight us)

Existing, reusable:

| Asset | Where | Why it matters |
|---|---|---|
| Segment planner + work stealing | `job.rs::plan_segments`, `claim_from` | the exact algorithm the coordinator needs, `MIN_SEGMENT = 512 KiB` floor included |
| Per-segment position, persisted | `Download.segments[].pos` in `state.json` (`store.rs`) | resume across restarts per segment already exists |
| Validator handling | `job.rs` (`If-Range` from `etag` / `last_modified`) | the "same file" guard is half-written |
| Per-host budget + AIMD | `hosts.rs` (`acquire`, `record_success`, `park`, `learn`) | the cap that must be *shared* with the agents (§5.1) |
| Checksums | `job.rs::hash_file`, `Download.checksum/verified` | per-segment and whole-file verification |
| Events | `/api/events` SSE | a `segment`/`agent` event fits without new plumbing |
| Loopback-by-default | `config.rs::allow_lan`, token + pairing | the security posture the agent mode must inherit |

The four collisions:

1. **Per-host budget becomes a distributed object.** Each agent opens sockets to
   the *same* host; three agents with 8 connections each is 24 sockets to an
   origin that already told us "not more than 8". Either the coordinator divides
   `maxPerHost` across agents (a *global* budget, not a per-process one), or the
   total is silently violated — which is exactly the behaviour `hosts.rs` exists
   to prevent. This is the single biggest design constraint, and it argues for
   few, large segments rather than many parallel ones.
2. **Validator drift.** Two machines hitting the same URL at different times can
   get different bytes if the origin is behind a CDN that shards by geography and
   the object is mutable. `If-Range` catches it per segment; the capability check
   catches it early. Neither can prevent an origin that lies (`ETag` reused for
   different content), which is why the whole-file hash stays mandatory.
3. **Statistics and the disk guard.** Bytes fetched on the VPS are *not* the PC's
   download; counting them inflates `all_time`, and counting only PC bytes makes
   the speed readout disagree with the wall clock. Decide one definition and put
   it in the API: *received by this machine*.
4. **The `.part` file is single-writer today.** `finish` assumes the local job
   wrote every byte; assembly from remote segments either writes through the same
   append path under a lock, or (cleaner) assembles into a second file and
   renames, so a crash never leaves a half-written part file that resume trusts.

## 6. The benchmark that decides whether to build it

Nothing in §1 is worth believing without numbers from *your* link. Same file, same
origin, same hour, alternating runs so the network does not drift between arms:

| Arm | What it measures |
|---|---|
| 1. Direct | `T_direct`, `B_origin_pc` |
| 2. VPS fetch only | `B_origin_vps` (does the origin even give the VPS more?) |
| 3. Relay | `T_relay` (whole file on the VPS, then pull) — `mz1-bench relay`, §7.2 |
| 4. Hybrid split | `T_hybrid` |
| 5. Two agents + PC | does the curve keep going up, or flatten? |

Protocol: 5 repetitions per arm, 3 files (1 GiB, 8 GiB, 40 GiB), start each arm
cold, and log per-second throughput, retries, HTTP statuses, bytes fetched (not
just bytes received), VPS CPU, and the VPS egress counter.

Recorded per run: `T`, `B_wall` (= `R/T`), bytes fetched / bytes received,
duplicate bytes, per-segment retries, validator changes, errors, and cost
(`egress GB × $/GB`, `hours × $/h`).

Pass/fail, decided before the first run:

| Gate | Condition |
|---|---|
| **G0 — capability** | checks 1–3 in §3 pass on the test origin, and validator is identical from both machines |
| **G1 — the origin is actually throttling us** | `B_origin_pc < 0.6 × B_link` (otherwise there is nothing to win and the project stops here) |
| **G2 — the VPS gets more** | `B_origin_vps ≥ 1.5 × B_origin_pc` |
| **G3 — the hybrid really is faster** | `T_hybrid ≤ 0.75 × T_direct` on the throttled origin |
| **G4 — it does not hurt where it cannot help** | on a link-bound origin, `T_hybrid ≤ 1.05 × T_direct` (the fallback must fire) |
| **G5 — no corruption, ever** | 100/100 assembled files hash-identical to the direct download, including 10 runs with the network killed mid-segment |
| **G6 — the price is sane** | cost per GiB of improvement stated in dollars; if the VPS costs more than the time it saves is worth, say so and stop |

Only G1–G3 green justifies the coordinator work. G5 is not optional: a speedup
that produces one corrupted file is a regression.

## 7. Phases, with gates between them

| Phase | Deliverable | Gate to continue |
|---|---|---|
| 0 | **shipped** — `mz1-bench` (`engine/src/bin/mz1-bench.rs`): capability checks, per-machine throughput, and `compare` for gates G1–G6. One binary, no agent, no engine change. See §7.1 | G1 + G2 |
| 1 | **shipped** — relay: the agent fetches one file, hashes it, serves it back with Range; the PC pulls it and compares hashes. `mz1-bench agent` + `mz1-bench relay` (§7.2) | G3 + G5 |
| 2 | Coordinator: segment leases, per-segment hashes, assembly into a second file, fallback paths | G4 + G5 |
| 3 | Integration: `Settings → Agents` (endpoint, token, role), `GET /api/agents`, an `agent` badge on the download row, the per-host budget division | tests + docs |
| 4 | Multi-agent scheduling (pick agents by measured throughput, drop the slow one mid-run) | G3 improves ≥ 10 % over phase 2 |

Effort, honestly: relay is ~400 lines plus tests; the coordinator is the expensive
part (2–3 weeks of careful work: leases, resume, validator drift, assembly
atomicity), and phase 4 is scheduling policy on top. None of it touches the
existing segmented downloader, which stays the default path.

### 7.1 Phase 0 is built: `mz1-bench`

```bash
cargo build --release --bin mz1-bench      # one extra binary, no new dependency

# 1. on the PC — capability checks + what the origin gives this machine
target/release/mz1-bench check https://origin/big.iso
target/release/mz1-bench measure https://origin/big.iso \
    --link-mbps 100 --role pc --write pc.json

# 2. on the VPS, same URL, same minute (over SSH — no agent, no port)
target/release/mz1-bench measure https://origin/big.iso --role vps --write vps.json

# 3. back on the PC — the verdict
target/release/mz1-bench compare --local pc.json --remote vps.json \
    --link-mbps 100 --vps-uplink-mbps 1000 --egress-usd-per-gb 0.01
```

What it does:

| Command | Output |
|---|---|
| `check` | checks 1–8 of §3 as a table plus JSON: `pass`, `fail`, `warn` (or `manual` for the two that only the VPS can answer: reachability from the agent, and the budget rule) |
| `measure` | best steady throughput over `--reps` runs of `--bytes` with `--connections` parallel ranges, after dropping the first second of ramp-up |
| `compare` | the three forecast times (direct / relay / hybrid), the gain, the remote byte share, the egress cost and minutes saved, validator/size agreement between the two machines, and gates G1–G6 with a go/no-go verdict |

Three things in the tool are deliberate:

1. **The baseline is GetWort's own downloader, not `curl`**: `--connections`
   defaults to 8. If a multi-connection download already saturates your link,
   there is nothing left for a VPS to add, and that is the most common reason the
   idea dies.
2. **It refuses to fake a measurement**: asking for 8 connections against an
   origin that ignores `Range` would pull the whole file eight times, so the tool
   stops and says so. A server that answers `200` to a ranged request has its
   stream cut at the byte budget.
3. **It compares validators across machines** before trusting either number: two
   different `ETag`s mean the two machines did not measure the same file, and the
   verdict is `no-go` regardless of the speed.

The forecast is a linear model of §1: it assumes a perfect split with no
coordination loss. Treat G3 as an upper bound — the real number needs arms 3 and 4,
which now exist (§7.2).

### 7.2 Phase 1 is built: the relay agent

```bash
# on the VPS
target/release/mz1-bench agent --dir /srv/relay --token "$(openssl rand -hex 16)" \
    --bind 0.0.0.0 --port 5199 --max-bytes 64GiB

# on the PC (same URL). --direct measures the baseline in the same run.
target/release/mz1-bench relay https://origin/big.iso \
    --agent http://vps.example:5199 --token <same token> \
    --direct --bytes 256MiB --link-mbps 100
```

The agent is an `axum` server in the same binary with four routes, all behind the
bearer token it printed at startup:

| Route | What it does |
|---|---|
| `GET /health` | version, job count, the directory, the max-bytes ceiling |
| `POST /job {url, expectedSize?}` | accepts a job, returns `202` and an id; the fetch starts immediately |
| `GET /job/:id` | `{state, bytes, total, etag, sha256, error, startedAt, finishedAt}` |
| `DELETE /job/:id` | removes the file and the entry |
| `GET /job/:id/data` | the finished file: `200`, or a single `206` with `Content-Range` + `Accept-Ranges`, and the sha256 as `ETag` |

The PC side (`relay`) then does what phase 0 did, against the agent instead of the
origin: it creates the job, polls with progress, and measures the pull **through
the same `measure_once` code** — so the agent is just another URL to GetWort's
model, and a range-capable one.

What the run prints:

```
  agent fetch  4.00 GiB in 1m 36s → 44.7 MB/s   (B_origin_vps)
  pull         4.00 GiB in 1m 03s → 68.1 MB/s   (1 connection)
  relay total  2m 39s   (fetch then pull, sequential — phase 1)
  pipelined    1m 36s   (the floor a coordinator could reach — phase 2)
  direct       3m 48s at 18.8 MB/s (measured now)
  gain         +30% sequential, +58% pipelined
  sha256       4a2b·9f0d — verified, identical to what the agent fetched
  gates: G3 pass, G5 pass
```

The honest details of this implementation:

1. **The sequential relay is what phase 1 is.** Fetching on the VPS and pulling
   afterwards is `T = fetch + pull`; the *pipelined* line (`max(fetch, pull)`) is
   the floor a coordinator would reach, printed so the next phase has a target,
   not a claim.
2. **Verification is free when the file is small.** If the file fits in `--bytes`
   the pull runs on one connection, covers the whole file, hashes the bytes as
   they arrive, and compares that with the agent's hash — G5 without a second
   pass. Above that budget the pull is a multi-connection measurement and the
   verdict is `manual`, because a multi-connection digest is meaningless (the
   segments arrive out of order).
3. **An agent is not a proxy.** `POST /job` accepts only `http(s)`, refuses
   loopback and link-local hosts unless `--allow-loopback` is given, enforces
   `--max-bytes` twice (on the header and while streaming, deleting the part file
   when it trips), and binds `127.0.0.1` unless you say otherwise. The token is
   generated for you when you do not pass one.
4. **The disk is not a leak.** A verified job is deleted from the agent after the
   comparison; `--keep` (or a failed verification) leaves it, and the URL is
   printed so it can be deleted by hand.

Tests (in the binary): a full HTTP round trip — `401` without the token, fetch,
`state: ready`, the agent's sha256 equal to the hash of the pulled bytes, a
`206 bytes=100-199` that matches the slice, `DELETE` that empties the registry —
plus a `--max-bytes` refusal and the hash/hex vectors. CI green on `01196c5`.

## 8. What I would not do

- **Not a proxy.** The proposal is right to insist on this: a SOCKS/HTTP proxy in
  front of the origin adds a hop, breaks `Range` assumptions, and turns the VPS
  into an open relay. The agent fetches the origin directly.
- **Not "sum the speeds" in the UI.** Showing `PC 20 + VPS 80 = 100 Mbps` while
  the file lands at 20 Mbps is the fastest way to lose the user's trust. Show
  *received by this machine*, and show the origin-side split separately.
- **Not silently, and not by default.** An agent is a setting with an explicit
  token; a download that leaves the machine goes through a capability check and a
  cost line, and its row says so.
- **Not multi-VPS before single-VPS works.** The proposal puts multi-VPS after the
  proof, which is the right order.

## 9. Copy-paste brief for an external audit (Arena AI or a reviewer)

> **Task:** audit the *MZ1 Hybrid Download Acceleration* proposal against the
> GetWort repository (`zougar99/getwort`, Rust engine in `engine/`, React UI in
> `web/`, Tauri shell in `src-tauri/`). **Do not change engine code.** Deliver a
> design document plus a feasibility report.
>
> **Read first:** `docs/HYBRID.md` (this file), `docs/ARCHITECTURE.md` §2.2
> (segmentation), §2.5c (per-host limits), §3.3–3.5 (extension bridge, native
> host), `engine/src/job.rs` (planner, `If-Range`, `finish`), `engine/src/hosts.rs`
> (budget + AIMD), `engine/src/store.rs` (what survives a restart).
>
> **Answer these, in this order:**
> 1. Given `B_link`, `B_origin_pc`, `B_origin_vps`, `B_vps_uplink`, derive the
>    exact condition under which a hybrid download is faster, and the condition
>    under which a *relay* is indistinguishable from it. Where does the derived
>    model disagree with §1 here?
> 2. Which of the eight capability checks in §3 are sufficient to guarantee that
>    the assembled file is byte-identical to a direct download? Name the origin
>    behaviours that pass all eight and still produce a corrupt file.
> 3. Specify the coordinator↔agent protocol: job/lease/segment messages, expiry,
>    takeover, idempotency keys, and what happens when the validator changes
>    mid-flight. Prove (or disprove) that a segment can never be written twice.
> 4. How does the per-host connection budget stay coherent when N agents fetch
>    from the same origin? Give the allocation rule and show it cannot exceed
>    `maxPerHost` in aggregate.
> 5. Propose the benchmark harness for §6 (tooling, what to log, how to alternate
>    arms, how to handle network drift), and the minimum evidence that would
>    convince a sceptical reviewer.
> 6. Estimate effort per phase (§7) and name the three things most likely to make
>    the project fail.
>
> **Deliverables:** the design doc (protocol, state machine, failure matrix,
> security model), the benchmark harness design, and a go/no-go recommendation
> keyed to gates G1–G6. **Non-goals:** implementing the coordinator, touching the
> existing download path, or any UI work.

---

*Written from the code as it stands at 1.4.0. The only code that came out of it is
the additive `mz1-bench` binary (phase 0); no engine module, UI file or extension
file was modified for it or for this document.*

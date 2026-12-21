# GetWort as a download intelligence platform

A download manager answers *"how fast is it going?"*. A platform answers three
more questions without opening a terminal:

| Question | Where GetWort answers it |
|---|---|
| What is true about this file *now*? | **File DNA** — path, size, source, hash, verdict |
| What should happen to it? | **AutoPilot** — pipelines with explicit steps |
| What is happening at all? | **Mission Control** — one aggregate screen |

This document is the map of that idea: what ships today, what is next, and — the
question that came with it — whether the platform needs its own file and
operation management layer.

## 1. The three layers

Nothing here is a second application. The platform is one engine with three
layers, each of which is ordinary code you can read:

1. **Facts** — `dna.json` (what each finished file is), `history.json` (what
   happened), `state.json` (what the machine is set up to do), plus the live
   `Shared` state (queue, hosts, limiters, disk).
2. **Actions** — the same operations the UI already uses: add, pause, resume,
   retry, limit, move, extract, verify, notify, command. AutoPilot is a
   *scheduler of those operations*, not a new executor.
3. **Views** — Mission Control (aggregate), Statistics (history), Finished (the
   list with DNA chips), Settings → Automation (pipelines). A view never owns
   state; it reads `/api/*` and refreshes.

The rule that keeps it honest: **facts are stored, views are computed, actions
are explicit**. Mission Control has no buttons that change the queue; a pipeline
records every step it took, in order, so a surprise is explainable afterwards.

## 2. The eight ideas and where they stand

| # | Idea | Status | Where |
|---|---|---|---|
| 1 | Download Mission Control | **shipped 1.4.0** | `web/src/components/MissionControl.tsx`, `GET /api/mission` |
| 2 | File DNA | **shipped 1.4.0** | `engine/src/dna.rs`, `GET /api/dna`, `POST /api/dna/verify` |
| 3 | AutoPilot Studio | **shipped 1.4.0** | `engine/src/pilot.rs`, `web/src/components/AutoPilotCard.tsx` |
| 4 | Storage Galaxy | next (view over DNA + disk) | — |
| 5 | Network Radar | partly (Link radar is client-side samples) | `MissionControl.tsx` |
| 6 | Extension Universe (plugin types + permissions) | not started | — |
| 7 | Time Machine (timeline, restore, review changes) | not started | `history.json` + `versions` in DNA are the seed |
| 8 | Natural language control with approval | not started | builds on AutoPilot steps |
| — | Download compare | not started | DNA has the hashes to compare |
| — | Smart storage migration | not started | AutoPilot `move` is the primitive |
| — | Portable workspace | not started | `import/export` + `state.json` are the seed |
| — | Timeline replay | not started | `history.json` |
| — | Privacy center | partly | Settings → Browser integration (pairing, token, native host) |
| — | Resource governor | partly | global/per-host/per-download limits, AIMD |
| — | Multi-engine hub | not started | — |
| — | Video & audio pages (yt-dlp as a lookup tool) | **shipped 1.5.0** | `engine/src/video.rs`, `GET /api/video`, `POST /api/video/add`, `getwort video` |
| — | MCP server for agents (`getwort mcp`) | **shipped 1.5.0** | `engine/src/mcp.rs`, [`docs/AGENTS.md`](AGENTS.md) |
| — | Hugging Face models by name/link | **shipped 1.5.0** | `engine/src/hf.rs`, `GET /api/hf`, `POST /api/hf/add`, `getwort hf` |
| — | Remembered per-host limits | **shipped 1.5.0** | `engine/src/hosts.rs` (`hosts.json`), `HostLimits::restore` |
| — | Recovery simulator | not started | crash-safe parts + `*.getwort.part` cleanup |

Ideas that must **not** be re-implemented, because they already exist under
different names: the Scheduler (night window), the Command Palette (`Ctrl+K`),
Watchers (RSS/page crawler), Packagizer (rules). New features point at those
instead of growing a second copy.

## 3. The question: does the platform need its own file/operation management?

**Short answer: it already has one — and adding a second would be the mistake.**

A download intelligence platform needs *one* registry of files and *one* place
where a file can be moved to. GetWort has both:

- **The registry** is the download list plus `history.json` plus `dna.json`,
  keyed by the download id. That id is the join key: a row in the Finished page,
  its DNA verdict and its AutoPilot runs all line up on it.
- **The operation** is `Shared::relocate_download` (record + DNA + event) with
  `pilot::run`'s `Target {dir, name}` as the only thing that can change a path.

What the list above *does* need is not a new subsystem but three rules, which
this round started enforcing:

1. **One id, everywhere.** Any new view joins on the download id; no view invents
   its own index into the filesystem. (`dna.json`, `history.json`, runs and the
   queue all carry it.)
2. **Every path change goes through one function.** A pipeline that renames or
   moves calls `relocate_download`, which updates the record, the DNA entry, the
   `.part` path and emits an event. Anything that moves a file on its own would
   quietly desynchronise three stores — so nothing does.
3. **Facts are append-only or capped, never silently rewritten.** History is a
   capped log; DNA keeps `versions` instead of forgetting that bytes changed;
   runs are a feed. "What changed?" is answerable later, which is the whole
   point of a Time Machine.

The moment a *second* file manager would be justified is when the platform has to
manage files GetWort did **not** download (a real library index, tags, watch
folders over existing media). That is a `Library` feature, not an operation
feature, and it should be a new `library.rs` with its own storage — not a rewrite
of the download list. Nothing in the MZ1 list requires it yet; Storage Galaxy and
Download Compare are both queries over DNA.

## 4. What "done" looks like for the rest

Ordered by cost, once the three shipped pieces have been used for a week:

1. **Download Compare** (small) — pick two DNA entries, diff hash/size/host, and
   say "identical bytes" when the sha256 matches. Pure UI over `/api/dna`.
2. **Storage Galaxy** (medium) — a treemap of `downloadDir` from DNA entries
   grouped by folder and category, with the disk guard drawn on top. Needs one
   engine walk, no schema change.
3. **Network Radar proper** (medium) — keep a ring of speed samples in the engine
   (2 minute and 1 hour resolutions) so outages survive a reload and the AIMD
   loop can cite them.
4. **Time Machine** (large) — `history.json` already has the timeline; the missing
   half is a *restore* operation (re-add a download from a finished entry) and the
   DNA `versions` list rendered as "this file changed on 12 March".
5. **Extension Universe** (large) — the honest version is a `providers/` folder
   with a manifest that declares its permissions, and a Settings card that shows
   them before enabling. Anything less is just a longer list of hooks.
6. **Hybrid acceleration / multi-engine** (proposal, benchmarked first) —
   `docs/HYBRID.md` audits the "PC + VPS workers, coordinator assembles the
   segments" idea against this engine: the gain exists only when the origin — not
   your last mile — is the bottleneck, a simple relay reaches the same speed for a
   static file, and the per-host budget has to become a shared object. Gates G1–G6
   in that document decide whether it is worth building. No code yet.
7. **Natural language control** (large, last) — parse into AutoPilot steps, show
   the plan, require an explicit approval, then run it through the existing
   executor. Never a second codepath.

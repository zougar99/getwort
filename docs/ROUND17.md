# Round 17 — MZ1 platform ideas (Mission Control, File DNA, AutoPilot)

Picked from the user's list: the three they flagged as strongest, implemented for
real (code + tests + docs + screenshots), not as mockups.

## Engine
- [x] `engine/src/dna.rs` — File DNA ledger (`dna.json`): per finished file id,
      path, size, sha256, state (unknown/ok/changed/missing), versions, checkedAt;
      `record()`, `verify()` (hash + size on disk), `summary()`.
- [x] `engine/src/pilot.rs` — AutoPilot pipelines: match on extensions/hosts/min
      size, ordered steps (`verify`, `rename`, `move`, `extract`, `notify`,
      `command`), run log ring buffer, `matches()`, `run()`.
- [x] `types.rs`: `Settings.pipelines: Vec<Pipeline>` (persisted in state.json).
- [x] `manager.rs`: `finish_download` records DNA + fires matching pipelines on a
      detached thread; helpers for move/rename record updates.
- [x] `api.rs`: `GET /api/dna`, `POST /api/dna/verify`, `GET /api/mission`,
      `GET /api/pipelines`, `POST /api/pipelines/run`, `GET /api/pipelines/runs`.

## Web
- [x] `MissionControl.tsx` + sidebar entry: queue counts, live speed dial, host
      constellation, disk guard, today/session/all-time, alerts, DNA + pilot chips.
- [x] Finished page: DNA chip per file (state + first 8 hex) and a Verify action.
- [x] Settings → Automation: AutoPilot Studio card (templates, enable, steps
      chips, run-now, recent runs).

## Docs
- [x] `docs/PLATFORM.md` — the platform map: three layers, the eight MZ1 ideas
      with status, and the answer to "does it need its own file/operation
      management?" (one registry keyed by download id, one path-changing
      function, append-only facts — a second file manager would desynchronise
      three stores).
- [x] README: platform positioning line, three feature bullets, six API rows,
      three screenshot cells, "The platform behind it".
- [x] ARCHITECTURE: §2.5k File DNA, §2.5l AutoPilot, §2.5m Mission Control, the
      finish-tail order, the component list, and seven new limits.
- [x] IDEAS: 2.4 / 2.5 / 3.6 shipped, 2.3 unblocked by DNA, next round reordered.

## Ship
- [x] versions 1.4.0 (engine/app), extension unchanged at 1.7.0.
- [x] README / ARCHITECTURE (§2.5k File DNA, §2.5l AutoPilot, §2.5m Mission
      Control) / IDEAS status.
- [x] screenshots: `mission-control.png`, `settings-autopilot.png`,
      `finished-dna.png`.

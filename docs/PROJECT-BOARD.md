# Project board — GetWort development

**Generated** by `scripts/project-board.py` from the repository's issues. Do not edit by hand: re-run it.

**Repository:** zougar99/getwort · **issues:** 30 (20 open) · **branch:** `arena/8bc443ee-getwort`

> A GitHub Projects v2 board could not be created from this session: every
> `createProjectV2` call returns `FORBIDDEN: Resource not accessible by integration`
> (the token has no `project` permission). The issues, labels and milestones below
> are the same data a Project would display, and importing them later is one click.


## Development Board

### To do / in progress

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #35 | Stage 2 — Engine: split job.rs, FTP, extractors, mux wiring, torrent without Node | open | v2.1 — Prism parity | component:engine p:high stage:2-engine verification:implemented |
| #36 | Stage 3 — Native host as its own crate + installer registration | open | v2.0 — Option B — seams | component:build component:engine p:high stage:3-native-host verification:implemented |
| #37 | Stage 4 — Desktop app: static window, window state, single-instance focus, OS notifications | open | v2.1 — Prism parity | component:desktop p:medium stage:4-desktop verification:implemented |
| #38 | Stage 5 — Extension backend: TypeScript + esbuild, one channel, typed protocol | open | v2.0 — Option B — seams | component:extension p:high stage:5-extension-backend verification:implemented |
| #39 | Stage 6 — Extension interface: popup, options, media overlay, save dialog | open | v2.1 — Prism parity | component:extension p:medium stage:6-extension-ui verification:blocked |
| #40 | Stage 7 — Communication + security: P2 redaction, P3 pairing, P4 TTL, P5 shell token, P6 CLI file, P7 default-on | open | v1.7 — Security gate (P1-P7) | component:engine p:critical stage:10-security stage:7-communication verification:implemented |
| #41 | Stage 8 — Prism parity: fill the seven missing capabilities | open | v2.1 — Prism parity | p:medium stage:8-parity verification:implemented |
| #42 | Stage 9 — GetWort-only strengths: REST API, MCP, webhooks, HF panel, host caps, pre-flight probe, DNA | open | v2.1 — Prism parity | component:engine p:medium stage:9-improvements verification:implemented |
| #43 | Stage 10 — Security, performance, reliability sweep | open | v1.7 — Security gate (P1-P7) | component:engine p:high stage:10-security verification:implemented |
| #44 | Stage 11 — Real browser + desktop runtime verification (harness) | open | v2.1 — Prism parity | p:high stage:11-verification verification:blocked |
| #45 | Stage 12 — Release gate: signing, licences, checksums, one version | open | v2.1 — Prism parity | component:build p:high stage:12-release verification:blocked |
| #47 | S1 — the engine authenticates nothing until a token is set (umbrella) | open | v1.7 — Security gate (P1-P7) | p:critical stage:10-security verification:implemented |
| #53 | P7 — make the token the default, with the four-client matrix green | open | v1.7 — Security gate (P1-P7) | p:critical stage:10-security verification:blocked |
| #54 | Feature parity tracker — 56 capabilities against Prism | open | v2.1 — Prism parity | p:medium stage:8-parity verification:implemented |
| #55 | Parity gap — FTP downloads (Prism §E11) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #57 | Parity gap — site extraction / yt-dlp-class resolver (Prism §M10) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #58 | Wire mux.rs to a UI path (Prism §M3) | open | v2.1 — Prism parity | component:desktop component:engine p:medium stage:8-parity verification:blocked |
| #59 | LAN transfer: TLS before it is wired (Prism §M7, decision O-2) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #60 | Torrent without a Node sidecar (Prism §M6) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #61 | Extension: cut permissions to what the features need (Prism §X7, R11) | open | v2.1 — Prism parity | component:extension p:medium stage:8-parity verification:blocked |

### Done

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #33 | Stage 0 — comparative audit against Prism (11 documents) | closed | — | component:docs p:high stage:0-audit verification:runtime-verified verification:tested |
| #34 | Stage 1 — Foundation: split api/, extract native host, store trait, one credential channel | closed | v2.0 — Option B — seams | component:engine p:critical stage:1-foundation verification:implemented |
| #46 | P1 — Host/Origin validation (DNS-rebinding gate) | closed | v1.7 — Security gate (P1-P7) | component:engine p:critical stage:10-security verification:tested |
| #48 | P2 — stop returning apiToken / pairingCode from /api/state and /api/settings | closed | v1.7 — Security gate (P1-P7) | component:engine p:critical stage:10-security stage:7-communication verification:implemented |
| #49 | P3 — pairing code: single use, 10-minute expiry, rate limited | closed | v1.7 — Security gate (P1-P7) | component:engine p:high stage:10-security stage:7-communication verification:implemented |
| #50 | P4 — extension token TTL ≤ 30 days + re-pair path | closed | v1.7 — Security gate (P1-P7) | component:extension p:high stage:10-security stage:5-extension-backend verification:implemented |
| #51 | P5 — desktop obtains its token over IPC instead of window.prompt + localStorage | closed | v1.7 — Security gate (P1-P7) | component:desktop p:high stage:10-security stage:7-communication verification:implemented |
| #52 | P6 — CLI / MCP token from a 0600 file, env as the override | closed | v1.7 — Security gate (P1-P7) | component:engine p:medium stage:10-security verification:implemented |
| #56 | Parity gap — antivirus hook on finished files (Prism §M9) | closed | v2.1 — Prism parity | component:desktop component:engine p:medium stage:8-parity verification:blocked |
| #62 | Process — one version across Cargo, tauri, web and extension | closed | v2.1 — Prism parity | component:build p:medium stage:8-parity verification:blocked |


## Development Roadmap

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #33 | Stage 0 — comparative audit against Prism (11 documents) | closed | — | component:docs p:high stage:0-audit verification:runtime-verified verification:tested |
| #34 | Stage 1 — Foundation: split api/, extract native host, store trait, one credential channel | closed | v2.0 — Option B — seams | component:engine p:critical stage:1-foundation verification:implemented |
| #35 | Stage 2 — Engine: split job.rs, FTP, extractors, mux wiring, torrent without Node | open | v2.1 — Prism parity | component:engine p:high stage:2-engine verification:implemented |
| #36 | Stage 3 — Native host as its own crate + installer registration | open | v2.0 — Option B — seams | component:build component:engine p:high stage:3-native-host verification:implemented |
| #37 | Stage 4 — Desktop app: static window, window state, single-instance focus, OS notifications | open | v2.1 — Prism parity | component:desktop p:medium stage:4-desktop verification:implemented |
| #38 | Stage 5 — Extension backend: TypeScript + esbuild, one channel, typed protocol | open | v2.0 — Option B — seams | component:extension p:high stage:5-extension-backend verification:implemented |
| #39 | Stage 6 — Extension interface: popup, options, media overlay, save dialog | open | v2.1 — Prism parity | component:extension p:medium stage:6-extension-ui verification:blocked |
| #40 | Stage 7 — Communication + security: P2 redaction, P3 pairing, P4 TTL, P5 shell token, P6 CLI file, P7 default-on | open | v1.7 — Security gate (P1-P7) | component:engine p:critical stage:10-security stage:7-communication verification:implemented |
| #41 | Stage 8 — Prism parity: fill the seven missing capabilities | open | v2.1 — Prism parity | p:medium stage:8-parity verification:implemented |
| #42 | Stage 9 — GetWort-only strengths: REST API, MCP, webhooks, HF panel, host caps, pre-flight probe, DNA | open | v2.1 — Prism parity | component:engine p:medium stage:9-improvements verification:implemented |
| #43 | Stage 10 — Security, performance, reliability sweep | open | v1.7 — Security gate (P1-P7) | component:engine p:high stage:10-security verification:implemented |
| #44 | Stage 11 — Real browser + desktop runtime verification (harness) | open | v2.1 — Prism parity | p:high stage:11-verification verification:blocked |
| #45 | Stage 12 — Release gate: signing, licences, checksums, one version | open | v2.1 — Prism parity | component:build p:high stage:12-release verification:blocked |


## Feature Parity with Prism

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #54 | Feature parity tracker — 56 capabilities against Prism | open | v2.1 — Prism parity | p:medium stage:8-parity verification:implemented |


## Bugs and Security

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #46 | P1 — Host/Origin validation (DNS-rebinding gate) | closed | v1.7 — Security gate (P1-P7) | component:engine p:critical stage:10-security verification:tested |
| #47 | S1 — the engine authenticates nothing until a token is set (umbrella) | open | v1.7 — Security gate (P1-P7) | p:critical stage:10-security verification:implemented |
| #48 | P2 — stop returning apiToken / pairingCode from /api/state and /api/settings | closed | v1.7 — Security gate (P1-P7) | component:engine p:critical stage:10-security stage:7-communication verification:implemented |
| #49 | P3 — pairing code: single use, 10-minute expiry, rate limited | closed | v1.7 — Security gate (P1-P7) | component:engine p:high stage:10-security stage:7-communication verification:implemented |
| #50 | P4 — extension token TTL ≤ 30 days + re-pair path | closed | v1.7 — Security gate (P1-P7) | component:extension p:high stage:10-security stage:5-extension-backend verification:implemented |
| #51 | P5 — desktop obtains its token over IPC instead of window.prompt + localStorage | closed | v1.7 — Security gate (P1-P7) | component:desktop p:high stage:10-security stage:7-communication verification:implemented |
| #52 | P6 — CLI / MCP token from a 0600 file, env as the override | closed | v1.7 — Security gate (P1-P7) | component:engine p:medium stage:10-security verification:implemented |
| #53 | P7 — make the token the default, with the four-client matrix green | open | v1.7 — Security gate (P1-P7) | p:critical stage:10-security verification:blocked |


## Desktop Application

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #37 | Stage 4 — Desktop app: static window, window state, single-instance focus, OS notifications | open | v2.1 — Prism parity | component:desktop p:medium stage:4-desktop verification:implemented |
| #51 | P5 — desktop obtains its token over IPC instead of window.prompt + localStorage | closed | v1.7 — Security gate (P1-P7) | component:desktop p:high stage:10-security stage:7-communication verification:implemented |
| #56 | Parity gap — antivirus hook on finished files (Prism §M9) | closed | v2.1 — Prism parity | component:desktop component:engine p:medium stage:8-parity verification:blocked |
| #58 | Wire mux.rs to a UI path (Prism §M3) | open | v2.1 — Prism parity | component:desktop component:engine p:medium stage:8-parity verification:blocked |


## Backend and Download Engine

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #34 | Stage 1 — Foundation: split api/, extract native host, store trait, one credential channel | closed | v2.0 — Option B — seams | component:engine p:critical stage:1-foundation verification:implemented |
| #35 | Stage 2 — Engine: split job.rs, FTP, extractors, mux wiring, torrent without Node | open | v2.1 — Prism parity | component:engine p:high stage:2-engine verification:implemented |
| #36 | Stage 3 — Native host as its own crate + installer registration | open | v2.0 — Option B — seams | component:build component:engine p:high stage:3-native-host verification:implemented |
| #40 | Stage 7 — Communication + security: P2 redaction, P3 pairing, P4 TTL, P5 shell token, P6 CLI file, P7 default-on | open | v1.7 — Security gate (P1-P7) | component:engine p:critical stage:10-security stage:7-communication verification:implemented |
| #42 | Stage 9 — GetWort-only strengths: REST API, MCP, webhooks, HF panel, host caps, pre-flight probe, DNA | open | v2.1 — Prism parity | component:engine p:medium stage:9-improvements verification:implemented |
| #43 | Stage 10 — Security, performance, reliability sweep | open | v1.7 — Security gate (P1-P7) | component:engine p:high stage:10-security verification:implemented |
| #46 | P1 — Host/Origin validation (DNS-rebinding gate) | closed | v1.7 — Security gate (P1-P7) | component:engine p:critical stage:10-security verification:tested |
| #48 | P2 — stop returning apiToken / pairingCode from /api/state and /api/settings | closed | v1.7 — Security gate (P1-P7) | component:engine p:critical stage:10-security stage:7-communication verification:implemented |
| #49 | P3 — pairing code: single use, 10-minute expiry, rate limited | closed | v1.7 — Security gate (P1-P7) | component:engine p:high stage:10-security stage:7-communication verification:implemented |
| #52 | P6 — CLI / MCP token from a 0600 file, env as the override | closed | v1.7 — Security gate (P1-P7) | component:engine p:medium stage:10-security verification:implemented |
| #55 | Parity gap — FTP downloads (Prism §E11) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #56 | Parity gap — antivirus hook on finished files (Prism §M9) | closed | v2.1 — Prism parity | component:desktop component:engine p:medium stage:8-parity verification:blocked |
| #57 | Parity gap — site extraction / yt-dlp-class resolver (Prism §M10) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #58 | Wire mux.rs to a UI path (Prism §M3) | open | v2.1 — Prism parity | component:desktop component:engine p:medium stage:8-parity verification:blocked |
| #59 | LAN transfer: TLS before it is wired (Prism §M7, decision O-2) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #60 | Torrent without a Node sidecar (Prism §M6) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |


## Browser Extensions

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #38 | Stage 5 — Extension backend: TypeScript + esbuild, one channel, typed protocol | open | v2.0 — Option B — seams | component:extension p:high stage:5-extension-backend verification:implemented |
| #39 | Stage 6 — Extension interface: popup, options, media overlay, save dialog | open | v2.1 — Prism parity | component:extension p:medium stage:6-extension-ui verification:blocked |
| #50 | P4 — extension token TTL ≤ 30 days + re-pair path | closed | v1.7 — Security gate (P1-P7) | component:extension p:high stage:10-security stage:5-extension-backend verification:implemented |
| #61 | Extension: cut permissions to what the features need (Prism §X7, R11) | open | v2.1 — Prism parity | component:extension p:medium stage:8-parity verification:blocked |


## Testing and Verification

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #39 | Stage 6 — Extension interface: popup, options, media overlay, save dialog | open | v2.1 — Prism parity | component:extension p:medium stage:6-extension-ui verification:blocked |
| #44 | Stage 11 — Real browser + desktop runtime verification (harness) | open | v2.1 — Prism parity | p:high stage:11-verification verification:blocked |
| #45 | Stage 12 — Release gate: signing, licences, checksums, one version | open | v2.1 — Prism parity | component:build p:high stage:12-release verification:blocked |
| #53 | P7 — make the token the default, with the four-client matrix green | open | v1.7 — Security gate (P1-P7) | p:critical stage:10-security verification:blocked |
| #55 | Parity gap — FTP downloads (Prism §E11) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #56 | Parity gap — antivirus hook on finished files (Prism §M9) | closed | v2.1 — Prism parity | component:desktop component:engine p:medium stage:8-parity verification:blocked |
| #57 | Parity gap — site extraction / yt-dlp-class resolver (Prism §M10) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #58 | Wire mux.rs to a UI path (Prism §M3) | open | v2.1 — Prism parity | component:desktop component:engine p:medium stage:8-parity verification:blocked |
| #59 | LAN transfer: TLS before it is wired (Prism §M7, decision O-2) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #60 | Torrent without a Node sidecar (Prism §M6) | open | v2.1 — Prism parity | component:engine p:medium stage:8-parity verification:blocked |
| #61 | Extension: cut permissions to what the features need (Prism §X7, R11) | open | v2.1 — Prism parity | component:extension p:medium stage:8-parity verification:blocked |
| #62 | Process — one version across Cargo, tauri, web and extension | closed | v2.1 — Prism parity | component:build p:medium stage:8-parity verification:blocked |


## Builds and Releases

| # | Title | State | Milestone | Labels |
|---|---|---|---|---|
| #36 | Stage 3 — Native host as its own crate + installer registration | open | v2.0 — Option B — seams | component:build component:engine p:high stage:3-native-host verification:implemented |
| #45 | Stage 12 — Release gate: signing, licences, checksums, one version | open | v2.1 — Prism parity | component:build p:high stage:12-release verification:blocked |
| #62 | Process — one version across Cargo, tauri, web and extension | closed | v2.1 — Prism parity | component:build p:medium stage:8-parity verification:blocked |


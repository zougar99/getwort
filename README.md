<p align="center">
  <img src="build/icon.png" width="96" alt="GetWort">
</p>

<h1 align="center">GetWort</h1>

<p align="center">
  <b>Download manager for Windows and Linux — backend + frontend + desktop app.</b><br>
  Multi-connection downloads, pause &amp; resume, a queue, speed limits and a glassy UI.
</p>

<p align="center">
  <img alt="platforms" src="https://img.shields.io/badge/Windows%20·%20Linux-555?style=flat-square">
  <img alt="node" src="https://img.shields.io/badge/Node.js-20%2B-339933?style=flat-square&logo=node.js&logoColor=white">
  <img alt="license" src="https://img.shields.io/badge/license-MIT-2ecc71?style=flat-square">
  <img alt="dependencies" src="https://img.shields.io/badge/runtime%20deps-0-8b5cf6?style=flat-square">
</p>

<p align="center">
  <img src="docs/screenshots/hero.png" width="900" alt="GetWort main window">
</p>

---

## 🇲🇦 بالدارجة

سلام! هاد المشروع هو **مدير تحميل كامل** (بحال [Prism](https://github.com/FortoGraphy/prism-download-manager))، مبني على جوج طبقات:

- **Backend** — محرك تحميل مكتوب بـ Node.js + TypeScript (بلا حتى مكتبة خارجية): كيقسم الملف على **حتى 32 اتصال**، كيدير Pause / Resume، Queue، تحديد السرعة، التحقق من الـ checksum، و إعادة المحاولة إلا طاحت الشبكة.
- **Frontend** — واجهة React + TypeScript + Vite: قائمة التحميلات، البحث، الفلاتر، تفاصيل كل تحميل (سرعة، خريطة الاتصالات، graph ديال السرعة)، إعدادات، و themes.
- **Desktop** — غلاف Electron كيخلي نفس التطبيق يخدم كنافذة عادية على **Windows** (installer `.exe` + portable) و **Linux** (AppImage + deb).

### كيفاش تشغلو (3 دقايق)

```bash
git clone https://github.com/zougar99/getwort.git
cd getwort
npm install
npm run dev
```

من بعد حل **http://localhost:5173** فالمتصفح. هاد الوضع كيشغل الـ backend على `127.0.0.1:5178` و الـ frontend على Vite.

### كيفاش تدير التطبيق ديال الديسكتوب

```bash
npm run desktop   # كيحل نافذة Electron (أول مرة كيحمل Electron)
npm run dist      # كيوجد الـ installers فـ release/
```

> `npm run dist` كيصنع **Linux** (AppImage, deb) فوق لينكس و **Windows** (NSIS + portable) فوق ويندوز. GitHub Actions كيصنع بجوج فكل push.

### المميزات

| | |
|---|---|
| ⚡ **حتى 32 اتصال** | كل ملف كيتقسم على segments و كل segment عندو اتصال بوحدو — أسرع بزاف من التحميل العادي. |
| ⏸ **Pause / Resume** | كيتوقف و كيكمل من نفس البلاصة، حتى إلا طفيت الحاسوب. |
| 📋 **Queue** | تحدد شحال من تحميل يكون خدام ف نفس الوقت، و الباقي كيتسنى. |
| 🚦 **تحديد السرعة** | حد للسرعة العام (MB/s) باش ما تخلعش المكالمات و الألعاب. |
| ✅ **Checksum** | SHA-256 / SHA-1 / MD5 كيتأكد من الملف من بعد ما يكمل. |
| 🔁 **Retry ذكي** | إلا طاحت الاتصالات، كيعاود بوحدو بلا ما يبدا من الصفر. |
| 🎨 **Dark / Light** | 6 ألوان، glass effect، و واجهة كتجاوب مع كل المقاسات. |
| 🔗 **Drag & Drop** | شد أي لينك و طيحو فوق النافذة، ولا Ctrl+V. |

---

## English

**GetWort** is a clean-room download manager in the spirit of Prism / IDM, built as three cooperating layers:

| Layer | Stack | What it does |
|---|---|---|
| **Engine + API** (`server/`) | Node.js 20+, TypeScript, **zero runtime dependencies** | Multi-segment HTTP(S) engine, queue, scheduler, resume state, rate limiter, checksums, REST API + Server-Sent Events |
| **UI** (`web/`) | React 19, TypeScript, Vite | Download list, search/filters, details (speed graph, segment map), add/settings modals, themes |
| **Desktop shell** (`desktop/`) | Electron + electron-builder | Native window, notifications, clipboard watcher, autostart; installers for Windows and Linux |

The same code runs in three ways: in your browser during development, as a local web app from `npm start`, and as a packaged desktop application.

### Screenshots

| | |
|---|---|
| ![Downloads](docs/screenshots/hero.png) | ![Details](docs/screenshots/details.png) |
| ![New download](docs/screenshots/add-download.png) | ![Settings](docs/screenshots/settings.png) |

<p align="center"><img src="docs/screenshots/light.png" width="820" alt="Light theme"></p>

### Features

- **Up to 32 parallel connections** per file, split into balanced byte ranges.
- **Pause / resume without losing bytes** — segment state is checkpointed to disk, `If-Range` protects against changed files.
- **Queue with a concurrency limit**, pause-all / resume-all, retry failed downloads.
- **Global speed limit** (token bucket) applied per chunk, so it stays honest.
- **Atomic finish**: everything is written to `<name>.getwort.part` and renamed to the final name only when complete.
- **Checksum verification** (SHA-256, SHA-1, MD5) after the last byte.
- **Live updates over SSE**, reconnecting automatically; the UI never polls for progress.
- **Real filenames** from `Content-Disposition` (including RFC 5987), unique-name handling, portable sanitisation.
- **Dark & light themes**, six accents, responsive layout, keyboard shortcuts (`Ctrl+N`, `Ctrl+F`, `Ctrl+Enter`, `/`, `Esc`).
- **Desktop extras**: native notifications, "start at login", clipboard monitoring.

### Requirements

- **Node.js 20 or newer** (22 recommended).
- **Windows 10/11** or **Linux** (any modern distro). macOS is not a target yet, but the code is platform-neutral.
- No database, no native modules, no build step for the engine.

### Quick start (development)

```bash
git clone https://github.com/zougar99/getwort.git
cd getwort
npm install
npm run dev
```

Open **http://localhost:5173**. This starts:

- the engine + API on `http://127.0.0.1:5178`,
- Vite on `http://localhost:5173`, proxying `/api` (including the event stream) to the engine.

### Desktop app

```bash
npm run desktop   # builds, then opens the Electron window
npm run dist      # builds installers into release/
```

`npm run dist` produces, on the platform that runs it:

| Platform | Artifacts |
|---|---|
| Linux | `release/GetWort-1.0.0-linux-x86_64.AppImage`, `release/getwort_1.0.0_amd64.deb` |
| Windows | `release/GetWort-1.0.0-setup.exe`, `release/GetWort-1.0.0-portable.exe` |

Installers have to be built on their own OS (or in CI, which does exactly that — see `.github/workflows/ci.yml`). The first `npm run desktop` / `npm run dist` downloads Electron, so it needs internet once.

### Run it as a local server (no Electron)

```bash
npm run build
npm start
```

The engine serves the built UI and the API from one port (`http://127.0.0.1:5178` by default) — handy on a headless box or behind a reverse proxy.

### Configuration

| Variable | Default | Meaning |
|---|---|---|
| `GETWORT_PORT` (or `PORT`) | `5178` | API/UI port when running the server directly |
| `GETWORT_HOST` | `127.0.0.1` | Bind address. Keep it on loopback unless you really mean it |
| `GETWORT_DATA_DIR` | OS config dir | Where `state.json` lives |
| `GETWORT_DOWNLOAD_DIR` | `~/Downloads/GetWort` | Default download folder |
| `GETWORT_WEB_DIR` | auto-detected | Folder containing the built `index.html` |

### How it works

```
┌─────────────────────────────  Browser / Electron window  ─────────────────────────────┐
│  React UI  ── REST (commands) ─┐                        ┌─ SSE (progress, toasts) ◀──  │
└────────────────────────────────┼────────────────────────┼─────────────────────────────┘
                                 ▼                        │
┌──────────────────────────────────────────  Node.js engine  ───────────────────────────┐
│  http server ─→ Manager ─→ Queue / scheduler ─→ DownloadJob × N ─→ net + fs             │
│                    │              │                    │                                │
│                    │              └── maxConcurrent    ├── segments {start, pos, end}    │
│                    └── state.json (atomic writes)      └── <file>.getwort.part           │
└────────────────────────────────────────────────────────────────────────────────────────┘
```

Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the engine internals (probing, segmentation, resume, retries, rate limiting, crash safety) and the full API reference.

### API in one look

| Method & path | Purpose |
|---|---|
| `GET /api/state` | Downloads, settings, system info |
| `POST /api/downloads` | Add one URL or a batch (`urls[]`, `dir`, `fileName`, `connections`, `checksum`, `start`) |
| `POST /api/downloads/:id/action` | `pause`, `resume`, `retry`, `start`, `cancel`, `open`, `reveal` |
| `DELETE /api/downloads/:id?file=1` | Remove from the list, optionally delete the file |
| `POST /api/downloads/actions` | `pause-all`, `resume-all`, `clear-completed` |
| `GET`/`PATCH /api/settings` | Read or change settings |
| `GET /api/browse?path=` | Folder picker backend |
| `POST /api/open` | Open or reveal a path with the OS |
| `GET /api/events` | Server-Sent Events: `hello`, `download`, `removed`, `settings`, `toast` |

### Project layout

```
getwort/
├── server/            engine + HTTP API (TypeScript, zero runtime deps)
│   ├── src/
│   │   ├── net.ts         redirect-following HTTP client, keep-alive agents
│   │   ├── probe.ts       1-byte range probe → size, ranges, filename
│   │   ├── job.ts         one download: workers, segments, retries, finishing
│   │   ├── manager.ts     queue, scheduler, events, settings, OS integration
│   │   ├── http.ts        REST + SSE + static file server
│   │   ├── store.ts       crash-safe JSON persistence
│   │   └── config.ts      paths, defaults, disk info
│   └── test/          engine tests against a local flaky HTTP server
├── web/               React UI (Vite)
│   └── src/components/  Sidebar, Toolbar, DownloadRow, DetailsPanel, modals…
├── desktop/           Electron main process + electron-builder config
├── scripts/           dev runner, icon generation, desktop packaging
├── build/             app icons
└── .github/workflows/ CI: typecheck, tests, installers for Linux + Windows
```

### Tests

```bash
npm test
```

The suite spins up a local HTTP server that supports ranges, ignores ranges, throttles, drops a connection and returns 404 — then checks multi-segment downloads, checksums, pause/resume stability, retries and the queue.

### Security notes

- The API binds to `127.0.0.1` and has no authentication: it is meant for your machine only. Do not expose it to a network.
- The UI is served with a strict Content-Security-Policy and no inline scripts.
- Downloads only use `http(s)`, filenames are sanitised, and nothing is executed after download.

### Roadmap

- FTP/FTPS and HLS/DASH segments
- BitTorrent / magnet links
- Browser extension + native messaging (like Prism's)
- Per-download speed limits, scheduling windows, categories
- Arabic / French interface, tray icon and mini-window
- macOS packaging

### Credits

Design ideas and feature targets are inspired by [Prism](https://github.com/FortoGraphy/prism-download-manager) and the classic Internet Download Manager. The implementation here is original and much smaller: no Rust, no SQLite, no native modules.

MIT licensed — see [LICENSE](LICENSE).

<p align="center">
  <img src="build/icon.png" width="96" alt="GetWort">
</p>

<h1 align="center">GetWort</h1>

<p align="center">
  <b>A download intelligence platform for Windows and Linux — Rust engine + React UI + Tauri shell.</b><br>
  Multi-connection downloads, pause &amp; resume, a queue and speed limits — plus Mission Control, File DNA and AutoPilot.
</p>

<p align="center">
  <img alt="platforms" src="https://img.shields.io/badge/Windows%20·%20Linux-555?style=flat-square">
  <img alt="rust" src="https://img.shields.io/badge/Rust-1.83%2B-000?style=flat-square&logo=rust&logoColor=white">
  <img alt="tauri" src="https://img.shields.io/badge/Tauri-2-24C8DB?style=flat-square&logo=tauri&logoColor=white">
  <img alt="license" src="https://img.shields.io/badge/license-MIT-2ecc71?style=flat-square">
  <a href="https://github.com/zougar99/getwort/releases"><img alt="release" src="https://img.shields.io/github/v/release/zougar99/getwort?include_prereleases&style=flat-square&color=violet"></a>
</p>

<p align="center">
  <img src="docs/screenshots/hero.png" width="900" alt="GetWort main window">
</p>

---

## 🇲🇦 بالدارجة

سلام! هاد المشروع هو **مدير تحميل كامل** مكتوب كامل بـ **Rust** من الفوق للتحت — بلا Node.js فالتطبيق، و بلا Chromium داخل الباك.

| طبقة | التقنية | شنو كتدير |
|---|---|---|
| **Engine + API** (`engine/`) | Rust: `axum` + `tokio` + `reqwest` | تحميل متعدد الاتصالات، Queue، Resume، تحديد السرعة، Checksum، REST + SSE |
| **UI** (`web/`) | React 19 + TypeScript + Vite | لائحة التحميلات، البحث، التفاصيل، الإعدادات، Themes |
| **Desktop** (`src-tauri/`) | Tauri 2 (webview ديال النظام) | نافذة عادية + installers لـ Windows و Linux |

### علاش خفيف على الـ RAM

- ماكاينش **Node runtime** و ماكاينش **Chromium** داخل الباك — الـ window كتستعمل webview ديال النظام (WebKitGTK فـ Linux، WebView2 فـ Windows).
- الـ Engine هو **binaire Rust** واحد، الـ UI **مدموجة فيه** (`include_dir!`) — ماشي سيرفر Node + ملفات.
- Segment buffers صغار، و الكتابة كتمشي نيشان فـ offsets فـ ملف `.part` — بلا ما نقراو الملف كامل فالذاكرة.

### كيفاش تشغلو

```bash
git clone https://github.com/zougar99/getwort.git
cd getwort

cargo run -p getwort-engine      # UI + API على http://127.0.0.1:5178
```

> الـ UI ديال production مدموجة فـ الـ binary، donc ما محتاجش Node باش تبني التطبيق.

باش تحل النافذة ديال الديسكتوب — بلا `tauri-cli`:

```bash
npm install
npm run build                  # كيكتب web/dist (التطبيق كيدمجه فالتوقيت ديال الكونپيل)
cargo run -p getwort-app       # النافذة
```

`tauri-cli` محتاج **غير** للـinstallers (`.msi` / `.deb` / `.AppImage`)— ماشي باش تشغّل
التطبيق. إلا فشل `cargo install tauri-cli` بـ`os error 3` على Windows، شوف
[`docs/build-windows.md`](docs/build-windows.md).

إلا بغيت تطوير الواجهة بـ hot reload (Vite):

```bash
npm install
npm run dev          # http://localhost:5173، كيدير proxy لـ /api على 5178
```

### المميزات

| | |
|---|---|
| ⚡ **حتى 32 اتصال** | كل ملف كيتقسم على segments، و الـ workers كيتسابقو: اللي كيخلص كياخد نص الـ segment لكبير (**work stealing**). |
| ⏸ **Pause / Resume** | كيتوقف و كيكمل من نفس البلاصة، حتى إلا طفيت الحاسوب. |
| 📋 **Queue b أولويات** | High / Normal / Low + حد ديال التحميلات اللي خدامين ف نفس الوقت. |
| 🚦 **تحديد السرعة** | حد عام، و حد خاص بكل ملف بوحدو. |
| 🪞 **Mirrors** | تقدر تعطي نفس الملف من عند بزاف ديال السيرفرات؛ كيبدل بيناتهم إلا واحد طاح. |
| 🗂 **Types** | تصفية حسب النوع (Video / Audio / Images / Archives / Documents / Programs…) |
| 🧩 **Browser extension** | كليك يمين على أي لينك / صورة / فيديو / selection → "Download with GetWort"، جميع اللينكات ولا الصور ولا الفيديوهات، **streams** اللي كتشغل الصفحة، و الـ popup فيه سرعة + queue + switch ديال الـ capture. الإصدار **1.9.6** كيصيفط **الكوكيز و الـ Referer** الحقيقيين (باش التحميل من بعد login يخدم)، و كيلقط HLS/DASH/فيديو كبير بلا ما يبطئ الصفحة. |
| 🌙 **برنامج ليلي** | ساعة معينة فيها حد للسرعة بوحدو (مثلا 1 MB/s من 1:00 حتى 7:00). |
| 📊 **Statistics** | شحال تحمل من الأول، السرعة الإجمالية، و توزيع الملفات حسب النوع. |
| 📥 **Import / Export** | تصدير اللائحة JSON، ولا تدخيل ملف aria2 (`-i`) بالخيارات ديالو. |
| 🗃 **Auto-sort + hooks** | ترتيب أوتوماتيكي فـ مجلدات، أمر shell من بعد كل تحميل، و إطفاء الجهاز من بعد ما تسالي اللائحة. |
| ✅ **Checksum** | SHA-256 / SHA-1 / MD5 كيتأكد من الملف من بعد ما يكمل. |
| 🔁 **Retry ذكي** | backoff + jitter، و كيكمل من نفس الـ offset. |
| 🎨 **Dark / Light** | 6 ألوان، glass effect، و واجهة كتجاوب مع كل المقاسات. |
| 🔗 **Drag & Drop** | شد أي لينك و طيحو فوق النافذة، ولا Ctrl+V. |
| 🎥 **Video / Audio pages** | حط لينك ديال صفحة فيديو → `yt-dlp` كيجيب غير اللينك المباشر و الـ headers، و **الـ engine** هو اللي كيحمل: 32 اتصال، resume، checksum، و DNA. اختياري. صفحة كتعطي فيديو و صوت بجوج ملفات: `getwort mux video.mp4 audio.m4a` كيدمجهم بـ`-c copy` بلا إعادة ترميز (خاص ffmpeg يكون مثبت، ما كاينش مع التطبيق). |
| 🤖 **MCP للأجونت** | `getwort mcp`: سيرفر Model Context Protocol على stdin/stdout، 6 أدوات، كل واحدة كتستعمل نفس الـ REST API ديال الواجهة. ماشي مفتوح بوحدو. |
| 🧠 **Hugging Face** | `hf:owner/repo/file.gguf` ولا لينك ديال الـ Hub → تحميل عادي، و **الـ SHA-256 اللي كينشر الـ Hub كيولي هو الـ checksum**. الـ repos الـ gated كتحتاج token، و الـ mirror كيف ما بغيت. |
| 🧠 **ذاكرة السيرفرات** | اللي تعلمنا من كل سيرفر (شحال من اتصال كيقبل) كيتسجل ف `hosts.json` و كيرجع من بعد إعادة التشغيل بالعمر ديالو. |
| 🎬 **HLS + DASH** | `.m3u8` و `.mpd`: كتختار أحسن variant، الـ segments كيتحملو بالتوازي، **AES-128** كيتفك تشفيرو ف الطريق، و إلا وقف التحميل كيكمل من فين وقف. |
| 📡 **Watchers (RSS)** | عطي لينك ديال feed ولا صفحة + pattern (`.mp3`، `.iso`…)، و كل 10 دقايق كيزيد اللينكات الجديدة بوحدو. |
| 🖥️ **Tray + mini widget** | من الـ tray: Pause all / Resume all / نافذة صغيرة كتعرض السرعة و التقدّم فوق كلشي. |
| 🔒 **API token + LAN** | تقدر تحمي الـ API بـ token و تخلي التطبيق يبان ف الشبكة (مثلا من التيليفون)، و تصيفط الملفات لـ WebDAV من بعد ما تكمل. |
| 🧩 **Native messaging** | الـ extension يقدر يشغل الـ engine براسو و يهدر معاه عبر pipe — بلا port scan و بلا CORS. (كان ماشي خدام قبل 1.8.0 حيت `nativeMessaging` كانت ناقصة من الـ manifest.) |
| 💾 **سؤال "فين نحفظو؟"** | بحال فـ Prism: كليك على لينك → التطبيق كيسولك: الأدرس مع زر copy، السمية، **✓ Resumable**، الـ MIME، الـ host، **الحجم الحقيقي** (probe ديال بايت واحد قبل ما يبدا أي تحميل)، شحال باقي فالديسك، المجلد + Browse، الـ Category، و checkbox **"Remember this folder for <Category>"** (كيولي `categoryDirs` فالإعدادات)، و description اختياري. من بعد: **Download later** / **Cancel** / **Start download**. `POST /api/capture` و `POST /api/downloads/:id/target`. | 
| ✅ **"Download complete"** | ملف كيخلص → ورقة فيها الاسم، `64.0 MB · finished in 2s · average 29.3 MB/s`، المسار، و **Open** / **Open folder** / copy path، و **Don't show again** (كيسد الـ `doneDialog`). | |

---

## English

**GetWort** is a self-contained download manager: Rust on the backend, React on the frontend, one binary that serves both:

| Layer | Stack | What it does |
|---|---|---|
| **Engine + API** (`engine/`) | Rust 1.77+, `axum`, `tokio`, `reqwest` (rustls) | Multi-segment HTTP(S) engine, queue, scheduler, resume state, token-bucket rate limiter, checksums, REST API + Server-Sent Events, **the built UI embedded in the binary** |
| **UI** (`web/`) | React 19, TypeScript, Vite | Download list, search/filters, details (speed graph, segment map), add/settings modals, themes |
| **Desktop shell** (`src-tauri/`) | Tauri 2 | Native window backed by the OS webview, installers for Windows and Linux |

There is no Node.js runtime and no Chromium in the shipped app: the engine is one Rust binary that serves the UI, the API and the downloads, and the window is the operating system's own webview.

### Why it is light on RAM

| | Electron (previous version) | GetWort (Rust + Tauri) |
|---|---|---|
| Download engine | Node.js process + V8 heap | one Rust binary, no GC |
| UI renderer | bundled Chromium (~100 MB+ RSS) | system WebView2 / WebKitGTK |
| Assets | served from disk by Node | embedded in the binary |
| Processes | 3+ (main, renderer, GPU, engine) | 1 app process + 1 webview |

Idle memory is dominated by the webview the OS already ships, not by a second browser.

### Screenshots

| | |
|---|---|
| ![Downloads](docs/screenshots/hero.png) | ![Details](docs/screenshots/details.png) |
| ![New download](docs/screenshots/add-download.png) | ![Settings](docs/screenshots/settings.png) |
| ![Speed & queues](docs/screenshots/settings-speed.png) | ![Tools](docs/screenshots/settings-tools.png) |
| ![About](docs/screenshots/settings-about.png) | ![About, light](docs/screenshots/settings-about-light.png) |
| ![Command palette](docs/screenshots/palette.png) | ![Multi-select](docs/screenshots/bulk-actions.png) |
| ![Rules](docs/screenshots/settings-rules.png) | ![Arabic interface](docs/screenshots/arabic.png) |
| ![Watchers](docs/screenshots/settings-watchers.png) | ![API access](docs/screenshots/settings-security.png) |
| ![Upload after finishing](docs/screenshots/settings-upload.png) | ![Mini widget](docs/screenshots/mini-widget.png) |
| ![Pairing code](docs/screenshots/settings-pairing.png) | ![Finished](docs/screenshots/finished.png) |
| ![Host totals](docs/screenshots/stats-hosts.png) | ![Webhook](docs/screenshots/settings-webhook.png) |
| ![Native host](docs/screenshots/settings-native.png) | ![Servers in use](docs/screenshots/settings-servers.png) |
| ![Mission Control](docs/screenshots/mission-control.png) | ![AutoPilot Studio](docs/screenshots/settings-autopilot.png) |
| ![File DNA on the Finished page](docs/screenshots/finished-dna.png) | ![Usage calendar](docs/screenshots/stats-calendar.png) |

<p align="center"><img src="docs/screenshots/light.png" width="820" alt="Light theme"></p>

### Features

- **Up to 32 parallel connections** per file with **work stealing**: the initial ranges (never smaller than 512 KiB) are a pool, and a worker that runs out of work splits the largest remaining range in half, so slow ranges get help instead of holding the download back.
- **Mirror sources per file**: add extra URLs for the same file; every retry rotates to the next source.
- **Priorities** (high / normal / low) for the queue, plus a **per-download speed limit** on top of the global one.
- **Pause / resume without losing bytes** — segment offsets are checkpointed to disk, `If-Range` protects against changed files.
- **Queue with a concurrency limit**, ordered by priority then age; pause-all / resume-all, retry failed downloads.
- **Global and per-file speed limits** (token bucket) applied per chunk, so they stay honest even when a chunk is larger than the bucket.
- **Turbo mode**: lift every limit (global and scheduled) for 15 or 30 minutes from the toolbar, then it expires on its own — the timer lives in the engine, not the window.
- **Slow-download watchdog**: if a file stays under a KB/s threshold for N seconds, GetWort pauses it (keeping the bytes) or restarts it from scratch, instead of waiting on a dead server forever.
- **Categories by file type** (video, audio, image, archive, document, program) computed by the engine and used for the sidebar filters.
- **Atomic finish**: everything is written to `<name>.getwort.part` and renamed to the final name only when complete.
- **Checksum verification** (SHA-256, SHA-1, MD5) after the last byte.
- **Live updates over SSE**, reconnecting automatically; the UI never polls for progress.
- **Real filenames** from `Content-Disposition` (including RFC 5987), unique-name handling, portable sanitisation.
- **Dark & light themes**, six accents, responsive layout, and keyboard shortcuts that the app draws from one table (`Ctrl/⌘` + `N`, `K`, `F`, `A`, `Enter`, plus `/`, `x`, `o`, `Esc`).
- **Browser extension** (`extension/` **1.9.6**, Manifest V3): right-click any link, image, media or selection → *Download with GetWort*; grab **every link / every image / every video / the streams the page plays** (or the current page, Alt+Shift+D / Alt+Shift+L); capture modes that fail open (click guard, `onDeterminingFilename`, `onCreated`) with a red `!` when the engine refuses; **the session's cookies and the Referer the page really sent ride along**, so a logged-in file downloads instead of a 403 HTML page; a **non-blocking sniffer** remembers HLS/DASH manifests and large progressive media per tab for the popup; a floating pill above the video you hover (per-site block list, follows scroll, resize and theater mode); and the **native messaging host** finally reachable (`nativeMessaging` was missing from the manifest, so the pipe never opened before this version). Works in Chrome, Edge, Brave and Firefox; CI now checks `node --check` on every script, builds both archives and runs `web-ext lint` on each push.
- **HLS and DASH streams** (`.m3u8` / `.m3u` / `.mpd`): the master playlist or manifest is parsed, the rendition with the highest `BANDWIDTH` (HLS) or `bandwidth` (DASH) is chosen, and the segments are fetched **in parallel** — `connections` at a time, capped at 8, each holding a slot in the per-host budget — then appended in playlist order through a small reorder buffer, so the part file stays a plain append. DASH supports `SegmentTemplate` (with `SegmentTimeline` or a fixed duration), `SegmentList` and single-file `SegmentBase`.
- **AES-128 HLS is decrypted on the fly**: `#EXT-X-KEY` is parsed (explicit `IV=` or the media-sequence IV), the key is fetched once, and each segment is decrypted with an in-tree AES-128-CBC before it touches the disk. `SAMPLE-AES`, DRM (`ContentProtection`) and byte-range segment lists are refused with a sentence that says why, instead of a broken file.
- **Streams resume**: a `….part.hls.json` checkpoint remembers which segments a stream already appended (and which playlist they came from), so pausing, losing the network or restarting the app continues at the next segment — and a live playlist that shifted under it starts over instead of mixing two windows.
- **AIMD per server**: the connection cap a server teaches us is not permanent. Every clean answer counts, and after twelve of them (at most one probe a minute) the learned limit climbs by one socket — never above `maxPerHost`. A refusal drops the count back to zero, so the loop tightens fast and recovers slowly. *Servers in use* shows the progress (`↑7/12`).
- **Video and audio pages** (optional, never bundled): `yt-dlp` is used as a *lookup* tool only — it returns the direct URL and the headers that CDN expects, and the **engine** downloads it with the usual 32 connections, resume, checksums and DNA entry. Formats are filtered to what this engine can actually fetch, so an `.m3u8` quality goes through the HLS path and an `.mpd` through the DASH one instead of being refused. Available in the add dialog (*Video or audio page*) and from the CLI. When a page offers the picture and the sound as two files — which is what 1080p means on most sites — `getwort mux <video> <audio>` (or `POST /api/tools/mux`) combines them with `-c copy`: no re-encode, the downloaded bytes are what lands. ffmpeg is not bundled, the same way `yt-dlp` is not; when it is missing the answer says so by name instead of leaving half a file.
- **An MCP server for agents** (`getwort mcp`): stdio JSON-RPC, six tools (`add_download`, `hf_add`, `list_downloads`, `check_link`, `server_limits`, `hash_file`), each one a REST call the UI already makes. Off by default, documented in [`docs/AGENTS.md`](docs/AGENTS.md).
- **Hugging Face models by name**: `hf:owner/repo/file.gguf` (or a `huggingface.co` / `hf-mirror.com` link) becomes a normal download, and **the Hub's published SHA-256 becomes the checksum**, so the bytes are verified by the usual finish path. Gated repositories use a token; the file listing is best effort so a download never fails because the API was down. Panel in the add dialog, `getwort hf`, and the `hf_add` MCP tool.
- **Per-host lessons survive a restart**: what a server taught us about how many sockets it tolerates is kept with its age in `hosts.json`, so the first download after a restart is not throttled a second time.
- **Native messaging host**: instead of guessing a port, the extension can ask the browser to launch the engine and talk over a pipe (`4-byte length + JSON`). One click in *Settings → Browser integration* writes the manifest for Chrome/Chromium/Edge/Brave and Firefox (Windows also gets the registry key); the host proxies `/api` calls with the caller's bearer token, so the extension needs neither a port nor CORS. `getwort-host --install-native-host <id>` and `--native-status` do the same from a terminal.
- **Stream detection in the popup**: when the page is already playing something, the popup lists the manifests it fetched (`.m3u8` / `.mpd`) with **HLS** / **DASH** buttons that queue them straight into the engine — no network interception and no extra permission.
- **Mission Control** (sidebar): one screen for the whole machine — a throughput ring, the queue as a stacked bar, bytes today / this session / all time, the disk guard, the busiest servers with their caps and any parking, the DNA verdicts, the last AutoPilot run and a single *Needs attention* column that collects failures, files that changed under us and a host that asked us to wait. Under it, the **Link radar** samples speed every 2.5 seconds and draws the last two minutes, so a dip is visible instead of remembered. `GET /api/mission` is the same object.
- **File DNA**: every finished file gets an entry in `dna.json` — real path, size, source host and URL, the SHA-256 (on first verify), a version counter when the bytes change under us, and one verdict: `unknown`, `ok`, `changed` or `missing`. The **Finished** page shows it as a chip per row (`verified`, `changed`, `missing`, `not hashed`) that rehashes that one file when clicked, and *Verify unhashed files* in Mission Control catches up with the backlog off the request thread. A pipeline that moves a file keeps its DNA entry pointing at the new path.
- **AutoPilot Studio** (*Settings → Automation*): named pipelines — a match (extensions, hosts, minimum size) plus ordered steps: **verify**, **rename**, **move**, **extract** (zip/tar), **notify**, **command** (`$GETWORT_FILE` in the environment). Every enabled pipeline whose match accepts a finished file runs on its own thread, in order; a step that fails is written to the run log and the rest still run, because "that archive was not a zip" should not swallow the notification. Three templates (*Verify and notify*, *File the ISOs*, *Unpack archives*), a *Run now* button that tries a pipeline on the newest finished file, and a *Recent runs* feed with the line-by-line outcome. `GET /api/pipelines`, `POST /api/pipelines/run`, `GET /api/pipelines/runs`.
- **Per-host connection budget**: every worker takes a slot for the server it talks to, so three files running with 8 connections each will not open 24 sockets to the same host. A server that answers 503/429 (or resets a connection) while several sockets are open teaches GetWort a lower number *for that host* for half an hour, instead of being hammered again on the next attempt. `Settings → Speed & queues → Connections per server`, 0 turns it off.
- **Servers in use**: *Settings → Speed & queues* lists every host the engine has talked to — sockets open right now, the limit in force and anything the server taught us — and a *Forget* button drops a learned cap. `GET /api/hosts` is the same data.
- **A Finished page** (sidebar): the last 500 completed files with size, duration, average speed, checksum state and where they came from — filterable, with *show in folder* and *copy link*, and a *Clear list* that keeps the daily totals. The engine keeps it in `history.json`, so it survives a restart.
- **Usage calendar and host totals** in Statistics: bytes per day for the last 30 days, and every host you have pulled from with its bytes and file count.
- **Webhook when a download ends**: one JSON POST on finish and on failure, two retries, and an HMAC-SHA256 signature header (`X-GetWort-Signature`) so the receiver can trust the body. *Settings → Automation → Webhook*, with a *Send test* button that reports the answer.
- **Inbox folder**: drop a `.txt`, `.url` or `.m3u8` of links in `inbox/` (next to your downloads by default) and the ticker queues it within a minute, then files it under `inbox/.done/`.
- **`Retry-After` is respected**: a server that answers `429`/`503` with a delay parks that host for exactly that long (capped at five minutes) instead of being hammered by every worker. The *Servers in use* panel shows the remaining wait.
- **A finish you can act on**: every landed file raises a toast with **Open** and **Folder** buttons and the real numbers (`393 MB · in 3m 34s · avg 1.84 MB/s`); when the queue drains, one summary toast says how many files and how much moved (`2 files · 4.85 GB · 5m 10s · avg 16.0 MB/s`) with a button for the download folder. With *Notify me when a download finishes* on, the OS notification appears too — but only while the window is in the background — and a click brings the app forward. *Open the folder when a file finishes* reveals each file as it lands (off by default). The details panel gains **Took** and **Average** rows on completed downloads.
- **"Where should this go?" — the dialog Prism has**: capturing a link in the browser no longer queues it silently. The extension hands it to `POST /api/capture`, the engine creates the row **Paused** (nothing starts) and the app opens a save dialog immediately, while one byte is fetched behind it to fill in the real name, size, MIME type and range support with: the **Address** and a copy button, the file name (editable), a green **✓ Resumable** chip, the MIME type and `host:port`, the size right-aligned over the **free space behind the folder**, **Save to** with *Browse…*, a **Category** select, **"Remember this folder for …"**, a collapsible description, and **Download later** / **Cancel** / **Start download**. Answering it is `POST /api/downloads/:id/target` — the engine re-runs its unique-name check, so the dialog cannot overwrite a file it does not know about. A remembered folder lives in `categoryDirs` and is honoured by every later `add()`, before auto-sort; Settings → Downloads lists them with a *forget* button. The question itself is switchable (*Settings → Downloads → Ask where to save*, and the extension's own copy of the switch), and a capture with no window open can be answered later from the row's folder button.
- **A "Download complete" sheet**: when a file lands, on top of the toast, a real dialog — the name, `size · finished in Ns · average X MB/s`, the path with a copy button, a checkmark ring, and **Open** / **Open folder** / copy, plus **Don't show again** which writes `doneDialog: false`. Off in *Settings → Downloads* if you prefer the quiet toast.
- **Sound cues**: a short synthesised tone when a download finishes, when one fails, when the queue drains and (opt-in) when a link is added. Four cue sets (*Chime*, *Soft*, *Blip*, *Arcade*), a volume slider and a preview button in *Settings → Appearance*; the tones are generated with the Web Audio API, so no audio files ship with the app. 0 volume or the master switch silences them.
- **Adaptive connections**: when throughput falls under half of what the same download already reached, GetWort trims its parallel connections (down to one) instead of hammering a struggling origin; the count grows back when the speed recovers.
- **Watchers (RSS / page crawler)**: point one at a feed or a listing page plus a pattern (`.mp3`, `.iso`, `1080p`), and every ten minutes the engine extracts the links, skips the ones it has already queued and adds the rest to the queue in the folder you chose. Up to 30 watchers; *Check now* polls immediately.
- **Tray icon and mini widget** (desktop app): show / hide, a small always-on-top speed widget, pause all, resume all and quit from the tray menu, without opening the main window.
- **Pairing instead of copy-pasting tokens**: *Settings → Browser integration* shows an 8-character code (readable out loud, no `0/O/1/I`). Type it in the extension's options page once: the extension trades it for the API token over `POST /api/pair`, keeps the token in browser storage and sends `Authorization: Bearer …` from then on. A wrong code is a `403` and nothing else happens. `/api/health` introduces the engine (`app`, `desktop`, `tokenRequired`, `pairing`) so the extension never adopts a stranger on a loopback port — the code itself never leaves the app.
- **API token and LAN mode**: require `Authorization: Bearer <token>` (or `?token=`) on every `/api` call, and optionally bind `0.0.0.0` so a phone or another machine on your network can open the UI. The UI asks for the token once and remembers it; the CLI reads `GETWORT_TOKEN`.
- **Upload after finishing**: files can be PUT to a WebDAV folder (Nextcloud, ownCloud, a NAS) as soon as they finish, with optional basic authentication.
- **Proxy and custom User-Agent** applied to every request (rebuilt from settings, no restart).
- **Night schedule**: a different speed limit inside a time window, in your own timezone.
- **Auto-sort** finished files into `Video/`, `Audio/`, `Archives/`, `Documents/`, `Programs/`.
- **Automation hooks**: run a shell command after each download (`GETWORT_FILE`, `GETWORT_DIR`, `GETWORT_URL` in the environment) and optionally shut the machine down when the queue empties.
- **Duplicate check** so the same link is not queued twice.
- **Command palette** (`Ctrl+K`): every action, filter, setting and download from one search field, with arrow-key navigation.
- **Multi-select** in the list — `Ctrl`/`⌘`-click, `Shift`-click for a range, `Ctrl/⌘+A` for everything on screen, or `x` on a focused row — with a bulk bar for pause, resume, retry, priority and remove.
- **Search syntax**: `status:failed`, `type:video`, `host:github.com`, `size:>1gb` — combined with plain words, no query language to learn.
- **Undo after removing** a download, straight from the toast.
- **Rules (packagizer)**: route downloads by host, name or extension to a folder, priority, speed limit or connection count.
- **Disk-space guard**: hold new downloads (with a log line) when the disk drops below the floor you set.
- **Metalink (.meta4)** import: mirrors and checksums come from the file.
- **English, العربية and Français**, with a real right-to-left layout for Arabic (logical CSS, mirrored chrome, bidi-safe numbers and URLs).
- **Statistics page**: all-time and per-session bytes, a live total-speed graph, and a breakdown by file type.
- **Import / export**: move a list between machines as GetWort JSON, or import an aria2 input file (`-i`) with `dir=`, `out=`, `split=`, `max-download-limit=`, `header=` options.
- **Built-in tools**: a HEAD link checker (status, size, range support, latency), a checksum tool (SHA-256 / SHA-1 / MD5 for any local file), stray `*.getwort.part` cleanup, and a live activity log — all from Settings → Tools, no terminal.
- **About that tells you something**: version, engine and shell, uptime, CPU threads, state-file size, links, keyboard shortcuts and a one-click **update check** against the latest GitHub release, plus *copy a bug report* for issues.
- **One binary** for the API and the UI: `getwort-engine` works on a headless box too.

### The platform behind it

Mission Control, File DNA and AutoPilot are the first three pieces of the same
idea: **facts are stored** (`dna.json`, `history.json`, `state.json`), **actions are
explicit** (pipelines, the same operations the UI uses) and **views are computed**
(nothing on the Mission Control screen writes). `docs/PLATFORM.md` maps the rest of
the plan — Storage Galaxy, Network Radar, Time Machine, Extension Universe, natural
language control — says where each one stands, and answers the design question that
comes with it: the platform needs *one* file registry (the download id) and *one*
path-changing function (`relocate_download`), not a second file manager.

One idea from that list is audited but **not** built: hybrid acceleration with a
VPS as a second download worker. `docs/HYBRID.md` derives the condition under which
it can be faster (only when the *origin*, not your line, is the bottleneck), and
ships two phases of it: `cargo build --release --bin mz1-bench` measures both
machines and says go or no-go before any coordinator exists, and `mz1-bench agent` +
`mz1-bench relay` run the simplest version that proves the claim — a VPS fetches a
file once, hashes it and serves it back, and the PC pulls it over the same
measurement path, comparing hashes byte for byte.

### Download

Prebuilt binaries are attached to every [release](https://github.com/zougar99/getwort/releases):

| Platform | File | Notes |
|---|---|---|
| Linux (Debian/Ubuntu) | `GetWort_<version>_amd64.deb` | `sudo apt install ./GetWort_*.deb` — needs `libwebkit2gtk-4.1-0` |
| Linux (any) | `GetWort_<version>_amd64.AppImage` | `chmod +x` and run, nothing to install |
| Windows 10/11 | `GetWort_<version>_x64-setup.exe` | NSIS installer; WebView2 is preinstalled on current Windows |
| Windows 10/11 | `GetWort_<version>_x64_en-US.msi` | Same build as an MSI, for `msiexec /i` deployments |
| **Windows (portable)** | `GetWort_<version>_x64_portable.zip` | Unzip anywhere and run `GetWort.exe` — no installer, settings stay in the folder |
| **Linux (portable)** | `GetWort_<version>_amd64_portable.tar.gz` | Extract, run `./GetWort` — no package manager involved |

The installers are built by CI on every `v*` tag (`.github/workflows/ci.yml`, job *Installers*) and uploaded to the matching release, together with the two portable archives.

**Portable mode.** The portable archives ship a `getwort.portable` marker next to the executable. When that file is present (or `GETWORT_PORTABLE=1` is set), GetWort keeps `state.json`, the logs and the settings in a `data/` folder beside the binary instead of the OS config directory — copy the folder to a USB stick and it works on the next machine. Without the marker the app behaves like a normal installed app.

### Requirements

- **Rust 1.83+** (`rustup` recommended). No OpenSSL needed — TLS is `rustls`.
- **Linux**: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `patchelf` (Debian/Ubuntu names).
- **Windows 10/11**: WebView2 (preinstalled on current Windows; the installer can bootstrap it) and the MSVC build tools.
- **Node.js 20+** is only needed if you want to *develop* the UI; the built UI is committed under `web/dist/`.

### Quick start

Run the engine and open the UI it serves:

```bash
cargo run -p getwort-engine        # getwort-server (default-run) → http://127.0.0.1:5178
cargo run -p getwort-engine --release
```

Run the tests:

```bash
cargo test -p getwort-engine
```

### Command line

`getwort` is a small client for a running engine — useful on a server or over SSH:

```bash
cargo run -p getwort-engine --bin getwort -- add https://example.com/big.iso --dir /srv/media --limit 5
getwort list --active          # or --failed / --done
getwort pause all              # resume all / pause <id>
getwort turbo 30               # lift every limit for 30 minutes, `turbo off` stops it
getwort check https://…        # HEAD probe: status, size, ranges, latency
getwort logs 20                # last lines of the engine activity log
getwort video https://…/watch?v=… --dry   # list the qualities yt-dlp found
getwort video https://…/watch?v=… --audio  # resolve one and queue it
getwort hf mlx-community/Llama-3.2-1B-4bit --dry           # list the files
getwort hf hf:owner/repo/model-Q4_K_M.gguf --dir /models    # queue one, with its SHA-256
getwort mcp                    # Model Context Protocol server on stdin/stdout
```

Set `GETWORT_PORT` (default `5178`) or `GETWORT_HOST` when the engine listens somewhere else.

### Desktop app

```bash
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                    # window with the dev build
cargo tauri build                  # installers into target/release/bundle/
```

`cargo tauri build` produces, on the platform that runs it:

| Platform | Artifacts |
|---|---|
| Linux | `target/release/bundle/appimage/GetWort_<version>_amd64.AppImage`, `target/release/bundle/deb/getwort_<version>_amd64.deb` |
| Windows | `target/release/bundle/nsis/GetWort_<version>_x64-setup.exe` |

Installers have to be built on their own OS — CI does exactly that on every `v*` tag (see `.github/workflows/ci.yml`).

Once running, the desktop app lives in the **system tray**: closing the window hides it (the downloads keep going) and the tray icon brings it back. The tray menu has *Show GetWort*, *Mini speed widget*, *Pause all*, *Resume all* and *Quit GetWort*; left-clicking the icon shows the window. `Settings → General → Window and tray` has the switch if you would rather have the close button quit.

If the icon is not visible on Windows 11, it is in the tray overflow: Windows hides new tray icons by default — open **Settings → Personalisation → Taskbar → Other system tray icons** and switch GetWort on (or drag it onto the taskbar). On Linux the tray needs `libayatana-appindicator3`, which the `.deb` pulls in.

### Browser extension

`extension/` is a Manifest V3 add-on with no build step for development:

1. **Chrome / Edge** — `chrome://extensions` → *Developer mode* → *Load unpacked* → pick `extension/`.
2. **Firefox** — `./extension/build.sh` once, then `about:debugging#/runtime/this-firefox` → *Load Temporary Add-on* → **`extension/dist/firefox/manifest.json`**. Loading `extension/manifest.json` gives you the Chromium build: it uses `background.service_worker`, which Firefox never runs, so it installs and does nothing.
3. **Store packages** — `./extension/build.sh` writes `extension/dist/GetWort-<version>-chrome.zip` and `…-firefox.zip` (the Firefox one swaps `background.service_worker` for the event-page `background.scripts`, which is what AMO accepts). The `extension` workflow signs and uploads to addons.mozilla.org with the `AMO_JWT_ISSUER` / `AMO_JWT_SECRET` secrets; see [`extension/README.md`](extension/README.md).
3. The engine publishes its port in `ipc.json`, so the extension follows the app instead of you typing a number. The app binds `5178` first and only walks up (to `5197`) when something else owns it; `GETWORT_PORT=5178` pins it.

What it does:

- right-click a link, image, video or the page → **Download with GetWort**;
- optionally **take over** the browser's own downloads (cancel + hand the URL to the engine);
- the popup adds the current tab's URL with a priority, and lists the last five tasks;
- the engine answers CORS only for `chrome-extension://` / `moz-extension://` origins, so a random web page still cannot drive it.

**Capture rules.** *Options* has a master *Pause capture* switch, a *Sites to leave alone* list (host fragments, one per line), an extension allow-list, a minimum size and the bypass key — the same rule set a capture hook needs before it is allowed to touch a download. Holding the bypass key on a link always wins.

**How a click becomes a download.** The extension does not rely on one hook: a content script stops clicks on file links *before* the browser starts anything (and replays the click if the engine declines), Chromium's `downloads.onDeterminingFilename` holds a download that slipped past it so the engine can accept or refuse it after the response headers, and Firefox's `downloads.onCreated` cancels the download immediately and hands it back with `downloads.download()` if the engine was not there. Hold `Alt` (or `Ctrl`/`Shift`/`Cmd`) on a link to leave it to the browser.

**The extension finds the engine by itself.** The desktop app listens on `127.0.0.1:5178` and only walks up to 5197 when that port is taken; the extension probes 5178…5197 (plus the port it remembers), caches the answer and rescans when a call fails — so you never have to type a port, even after a restart on a different one. *Options → Find my engine* runs the scan on demand.

### Developing the UI

```bash
npm install
npm run dev        # Vite on :5173, proxies /api (including SSE) to :5178
npm run build      # rebuilds web/dist — commit it, the engine embeds it
```

The engine embeds `web/dist` at compile time, so after changing the UI either rebuild it (`npm run build`) or run the Vite dev server next to the engine. CI fails if `web/dist` is out of date.

### Configuration

| Variable | Default | Meaning |
|---|---|---|
| `GETWORT_PORT` (or `PORT`) | `5178` | API/UI port when running the engine directly |
| `GETWORT_HOST` | `127.0.0.1` | Bind address. Keep it on loopback unless you really mean it |
| `GETWORT_DATA_DIR` | OS config dir | Where `state.json` lives |
| `GETWORT_DOWNLOAD_DIR` | `~/Downloads/GetWort` | Default download folder |
| `GETWORT_TOKEN` | — | API token, when the engine requires one (used by the CLI) |

The desktop app always binds to a free loopback port and stores state in the OS config directory.

Settings live in `state.json` and are edited in a **two-pane dialog**: a searchable list of sections on the left — General, Appearance, Downloads, Rules, Watchers, Speed & queues, Connection, Scheduler, Automation, Browser integration, Data, Tools, About — and grouped cards on the right. Everything saves as you type or drag; there is no OK button. See `docs/screenshots/settings-automation.png` and `settings-search.png` for the automation and search states, and `settings-speed.png` / `settings-tools.png` / `settings-about.png` for the round-four additions.

### How it works

```
┌────────────────────────  Webview window (Tauri) / Browser  ───────────────────────────┐
│  React UI  ── REST (commands) ─┐                        ┌─ SSE (progress, toasts) ◀──  │
└────────────────────────────────┼────────────────────────┼─────────────────────────────┘
                                 ▼                        │
┌───────────────────────────────  Rust engine (one binary)  ────────────────────────────┐
│  axum server ─→ Manager ─→ Queue / scheduler ─→ download jobs × N ─→ reqwest + fs      │
│                    │              │                    │                                │
│                    │              └── maxConcurrent    ├── segments {start, pos, end}    │
│                    └── state.json (atomic writes)      └── <file>.getwort.part           │
│  static files: the React build, embedded with include_dir!                             │
└────────────────────────────────────────────────────────────────────────────────────────┘
```

Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the engine internals (probing, segmentation, resume, retries, rate limiting, crash safety) and the full API reference.

### API in one look

| Method & path | Purpose |
|---|---|
| `GET /api/health` | Liveness + version, and who we are: `{app, name, version, engine, desktop, tokenRequired, pairing}` |
| `POST /api/pair` | `{code}` → `{token, version}` — the extension trades the pairing code for the API token (`403` on a wrong code) |
| `GET /api/state` | Downloads, settings, system info, stats |
| `POST /api/downloads` | Add one URL or a batch (`urls[]`, `dir`, `fileName`, `connections`, `checksum`, `start`, `mirrors[]`, `priority`, `limit`, `maxRetries`) |
| `POST /api/capture` | `{url, dir?, fileName?, headers?}` → the row created **Paused** with `needsTarget`, plus the probe's `size`/`resumable`/`contentType` and `{free, total, remembered}` for the save dialog |
| `POST /api/downloads/:id/target` | `{dir, fileName, category, start, remember, note}` — answers a capture; `start: false` is *Download later* |
| `GET /api/space?path=` | `{path, free, total}` — free space behind a folder (walks up to the nearest parent that exists) |
| `POST /api/downloads/:id/action` | `pause`, `resume`, `retry`, `start`, `cancel`, `open`, `reveal`, `priority` (`{value: 0-2}`), `limit` (`{value: bytes/s}`, 0 = global) |
| `DELETE /api/downloads/:id?file=1` | Remove from the list, optionally delete the file |
| `POST /api/downloads/actions` | `pause-all`, `resume-all`, `clear-completed` |
| `GET`/`PATCH /api/settings` | Read or change settings |
| `GET /api/browse?path=` | Folder picker backend |
| `POST /api/open` | `{path}` to open a file, `{target: "downloads" \| "data"}` for a folder, `{target: "url", path}` for an http(s) link |
| `GET /api/stats` | `{stats, history, uptime}` — counter totals and the speed graph |
| `GET /api/downloads/export` | Portable JSON of the list (URLs, mirrors, priorities, limits) |
| `POST /api/downloads/import` | `{data, format: "getwort" \| "aria2" \| "metalink", start}` — metalink is also detected from the content |
| `GET /api/events` | Server-Sent Events: `hello`, `download`, `removed`, `settings`, `toast`, `turbo` |
| `POST /api/turbo` | `{minutes}` — lift every speed limit until the timer ends (`0` cancels) |
| `POST /api/watchers/check` | Poll every watcher now instead of waiting for the ten-minute tick |
| `GET /api/logs` | Recent engine activity: `{logs: [{at, level, message}]}` |
| `GET /api/history` | Finished downloads, day buckets and host totals: `{entries, days, hosts, today}` |
| `DELETE /api/history` | Clear the finished list (the day/host totals stay) |
| `GET /api/stats/daily` | `{days: [{day, bytes}], hosts: [{host, bytes, files}]}` for the calendar |
| `POST /api/webhook/test` | Send one signed test payload and report `{ok, status, attempts}` |
| `GET /api/mission` | Everything Mission Control shows: `{queue, speed, bytes, hosts, disk, dna, automation, alerts, uptime}` |
| `GET /api/dna` | File DNA ledger: `{entries: [{id, fileName, path, url, host, size, sha256, state, checkedAt, versions}], total, missing, changed}` |
| `POST /api/dna/verify` | `{id}` rehashes one file; `{}` hashes up to 20 entries that never had a hash |
| `GET /api/pipelines` | `{pipelines, templates}` — AutoPilot as stored in the settings |
| `POST /api/pipelines/run` | `{pipelineId, downloadId?}` → one run now (newest finished file when no id is given) |
| `GET /api/pipelines/runs` | The last 40 runs, newest first, each with its step-by-step lines |
| `GET /api/native` | Native messaging manifests: where they would live, which exist, and this binary's path |
| `POST /api/native/install` | `{extensionId}` → writes the browser manifests (`{written, failed, host, binary}`) |
| `GET /api/hosts` | Per-host budget: `{hosts: [{host, active, limit, learned, learnedSeconds}], sockets, granted, waits, maxPerHost}` |
| `POST /api/hosts/forget` | `{host}` to drop a learned limit for one host, `{}` for all of them |
| `GET /api/update` | Latest GitHub release vs. the running version |
| `POST /api/tools/hash` | `{path, algorithm}` → SHA-256 / SHA-1 / MD5 of a local file |
| `POST /api/tools/check` | `{url}` → status, size, range support, content type, latency |
| `POST /api/tools/cleanup` | Delete stray `*.getwort.part` files nobody owns |

### Project layout

```
getwort/
├── Cargo.toml           workspace: engine + src-tauri
├── engine/              Rust crate: engine, queue, API, embedded UI
│   └── src/
│       ├── net.rs         shared reqwest client
│       ├── probe.rs       1-byte range probe → size, ranges, filename
│       ├── job.rs         worker pool, work stealing, retries, fsync + rename
│       ├── manager.rs     queue, scheduler, events, settings, OS integration
│       ├── api.rs         REST + SSE + embedded static files (axum)
│       ├── store.rs       crash-safe JSON persistence
│       ├── ratelimit.rs   token bucket
│       └── config.rs      paths, defaults, disk info
├── src-tauri/           Tauri 2 shell: boot the engine, open the window
├── web/                 React UI (Vite); web/dist is committed
├── extension/           Manifest V3 browser bridge (Chrome/Edge/Firefox)
├── build/               app icon source (png/ico)
└── .github/workflows/   CI: cargo test, cargo check on Linux + Windows, installers on tags
```

### Tests

```bash
cargo test -p getwort-engine
```

Unit tests cover filename sanitising, header parsing, segment planning and stealing, categories, the clock window parser, aria2 input-file parsing, rate parsing, state persistence, checksum helpers and the RSS/Atom link extractor used by the watchers. End-to-end tests run a real axum source server and check the full pipeline: multi-connection downloads, pause/resume, checksum verification, mirror fallback, priority ordering, per-download limits and that the worker pool writes every byte exactly once. CI runs them on every push and pull request.

### Security notes

- The API binds to `127.0.0.1` by default and has no authentication: it is meant for your machine only.
- If you need it from another device, turn on **Settings → Connection → API access**: set a token (every `/api` call then needs `Authorization: Bearer <token>` or `?token=`, except `/api/health` and `/api/pair`), and only then switch **Listen on the local network** on. The token and the WebDAV password live in `state.json` in clear text — it is a LAN convenience, not a vault.
- Downloads only use `http(s)`; filenames are sanitised, nothing is executed after download.
- The Tauri window has no IPC surface: the UI talks to the local engine over HTTP only.

### Roadmap

The short list below is the public version of [`docs/IDEAS.md`](docs/IDEAS.md), which carries the concrete method for each one (files, data structures, protocol details, effort).

- A **Finished** page: every completed file with its size, duration, average speed, checksum result and upload status, not just the last toast
- *Try another mirror* straight from the failure toast, without opening the details panel
- Auto-extract archives (zip/tar) into a sibling folder after a successful download
- "Tell me when this one is done": pin a download so only it raises a notification in a long queue
- A *Test* button per host in *Servers in use* (latency, range support) instead of only the counter
- Custom cue files: drop a short WAV next to the four built-in sets
- A QR code in *Settings → Connection* so a phone can open LAN mode without typing the address
- BitTorrent / magnet links
- Scheduling windows (start/stop hours) per queue
- Per-chunk checksums inside metalink files
- S3 / object-storage uploads next to WebDAV
- macOS packaging

### License

MIT — see [LICENSE](LICENSE).

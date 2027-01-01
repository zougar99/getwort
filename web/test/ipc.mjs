/**
 * The desktop's own path: no port, no token, no HTTP for the API.
 *
 * `smoke.mjs` mounts the bundle the way a *browser tab* uses it — relative paths,
 * a token in the header, a fixture server on loopback. This mounts the same built
 * bundle the way the *desktop shell* uses it: `window.__TAURI__` present and
 * `window.__GETWORT_IPC__ === true`, so every `/api/...` call must go through
 * `invoke('api_request', …)` and the fixture server must see nothing but the event
 * stream.
 *
 * That is the claim Phase A makes — "the desktop does not need the engine's port or
 * the API token" — and it is asserted, not described:
 *
 *   1. the bundle renders and shows engine data that only arrived over IPC;
 *   2. `api_request` was called for the routes the app loads on start;
 *   3. the fixture server received no `/api/...` request except the event stream;
 *   4. no argument passed to the shell carried a token.
 *
 * What it does not prove: that the Rust `api_request` command exists. That is
 * `src-tauri/src/main.rs` and a compile — `docs/architecture/DESKTOP-BRIDGE.md`
 * says so, and the flag stays off until that compile has run.
 *
 * Run: node test/ipc.mjs
 */
import { readFileSync, readdirSync } from 'node:fs';
import { createServer } from 'node:http';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { JSDOM } from 'jsdom';

const here = dirname(fileURLToPath(import.meta.url));
const dist = join(here, '..', 'dist');
const bundle = join(dist, 'assets', readdirSync(join(dist, 'assets')).find((name) => name.endsWith('.js')));

let passed = 0;
let failed = 0;
function ok(label, condition, detail = '') {
  if (condition) {
    passed += 1;
    console.log(`PASS  ${label}`);
  } else {
    failed += 1;
    console.log(`FAIL  ${label}${detail ? `\n        ${detail}` : ''}`);
  }
}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// --------------------------------------------------------------- fixture engine
const settings = {
  downloadDir: 'C:\\Users\\werlist99\\Downloads',
  maxConcurrent: 3,
  connections: 8,
  speedLimit: 0,
  scheduleLimit: 0,
  proxy: '',
  userAgent: '',
  onCompleteCommand: '',
  theme: 'system',
  notify: true,
  utcOffsetMinutes: 60,
  doneDialog: true,
  uploadUrl: '',
  webhookUrl: '',
  torrentEnabled: false,
  torrentListenPort: 6881,
  lanEnabled: false,
};

const download = {
  id: 'dl-1',
  url: 'https://example.com/debian-13.iso',
  fileName: 'debian-13.iso',
  dir: settings.downloadDir,
  totalBytes: 1024 * 1024,
  downloadedBytes: 512 * 1024,
  status: 'downloading',
  speed: 2048,
  progress: 50,
  connections: 4,
  createdAt: Date.now(),
  segments: [],
  retries: 0,
  priority: 1,
};

const routes = {
  '/api/state': {
    downloads: [download],
    settings,
    system: {
      dataDir: 'C:\\Users\\werlist99\\AppData\\Roaming\\GetWort',
      version: '1.6.0',
      os: 'windows',
      arch: 'x86_64',
      engine: '1.6.0',
      ffmpeg: false,
      platform: 'windows',
    },
    stats: { active: 1, queued: 0, currentSpeed: 2048, totalDownloaded: 0, lifetimeBytes: 0 },
  },
  '/api/events/ticket': { ticket: 'fixture-ticket', expires_ms: 30000 },
  '/api/settings': { settings },
  '/api/stats': { stats: {}, history: [], uptime: 60 },
  '/api/native': { host: 'com.getwort.host', installed: [], problems: [] },
  '/api/hosts': { hosts: [] },
  '/api/logs': { logs: [] },
  '/api/history': { entries: [], total: 0 },
  '/api/diagnostics': { ok: true },
  '/api/update': { available: false, version: '1.6.0' },
  '/api/mission': { items: [] },
  '/api/dna': { entries: [] },
  '/api/pipelines': { pipelines: [], templates: [] },
  '/api/pipelines/runs': { runs: [] },
};

const httpRequests = [];
const server = createServer((req, res) => {
  const path = (req.url || '/').split('?')[0];
  httpRequests.push(path);
  if (path === '/api/events') {
    res.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache' });
    res.write(': connected\n\n');
    return; // held open: the app keeps an EventSource here
  }
  const body = routes[path];
  res.writeHead(body === undefined ? 404 : 200, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify(body === undefined ? { error: `no fixture for ${path}` } : body));
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const base = `http://127.0.0.1:${server.address().port}`;

// ---------------------------------------------------------------------- the DOM
/**
 * Mount the built bundle in a window of its own.
 *
 * `ipc` decides what the shell looks like: with the flag and a working `invoke`
 * the page must use IPC; with an `invoke` that throws it must fall back to HTTP
 * and still draw itself. Both are run, because a seam that has only ever been
 * tested one way is half a seam.
 */
function mount({ ipc, invokeFn }) {
  const errors = [];
  /** Every `listen(channel, handler)` the page made, so a frame can be delivered. */
  const listened = [];
  /** How many `EventSource`s the page opened: over IPC there must be none. */
  const sources = [];
  const dom = new JSDOM(readFileSync(join(dist, 'index.html'), 'utf8'), {
    // The real shell serves the bundle from `tauri://localhost`; the origin here
    // is irrelevant because the IPC path may not use the network at all.
    url: `${base}/`,
    pretendToBeVisual: true,
    runScripts: 'outside-only',
  });
  const { window } = dom;

  window.__TAURI__ = {
    core: { invoke: invokeFn },
    event: {
      listen: async (event, handler) => {
        listened.push({ event, handler });
        return () => {
          listened.splice(listened.indexOf(handler), 1);
        };
      },
    },
  };
  if (ipc) window.__GETWORT_IPC__ = true;

  window.matchMedia = (query) => ({
    matches: false,
    media: query,
    onchange: null,
    addEventListener() {},
    removeEventListener() {},
    addListener() {},
    removeListener() {},
    dispatchEvent() {
      return false;
    },
  });
  window.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  window.IntersectionObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  };
  window.EventSource = class {
    constructor(url) {
      this.url = url;
      sources.push(url);
      this.readyState = 0;
      setTimeout(() => {
        this.readyState = 1;
        this.onopen && this.onopen();
      }, 0);
    }
    addEventListener() {}
    removeEventListener() {}
    close() {
      this.readyState = 2;
    }
  };
  window.HTMLElement.prototype.scrollIntoView = function scrollIntoView() {};
  window.scrollTo = () => undefined;
  const realFetch = globalThis.fetch;
  window.fetch = (input, init) => {
    const url = typeof input === 'string' ? input : input.url;
    return realFetch(url.startsWith('/') ? `${base}${url}` : url, init);
  };
  window.prompt = () => null;
  window.confirm = () => true;
  window.console.error = (...args) => errors.push(args.join(' '));
  window.addEventListener('error', (event) => errors.push(String(event.error || event.message)));
  window.addEventListener('unhandledrejection', (event) => errors.push(String(event.reason)));

  window.eval(readFileSync(bundle, 'utf8'));
  return { window, errors, listened, sources };
}

// ============================================================ phase 1: over IPC
const calls = [];
const invokeOk = async (command, args) => {
  calls.push({ command, args });
  if (command === 'pairing_secrets') return { apiToken: '', pairingCode: '', pairingExpiresAt: 0 };
  if (command !== 'api_request') throw new Error(`unexpected command ${command}`);
  const path = String(args?.path ?? '').split('?')[0];
  const body = routes[path];
  return {
    status: body === undefined ? 404 : 200,
    body: JSON.stringify(body === undefined ? { error: `no fixture for ${path}` } : body),
  };
};

const first = mount({ ipc: true, invokeFn: invokeOk });
await sleep(1200);
const window = first.window;
const errors = first.errors;

// ---------------------------------------------------------------------- the claims
const text = window.document.body.textContent || '';

ok('the bundle renders under the shell', (window.document.getElementById('root')?.childElementCount ?? 0) > 0);
ok(
  'engine data arrived over IPC and is on screen',
  /debian-13\.iso/.test(text),
  'the fixture download is not in the DOM',
);

const apiRequests = calls.filter((call) => call.command === 'api_request');
ok(
  'the shell was asked for the routes the app loads on start',
  apiRequests.some((call) => call.args?.path === '/api/state') &&
    apiRequests.some((call) => String(call.args?.path || '').startsWith('/api/')),
  `calls: ${apiRequests.map((call) => call.args?.path).join(', ') || 'none'}`,
);
ok(
  'every IPC call is a method, a path and a body — nothing else',
  apiRequests.every((call) => {
    const keys = Object.keys(call.args || {}).sort();
    return keys.every((key) => ['method', 'path', 'body'].includes(key));
  }),
  `keys: ${JSON.stringify(apiRequests.map((call) => Object.keys(call.args || {})))}`,
);
ok(
  'no token was passed to the shell',
  !JSON.stringify(calls).match(/authorization|bearer|token/i),
  'a credential appears in the IPC arguments',
);

// The live interface, over the shell's own channel rather than a stream the page
// opened itself: that stream is the last thing that needed the token.
const channel = first.listened.find((entry) => entry.event === 'getwort-event');
ok('the page subscribed to the shell\'s event channel', Boolean(channel), `listened: ${first.listened.map((e) => e.event).join(', ') || 'nothing'}`);
ok(
  'the page opened no SSE stream of its own',
  first.sources.length === 0,
  `EventSource: ${first.sources.join(', ')}`,
);
if (channel) {
  channel.handler({ payload: JSON.stringify({ type: 'toast', level: 'info', message: 'hello-from-the-shell' }) });
  await sleep(300);
  const afterToast = first.window.document.body.textContent || '';
  ok(
    'a frame from the shell changes the interface',
    /hello-from-the-shell/.test(afterToast),
    'the toast the shell delivered is not on screen',
  );
}

const nonStreaming = httpRequests.filter((path) => !path.startsWith('/api/events'));
ok(
  'the API never touched HTTP',
  nonStreaming.length === 0,
  `HTTP saw: ${nonStreaming.join(', ')}`,
);
ok(
  'the event stream is the only HTTP request left',
  httpRequests.every((path) => path.startsWith('/api/events')),
  `HTTP saw: ${httpRequests.join(', ')}`,
);

if (errors.length) {
  console.log('\nconsole errors and rejections (over IPC):');
  for (const line of errors.slice(0, 20)) console.log(`  - ${line.slice(0, 400)}`);
}

// ================================================== phase 2: the shell cannot answer
//
// A shell that advertises the command and then throws is the one failure the flag
// cannot prevent — a half-deployed shell, a command that panicked. The page must
// not white-screen on it: it falls back to HTTP for the rest of the session and
// says so once.
const httpBefore = httpRequests.length;
const brokenCalls = [];
const invokeBroken = async (command) => {
  brokenCalls.push(command);
  throw new Error('api_request is not available in this build');
};
const second = mount({ ipc: true, invokeFn: invokeBroken });
await sleep(1500);
const secondText = second.window.document.body.textContent || '';
const fallbackHttp = httpRequests.slice(httpBefore).filter((path) => !path.startsWith('/api/events'));

ok(
  'a shell that throws does not white-screen the app',
  (second.window.document.getElementById('root')?.childElementCount ?? 0) > 0 && /debian-13\.iso/.test(secondText),
  'the app did not render its data after the shell refused',
);
ok(
  'the page fell back to HTTP for the rest of the session',
  fallbackHttp.some((path) => path.startsWith('/api/')),
  `HTTP saw: ${fallbackHttp.join(', ') || 'nothing'}`,
);
ok(
  'a shell that throws leaves the page on the engine\'s own stream',
  second.sources.length > 0,
  'the page never opened an EventSource after the shell failed',
);
ok(
  'the stream opened over HTTP carries only a single-use ticket',
  second.sources.length > 0 &&
    second.sources.every((url) => url.includes('/api/events?ticket=fixture-ticket') && !url.includes('token=')),
  `EventSource URLs: ${second.sources.join(', ')}`,
);
ok(
  'the fallback asked once, not once per request',
  brokenCalls.filter((command) => command === 'api_request').length === 1,
  `api_request was invoked ${brokenCalls.filter((c) => c === 'api_request').length} times`,
);

if (second.errors.length) {
  console.log('\nconsole errors and rejections (broken shell):');
  for (const line of second.errors.slice(0, 20)) console.log(`  - ${line.slice(0, 400)}`);
}

server.close();
console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

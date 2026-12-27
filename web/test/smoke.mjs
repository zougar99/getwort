/**
 * The app, rendered: does it actually draw itself, and does every settings
 * section survive being opened?
 *
 * There is no browser in this sandbox and no way to compile the Rust half, so
 * this is the closest thing to "run the app" that can be done here: the *built*
 * bundle (dist/assets/index-*.js, the exact file the desktop app embeds) is
 * mounted in jsdom against a local server that speaks the engine's JSON shapes.
 *
 * What it proves: the bundle evaluates, React renders without throwing, the
 * settings modal opens, and all twelve sections render with the engine's real
 * field names. What it does not prove: anything about Rust, the window, or a
 * real browser's layout.
 *
 * Run: node test/smoke.mjs
 */
import { readFileSync, readdirSync } from 'node:fs';
import { createServer } from 'node:http';
import { fileURLToPath, pathToFileURL } from 'node:url';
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

// ------------------------------------------------------------------ fixture API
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
  url: 'https://example.com/file.iso',
  fileName: 'file.iso',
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

const state = {
  downloads: [download],
  settings,
  system: {
    dataDir: 'C:\\Users\\werlist99\\AppData\\Roaming\\GetWort',
    version: '2.2.0',
    os: 'windows',
    arch: 'x86_64',
    engine: '2.2.0',
    ffmpeg: false,
    platform: 'windows',
  },
  stats: { active: 1, queued: 0, currentSpeed: 2048, totalDownloaded: 0, lifetimeBytes: 0 },
};

const nativeStatus = {
  host: 'com.getwort.host',
  binary: 'C:\\Users\\werlist99\\AppData\\Local\\GetWort\\getwort-server.exe',
  firefoxId: 'getwort@zougar99.github.io',
  manifests: ['C:\\Users\\werlist99\\AppData\\Roaming\\GetWort\\com.getwort.host.json'],
  installed: ['C:\\Users\\werlist99\\AppData\\Roaming\\GetWort\\com.getwort.host.json'],
  app: 'C:\\Users\\werlist99\\AppData\\Local\\GetWort\\getwort-app.exe',
  listening: 5178,
  problems: [],
};

const routes = {
  '/api/state': state,
  '/api/settings': { settings, system: state.system },
  '/api/stats': { stats: state.stats, history: [], uptime: 60 },
  '/api/native': nativeStatus,
  '/api/hosts': { hosts: [] },
  '/api/logs': { logs: [] },
  '/api/history': { entries: [], total: 0 },
  '/api/diagnostics': { ok: true },
  '/api/update': { available: false, version: '2.2.0' },
  '/api/mission': { items: [] },
  '/api/dna': { entries: [] },
  '/api/pipelines': { pipelines: [], templates: [] },
  '/api/pipelines/runs': { runs: [] },
};

const requests = [];
const server = createServer((req, res) => {
  const path = (req.url || '/').split('?')[0];
  requests.push(path);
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
const errors = [];
const dom = new JSDOM(readFileSync(join(dist, 'index.html'), 'utf8'), {
  url: `${base}/`,
  pretendToBeVisual: true,
  runScripts: 'outside-only',
});
const { window } = dom;

// jsdom lacks these; a real browser has all of them, so providing them here is
// supplying the browser, not patching the app.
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

// The bundle calls the API with relative paths; in jsdom that needs an absolute
// origin, so every fetch is rewritten to the fixture server.
const realFetch = globalThis.fetch;
window.fetch = (input, init) => {
  const url = typeof input === 'string' ? input : input.url;
  return realFetch(url.startsWith('/') ? `${base}${url}` : url, init);
};
window.prompt = () => null;
window.confirm = () => true;

window.console.error = (...args) => {
  errors.push(args.map(String).join(' '));
};
window.addEventListener('error', (event) => errors.push(`window error: ${event.message}`));
window.addEventListener('unhandledrejection', (event) =>
  errors.push(`unhandled rejection: ${event.reason && event.reason.message ? event.reason.message : event.reason}`),
);

// React and everything else read these off the global object, exactly as they
// would in a browser.
const globals = [
  'window',
  'document',
  'navigator',
  'location',
  'history',
  'localStorage',
  'sessionStorage',
  'HTMLElement',
  'Element',
  'Node',
  'Event',
  'CustomEvent',
  'MouseEvent',
  'KeyboardEvent',
  'DOMParser',
  'XMLHttpRequest',
  'FormData',
  'Blob',
  'File',
  'FileList',
  'getComputedStyle',
  'requestAnimationFrame',
  'cancelAnimationFrame',
  'matchMedia',
  'ResizeObserver',
  'IntersectionObserver',
  'EventSource',
  'fetch',
];
// jsdom implements the whole browser surface (MutationObserver, Range, CSS,
// DOMRect, performance, getComputedStyle...) — take all of it rather than
// maintaining a list that is always one entry short.
for (const name of Object.getOwnPropertyNames(window)) {
  if (name in globalThis && !globals.includes(name)) continue;
  if (!globals.includes(name)) globals.push(name);
}

for (const name of globals) {
  const value = window[name];
  const bound = typeof value === 'function' && name !== 'window' ? value.bind(window) : value;
  try {
    globalThis[name] = bound;
  } catch {
    // `navigator` is a getter on Node's global: define it instead of assigning.
    Object.defineProperty(globalThis, name, { value: bound, configurable: true, writable: true });
  }
}
if (!globalThis.requestAnimationFrame) globalThis.requestAnimationFrame = (cb) => setTimeout(cb, 16);

// React decides it is in a browser by looking for this.
globalThis.IS_REACT_ACT_ENVIRONMENT = false;

let failedImport = '';
try {
  await import(pathToFileURL(bundle).href);
} catch (error) {
  failedImport = error && error.stack ? error.stack : String(error);
}

ok('the bundle evaluates', failedImport === '', failedImport.split('\n').slice(0, 4).join('\n        '));
await sleep(400);

const root = window.document.getElementById('root');
ok('React rendered something', Boolean(root && root.children.length), root ? root.innerHTML.slice(0, 200) : 'no #root');
ok(
  'the fixture engine was asked for state',
  requests.includes('/api/state'),
  `asked: ${requests.slice(0, 8).join(', ')}`,
);

// ---------------------------------------------------------- every settings page
const clickByText = (label) => {
  const nodes = [...window.document.querySelectorAll('button, a, [role="tab"], li')];
  const target = nodes.find((node) => (node.textContent || '').trim() === label);
  if (target) target.dispatchEvent(new window.MouseEvent('click', { bubbles: true }));
  return Boolean(target);
};

// The gear has no text, so the trigger is found by text first and by title second. It is focused
// *before* the click, because a dialog is expected to hand the focus back to whatever it took it
// from, and that only works if the test stands where a keyboard user would.
const findSettingsTrigger = () =>
  [...window.document.querySelectorAll('button, a, [role="tab"]')].find(
    (node) => ['Settings', 'Open settings'].includes((node.textContent || '').trim()),
  ) ??
  [...window.document.querySelectorAll('button')].find((button) =>
    /settings/i.test(button.getAttribute('title') || button.getAttribute('aria-label') || ''),
  );
const settingsTrigger = findSettingsTrigger();
if (settingsTrigger) {
  settingsTrigger.focus();
  settingsTrigger.dispatchEvent(new window.MouseEvent('click', { bubbles: true }));
}
await sleep(250);
ok('the settings modal opens', Boolean(window.document.querySelector('.settings-modal, [class*="settings"]')));

const sections = [
  'General',
  'Appearance',
  'Downloads',
  'Rules',
  'Watchers',
  'Speed & queues',
  'Connection',
  'Scheduler',
  'Automation',
  'Browser integration',
  'Data',
  'Tools',
  'About',
];

for (const label of sections) {
  const before = errors.length;
  const found = clickByText(label);
  await sleep(120);
  ok(
    `settings · ${label}`,
    found && errors.length === before,
    !found ? 'the section is not in the list' : errors.slice(before).join(' | ').slice(0, 300),
  );
}

// The browser-integration panel reads fields the engine only started sending in
// 2.2.0; a missing one used to take the whole modal down. Asserted here, after
// the section is opened last, because the modal only renders the open one.
clickByText('Browser integration');
await sleep(200);
const panel = window.document.body.textContent || '';
ok(
  'browser integration shows the repaired state',
  /com\.getwort\.host/.test(panel) || /Repair now/.test(panel),
  'neither the manifest path nor the Repair button is on screen',
);

// -------------------------------------------------------- the dialog's own behaviour
//
// Only reachable from a keyboard, and only wrong in ways a mouse user never sees: Tab used to walk
// out of an open dialog into the app behind it, and closing one left the focus nowhere at all.
const dialogOf = () => window.document.querySelector('[role="dialog"][aria-modal="true"]');
const focused = () => window.document.activeElement;
const tabbable = (root) =>
  [...root.querySelectorAll('a[href], button, input, select, textarea, [tabindex]:not([tabindex="-1"])')].filter(
    (element) => !element.disabled && element.getAttribute('aria-hidden') !== 'true' && element.tabIndex !== -1,
  );
const press = (key, init = {}) => {
  const event = new window.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init });
  (focused() || window.document.body).dispatchEvent(event);
  return event;
};

await sleep(120);
const dialog = dialogOf();
ok('the settings dialog is a modal dialog', Boolean(dialog), 'no [role="dialog"][aria-modal="true"]');
ok(
  'opening it moves the focus inside',
  Boolean(dialog && dialog.contains(focused())),
  `focus is on ${focused()?.tagName ?? 'nothing'}`,
);

const controls = dialog ? tabbable(dialog) : [];
const firstControl = controls[0];
const lastControl = controls[controls.length - 1];
ok('the dialog has controls to move between', controls.length > 1, `${controls.length} control(s)`);

if (firstControl && lastControl) {
  lastControl.focus();
  const forward = press('Tab');
  ok(
    'Tab at the last control wraps to the first, not into the page behind',
    focused() === firstControl && forward.defaultPrevented,
    `focus went to ${focused()?.tagName ?? 'nothing'}`,
  );

  firstControl.focus();
  const backward = press('Tab', { shiftKey: true });
  ok(
    'Shift+Tab at the first control wraps to the last',
    focused() === lastControl && backward.defaultPrevented,
    `focus went to ${focused()?.tagName ?? 'nothing'}`,
  );
}

press('Escape');
await sleep(200);
ok('Escape closes it', !dialogOf(), 'still open after Escape');
ok(
  'and the focus goes back where it came from',
  Boolean(settingsTrigger) && focused() === settingsTrigger,
  `focus is on ${focused()?.tagName ?? 'nothing'}`,
);

if (errors.length) {
  console.log('\nconsole errors and rejections:');
  for (const line of errors.slice(0, 20)) console.log(`  - ${line.slice(0, 400)}`);
}

server.close();
console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

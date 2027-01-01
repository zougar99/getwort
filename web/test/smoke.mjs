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

// Three downloads, not one: with a single row "select all" and "select the one row" are the same
// assertion, and a broken Ctrl+A would pass it. The extra two are queued, so the totals in `stats`
// still describe the one active transfer.
const queued = (id, fileName, priority) => ({
  ...download,
  id,
  url: `https://example.com/${fileName}`,
  fileName,
  downloadedBytes: 0,
  status: 'queued',
  speed: 0,
  progress: 0,
  connections: 0,
  priority,
});

const state = {
  downloads: [download, queued('dl-2', 'archive.zip', 2), queued('dl-3', 'notes.pdf', 3)],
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
  '/api/events/ticket': { ticket: 'fixture-ticket', expires_ms: 30000 },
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
window.__eventSourceUrls = [];
window.EventSource = class {
  constructor(url) {
    this.url = url;
    window.__eventSourceUrls.push(String(url));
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

// The About section now prints its shortcut list from `src/shortcuts.ts`, the same table the window
// handler is typed against — so this assertion is about the wiring, not about a hand-written list.
clickByText('About');
await sleep(150);
const shortcutRows = Array.from(window.document.querySelectorAll('.shortcut-grid .shortcut')).map((row) =>
  row.textContent?.replace(/\s+/g, ' ').trim(),
);
ok(
  'the settings page lists the keys the window answers, from the shared table',
  shortcutRows.some((row) => /^Ctrl \+ A/.test(row ?? '')) &&
    shortcutRows.some((row) => /^Ctrl \+ K/.test(row ?? '')) &&
    shortcutRows.some((row) => /^Ctrl \+ F/.test(row ?? '')) &&
    shortcutRows.length >= 8,
  shortcutRows.join(' | ').slice(0, 300),
);

// Every key the shortcut card can print has to exist in all three dictionaries, or the card shows a
// raw `shortcut.…` token in Arabic and French. Read from the source so a key added to `en` alone fails
// here instead of in a screenshot nobody looks at.
const i18nSource = readFileSync(join(here, '..', 'src', 'i18n.ts'), 'utf8');
const dictKeys = (lang) => {
  const start = i18nSource.indexOf(`const ${lang}: Dict = {`);
  const end = i18nSource.indexOf('\n};', start);
  return new Set(
    [...i18nSource.slice(start, end).matchAll(/^\s*'([^']+)':/gm)].map((match) => match[1]),
  );
};
const shortcutKeys = [
  'shortcut.new', 'shortcut.palette', 'shortcut.search', 'shortcut.selectAll', 'shortcut.escape',
  'shortcut.submit', 'shortcut.open', 'shortcut.tick', 'bulk.label', 'bulk.priority',
];
const missingByLang = ['en', 'ar', 'fr'].map((lang) => {
  const keys = dictKeys(lang);
  const missing = shortcutKeys.filter((key) => !keys.has(key));
  return missing.length ? `${lang}: ${missing.join(', ')}` : null;
}).filter(Boolean);
ok(
  'every shortcut string exists in English, Arabic and French',
  missingByLang.length === 0,
  missingByLang.join(' | '),
);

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

// A skip link, because the toolbar and the sidebar sit between Tab and the list. First in the
// document, invisible until focused, and it moves the focus rather than only scrolling.
const skip = window.document.querySelector('.skip-link');
ok(
  'the first thing Tab reaches is a skip link',
  Boolean(skip) && skip === window.document.querySelector('a, button, input, [tabindex]'),
  `first focusable is <${window.document.querySelector('a, button, input, [tabindex]')?.className}>`,
);
skip?.dispatchEvent(new window.MouseEvent('click', { bubbles: true, cancelable: true }));
await sleep(100);
ok(
  'activating it moves the focus to the content',
  window.document.activeElement?.id === 'main',
  `focus is on <${window.document.activeElement?.tagName.toLowerCase()} id="${window.document.activeElement?.id}">`,
);

// ------------------------------------------------- the shortcuts the app promises
//
// The settings page prints its list from `src/shortcuts.ts`, and the window's handlers are typed
// against the same table, so a documented key with no handler does not compile. What a type cannot
// prove is that each published key actually does its job, and that the keys a text field needs
// still reach the field — that is what this block is for.
const rows = () => window.document.querySelectorAll('.row');
const bulkCount = () => window.document.querySelector('.bulk-count')?.textContent?.trim() ?? '';
const searchField = () => window.document.querySelector('.search-field input');

// Ctrl+F from wherever the focus happens to be: the toolbar used to listen for it privately, which
// meant the browser's own Find dialog opened unless the toolbar had focus.
window.document.activeElement?.blur?.();
press('f', { ctrlKey: true });
await sleep(120);
ok(
  'Ctrl+F reaches the search field from outside the toolbar',
  window.document.activeElement === searchField(),
  `focus went to <${focused()?.tagName.toLowerCase()} class="${focused()?.className}">`,
);

// Now the focus is in a text field. Ctrl+A there must select the text, not the download list, and
// the palette must still open because it is a global command.
press('a', { ctrlKey: true });
await sleep(120);
ok(
  'Ctrl+A in the search field selects text instead of the whole list',
  !bulkCount(),
  `bulk bar says "${bulkCount()}" while typing`,
);

press('k', { ctrlKey: true });
await sleep(150);
ok(
  'Ctrl+K opens the command palette even from inside the search field',
  Boolean(window.document.querySelector('.palette[role="dialog"]')),
  'no .palette[role=dialog] after Ctrl+K',
);

// A dialog owns the keyboard: Ctrl+A inside it must not reach the list behind it.
press('a', { ctrlKey: true });
await sleep(120);
ok(
  'Ctrl+A inside the palette leaves the list alone',
  !bulkCount(),
  `bulk bar says "${bulkCount()}" with the palette open`,
);
press('Escape');
await sleep(150);
ok('and the palette closes on Escape', !window.document.querySelector('.palette'), 'palette still open');

// The palette claims `aria-modal="true"`, so it has to keep the promise: focus in, Tab inside,
// focus back on close. Before it shared `useDialogFocus` with the other dialogs it kept none of them.
const opener = window.document.querySelector('.row');
opener?.focus();
ok('a row can hold the focus before the palette opens', focused() === opener, 'the row did not take focus');
press('k', { ctrlKey: true });
await sleep(200);
const paletteRoot = window.document.querySelector('.palette');
ok(
  'Ctrl+K puts the focus in the palette',
  Boolean(paletteRoot?.contains(focused() ?? null)),
  `focus is on <${focused()?.tagName.toLowerCase()} class="${focused()?.className}">`,
);

const paletteControls = () => [...(paletteRoot?.querySelectorAll('button, input') ?? [])];
const paletteLast = paletteControls().at(-1);
paletteLast?.focus();
press('Tab');
await sleep(80);
ok(
  'Tab at the last palette control wraps to the first',
  focused() === paletteControls()[0],
  `focus went to <${focused()?.tagName.toLowerCase()} class="${focused()?.className}">`,
);

press('Escape');
await sleep(200);
ok(
  'closing the palette hands the focus back to the row it came from',
  !window.document.querySelector('.palette') && focused() === opener,
  `palette ${window.document.querySelector('.palette') ? 'still open' : 'closed'}, focus on <${focused()?.tagName.toLowerCase()} class="${focused()?.className}">`,
);

window.document.activeElement?.blur?.();
const visible = rows().length;
ok('the list has rows to select', visible > 1, `${visible} row(s) on screen — select-all means nothing with one`);

// `x` on a focused row, so a multi-selection is reachable with the keyboard alone.
const rowEls = Array.from(rows());
rowEls[0]?.focus();
press('x');
await sleep(150);
ok('x ticks the row that has the focus', bulkCount() === '1 selected', `bulk bar says "${bulkCount()}"`);
rowEls[1]?.focus();
press('x', { shiftKey: true });
await sleep(150);
ok(
  'Shift+x extends the selection to the next row',
  bulkCount() === '2 selected',
  `bulk bar says "${bulkCount()}"`,
);
press('Escape');
await sleep(150);
ok('and Escape clears it', !bulkCount(), `bulk bar still says "${bulkCount()}"`);
// From a clean state: on the old handler this pressed nothing and the bulk bar stayed empty.
press('a', { ctrlKey: true });
await sleep(150);
ok(
  'Ctrl+A selects every download on screen',
  new RegExp(`^${visible} selected$`).test(bulkCount()),
  `bulk bar says "${bulkCount()}" for ${visible} row(s)`,
);

press('Escape');
await sleep(150);
ok('Escape clears a selection made with the keyboard', !bulkCount(), `bulk bar still says "${bulkCount()}"`);

// Again from the mouse path, so neither Escape assertion depends on the other's setup succeeding.
window.document.querySelector('.row-check')?.dispatchEvent(
  new window.MouseEvent('click', { bubbles: true }),
);
await sleep(150);
ok('a row can still be selected with its checkbox', bulkCount() === '1 selected', `bulk bar says "${bulkCount()}"`);

press('Escape');
await sleep(150);
ok('and Escape clears that selection too', !bulkCount(), `bulk bar still says "${bulkCount()}"`);

// The token must never ride in a URL. The page asks the engine for a short-lived,
// single-use ticket first; the EventSource sees only that.
ok(
  'the event stream opens with a single-use ticket, never the API token',
  window.__eventSourceUrls.length > 0 &&
    window.__eventSourceUrls.every(
      (url) => url.includes('/api/events?ticket=fixture-ticket') && !url.includes('token='),
    ),
  `EventSource URLs: ${JSON.stringify(window.__eventSourceUrls)}`,
);
ok(
  'the page asked the engine for an event ticket before opening the stream',
  requests.includes('/api/events/ticket'),
  `requested: ${JSON.stringify([...new Set(requests)])}`,
);

if (errors.length) {
  console.log('\nconsole errors and rejections:');
  for (const line of errors.slice(0, 20)) console.log(`  - ${line.slice(0, 400)}`);
}

server.close();
console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

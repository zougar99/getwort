/**
 * The capture path, run for real — no browser, but not a mock of the code.
 *
 * `background.js` is loaded into a VM with a `chrome` stand-in and the real
 * `fetch`. A local HTTP server plays the app: `legacy` speaks the published
 * v1.0.2 API (no `/api/capture`), `modern` speaks this branch's API. The test
 * dispatches the same events Chromium dispatches and reads what the extension
 * actually did.
 *
 * Run: node extension/test/capture.test.mjs
 */
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { createConnection } from 'node:net';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import vm from 'node:vm';

const here = dirname(fileURLToPath(import.meta.url));
// The built service worker, not the source: this is what a browser runs, and the
// build is what turns `src/background.ts` plus `src/lib/*` into one script.
const source = readFileSync(join(here, '..', 'dist', 'chrome', 'background.js'), 'utf8');

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

let passed = 0;
let failed = 0;

function eq(actual, expected, label) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) {
    passed += 1;
    console.log(`PASS  ${label}`);
  } else {
    failed += 1;
    console.log(`FAIL  ${label}\n        expected ${JSON.stringify(expected)}\n        got      ${JSON.stringify(actual)}`);
  }
}

// --------------------------------------------------------------- fake engine
async function startEngine(mode, port) {
  const log = [];
  const state = { mode };
  let lastQueued = '';
  const server = createServer((req, res) => {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      log.push({ method: req.method, url: req.url, body });
      const send = (code, payload) => {
        res.writeHead(code, {
          'content-type': 'application/json',
          'access-control-allow-origin': '*',
        });
        res.end(JSON.stringify(payload));
      };
      if (req.url === '/api/health') {
        return send(200, {
          ok: true,
          app: 'getwort',
          name: 'GetWort',
          engine: 'rust',
          version: state.mode === 'legacy' ? '1.0.2' : '1.6.0',
          tokenRequired: false,
          ...(state.mode === 'modern' ? { capture: { askWhereToSave: true } } : {}),
        });
      }
      if (req.method === 'POST' && req.url === '/api/capture') {
        if (state.mode === 'legacy') return send(404, { error: 'not found' });
        if (state.mode === 'failing') {
          return send(200, { download: { id: 'row-failing' }, decision: 'pending' });
        }
        return send(200, { download: { id: 'row-capture' }, decision: 'pending' });
      }
      if (req.method === 'POST' && req.url === '/api/tools/check') {
        if (state.mode === 'unfetchable') {
          return send(200, { ok: false, status: 403, url: lastQueued });
        }
        if (state.mode === 'headless') {
          return send(200, { ok: false, status: 405, url: lastQueued });
        }
        return send(200, { ok: true, status: 200, size: 1024, resumable: true });
      }
      if (req.method === 'POST' && req.url === '/api/downloads') {
        try {
          const posted = JSON.parse(body || '{}');
          lastQueued = (posted.urls && posted.urls[0]) || posted.url || lastQueued;
        } catch {
          /* not json */
        }
        if (state.mode === 'legacy') {
          return send(200, {
            downloads: [{ id: 'row-legacy', url: lastQueued, status: 'paused' }],
            stats: {},
          });
        }
        return send(200, { downloads: [{ id: 'row-queued', url: 'https://example.com/file.zip' }] });
      }
      if (req.method === 'GET' && req.url === '/api/downloads') {
        if (state.mode === 'failing') {
          return send(200, {
            downloads: [{ id: 'row-failing', url: 'https://example.com/locked.zip', status: 'failed' }],
          });
        }
        return send(200, {
          downloads: lastQueued ? [{ id: 'row-legacy', url: lastQueued, status: 'paused' }] : [],
        });
      }
      if (req.method === 'POST' && /^\/api\/downloads\/[^/]+\/action$/.test(req.url)) {
        return send(200, { ok: true });
      }
      if (req.method === 'DELETE' && /^\/api\/downloads\/[^/]+$/.test(req.url)) {
        return send(200, { ok: true });
      }
      if (req.url === '/api/stats') {
        return send(200, { stats: { active: 0, queued: 0, currentSpeed: 0 } });
      }
      return send(200, {});
    });
  });
  await new Promise((resolve) => server.listen(port, '127.0.0.1', resolve));
  return { server, log, state };
}

// --------------------------------------------------------------- fake chrome
function makeChrome({ chromium = true, firefox = false, cookies = [] } = {}) {
  const calls = { cancel: [], suggest: [], notifications: [], windows: [], download: [] };
  const storage = () => {
    const data = new Map();
    const area = {
      get(defaults) {
        const out = {};
        if (Array.isArray(defaults)) {
          for (const key of defaults) out[key] = data.get(key);
        } else if (defaults && typeof defaults === 'object') {
          for (const [key, value] of Object.entries(defaults)) {
            out[key] = data.has(key) ? data.get(key) : value;
          }
        }
        return Promise.resolve(out);
      },
      set(items) {
        for (const [key, value] of Object.entries(items || {})) data.set(key, value);
        return Promise.resolve();
      },
      remove(key) {
        for (const item of [].concat(key)) data.delete(item);
        return Promise.resolve();
      },
    };
    return area;
  };

  const listeners = new Map();
  const hook = (name) => {
    if (!listeners.has(name)) {
      listeners.set(name, []);
      listeners.set(`${name}.api`, {
        addListener: (fn) => listeners.get(name).push(fn),
        removeListener: () => {},
        hasListener: () => listeners.get(name).length > 0,
      });
    }
    return listeners.get(`${name}.api`);
  };

  const downloads = {
    onCreated: hook('downloads.onCreated'),
    cancel: (id) => {
      calls.cancel.push(id);
      return Promise.resolve();
    },
    erase: () => Promise.resolve(),
    removeFile: () => Promise.resolve(),
    search: () => Promise.resolve([]),
    download: (options) => {
      calls.download.push(options);
      return Promise.resolve(1);
    },
    onChanged: hook('downloads.onChanged'),
  };
  if (chromium) downloads.onDeterminingFilename = hook('downloads.onDeterminingFilename');

  const notifications = {
    create: (first, second) => {
      const options = second || first;
      calls.notifications.push({ id: second ? first : options.id, options });
      return Promise.resolve(second ? first : 'generated');
    },
    clear: () => Promise.resolve(true),
    onButtonClicked: hook('notifications.onButtonClicked'),
    onClosed: hook('notifications.onClosed'),
  };

  const chrome = {
    runtime: {
      id: 'getwort-test-extension',
      lastError: undefined,
      getManifest: () => ({ version: '1.9.3' }),
      getURL: (path) =>
        firefox
          ? `moz-extension://test-uuid/${path}`
          : `chrome-extension://getwort-test-extension/${path}`,
      connectNative: () => {
        throw new Error('native messaging unavailable');
      },
      sendMessage: () => Promise.resolve(),
      onMessage: hook('runtime.onMessage'),
      onInstalled: hook('runtime.onInstalled'),
      onStartup: hook('runtime.onStartup'),
      onConnect: hook('runtime.onConnect'),
 Holi: undefined,
    },
    storage: {
      local: storage(),
      session: storage(),
      sync: storage(),
      onChanged: hook('storage.onChanged'),
    },
    downloads,
    notifications,
    tabs: {
      query: () => Promise.resolve([]),
      sendMessage: () => Promise.resolve(),
      create: () => Promise.resolve({}),
      update: () => Promise.resolve({}),
      get: () => Promise.resolve({}),
      onUpdated: hook('tabs.onUpdated'),
      onRemoved: hook('tabs.onRemoved'),
      onActivated: hook('tabs.onActivated'),
    },
    action: {
      setBadgeText: () => Promise.resolve(),
      setBadgeBackgroundColor: () => Promise.resolve(),
      setTitle: () => Promise.resolve(),
      setIcon: () => Promise.resolve(),
      onClicked: hook('action.onClicked'),
    },
    contextMenus: {
      removeAll: (cb) => {
        if (cb) cb();
        return Promise.resolve();
      },
      create: () => 'menu',
      update: () => Promise.resolve(),
      onClicked: hook('contextMenus.onClicked'),
    },
    webRequest: {
      onHeadersReceived: hook('webRequest.onHeadersReceived'),
      onBeforeSendHeaders: hook('webRequest.onBeforeSendHeaders'),
      onBeforeRequest: hook('webRequest.onBeforeRequest'),
      onCompleted: hook('webRequest.onCompleted'),
      onSendHeaders: hook('webRequest.onSendHeaders'),
    },
    cookies: {
      getAll: () =>
        Promise.resolve(
          cookies.map((cookie) => ({
            domain: '.example.com',
            path: '/',
            secure: true,
            ...cookie,
          })),
        ),
      onChanged: hook('cookies.onChanged'),
    },
    scripting: { executeScript: () => Promise.resolve([]) },
    windows: {
      create: (options) => {
        calls.windows.push(options);
        return Promise.resolve({ id: 1 });
      },
      onFocusChanged: hook('windows.onFocusChanged'),
    },
    alarms: { create: () => {}, clear: () => Promise.resolve(true), onAlarm: hook('alarms.onAlarm') },
    commands: { onCommand: hook('commands.onCommand') },
    idle: { onStateChanged: hook('idle.onStateChanged'), setDetectionInterval: () => {} },
  };

  return { chrome, calls, listeners };
}

async function boot(options) {
  // 5178 is often busy in this sandbox; discovery prefers the saved port, which
  // is what the seeding below is for.
  const port = options.port || 5190;
  const engine = await startEngine(options.mode, port);
  const mock = makeChrome(options);
  await mock.chrome.storage.local.set({ port });
  if (options.settings) await mock.chrome.storage.local.set(options.settings);
  const seen = [];
  const tracedFetch = (input, init) => {
    seen.push(String(input));
    return fetch(input, init);
  };
  const context = vm.createContext({
    chrome: mock.chrome,
    fetch: tracedFetch,
    AbortSignal,
    URL,
    URLSearchParams,
    console,
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    TextDecoder,
    TextEncoder,
    structuredClone,
    queueMicrotask,
  });
  vm.runInContext(source, context, { filename: 'background.js' });
  await sleep(120); // let loadState() and the port scan settle
  return { engine, mock, context, seen };
}

function downloads(log) {
  return log.filter((entry) => entry.url.startsWith('/api/downloads'));
}

// ------------------------------------------------------------------ the cases
async function legacyCase() {
  console.log('\n— v1.0.2: no /api/capture, so the extension must ask —');
  const { engine, mock, seen } = await boot({ mode: 'legacy', port: 5190 });
  const hook = mock.listeners.get('downloads.onDeterminingFilename')[0];
  eq(typeof hook, 'function', 'the Chromium hook is registered');

  let suggested = 0;
  hook(
    {
      id: 42,
      url: 'https://example.com/file.zip',
      finalUrl: 'https://example.com/file.zip',
      filename: 'file.zip',
      fileSize: 1024,
      totalBytes: 1024,
      mime: 'application/zip',
      referrer: 'https://example.com/',
    },
    () => {
      suggested += 1;
    },
  );
  await sleep(600);

  if (process.env.DEBUG_CAPTURE) {
    console.log('       fetch:', seen.join(' '));
    console.log('       engine log:', JSON.stringify(engine.log));
    console.log('       notifications:', JSON.stringify(mock.calls.notifications));
  }
  const posts = engine.log.filter((entry) => entry.method === 'POST');
  eq(
    posts.some((entry) => entry.url === '/api/capture'),
    true,
    'it tried /api/capture first',
  );
  const queued = posts.find((entry) => entry.url === '/api/downloads');
  eq(Boolean(queued), true, 'it fell back to /api/downloads on the 404');
  const payload = queued ? JSON.parse(queued.body || '{}') : {};
  eq(payload.start, false, 'the row is created paused, so the question means something');
  eq(mock.calls.cancel, [42], 'the browser copy is cancelled');
  eq(suggested, 0, 'suggest() was never called — the browser writes nothing');
  const questions = mock.calls.notifications.filter((entry) => Array.isArray(entry.options.buttons));
  eq(questions.length, 1, 'one question, not two');
  const buttons = questions[0] ? questions[0].options.buttons : [];
  eq(
    buttons.map((button) => button.title),
    ['Download now', 'Later', 'Cancel'],
    'the three answers',
  );

  // "Download now"
  const onButton = mock.listeners.get('notifications.onButtonClicked')[0];
  const id = questions[0] ? questions[0].id : '';
  if (onButton && id) {
    onButton(id, 0);
    await sleep(200);
    const startCall = engine.log.find(
      (entry) => entry.method === 'POST' && /\/action$/.test(entry.url),
    );
    eq(Boolean(startCall), true, '"Download now" starts the row');
    if (startCall) eq(JSON.parse(startCall.body).action, 'start', 'with action: start');

    // "Cancel"
    onButton(id, 2);
    await sleep(200);
    const removed = engine.log.find((entry) => entry.method === 'DELETE');
    eq(Boolean(removed), true, '"Cancel" deletes the row');
  } else {
    eq('button click', 'reached', 'the notification can be answered');
  }

  engine.server.close();
}

async function modernCase() {
  console.log('\n— a newer app: it has its own dialog, so no notification —');
  const { engine, mock } = await boot({ mode: 'modern', port: 5191 });
  const hook = mock.listeners.get('downloads.onDeterminingFilename')[0];
  let suggested = 0;
  hook(
    {
      id: 43,
      url: 'https://example.com/file.zip',
      finalUrl: 'https://example.com/file.zip',
      filename: 'file.zip',
      fileSize: 1024,
      totalBytes: 1024,
      mime: 'application/zip',
      referrer: 'https://example.com/',
    },
    () => {
      suggested += 1;
    },
  );
  await sleep(600);

  const posts = engine.log.filter((entry) => entry.method === 'POST');
  eq(posts.some((entry) => entry.url === '/api/capture'), true, 'it used /api/capture');
  eq(
    posts.some((entry) => entry.url === '/api/downloads'),
    false,
    'and did not queue a second row',
  );
  eq(mock.calls.cancel, [43], 'the browser copy is cancelled');
  eq(suggested, 0, 'suggest() was never called');
  eq(
    mock.calls.notifications.filter((entry) => Array.isArray(entry.options.buttons)).length,
    0,
    'the app asks, so the extension does not',
  );

  engine.server.close();
}

async function twiceCase() {
  console.log('\n— one download seen twice must make one row —');
  const { engine, mock } = await boot({ mode: 'legacy', port: 5192 });
  const determining = mock.listeners.get('downloads.onDeterminingFilename')[0];
  const item = {
    id: 44,
    url: 'https://example.com/twice.zip',
    finalUrl: 'https://example.com/twice.zip',
    filename: 'twice.zip',
    fileSize: 2048,
    totalBytes: 2048,
    mime: 'application/zip',
    referrer: '',
  };
  determining(item, () => {});
  determining(item, () => {});
  await sleep(600);
  const queued = engine.log.filter(
    (entry) => entry.method === 'POST' && entry.url === '/api/downloads',
  );
  eq(queued.length, 1, 'two determining events, one queue call');
  eq(
    mock.calls.notifications.filter((entry) => Array.isArray(entry.options.buttons)).length,
    1,
    'and one question',
  );
  engine.server.close();
}

async function offlineCase() {
  console.log('\n— no app running: the browser must keep its download —');
  // The case needs an empty port window; anything answering in 5178..5197 turns
  // it into a test of that server instead.
  for (let port = 5178; port < 5198; port += 1) {
    const busy = await new Promise((resolve) => {
      const socket = createConnection({ host: '127.0.0.1', port });
      socket.setTimeout(80);
      socket.on('connect', () => {
        socket.destroy();
        resolve(true);
      });
      socket.on('timeout', () => {
        socket.destroy();
        resolve(false);
      });
      socket.on('error', () => resolve(false));
    });
    if (busy) {
      console.log(`SKIP  a server is listening on ${port}, so "no app running" cannot be staged`);
      return;
    }
  }
  const engine = await startEngine('legacy', 5193);
  await new Promise((resolve) => engine.server.close(resolve));
  const mock = makeChrome({ chromium: true });
  await mock.chrome.storage.local.set({ port: 5193 });
  const context = vm.createContext({
    chrome: mock.chrome,
    fetch,
    AbortSignal,
    URL,
    URLSearchParams,
    console,
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    TextDecoder,
    TextEncoder,
    structuredClone,
    queueMicrotask,
  });
  vm.runInContext(source, context, { filename: 'background.js' });
  await sleep(400);

  const hook = mock.listeners.get('downloads.onDeterminingFilename')[0];
  let suggested = 0;
  hook(
    {
      id: 45,
      url: 'https://example.com/offline.zip',
      finalUrl: 'https://example.com/offline.zip',
      filename: 'offline.zip',
      fileSize: 4096,
      totalBytes: 4096,
      mime: 'application/zip',
      referrer: '',
    },
    () => {
      suggested += 1;
    },
  );
  await sleep(2600);
  eq(mock.calls.cancel.length, 0, 'nothing is cancelled when the app is not there');
  eq(suggested, 1, 'the browser proceeds with its own copy');
  eq(
    mock.calls.notifications.filter((entry) => Array.isArray(entry.options.buttons)).length,
    0,
    'and no question is asked about a row that does not exist',
  );
}

async function firefoxCase() {
  console.log('\n— Firefox: cancelled before the first byte, and asked in a window —');
  const { engine, mock } = await boot({ mode: 'legacy', port: 5195, firefox: true, chromium: false });
  // `listenForMedia` registers on this event too; the capture hook is the one
  // that talks about files.
  const all = mock.listeners.get('webRequest.onHeadersReceived') || [];
  const blocking = all.find((fn) => String(fn).includes('looksLikeFile'));
  eq(Boolean(blocking), true, 'the blocking capture listener is registered');
  if (!blocking) {
    engine.server.close();
    return;
  }
  const answer = await blocking({
    url: 'https://example.com/file.zip',
    tabId: 3,
    type: 'main_frame',
    responseHeaders: [
      { name: 'content-disposition', value: 'attachment; filename="file.zip"' },
      { name: 'content-type', value: 'application/zip' },
    ],
  });
  await sleep(300);
  eq(answer, { cancel: true }, 'the download is cancelled before it starts');
  const queued = engine.log.filter(
    (entry) => entry.method === 'POST' && entry.url === '/api/downloads',
  );
  eq(queued.length, 1, 'and the row exists in the app');
  if (process.env.DEBUG_FIREFOX) {
    console.log('       engine log:', JSON.stringify(engine.log));
    console.log('       windows:', JSON.stringify(mock.calls.windows));
  }
  eq(mock.calls.notifications.length, 0, 'no notification (Firefox has no buttons)');
  eq(mock.calls.windows.length, 1, 'a window asks instead');
  eq(
    mock.calls.windows[0] ? mock.calls.windows[0].url.includes('ask.html?id=') : false,
    true,
    'and it carries the row id',
  );

  // the window's "Download now"
  const onMessage = mock.listeners.get('runtime.onMessage')[0];
  const url = mock.calls.windows[0] ? mock.calls.windows[0].url : '';
  const id = decodeURIComponent((/id=([^&]+)/.exec(url) || [])[1] || '');
  if (onMessage && id) {
    // The sender guard is on: a message must come from this extension.
    onMessage(
      { type: 'answer-download', id, choice: 'now' },
      { id: 'getwort-test-extension' },
      () => {},
    );
    await sleep(300);
    const start = engine.log.find((entry) => entry.method === 'POST' && /\/action$/.test(entry.url));
    eq(Boolean(start), true, '"Download now" in the window starts the row');
  }
  // the diagnosis the interface shows instead of a console
  if (onMessage) {
    const diag = await new Promise((resolve) =>
      onMessage({ type: 'diagnostics' }, { id: 'getwort-test-extension' }, resolve),
    );
    eq(diag && diag.firefox, true, 'diagnosis says Firefox');
    eq(diag && diag.mode, 'blocking', 'and names the path it is using');
    eq(
      diag && diag.lastDecision ? diag.lastDecision.outcome : null,
      'cancelled',
      'and remembers the last decision',
    );
  }
  engine.server.close();
}

async function selfTestCase() {
  console.log('\n— the self-test does the four things rather than describing them —');
  const { engine, mock } = await boot({ mode: 'legacy', port: 5196, firefox: true, chromium: false });
  const onMessage = mock.listeners.get('runtime.onMessage')[0];
  const reply = await new Promise((resolve) =>
    onMessage({ type: 'selftest' }, { id: 'getwort-test-extension' }, resolve),
  );
  eq(Array.isArray(reply && reply.steps), true, 'four steps come back');
  eq(reply && reply.steps.length, 4, 'exactly four');
  const names = (reply.steps || []).map((step) => step.name);
  eq(names.join('|'), 'Site access|Engine|Capture path|Round trip', 'in the order they break');
  eq(Boolean(reply.steps[1].ok), true, 'the engine answered');
  eq(Boolean(reply.steps[3].ok), true, 'the app took a row and deleted it again');
  const removed = engine.log.find(
    (entry) => entry.method === 'DELETE' && /\/api\/downloads\//.test(entry.url),
  );
  eq(Boolean(removed), true, 'and the row is really gone');
  engine.server.close();
}

async function offCase() {
  console.log('\n— capture off: the browser keeps the file, and it says why —');
  const { engine, mock } = await boot({
    mode: 'legacy',
    port: 5194,
    settings: { takeover: false, settingsVersion: 2 },
  });
  const item = {
    id: 46,
    url: 'https://example.com/off.zip',
    finalUrl: 'https://example.com/off.zip',
    filename: 'off.zip',
    fileSize: 1024,
    totalBytes: 1024,
    mime: 'application/zip',
    referrer: '',
  };
  let suggested = 0;
  mock.listeners.get('downloads.onDeterminingFilename')[0](item, () => {
    suggested += 1;
  });
  await sleep(400);

  eq(mock.calls.cancel.length, 0, 'nothing is taken over');
  eq(suggested, 1, 'the browser proceeds');
  const skips = mock.calls.notifications.filter((entry) =>
    String(entry.options.title || '').startsWith('GetWort did not take'),
  );
  eq(skips.length, 1, 'a skip is explained out loud');
  eq(
    skips[0] ? skips[0].options.message.includes('take-over is off') : false,
    true,
    'and the message names the reason',
  );
  eq(
    skips[0] ? skips[0].options.buttons.map((button) => button.title) : [],
    ['Turn capture on'],
    'with the one button that fixes it',
  );

  // and that button works
  const onButton = mock.listeners.get('notifications.onButtonClicked')[0];
  if (onButton && skips[0]) {
    onButton(skips[0].id, 0);
    await sleep(300);
    const stored = await mock.chrome.storage.local.get(['takeover']);
    eq(stored.takeover, true, 'pressing it turns capture on');
    mock.listeners.get('downloads.onDeterminingFilename')[0](
      { ...item, id: 47, url: 'https://example.com/retry.zip', finalUrl: 'https://example.com/retry.zip' },
      () => {},
    );
    await sleep(600);
    const queued = engine.log.filter(
      (entry) => entry.method === 'POST' && entry.url === '/api/downloads',
    );
    eq(queued.length, 1, 'the next download is taken over');
  }
  engine.server.close();
}

async function sessionCase() {
  console.log('\n— the cookies that made the link work are the ones the app needs —');
  const { engine, mock } = await boot({
    mode: 'modern',
    port: 5197,
    settings: { sendSession: true },
    cookies: [{ name: 'session', value: 'auth-token-123' }],
  });
  const hook = mock.listeners.get('downloads.onDeterminingFilename')[0];
  hook(
    {
      id: 51,
      url: 'https://example.com/private/report.pdf',
      finalUrl: 'https://example.com/private/report.pdf',
      filename: 'report.pdf',
      fileSize: 4096,
      totalBytes: 4096,
      mime: 'application/pdf',
      referrer: 'https://example.com/account',
    },
    () => {},
  );
  await sleep(700);
  const capture = engine.log.find((entry) => entry.method === 'POST' && entry.url === '/api/capture');
  eq(Boolean(capture), true, 'the dialog path was used');
  const posted = capture ? JSON.parse(capture.body || '{}') : {};
  eq(Boolean(posted.headers), true, 'the handoff carries the session, not just the URL');
  if (posted.headers) {
    eq(String(posted.headers.Cookie || '').includes('auth-token-123'), true, 'including the cookie the site set');
    eq(posted.headers.Referer, 'https://example.com/account', 'and the referer the page sent');
  }
  engine.server.close();
}

async function lostDownloadCase() {
  console.log('\n— the app accepts the row and then cannot fetch it —');
  const { engine, mock } = await boot({ mode: 'failing', port: 5196 });
  const hook = mock.listeners.get('downloads.onDeterminingFilename')[0];
  hook(
    {
      id: 52,
      url: 'https://example.com/locked.zip',
      finalUrl: 'https://example.com/locked.zip',
      filename: 'locked.zip',
      fileSize: 8192,
      totalBytes: 8192,
      mime: 'application/zip',
      referrer: '',
    },
    () => {},
  );
  // The guard looks again after 1.2 s; give it the time to see the failed row.
  await sleep(2200);
  eq(mock.calls.cancel, [52], 'the browser copy was still cancelled first');
  eq(mock.calls.download.length, 1, 'and then given back when the app failed');
  eq(
    mock.calls.download[0] && mock.calls.download[0].url,
    'https://example.com/locked.zip',
    'the same URL, so the session in the browser is the one that fetches it',
  );
  const said = mock.calls.notifications.some((entry) =>
    String(entry.options && entry.options.message).includes('browser is downloading it instead'),
  );
  eq(said, true, 'and the person is told, instead of a silent Cancelled');
  engine.server.close();
}

async function unfetchableCase() {
  console.log('\n— the app cannot fetch it: the browser keeps its own copy —');
  const { engine, mock } = await boot({ mode: 'unfetchable', port: 5193 });
  const hook = mock.listeners.get('downloads.onDeterminingFilename')[0];
  let suggested = 0;
  hook(
    {
      id: 61,
      url: 'https://example.com/artifact.zip',
      finalUrl: 'https://example.com/artifact.zip',
      filename: 'artifact.zip',
      fileSize: 4096,
      totalBytes: 4096,
      mime: 'application/zip',
      referrer: '',
    },
    () => {
      suggested += 1;
    },
  );
  await sleep(900);
  eq(mock.calls.cancel, [], 'nothing is cancelled when the app says it cannot fetch it');
  eq(suggested, 1, 'the browser is released to write its own copy');
  eq(
    engine.log.some((entry) => entry.url === '/api/capture'),
    false,
    'and no row is created for a download that would have failed',
  );
  engine.server.close();
}

async function headRefusedCase() {
  console.log('\n— a server that refuses HEAD is not a dead download —');
  const { engine, mock } = await boot({ mode: 'headless', port: 5194 });
  const hook = mock.listeners.get('downloads.onDeterminingFilename')[0];
  hook(
    {
      id: 62,
      url: 'https://example.com/file.zip',
      finalUrl: 'https://example.com/file.zip',
      filename: 'file.zip',
      fileSize: 1024,
      totalBytes: 1024,
      mime: 'application/zip',
      referrer: '',
    },
    () => {},
  );
  await sleep(900);
  eq(mock.calls.cancel, [62], 'a 405 on the probe still hands the download over');
  eq(
    engine.log.some((entry) => entry.url === '/api/capture'),
    true,
    'and the row is created',
  );
  engine.server.close();
}

await legacyCase();
await firefoxCase();
await selfTestCase();
await modernCase();
await twiceCase();
await offCase();
await offlineCase();
await sessionCase();
await lostDownloadCase();
await unfetchableCase();
await headRefusedCase();

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

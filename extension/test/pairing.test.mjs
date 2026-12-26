/**
 * The pairing token's lifetime, run for real (audit S9, P4).
 *
 * `background.js` is loaded into a VM with a `chrome` stand-in and a real local
 * HTTP server playing the app. What is checked here is what the extension does to
 * storage and to the wire:
 *
 * - pairing stamps a 30-day expiry next to the token;
 * - a token that has expired is dropped, reported as "expired", and the next call
 *   goes out **without** the header — and the failure is the existing "needs
 *   pairing" message, not a silent drop;
 * - a token from a build before the TTL has no expiry stamped: it is accepted
 *   once and stamped, so an upgrade does not log every browser out.
 *
 * Run: node extension/test/pairing.test.mjs
 */
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import vm from 'node:vm';

const here = dirname(fileURLToPath(import.meta.url));
// The built service worker, not the source: this is what a browser runs, and the
// build is what turns `src/background.ts` plus `src/lib/*` into one script.
const source = readFileSync(join(here, '..', 'dist', 'chrome', 'background.js'), 'utf8');

const DAY = 24 * 60 * 60 * 1000;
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

function ok(condition, label) {
  eq(Boolean(condition), true, label);
}

/** A server that plays the app: it wants a bearer token on everything but health. */
async function startEngine(port) {
  const log = [];
  const server = createServer((req, res) => {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      const authorization = req.headers.authorization || '';
      log.push({ method: req.method, url: req.url, body, authorization });
      const send = (code, payload) => {
        res.writeHead(code, { 'content-type': 'application/json', 'access-control-allow-origin': '*' });
        res.end(JSON.stringify(payload));
      };
      if (req.url === '/api/health') {
        return send(200, {
          ok: true,
          app: 'getwort',
          name: 'GetWort',
          engine: 'rust',
          version: '1.6.0',
          tokenRequired: true,
          capture: { askWhereToSave: false },
        });
      }
      if (req.method === 'POST' && req.url === '/api/pair') {
        return send(200, { ok: true, token: 'paired-token', version: '1.6.0' });
      }
      // Everything else is behind the token, like the engine with one set.
      if (!authorization.startsWith('Bearer ')) {
        return send(401, { error: 'Missing or wrong API token' });
      }
      if (req.url === '/api/settings') {
        return send(200, { downloadDir: '/downloads', priority: 1, askWhereToSave: false });
      }
      return send(200, {});
    });
  });
  await new Promise((resolve) => server.listen(port, '127.0.0.1', resolve));
  return { server, log };
}

/** Just enough `chrome` for background.js to load and to answer messages. */
function makeChrome() {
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

  const chrome = {
    runtime: {
      id: 'getwort-test-extension',
      lastError: undefined,
      getManifest: () => ({ version: '1.9.3' }),
      getURL: (path) => `chrome-extension://getwort-test-extension/${path}`,
      connectNative: () => {
        throw new Error('native messaging unavailable');
      },
      sendMessage: () => Promise.resolve(),
      onMessage: hook('runtime.onMessage'),
      onInstalled: hook('runtime.onInstalled'),
      onStartup: hook('runtime.onStartup'),
      onConnect: hook('runtime.onConnect'),
    },
    storage: {
      local: area,
      session: area,
      sync: area,
      onChanged: hook('storage.onChanged'),
    },
    downloads: {
      onCreated: hook('downloads.onCreated'),
      cancel: () => Promise.resolve(),
      erase: () => Promise.resolve(),
      removeFile: () => Promise.resolve(),
      search: () => Promise.resolve([]),
      download: () => Promise.resolve(1),
      onChanged: hook('downloads.onChanged'),
      onDeterminingFilename: hook('downloads.onDeterminingFilename'),
    },
    notifications: {
      create: () => Promise.resolve('id'),
      clear: () => Promise.resolve(true),
      onButtonClicked: hook('notifications.onButtonClicked'),
      onClosed: hook('notifications.onClosed'),
    },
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
    cookies: { getAll: () => Promise.resolve([]), onChanged: hook('cookies.onChanged') },
    scripting: { executeScript: () => Promise.resolve([]) },
    windows: { create: () => Promise.resolve({ id: 1 }), onFocusChanged: hook('windows.onFocusChanged') },
    alarms: { create: () => {}, clear: () => Promise.resolve(true), onAlarm: hook('alarms.onAlarm') },
    commands: { onCommand: hook('commands.onCommand') },
    idle: { onStateChanged: hook('idle.onStateChanged'), setDetectionInterval: () => {} },
  };

  return { chrome, listeners, data };
}

/** Boot the extension against `port`, with whatever storage we want seeded. */
async function boot({ port, seed = {} }) {
  const engine = await startEngine(port);
  const mock = makeChrome();
  await mock.chrome.storage.local.set({ port });
  if (Object.keys(seed).length > 0) await mock.chrome.storage.local.set(seed);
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
    Response,
    Request,
    Headers,
  });
  vm.runInContext(source, context, { filename: 'background.js' });
  await sleep(150);
  return { engine, mock, context };
}

/**
 * Send a message the way the popup does, and wait for the answer.
 *
 * The sender id has to match the extension's own: `background.js` refuses every
 * message from anywhere else.
 */
function send(mock, message) {
  const listener = mock.listeners.get('runtime.onMessage')[0];
  return new Promise((resolve) => {
    let settled = false;
    const done = (reply) => {
      if (settled) return;
      settled = true;
      resolve(reply);
    };
    listener(message, { id: 'getwort-test-extension' }, done);
    setTimeout(() => done(null), 4000);
  });
}

async function pairingStampsATtl() {
  console.log('\n— pairing stamps a thirty-day expiry —');
  const { engine, mock } = await boot({ port: 5201 });
  const before = Date.now();
  const reply = await send(mock, { type: 'pair', code: 'ABCD2345' });
  ok(reply && reply.ok, 'pairing succeeded');
  eq(reply && reply.token, 'paired-token', 'the engine token came back');

  const stored = await mock.chrome.storage.local.get({
    pairingToken: '',
    pairingTokenExpiresAt: 0,
  });
  eq(stored.pairingToken, 'paired-token', 'the token is stored');
  const expires = Number(stored.pairingTokenExpiresAt);
  ok(expires > before, 'the expiry is in the future');
  ok(
    expires - before <= 30 * DAY + 60_000 && expires - before > 29 * DAY,
    `the expiry is thirty days out, not longer (${Math.round((expires - before) / DAY)} days)`,
  );

  const state = await send(mock, { type: 'pairing-state' });
  eq(state && state.paired, true, 'pairing-state agrees this browser is paired');
  eq(state && state.expired, false, 'and that nothing has expired');

  engine.server.close();
}

async function anExpiredTokenIsDroppedLoudly() {
  console.log('\n— an expired token is dropped, and the failure is not silent —');
  const { engine, mock } = await boot({
    port: 5202,
    seed: { pairingToken: 'stale-token', pairingTokenExpiresAt: Date.now() - 1000 },
  });

  const state = await send(mock, { type: 'pairing-state' });
  eq(state && state.paired, false, 'the browser is no longer paired');
  eq(state && state.expired, true, 'and it says the pairing expired');

  const stored = await mock.chrome.storage.local.get({
    pairingToken: 'still-here',
    pairingTokenExpiresAt: 1,
    unauthorized: false,
  });
  eq(stored.pairingToken, '', 'the dead token is gone from storage');
  eq(Number(stored.pairingTokenExpiresAt), 0, 'so is its expiry');
  eq(stored.unauthorized, true, 'the popup is told to say "pair again"');

  // The next engine call must go out with no header at all — a dead token is not
  // better than none, and the 401 that follows carries the message the user knows.
  const reply = await send(mock, { type: 'sync-from-app' });
  eq(reply && reply.ok, false, 'the call fails rather than pretending');
  ok(
    /pairing/i.test(String((reply && reply.error) || '')),
    `the error still says "pairing" (${reply && reply.error})`,
  );

  const settingsCalls = engine.log.filter((entry) => entry.url === '/api/settings');
  ok(settingsCalls.length >= 1, 'it did reach the engine');
  eq(
    settingsCalls.map((entry) => entry.authorization),
    settingsCalls.map(() => ''),
    'and not one of those calls carried an Authorization header',
  );

  engine.server.close();
}

async function aLegacyTokenIsAdoptedOnce() {
  console.log('\n— a token from before the TTL keeps working, and gains one —');
  const { engine, mock } = await boot({
    port: 5203,
    seed: { pairingToken: 'legacy-token' },
  });
  const before = Date.now();

  const state = await send(mock, { type: 'pairing-state' });
  eq(state && state.paired, true, 'the browser is still paired after the upgrade');
  ok(Number(state && state.expiresAt) > before, 'a fresh expiry was stamped');

  const stored = await mock.chrome.storage.local.get({ pairingTokenExpiresAt: 0 });
  const expires = Number(stored.pairingTokenExpiresAt);
  ok(
    expires - before > 29 * DAY && expires - before <= 30 * DAY + 60_000,
    'the stamped expiry is thirty days out',
  );

  // And the token really is still used: an authenticated call succeeds.
  const reply = await send(mock, { type: 'sync-from-app' });
  eq(reply && reply.ok, true, 'an authenticated call still works');
  const settings = engine.log.filter((entry) => entry.url === '/api/settings');
  eq(settings[0] && settings[0].authorization, 'Bearer legacy-token', 'with the old token');

  engine.server.close();
}

async function aRePairedBrowserRecovers() {
  console.log('\n— pairing again after an expiry recovers the browser —');
  const { engine, mock } = await boot({
    port: 5204,
    seed: { pairingToken: 'stale-token', pairingTokenExpiresAt: Date.now() - 1000 },
  });
  await send(mock, { type: 'pairing-state' });
  const reply = await send(mock, { type: 'pair', code: 'WXYZ6789' });
  eq(reply && reply.ok, true, 'pairing again succeeds');
  const state = await send(mock, { type: 'pairing-state' });
  eq(state && state.paired, true, 'and the browser is paired again');
  const stored = await mock.chrome.storage.local.get({ unauthorized: true });
  eq(stored.unauthorized, false, 'the "needs pairing" flag is cleared');
  engine.server.close();
}

await pairingStampsATtl();
await anExpiredTokenIsDroppedLoudly();
await aLegacyTokenIsAdoptedOnce();
await aRePairedBrowserRecovers();

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

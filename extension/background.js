// GetWort browser bridge — talks to the local engine over HTTP.
const DEFAULT_PORT = 5178;

/** Chrome/Firefox launch this program and speak framed JSON to it (see engine/src/native.rs). */
const NATIVE_HOST = 'com.getwort.host';

/** Once the host has replied, stop asking: it is either installed or it is not. */
let nativeUsable = true;
const BADGE_COLOR = '#8b5cf6';
const LINK_LIMIT = 50;

const SETTING_DEFAULTS = {
  port: DEFAULT_PORT,
  takeover: false,
  priority: 1,
  dir: '',
  interrupt: true,
  minSizeMb: 0,
  extensions: '',
  notify: true,
  batchLimit: LINK_LIMIT,
  /** Master switch: stop taking downloads over without changing anything else. */
  paused: false,
  /** Hosts the extension leaves alone, one substring per line (`bank.com`). */
  excludedSites: '',
  /** Modifier that hands a click back to the browser. */
  bypassKey: 'alt',
};

/**
 * The download hooks have to decide in milliseconds — a Chrome download is held
 * for as long as `onDeterminingFilename` says so, and a Firefox one is already
 * being written. So the settings live in memory, refreshed on start and on every
 * change, and the decision itself never awaits.
 */
let cachedSettings = { ...SETTING_DEFAULTS };

async function loadState() {
  cachedSettings = await chrome.storage.local.get(SETTING_DEFAULTS);
}

chrome.storage.onChanged.addListener((changes, area) => {
  if (area !== 'local') return;
  for (const [key, change] of Object.entries(changes)) {
    if (key in SETTING_DEFAULTS) cachedSettings[key] = change.newValue;
  }
});
void loadState().catch(() => {});

async function getSettings() {
  return chrome.storage.local.get({
    port: DEFAULT_PORT,
    takeover: false,
    priority: 1,
    dir: '',
    interrupt: true,
    minSizeMb: 0,
    extensions: '',
    notify: true,
    batchLimit: LINK_LIMIT,
  });
}

function apiBase(port) {
  return `http://127.0.0.1:${port}`;
}

function notify(title, message) {
  if (!chrome.notifications) return;
  try {
    chrome.notifications.create({
      type: 'basic',
      iconUrl: 'icons/128.png',
      title,
      message,
    });
  } catch {
    /* notifications are optional */
  }
}

/** The desktop app binds 5178 first and walks up when it is taken. */
const PORT_WINDOW = 20;

let cachedPort = 0;
let warnedOffline = false;

/**
 * A port answering 200 is not enough: another local tool could be listening
 * there. Only an engine that introduces itself as GetWort is adopted.
 */
async function probe(port) {
  try {
    const response = await fetch(`${apiBase(port)}/api/health`, {
      cache: 'no-store',
      signal: AbortSignal.timeout(900),
    });
    if (!response.ok) return null;
    const data = await response.json().catch(() => null);
    if (!data) return null;
    const ours =
      data.app === 'getwort' ||
      // Older engines: no `app`, but they do send this name.
      (typeof data.name === 'string' && data.name.toLowerCase() === 'getwort');
    return ours ? data : null;
  } catch {
    return null;
  }
}

/**
 * Find the engine: the port saved in the options first, then 5178…5197 in
 * parallel. The hit is cached in memory and in storage, so a restart of the app
 * on the same port costs nothing and a restart on a new port is one scan away.
 */
async function discoverPort({ force = false } = {}) {
  if (cachedPort && !force) return cachedPort;

  const { port: saved } = await chrome.storage.local.get({ port: DEFAULT_PORT });
  const candidates = new Set([Number(saved) || DEFAULT_PORT]);
  for (let offset = 0; offset < PORT_WINDOW; offset += 1) candidates.add(DEFAULT_PORT + offset);

  const ports = [...candidates];
  const results = await Promise.all(ports.map(async (port) => ({ port, health: await probe(port) })));
  const hit = results.find((result) => result.health);
  const found = hit ? hit.port : 0;

  if (found) {
    cachedPort = found;
    const patch = { port: found };
    if (hit && hit.health.version) patch.engineVersion = hit.health.version;
    // Remember whether the engine wants a token, so the options page can say so
    // before any call fails.
    if (hit) patch.tokenRequired = Boolean(hit.health.tokenRequired);
    if (found !== saved || (hit && hit.health.version)) await chrome.storage.local.set(patch);
  } else {
    cachedPort = 0;
  }
  return found;
}

/** The bearer token obtained by pairing, if the user paired this browser. */
async function pairedToken() {
  const { pairingToken } = await chrome.storage.local.get({ pairingToken: '' });
  return typeof pairingToken === 'string' ? pairingToken.trim() : '';
}

/**
 * One request over the browser's native messaging pipe. A fresh port per call
 * keeps this simple (the host is a short-lived child process either way).
 */
async function nativeRequest(message, timeoutMs = 5000) {
  if (!chrome.runtime.connectNative) throw new Error('native messaging unavailable');
  const port = chrome.runtime.connectNative(NATIVE_HOST);
  return new Promise((resolve, reject) => {
    let settled = false;
    const finish = (fn, value) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      try {
        port.disconnect();
      } catch {
        // already gone
      }
      fn(value);
    };
    const timer = setTimeout(() => finish(reject, new Error('native host did not answer')), timeoutMs);
    port.onMessage.addListener((reply) => finish(resolve, reply));
    port.onDisconnect.addListener(() => {
      const error = chrome.runtime.lastError;
      finish(reject, new Error(error ? error.message : 'native host is not installed'));
    });
    try {
      port.postMessage(message);
    } catch (error) {
      finish(reject, error);
    }
  });
}

/**
 * Try the pipe before the port scan. Returns `null` when the host is missing or
 * the engine is not reachable that way, so the caller can fall back to HTTP.
 */
async function nativeEngine(path, init) {
  if (!nativeUsable) return null;
  const method = String((init && init.method) || 'GET').toUpperCase();
  if (!['GET', 'POST', 'PATCH', 'DELETE'].includes(method)) return null;
  let body;
  if (init && init.body) {
    try {
      body = JSON.parse(init.body);
    } catch {
      body = init.body;
    }
  }
  let reply;
  try {
    reply = await nativeRequest({
      cmd: 'request',
      method,
      path,
      body,
      token: await pairedToken(),
    });
  } catch (error) {
    // No host installed is normal: remember it and never pay the round trip again.
    nativeUsable = false;
    await chrome.storage.local.set({ nativeHost: false });
    return null;
  }
  if (!reply) return null;
  if (reply.ok === false && !reply.status) {
    // The host exists but the app is not running: fall through to HTTP, whose
    // error is the one the user already knows how to fix.
    return null;
  }
  await chrome.storage.local.set({ nativeHost: true });
  if (reply.status === 401) {
    await chrome.storage.local.set({ unauthorized: true });
    throw new Error('This engine needs pairing — open the GetWort options page');
  }
  return new Response(JSON.stringify(reply.body ?? {}), {
    status: reply.status || 200,
    headers: { 'Content-Type': 'application/json' },
  });
}

/** Headers for every engine call: the token rides along when there is one. */
async function engineHeaders(extra = {}) {
  const token = await pairedToken();
  return token ? { Authorization: `Bearer ${token}`, ...extra } : { ...extra };
}

/**
 * Trade the pairing code for an API token. The code is shown in the app under
 * Settings → Browser integration.
 */
async function pair(code) {
  const port = await discoverPort({ force: true });
  if (!port) throw new Error('GetWort engine not found — start the app first');
  const response = await fetch(`${apiBase(port)}/api/pair`, {
    method: 'POST',
    cache: 'no-store',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ code: String(code || '').trim() }),
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(data.error || 'That pairing code was refused');
  const token = String(data.token || '').trim();
  if (!token) throw new Error('The engine did not return a token');
  await chrome.storage.local.set({ pairingToken: token, tokenRequired: true });
  await chrome.storage.local.set({ port });
  return token;
}

async function unpair() {
  await chrome.storage.local.set({ pairingToken: '' });
}

async function engineOnline() {
  return (await discoverPort()) > 0;
}

/**
 * Every engine call goes through here: it resolves the port, and when the
 * request fails outright it re-scans once — this is what makes a restarted app
 * on a different port work without the user touching the options page.
 */
async function engineFetch(config, path, init) {
  // A native host, when installed, needs no port, no CORS and no scan.
  const native = await nativeEngine(path, init).catch((error) => {
    if (String(error.message || '').includes('pairing')) throw error;
    return null;
  });
  if (native) return native;

  let port = (await discoverPort()) || Number(config.port) || DEFAULT_PORT;
  const request = async (target) => {
    const headers = await engineHeaders((init && init.headers) || {});
    const response = await fetch(`${apiBase(target)}${path}`, {
      cache: 'no-store',
      ...init,
      headers,
    });
    if (response.status === 401) {
      // The engine wants a token (or a different one): the options page is where
      // the pairing code goes, so flag it instead of failing silently.
      await chrome.storage.local.set({ unauthorized: true });
      throw new Error('This engine needs pairing — open the GetWort options page');
    }
    return response;
  };
  try {
    return await request(port);
  } catch (first) {
    const retry = await discoverPort({ force: true });
    if (!retry) {
      if (!warnedOffline && config.notify) {
        warnedOffline = true;
        notify(
          'GetWort engine not found',
          'Start the GetWort app (it listens on 127.0.0.1:5178 and up), then try again.',
        );
      }
      throw new Error('GetWort engine not found on 127.0.0.1 — is the app running?');
    }
    return await request(retry);
  }
}

function clean(urls) {
  const seen = new Set();
  const result = [];
  for (const url of urls) {
    if (!/^https?:/i.test(url || '')) continue;
    if (seen.has(url)) continue;
    seen.add(url);
    result.push(url);
  }
  return result;
}

async function addDownloads(urls, overrides = {}) {
  const config = { ...(await getSettings()), ...overrides };
  const list = clean(urls);
  if (list.length === 0) throw new Error('no http(s) links found');
  const payload = {
    urls: list,
    start: true,
    priority: Number(config.priority) || 1,
  };
  if (config.dir) payload.dir = config.dir;

  const response = await engineFetch(config, '/api/downloads', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  const body = await response.json().catch(() => ({}));
  if (!response.ok && !(body.added && body.added.length)) {
    throw new Error(body.error || `engine said ${response.status}`);
  }
  const added = body.added || [];
  if (config.notify) {
    notify(
      'GetWort',
      added.length === 1 ? `Downloading ${added[0].fileName}` : `${added.length} downloads added`,
    );
  }
  void refreshBadge();
  return added;
}

async function engineCall(path, options = {}) {
  const config = await getSettings();
  const response = await engineFetch(config, path, options);
  if (!response.ok) throw new Error(`engine said ${response.status}`);
  return response.json();
}

/** Badge shows how many downloads are running right now. */
async function refreshBadge() {
  try {
    const config = await getSettings();
    const state = await engineFetch(config, '/api/downloads').then((r) => r.json());
    const active = (state.downloads || []).filter(
      (item) => item.status === 'downloading' || item.status === 'probing',
    ).length;
    await chrome.action.setBadgeBackgroundColor({ color: BADGE_COLOR });
    await chrome.action.setBadgeText({ text: active > 0 ? String(active) : '' });
  } catch {
    await chrome.action.setBadgeText({ text: '' });
  }
}

/** Runs inside the page: collect every anchor plus obvious media sources. */
/**
 * Runs inside the page: the manifests it is already playing or has fetched.
 * `performance.getEntriesByType('resource')` sees exactly what the player
 * loaded, which is why no extra permission is needed for this.
 */
function collectStreams() {
  const found = [];
  const seen = new Set();
  const add = (url) => {
    if (typeof url !== 'string' || !url) return;
    if (!/\.(m3u8|mpd)(\?|#|$)/i.test(url)) return;
    if (seen.has(url)) return;
    seen.add(url);
    found.push(url);
  };
  for (const element of document.querySelectorAll('video, audio, source')) {
    add(element.currentSrc);
    add(element.src);
    const source = element.querySelector && element.querySelector('source');
    if (source) add(source.src);
  }
  try {
    for (const entry of performance.getEntriesByType('resource') || []) add(entry.name);
  } catch {
    // a page with a locked-down performance API simply yields fewer results
  }
  return found.slice(0, 8);
}

function collectLinks() {
  const found = [];
  for (const anchor of document.querySelectorAll('a[href]')) {
    const href = anchor.href;
    if (!/^https?:/i.test(href)) continue;
    found.push({ url: href, text: (anchor.textContent || '').trim().slice(0, 120) });
  }
  for (const media of document.querySelectorAll('video[src], audio[src], source[src], img[src]')) {
    const src = media.currentSrc || media.src;
    if (src && /^https?:/i.test(src)) found.push({ url: src, text: media.tagName.toLowerCase() });
  }
  const seen = new Set();
  return found.filter((entry) => {
    if (seen.has(entry.url)) return false;
    seen.add(entry.url);
    return true;
  });
}

function extensionFilter(list, extensions) {
  const wanted = (extensions || '')
    .split(/[\s,]+/)
    .map((entry) => entry.trim().toLowerCase().replace(/^\./, ''))
    .filter(Boolean);
  if (wanted.length === 0) return list;
  return list.filter((entry) => {
    const clean = entry.url.split(/[?#]/)[0].toLowerCase();
    return wanted.some((extension) => clean.endsWith(`.${extension}`));
  });
}

async function grabLinks(tabId, overrides = {}) {
  const config = await getSettings();
  const [result] = await chrome.scripting.executeScript({
    target: { tabId },
    func: collectLinks,
  });
  const found = (result && result.result) || [];
  const filtered = extensionFilter(found, config.extensions);
  const urls = filtered.slice(0, Number(config.batchLimit) || LINK_LIMIT).map((entry) => entry.url);
  if (urls.length === 0) throw new Error('no matching links on this page');
  return addDownloads(urls, overrides);
}

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: 'getwort-link',
      title: 'Download with GetWort',
      contexts: ['link', 'image', 'video', 'audio', 'selection'],
    });
    chrome.contextMenus.create({
      id: 'getwort-page',
      title: 'Download this page with GetWort',
      contexts: ['page'],
    });
    chrome.contextMenus.create({
      id: 'getwort-grab',
      title: 'Send every link on this page to GetWort',
      contexts: ['page', 'selection'],
    });
  });
  chrome.alarms.create('getwort-badge', { periodInMinutes: 1 });
  void refreshBadge();
});

chrome.runtime.onStartup.addListener(() => {
  chrome.alarms.create('getwort-badge', { periodInMinutes: 1 });
  void refreshBadge();
});

chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === 'getwort-badge') void refreshBadge();
});

chrome.commands.onCommand.addListener(async (command) => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab || !tab.id) return;
  try {
    if (command === 'send-current-page' && tab.url) {
      await addDownloads([tab.url]);
    } else if (command === 'grab-links') {
      await grabLinks(tab.id);
    }
  } catch (error) {
    notify('GetWort', String(error.message || error));
  }
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  try {
    if (info.menuItemId === 'getwort-grab' && tab && tab.id) {
      await grabLinks(tab.id);
      return;
    }
    const url = info.linkUrl || info.srcUrl || info.selectionText || info.pageUrl || (tab && tab.url);
    if (!url || !/^https?:/i.test(url)) return;
    await addDownloads([url]);
  } catch (error) {
    notify('GetWort is not reachable', String(error.message || error));
  }
});

// --------------------------------------------------------------- take-over
//
// Two hooks, because the browsers differ (the same split a download manager with
// a native helper uses):
//
// * Chromium: `downloads.onDeterminingFilename` fires after the response headers
//   and *before* the file is opened. Returning `true` holds the download until we
//   call `suggest()`, which is the only moment a manager can take a download over
//   without a race. Accept → cancel + suggest; anything else → suggest and the
//   browser saves it (fail open).
// * Firefox has no `onDeterminingFilename`, so a download that exists is already
//   being written: `downloads.onCreated` is the hook, the decision is made from
//   the cached settings without awaiting anything, and a download the engine
//   refuses is handed back to the browser with `downloads.download()`.
//
// On top of both, a content script stops the click before the browser even starts
// a download: that is the fastest path and the one that never loses a byte.

const CAPTURE_TIMEOUT_MS = 1200;

/** Was this download already offered to the engine (both hooks can see it)? */
const decided = new Map();

function markDecided(id) {
  decided.set(id, Date.now());
  for (const [key, at] of decided) if (Date.now() - at > 30_000) decided.delete(key);
}

function alreadyDecided(id) {
  return decided.has(id);
}

/** `host` contains one of the listed fragments (blank lines and `#` ignored). */
function isExcluded(url, list) {
  if (!list) return false;
  let host = '';
  try {
    host = new URL(url).hostname.toLowerCase();
  } catch {
    return false;
  }
  return String(list)
    .split(/[\s,]+/)
    .map((entry) => entry.trim().toLowerCase())
    .filter((entry) => entry && !entry.startsWith('#'))
    .some((entry) => host === entry || host.endsWith(`.${entry}`) || host.includes(entry));
}

/** Rules that do not need the network — everything the cached settings can answer. */
function captureRules(url, size) {
  const config = cachedSettings;
  if (config.paused) return false;
  if (!config.takeover) return false;
  if (!/^https?:/i.test(url)) return false;
  if (isExcluded(url, config.excludedSites)) return false;
  const minSize = Number(config.minSizeMb) || 0;
  if (minSize > 0 && size > 0 && size < minSize * 1024 * 1024) return false;
  if (config.extensions) {
    const [entry] = extensionFilter([{ url }], config.extensions);
    if (!entry) return false;
  }
  return true;
}

/** Port lookups are cached too: a probe must never sit in the download's way. */
async function enginePortNow() {
  if (cachedPort) {
    if (await probe(cachedPort)) return cachedPort;
    cachedPort = 0;
  }
  return discoverPort();
}

/** Ask the engine to take the URL. Resolves `true` only when it accepted. */
async function offerToEngine({ url, filename, referrer }) {
  const port = await enginePortNow();
  if (!port) return false;
  const payload = { urls: [url], start: true, priority: Number(cachedSettings.priority) || 1 };
  if (cachedSettings.dir) payload.dir = cachedSettings.dir;
  if (filename) payload.fileName = filename;
  try {
    const response = await fetch(`${apiBase(port)}/api/downloads`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
      signal: AbortSignal.timeout(CAPTURE_TIMEOUT_MS - 200),
    });
    return response.ok;
  } catch {
    return false;
  }
}

async function dropBrowserCopy(id) {
  try {
    await chrome.downloads.cancel(id);
  } catch {
    try {
      const [item] = await chrome.downloads.search({ id });
      if (item && item.state === 'complete') await chrome.downloads.removeFile(id);
    } catch {
      /* already gone */
    }
  }
  if (cachedSettings.interrupt) {
    try {
      await chrome.downloads.erase({ id });
    } catch {
      /* best effort */
    }
  }
}

/** Chromium: hold the download, ask, then either cancel it or let it through. */
async function onDetermining(item, suggest) {
  let settled = false;
  const release = () => {
    if (settled) return;
    settled = true;
    try {
      suggest();
    } catch {
      /* the download was already handled */
    }
  };

  const url = item.finalUrl || item.url;
  const size = item.fileSize > 0 ? item.fileSize : item.totalBytes;
  if (!captureRules(url, size)) {
    release();
    return;
  }

  markDecided(item.id);
  // Never hold the browser hostage: if the engine is slow, the browser saves it.
  const guard = setTimeout(release, CAPTURE_TIMEOUT_MS);

  const accepted = await offerToEngine({
    url,
    filename: item.filename ? item.filename.split(/[\\/]/).pop() : undefined,
    referrer: item.referrer,
  });
  clearTimeout(guard);

  if (!accepted) {
    release();
    return;
  }
  release();
  await dropBrowserCopy(item.id);
  if (cachedSettings.notify) notify('GetWort', `Taking over ${url}`);
}

/** Firefox: the download already started, so cancel it right away. */
chrome.downloads.onCreated.addListener((item) => {
  const url = item.finalUrl || item.url;
  const size = item.fileSize > 0 ? item.fileSize : item.totalBytes;
  if (alreadyDecided(item.id) || !captureRules(url, size)) return;

  // Cancel first, decide after: every awaited millisecond is a byte on disk.
  const cancelled = chrome.downloads.cancel(item.id).catch(() => {});
  markDecided(item.id);

  void cancelled
    .then(() => offerToEngine({ url, referrer: item.referrer }))
    .then(async (accepted) => {
      if (accepted) {
        if (cachedSettings.interrupt) {
          try {
            await chrome.downloads.erase({ id: item.id });
          } catch {
            /* ignore */
          }
        }
        if (cachedSettings.notify) notify('GetWort', `Taking over ${url}`);
        return;
      }
      // Fail open: the engine said no, so give the download back to the browser.
      try {
        await chrome.downloads.download({ url, conflictAction: 'uniquify' });
      } catch {
        /* the browser may refuse; the user can click again */
      }
    });
});

// Chromium-only API (Firefox has no equivalent, hence the property lookup rather
// than a static member access — the AMO linter flags the latter as unsupported).
const filenameHook = chrome.downloads['onDeterminingFilename'];
if (filenameHook) {
  filenameHook.addListener((item, suggest) => {
    void onDetermining(item, suggest);
    return true; // suggest() is called later
  });
}

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  (async () => {
    try {
      if (message.type === 'takeover-click') {
        const url = String(message.url || '');
        const filename = message.filename ? String(message.filename) : undefined;
        if (!captureRules(url, 0)) {
          sendResponse({ accepted: false, reason: 'rules' });
          return;
        }
        const accepted = await offerToEngine({ url, filename });
        sendResponse({ accepted });
        return;
      }
      if (message.type === 'add') {
        const added = await addDownloads([message.url], message.overrides || {});
        sendResponse({ ok: true, added });
        return;
      }
      if (message.type === 'grab') {
        const added = await grabLinks(message.tabId, message.overrides || {});
        sendResponse({ ok: true, added });
        return;
      }
      if (message.type === 'find-streams') {
        const [result] = await chrome.scripting.executeScript({
          target: { tabId: message.tabId },
          func: collectStreams,
        });
        sendResponse({ ok: true, streams: (result && result.result) || [] });
        return;
      }
      if (message.type === 'count-links') {
        const config = await getSettings();
        const [result] = await chrome.scripting.executeScript({
          target: { tabId: message.tabId },
          func: collectLinks,
        });
        const found = (result && result.result) || [];
        sendResponse({ ok: true, count: extensionFilter(found, config.extensions).length });
        return;
      }
      if (message.type === 'status') {
        const port = await discoverPort();
        let summary = null;
        if (port) {
          try {
            summary = await engineCall('/api/stats');
          } catch {
            summary = null;
          }
        }
        const { unauthorized } = await chrome.storage.local.get({ unauthorized: false });
        sendResponse({ ok: port > 0, port, summary, unauthorized: Boolean(unauthorized) });
        return;
      }
      if (message.type === 'pair') {
        try {
          const token = await pair(message.code);
          await chrome.storage.local.set({ unauthorized: false });
          sendResponse({ ok: true, token });
        } catch (error) {
          sendResponse({ ok: false, error: String(error.message || error) });
        }
        return;
      }
      if (message.type === 'unpair') {
        await unpair();
        await chrome.storage.local.set({ unauthorized: false });
        sendResponse({ ok: true });
        return;
      }
      if (message.type === 'pairing-state') {
        const token = await pairedToken();
        const { engineVersion, nativeHost } = await chrome.storage.local.get({
          engineVersion: '',
          nativeHost: null,
        });
        sendResponse({ ok: true, paired: Boolean(token), engineVersion, nativeHost });
        return;
      }
      if (message.type === 'discover') {
        const port = await discoverPort({ force: true });
        sendResponse({ ok: port > 0, port });
        return;
      }
      if (message.type === 'bulk') {
        await engineCall('/api/downloads/actions', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ action: message.action }),
        });
        sendResponse({ ok: true });
        return;
      }
      if (message.type === 'recent') {
        const state = await engineCall('/api/downloads');
        sendResponse({ ok: true, downloads: (state.downloads || []).slice(-5).reverse() });
        return;
      }
      sendResponse({ ok: false, error: 'unknown message' });
    } catch (error) {
      sendResponse({ ok: false, error: String(error.message || error) });
    }
  })();
  return true;
});

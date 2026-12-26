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
  takeover: true,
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
  /** MIME types the engine should take over, e.g. `application/zip`. */
  mimeTypes: '',
  /** Capture only when the bypass key is held (the reverse of the default). */
  holdToCapture: false,
  /** Send the session's cookies and the real Referer with the download. */
  sendSession: true,
  /** Remember the HLS/DASH/progressive media each tab plays, for the popup. */
  sniffMedia: true,
  /**
   * Hand the link to the app's save dialog instead of queuing it straight away:
   * folder, name, category, size, MIME type and free space, then Start.
   */
  askWhereToSave: true,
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
    takeover: true,
    priority: 1,
    dir: '',
    interrupt: true,
    minSizeMb: 0,
    extensions: '',
    mimeTypes: '',
    notify: true,
    batchLimit: LINK_LIMIT,
    sendSession: true,
    holdToCapture: false,
    askWhereToSave: true,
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
/** What the engine says about capture, which outranks the local copy: the app
 *  owns "ask where to save", the extension only asks the question. */
let engineCapture = {};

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
    // A new port may be a new app: forget what the old one could not do.
    if (force) {
      engineMissingCapture = false;
      void chrome.storage.local.set({ engineNoCapture: false });
    }
    const patch = { port: found };
    if (hit && hit.health.version) patch.engineVersion = hit.health.version;
    // Remember whether the engine wants a token, so the options page can say so
    // before any call fails.
    if (hit) patch.tokenRequired = Boolean(hit.health.tokenRequired);
    if (hit && hit.health.capture && typeof hit.health.capture === 'object') {
      engineCapture = hit.health.capture;
    }
    if (found !== saved || (hit && hit.health.version)) await chrome.storage.local.set(patch);
  } else {
    cachedPort = 0;
  }
  return found;
}

/**
 * Why the app is not answering, in words a user can act on.
 *
 * Prism's `classifyDisconnect`. The three failures look identical from the
 * popup — "not connected" — but the fix is different for each: start the app,
 * register the native host, or look at the pairing.
 */
function classifyDisconnect(message) {
  const text = String(message || '').toLowerCase();
  if (!text) return { state: 'unknown', reason: 'no answer yet', hint: 'Open the GetWort app.' };
  if (text.includes('not installed') || text.includes('not found') || text.includes('forbidden')) {
    return {
      state: 'host_missing',
      reason: 'the native host is not registered',
      hint: 'Settings → Browser integration → install the helper, then reload the extension.',
    };
  }
  if (text.includes('did not answer') || text.includes('timeout')) {
    return { state: 'app_down', reason: 'the app did not answer in time', hint: 'Open the GetWort app.' };
  }
  if (text.includes('denied') || text.includes('401') || text.includes('token')) {
    return { state: 'error', reason: 'the app wants a pairing code', hint: 'Options → Pairing.' };
  }
  return { state: 'error', reason: text, hint: 'Check the app log.' };
}

/**
 * `null` = not read yet, `true` = the running app answers 404 on `/api/capture`.
 *
 * The published app (v1.0.2) has no such route: it exposes `/api/downloads` and
 * nothing else for starting one. Without this the extension would ask for a
 * dialog that cannot open and give every download back to the browser.
 */
let engineMissingCapture = null;

/**
 * How long a paired token is trusted. Thirty days is the ceiling the audit asked
 * for (S9): long enough that a working browser is never nagged, short enough that
 * a token copied out of the profile does not work forever.
 */
const PAIRING_TTL_MS = 30 * 24 * 60 * 60 * 1000;

/**
 * The paired token, if this browser has one that is still good.
 *
 * `{ token, expiresAt, expired }`. Three cases, and they are deliberately
 * different:
 *
 * - no token → `expired: false`, nothing to say;
 * - a token with no expiry (paired before this build) → accepted once and stamped
 *   with a fresh TTL, so upgrading does not log everybody out;
 * - a token past its expiry → forgotten, `unauthorized: true` set so the popup and
 *   the diagnose page say "pair again", and `expired: true` for the caller.
 *
 * The old behaviour was the fourth case: a token with no lifetime at all.
 */
async function pairingState() {
  const stored = await chrome.storage.local.get({ pairingToken: '', pairingTokenExpiresAt: 0 });
  const token = typeof stored.pairingToken === 'string' ? stored.pairingToken.trim() : '';
  if (!token) return { token: '', expiresAt: 0, expired: false };

  const expiresAt = Number(stored.pairingTokenExpiresAt) || 0;
  const now = Date.now();
  if (expiresAt > now) return { token, expiresAt, expired: false };

  if (expiresAt === 0) {
    const stamped = now + PAIRING_TTL_MS;
    await chrome.storage.local.set({ pairingTokenExpiresAt: stamped });
    return { token, expiresAt: stamped, expired: false };
  }

  // Expired: drop the token, keep the reason. A capture that quietly did nothing
  // is the failure mode this whole file exists to avoid.
  await chrome.storage.local.set({
    pairingToken: '',
    pairingTokenExpiresAt: 0,
    unauthorized: true,
    lastPairingExpiredAt: now,
  });
  return { token: '', expiresAt: 0, expired: true };
}

/** The bearer token obtained by pairing, if the user paired this browser. */
async function pairedToken() {
  return (await pairingState()).token;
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
      const message = error ? error.message : 'native host is not installed';
      // Kept so the popup can name the fix instead of saying "not connected".
      void chrome.storage.local.set({ lastConnectError: String(message) }).catch(() => {});
      finish(reject, new Error(message));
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
    // Deliberately no token. The host runs as the user, reads the engine's own
    // `0600` token file, and adds it to the request it proxies — the browser
    // never has to be paired, and a stolen profile yields no credential.
    reply = await nativeRequest({ cmd: 'request', method, path, body });
  } catch (error) {
    // No host installed is normal: remember it and never pay the round trip again.
    nativeUsable = false;
    await chrome.storage.local.set({ nativeHost: false });
    return null;
  }
  // A host from a build before the token moved into it still insists on one.
  // Pairing is the only way such a host accepts a call, so retry once with the
  // token *if this browser happens to have paired* — and never ask for a pairing
  // code because of a native call.
  if (reply && reply.status === 401) {
    const token = await pairedToken();
    if (token) {
      try {
        reply = await nativeRequest({ cmd: 'request', method, path, body, token });
      } catch {
        return null;
      }
    }
  }
  if (!reply) return null;
  if (reply.ok === false && !reply.status) {
    // The host exists but the app is not running: fall through to HTTP, whose
    // error is the one the user already knows how to fix.
    return null;
  }
  await chrome.storage.local.set({ nativeHost: true });
  if (reply.status === 401) {
    // A refused token is not worth keeping: leaving it in place means every later
    // call pays the same round trip to be told the same thing.
    await chrome.storage.local.set({ unauthorized: true, pairingToken: '', pairingTokenExpiresAt: 0 });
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
  await chrome.storage.local.set({
    pairingToken: token,
    pairingTokenExpiresAt: Date.now() + PAIRING_TTL_MS,
    tokenRequired: true,
  });
  await chrome.storage.local.set({ port });
  return token;
}

async function unpair() {
  await chrome.storage.local.set({ pairingToken: '', pairingTokenExpiresAt: 0 });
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

// ------------------------------------------------------- request context
//
// A download is only half the story: the file often needs the session's cookies
// and the exact `Referer` the page sent — that is the difference between a 200
// and a 403 on half the internet. Two sources, neither of them blocking:
//
//  * `webRequest.onSendHeaders` remembers, for a minute, the Cookie / Referer /
//    User-Agent / Origin of the requests a tab made (`extraHeaders` is what makes
//    the Cookie header visible at all);
//  * `chrome.cookies.getAll({url})` fills the cookies in when the first source
//    never saw the request (a download the browser started straight from a
//    `Content-Disposition`, for instance).
//
// Both are best effort and both are optional: no headers is a valid answer, and
// the download then goes out exactly as before.

const CONTEXT_TTL_MS = 60_000;
const CONTEXT_MAX = 400;
const HEADER_NAMES = {
  cookie: 'Cookie',
  referer: 'Referer',
  'user-agent': 'User-Agent',
  origin: 'Origin',
};

/** `url` → `{ headers, at }`, pruned on write. */
const contexts = new Map();

function rememberContext(url, headers) {
  if (!url) return;
  contexts.set(url, { headers, at: Date.now() });
  if (contexts.size <= CONTEXT_MAX) return;
  for (const [key, value] of contexts) {
    if (Date.now() - value.at > CONTEXT_TTL_MS) contexts.delete(key);
  }
  while (contexts.size > CONTEXT_MAX) {
    const oldest = contexts.keys().next();
    if (oldest.done) break;
    contexts.delete(oldest.value);
  }
}

/** Exact URL first, then the same URL without its query — a token changes. */
function lookupContext(url) {
  if (!url) return null;
  const candidates = [url];
  const bare = url.split(/[?#]/)[0];
  if (bare !== url) candidates.push(bare);
  for (const key of candidates) {
    const hit = contexts.get(key);
    if (hit && Date.now() - hit.at <= CONTEXT_TTL_MS) return hit.headers;
  }
  return null;
}

function rememberFromHeaders(details) {
  if (!details || !Array.isArray(details.requestHeaders)) return;
  const headers = {};
  for (const header of details.requestHeaders) {
    const name = String(header.name || '').toLowerCase();
    const mapped = HEADER_NAMES[name];
    if (!mapped || header.value == null) continue;
    const value = String(header.value);
    // A pathological header is not worth carrying into a download request.
    if (!value || value.length > 8192) continue;
    headers[mapped] = value;
  }
  if (Object.keys(headers).length > 0) rememberContext(details.url, headers);
}

/**
 * Chromium wants `extraHeaders` in extraInfoSpec to expose `Cookie`; Firefox
 * rejects that string outright, so the listener is registered twice-catch.
 */
function listenForHeaders() {
  if (!chrome.webRequest || !chrome.webRequest.onSendHeaders) return;
  const filter = { urls: ['http://*/*', 'https://*/*'] };
  try {
    chrome.webRequest.onSendHeaders.addListener(rememberFromHeaders, filter, [
      'requestHeaders',
      'extraHeaders',
    ]);
    return;
  } catch {
    // fall through to the plain flavour
  }
  try {
    chrome.webRequest.onSendHeaders.addListener(rememberFromHeaders, filter, ['requestHeaders']);
  } catch {
    /* the cookies API still covers the common case */
  }
}
listenForHeaders();

/** The session's cookies for one URL, in `name=value; …` order. */
/** Same scheme and host — hosts, not registrable domains: stricter than the
 *  browser, so a Strict cookie is never re-added where the browser withheld it. */
function sameSchemeAndHost(left, right) {
  try {
    const a = new URL(left);
    const b = new URL(right);
    return a.protocol === b.protocol && a.hostname === b.hostname;
  } catch {
    return false;
  }
}

/**
 * The Cookie header to attach to a download the extension is about to hand over.
 *
 * `chrome.cookies.getAll({url})` answers as if the navigation were the user's
 * own, which includes `SameSite=Strict` cookies. The browser deliberately leaves
 * those out of a request another site started — and re-adding them would hand
 * any page a signed-in GET to another site: evil.example starts a download from
 * bank.example, GetWort fetches it with the session cookie and writes the file
 * to disk. So Strict cookies go in only when the initiator is the download's own
 * scheme and host; an unknown initiator counts as another site.
 *
 * (Same rule as Prism's `storeCookiesToAdd`; Lax and None are unaffected, the
 * browser would send those on a plain top-level navigation anyway.)
 */
async function cookieHeader(url, initiator) {
  if (!chrome.cookies || !chrome.cookies.getAll) return '';
  try {
    const jar = await chrome.cookies.getAll({ url });
    const sameSite = initiator && sameSchemeAndHost(initiator, url);
    const permitted = sameSite
      ? jar
      : jar.filter((cookie) => String(cookie.sameSite || '').toLowerCase() !== 'strict');
    return permitted
      .slice()
      .sort((left, right) => (right.path || '').length - (left.path || '').length)
      .map((cookie) => `${cookie.name}=${cookie.value}`)
      .join('; ');
  } catch {
    return '';
  }
}

/**
 * What the engine should send with this URL. `referer` is the browser's own
 * value when it has one — it is the truthful one — and the page URL otherwise.
 */
async function requestHeadersFor(url, referer) {
  if (!cachedSettings.sendSession) return undefined;
  const remembered = lookupContext(url) || {};
  const headers = {};
  for (const [name, value] of Object.entries(remembered)) headers[name] = value;
  // The page that started the download, as the browser names it. Needed before
  // the cookie question, which is the whole reason it matters.
  const referrer = (referer || remembered.Referer || '').trim();
  if (!headers.Cookie) {
    const jar = await cookieHeader(url, referrer);
    if (jar) headers.Cookie = jar;
  }
  if (referrer && /^https?:/i.test(referrer)) headers.Referer = referrer;
  return Object.keys(headers).length > 0 ? headers : undefined;
}

// -------------------------------------------------------------- media sniffer
//
// `webRequest.onHeadersReceived` without blocking: it only watches, so a page is
// never slowed down by it. Manifests are always kept; progressive media only when
// it is big enough to be a file rather than a sound effect; segments are dropped
// once a manifest is known (a 4-second `.ts` is not a download).

const MEDIA_MIN_BYTES = 64 * 1024;
const MANIFEST_PATTERN = /\.(m3u8|mpd)([?#]|$)/i;
const SEGMENT_PATTERN = /\.(ts|m4s|aac|m4v)([?#]|$)/i;
const MEDIA_TYPE = /^(video|audio)\//i;
const IGNORED_HOSTS = /(^|\.)googlevideo\.com$/i;

function headerValue(headers, name) {
  const wanted = name.toLowerCase();
  for (const header of headers || []) {
    if (String(header.name || '').toLowerCase() === wanted && header.value != null) {
      return String(header.value);
    }
  }
  return '';
}

function mediaKey(tabId) {
  return `media:${tabId}`;
}

async function listMedia(tabId) {
  if (!chrome.storage.session) return [];
  try {
    const stored = await chrome.storage.session.get({ [mediaKey(tabId)]: [] });
    const list = stored[mediaKey(tabId)];
    return Array.isArray(list) ? list : [];
  } catch {
    return [];
  }
}

async function rememberMedia(tabId, entry) {
  if (!chrome.storage.session) return;
  const list = await listMedia(tabId);
  const identity = entry.key || mediaIdentity(entry.url);
  // Same film, another range: replace the weaker entry instead of adding one.
  const before = list.filter((item) => (item.key || mediaIdentity(item.url)) !== identity);
  if (before.length !== list.length) {
    const previous = list.find((item) => (item.key || mediaIdentity(item.url)) === identity);
    if (previous && (previous.size || 0) >= (entry.size || 0)) return;
  }
  const next = [{ ...entry, key: identity }, ...before].slice(0, 30);
  try {
    await chrome.storage.session.set({ [mediaKey(tabId)]: next });
  } catch {
    /* session storage can be unavailable in private windows */
  }
  void announceMedia(tabId, next.length);
}

/**
 * Tell the tab how many streams it has: the in-page button appears on the first
 * one, and the badge counts them (Prism's `setTabCount`).
 *
 * Both calls are per-tab, so a tab with seven streams does not make every other
 * tab read "7". A failure here is silent — the media list is the real state.
 */
async function announceMedia(tabId, count) {
  if (!tabId || tabId < 0) return;
  try {
    await chrome.action.setBadgeText({ tabId, text: count > 0 ? String(count) : '' });
    if (count > 0) {
      await chrome.action.setBadgeBackgroundColor({ tabId, color: BADGE_COLOR });
      await chrome.action.setTitle({
        tabId,
        title: `GetWort — ${count} stream${count === 1 ? '' : 's'} on this page`,
      });
    }
  } catch {
    /* a closed tab, or a browser without badges on this surface */
  }
  try {
    await chrome.tabs.sendMessage(tabId, { type: 'getwort-media-count', count });
  } catch {
    /* no content script in this tab: a chrome:// page, or one that loaded before install */
  }
}

/**
 * Identity of a media resource.
 *
 * A player fetches one file in byte ranges and with cache-busting parameters, so
 * the same film arrives as a dozen URLs. Prism normalises before it dedupes; the
 * parameters below are the ones that only ever name a range or a moment.
 */
function mediaIdentity(url) {
  try {
    const parsed = new URL(url);
    parsed.hash = '';
    for (const name of ['range', 'bytes', 'rn', 'rbuf', 'bytestart', 'byteend', '_']) {
      parsed.searchParams.delete(name);
    }
    return parsed.toString();
  } catch {
    return url;
  }
}

/**
 * The quality a stream names in its own URL — `1080p`, `2160`, `4k`.
 *
 * Players put it there far more often than in a manifest, and it is the first
 * thing anyone reads in a list of eight streams. Prism's `qualityFromUrl`.
 */
function qualityFromUrl(url) {
  const text = String(url || '');
  const height = /(?:^|[^0-9])(\d{3,4})p(?:[^0-9]|$)/i.exec(text);
  if (height) return `${height[1]}p`;
  const known = /(?:^|[^0-9])(2160|1440|1080|720|480|360)(?:[^0-9]|$)/.exec(text);
  if (known) return `${known[1]}p`;
  if (/[/_.-]4k([/_.-]|$)/i.test(text)) return '4K';
  return '';
}

/** Extensions that are media whatever the server called them. */
const MEDIA_EXTENSION = /\.(mp4|m4v|webm|mkv|mov|avi|m4a|mp3|aac|opus|ogg|flac|wav)([?#]|$)/i;

/**
 * The size of the whole thing, not of the chunk we happened to see.
 * `content-range: bytes 0-1023/5242880` carries the total after the slash; a
 * bare `content-length` on a ranged response is 1 KB for a 5 MB film.
 */
function totalSizeOf(contentLength, contentRange) {
  if (contentRange) {
    const after = String(contentRange).split('/').pop().trim();
    if (/^\d+$/.test(after)) return Number(after);
  }
  const length = Number(contentLength) || 0;
  return length > 0 ? length : 0;
}

function sniff(details) {
  if (!cachedSettings.sniffMedia) return;
  if (!details || details.tabId < 0) return;
  const url = details.url || '';
  if (!/^https?:/i.test(url)) return;
  let host = '';
  try {
    host = new URL(url).hostname;
  } catch {
    return;
  }
  if (IGNORED_HOSTS.test(host)) return;

  // A redirect or an error is not media: only a 2xx has a body worth keeping.
  if (details.statusCode && (details.statusCode < 200 || details.statusCode >= 300)) return;

  const type = headerValue(details.responseHeaders, 'content-type') || '';
  const length = totalSizeOf(
    headerValue(details.responseHeaders, 'content-length'),
    headerValue(details.responseHeaders, 'content-range'),
  );
  const manifest = MANIFEST_PATTERN.test(url);
  if (!manifest) {
    if (SEGMENT_PATTERN.test(url)) return;
    // MIME first, then the name: plenty of servers call an .mp4
    // `application/octet-stream`, and those were invisible to the sniffer.
    const looksMedia = MEDIA_TYPE.test(type) || MEDIA_EXTENSION.test(url);
    if (!looksMedia) return;
    if (length > 0 && length < MEDIA_MIN_BYTES) return;
  }
  void rememberMedia(details.tabId, {
    url,
    key: mediaIdentity(url),
    kind: /\.mpd([?#]|$)/i.test(url) ? 'dash' : /\.m3u8([?#]|$)/i.test(url) ? 'hls' : 'file',
    type,
    quality: qualityFromUrl(url),
    size: length,
    at: Date.now(),
  });
}

function listenForMedia() {
  if (!chrome.webRequest || !chrome.webRequest.onHeadersReceived) return;
  try {
    chrome.webRequest.onHeadersReceived.addListener(
      sniff,
      { urls: ['http://*/*', 'https://*/*'] },
      ['responseHeaders'],
    );
  } catch {
    /* no sniffer: the popup falls back to the page's own resource list */
  }
}
listenForMedia();

/**
 * A single-page app changes address without a load. With `webNavigation` this
 * is exact; the content-script poll from before is only a 1.5 s guess, and it
 * stays as the fallback for a browser that has the permission refused.
 */
if (chrome.webNavigation && chrome.webNavigation.onHistoryStateUpdated) {
  chrome.webNavigation.onHistoryStateUpdated.addListener((details) => {
    if (!details || details.frameId !== 0) return;
    if (!chrome.storage.session) return;
    try {
      void chrome.storage.session.remove(mediaKey(details.tabId));
    } catch {
      /* ignore */
    }
    void announceMedia(details.tabId, 0);
  });
}

if (chrome.tabs && chrome.tabs.onUpdated) {
  chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
    if (!changeInfo || !(changeInfo.status === 'loading' || changeInfo.url)) return;
    if (!chrome.storage.session) return;
    // A new page: the previous page's media list is no longer true.
    try {
      void chrome.storage.session.remove(mediaKey(tabId));
    } catch {
      /* ignore */
    }
    void announceMedia(tabId, 0);
  });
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
  if (list.length === 1) {
    // One link the user chose by hand: the session's cookies come along, so a
    // logged-in file (a receipt, an export, a private asset) actually downloads.
    const headers = await requestHeadersFor(list[0], '');
    if (headers) payload.headers = headers;
  }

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

/**
 * Fail open, but say so: when the engine refuses or is not running, the browser
 * keeps the download and the toolbar shows a red `!` for a minute. A user who
 * cannot tell "the app took it" from "nothing happened" will not trust either.
 */
async function flashFailure() {
  try {
    await chrome.action.setBadgeBackgroundColor({ color: '#ef4444' });
    await chrome.action.setBadgeText({ text: '!' });
    await chrome.action.setTitle({ title: 'GetWort did not take the last download' });
  } catch {
    return;
  }
  setTimeout(() => {
    void chrome.action.setTitle({ title: 'GetWort' });
    void refreshBadge();
  }, 60_000);
}

/** Badge shows how many downloads are running right now. */
async function refreshBadge() {
  try {
    const config = await getSettings();
    if (!config.takeover) {
      // A badge that says nothing while capture is off is how a working
      // extension looks broken. This one says why, on every tab.
      await chrome.action.setBadgeBackgroundColor({ color: '#6b7280' });
      await chrome.action.setBadgeText({ text: 'off' });
      await chrome.action.setTitle({ title: 'GetWort — capture is off (click the icon)' });
      return;
    }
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

/**
 * Runs inside the page: everything of one kind. Injected as a function, so it
 * cannot use anything from this file — it must stand on its own.
 */
function collectByKind(kind) {
  const out = [];
  const seen = new Set();
  const push = (url, text) => {
    if (typeof url !== 'string' || !/^https?:/i.test(url) || seen.has(url)) return;
    seen.add(url);
    out.push({ url, text: String(text || '').slice(0, 120) });
  };
  if (kind === 'images') {
    for (const image of document.querySelectorAll('img[src]')) {
      push(image.currentSrc || image.src, image.alt || 'image');
    }
    for (const image of document.querySelectorAll('picture source[srcset], img[srcset]')) {
      const first = (image.getAttribute('srcset') || '').split(',').pop() || '';
      push(first.trim().split(/\s+/)[0], 'image');
    }
  } else if (kind === 'videos') {
    for (const media of document.querySelectorAll('video, audio, source')) {
      push(media.currentSrc || media.src, media.tagName.toLowerCase());
    }
    for (const frame of document.querySelectorAll('iframe[src]')) {
      if (/\.(mp4|webm|m3u8|mpd)([?#]|$)/i.test(frame.src)) push(frame.src, 'frame');
    }
  } else if (kind === 'streams') {
    try {
      for (const entry of performance.getEntriesByType('resource') || []) {
        if (/\.(m3u8|mpd)([?#]|$)/i.test(entry.name)) push(entry.name, 'stream');
      }
    } catch {
      /* a locked-down performance API simply yields fewer results */
    }
    for (const media of document.querySelectorAll('video, audio, source')) {
      push(media.currentSrc || media.src, 'stream');
    }
  } else {
    for (const anchor of document.querySelectorAll('a[href]')) {
      push(anchor.href, (anchor.textContent || '').trim());
    }
  }
  return out;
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

/**
 * Every item of one kind on the page. `kind` is links | images | videos | streams
 * and `only` (optional) keeps the ones whose URL ends with a listed extension —
 * "all images" on a gallery page should not queue the tracker pixels too.
 */
/**
 * Run a collector in the top document **and** in every iframe, then flatten.
 *
 * `executeScript` answers one result per frame, and a page that keeps its media
 * in a player iframe (the common case) has nothing in the top frame at all.
 * Prism's `collect.ts` does the same and reports how many frames answered.
 */
let lastFrameCount = 0;

async function collectInAllFrames(tabId, func, args = []) {
  const results = await chrome.scripting.executeScript({
    target: { tabId, allFrames: true },
    func,
    args,
  });
  const seen = new Set();
  const found = [];
  // How many documents answered. A batch that suddenly reports 1 frame where it
  // used to report 5 is the difference between "the site changed" and "the
  // extension broke", and the popup says which.
  lastFrameCount = (results || []).length;
  for (const entry of results || []) {
    for (const item of (entry && entry.result) || []) {
      const url = typeof item === 'string' ? item : item && item.url;
      if (!url || seen.has(url)) continue;
      seen.add(url);
      found.push(typeof item === 'string' ? { url, text: '' } : item);
    }
  }
  return found;
}

async function grabKind(tabId, kind, overrides = {}) {
  const config = await getSettings();
  let found = await collectInAllFrames(tabId, collectByKind, [kind]);
  if (kind === 'links' && config.extensions) found = extensionFilter(found, config.extensions);
  if (kind === 'images') {
    found = found.filter((entry) => /\.(png|jpe?g|webp|gif|avif|svg|bmp|tiff?)([?#]|$)/i.test(entry.url));
  }
  const urls = found.slice(0, Number(config.batchLimit) || LINK_LIMIT).map((entry) => entry.url);
  if (urls.length === 0) throw new Error(`no ${kind} on this page`);
  return addDownloads(urls, overrides);
}

async function grabLinks(tabId, overrides = {}) {
  const config = await getSettings();
  const found = await collectInAllFrames(tabId, collectLinks);
  const filtered = extensionFilter(found, config.extensions);
  const urls = filtered.slice(0, Number(config.batchLimit) || LINK_LIMIT).map((entry) => entry.url);
  if (urls.length === 0) throw new Error('no matching links on this page');
  return addDownloads(urls, overrides);
}

chrome.runtime.onInstalled.addListener(async (details) => {
  // Versions before 1.9.2 defaulted `takeover` to false *and* wrote it to
  // storage the moment the options page was saved — so the new default never
  // reached an existing profile and capture stayed silently off. `settingsVersion`
  // is written only by this handler, so its absence identifies an old profile.
  try {
    const stored = await chrome.storage.local.get(['settingsVersion']);
    if (!stored.settingsVersion) {
      await chrome.storage.local.set({ takeover: true, settingsVersion: 2 });
    }
  } catch {
    /* storage can be unavailable during an update */
  }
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
    chrome.contextMenus.create({
      id: 'getwort-images',
      title: 'Send every image on this page to GetWort',
      contexts: ['page'],
    });
    chrome.contextMenus.create({
      id: 'getwort-videos',
      title: 'Send every video on this page to GetWort',
      contexts: ['page', 'video', 'audio'],
    });
    chrome.contextMenus.create({
      id: 'getwort-streams',
      title: 'Send the streams this page plays to GetWort',
      contexts: ['page'],
    });
    // The plain HTTP path cannot finish an HLS/DASH page: yt-dlp merges the
    // formats and picks the audio. Two entries, because "video" and "mp3" are
    // the two things anyone asks for.
    chrome.contextMenus.create({
      id: 'getwort-video-engine',
      title: 'Download with the video engine (yt-dlp)',
      contexts: ['page', 'video', 'audio', 'link'],
    });
    chrome.contextMenus.create({
      id: 'getwort-audio-engine',
      // Not MP3: the engine takes the best audio-only stream as it is. Promising
      // a transcode it does not do would be a lie in a menu.
      title: 'Download only the audio (yt-dlp)',
      contexts: ['page', 'video', 'audio', 'link'],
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
    const kinds = { 'getwort-grab': 'links', 'getwort-images': 'images', 'getwort-videos': 'videos', 'getwort-streams': 'streams' };
    if (kinds[info.menuItemId] && tab && tab.id) {
      await grabKind(tab.id, kinds[info.menuItemId]);
      return;
    }
    const engineMode = { 'getwort-video-engine': 'video', 'getwort-audio-engine': 'audio' }[info.menuItemId];
    if (engineMode) {
      const target = info.linkUrl || info.srcUrl || info.pageUrl || (tab && tab.url);
      if (!target || !/^https?:/i.test(target)) return;
      void videoEngine(target, engineMode);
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

// Two requests, not one: a 404 on `/api/capture` is followed by a plain queue.
// The old 1.2 s budget expired between them, and the browser kept the file.
const CAPTURE_TIMEOUT_MS = 2000;

/**
 * The last few capture decisions, with the reason.
 *
 * Prism keeps the same record (`lastCapture`); without it, "why did it not take
 * my download?" has no answer short of a console the user never opens. Bounded,
 * in memory only, readable through the `diagnostics` message.
 */
const recentCaptures = [];

function noteCapture(url, result) {
  recentCaptures.unshift({ at: Date.now(), url, result });
  if (recentCaptures.length > 20) recentCaptures.length = 20;
  if (result !== 'handed off') console.debug('[getwort] capture:', result, url);
}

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
/**
 * Rules that do not need the network — everything the cached settings can answer.
 *
 * `fromClick` matters: in "capture only with the key" mode the download hooks stay
 * out of the way entirely, and only a click that held the key is accepted.
 */
/**
 * The reason a download was left alone, in a word the popup can print.
 *
 * A boolean said "no" without saying why, and "why" is the entire difference
 * between a settings problem and a site the extension cannot see.
 */
function captureRefusal(url, size, mime, fromClick = false) {
  const config = cachedSettings;
  if (config.paused) return 'capture is paused';
  if (!config.takeover) return 'take-over is off';
  if (config.holdToCapture && !fromClick) return 'needs the bypass key';
  if (!/^https?:/i.test(url)) return /^blob:/i.test(url) ? 'a blob: download the page made' : 'not a link';
  if (isExcluded(url, config.excludedSites)) return 'site is excluded';
  const minSize = Number(config.minSizeMb) || 0;
  if (minSize > 0 && size > 0 && size < minSize * 1024 * 1024) return `smaller than ${minSize} MB`;
  if (config.extensions) {
    const [entry] = extensionFilter([{ url }], config.extensions);
    if (!entry) return 'not in the allowed extensions';
  }
  if (config.mimeTypes) {
    const wanted = String(config.mimeTypes)
      .split(/[\s,]+/)
      .map((entry) => entry.trim().toLowerCase())
      .filter(Boolean);
    const type = String(mime || '').toLowerCase().split(';')[0].trim();
    if (wanted.length > 0 && type && !wanted.some((entry) => type === entry || type.startsWith(entry))) {
      return 'not in the allowed types';
    }
  }
  return '';
}

function captureRules(url, size, mime, fromClick = false) {
  return captureRefusal(url, size, mime, fromClick) === '';
}

/**
 * Ask the engine to take the URL. Resolves `true` only when it accepted.
 *
 * This goes through `engineFetch`, which means the same three things every other
 * call gets: the native host when it is installed, the bearer token when the
 * engine is paired, and one re-scan when the app moved ports. The hand-rolled
 * `fetch` this replaces sent no token at all, so a paired engine refused every
 * capture with a 401 — the capture looked broken while the app was fine.
 */
async function offerToEngine({ url, filename, referrer }) {
  // Two ways in, and the app decides which: `/api/capture` creates the row
  // Paused and opens the "where do you want it?" dialog (Prism's behaviour),
  // while `/api/downloads` queues it with the remembered folder and no questions.
  // An app older than this extension has no `/api/capture` and no save dialog:
  // it answers 404. Remembered on the first miss, so the fallback costs one
  // round-trip once and never again — and cleared by `discover`.
  if (engineMissingCapture === null) {
    const stored = await chrome.storage.local.get({ engineNoCapture: false });
    engineMissingCapture = Boolean(stored.engineNoCapture);
  }
  const ask =
    !engineMissingCapture &&
    (typeof engineCapture.askWhereToSave === 'boolean'
      ? engineCapture.askWhereToSave
      : cachedSettings.askWhereToSave !== false);
  const queued = () => ({
    urls: [url],
    start: true,
    priority: Number(cachedSettings.priority) || 1,
  });
  const payload = ask ? { url, start: false } : queued();
  if (!ask && cachedSettings.dir) payload.dir = cachedSettings.dir;
  if (filename) payload.fileName = filename;
  const headers = await requestHeadersFor(url, referrer);
  // The dialog path used to post `{url, start:false}` and nothing else, so the
  // cookies that made the link work were dropped exactly where the app needs
  // them most — a logged-in file, a GitHub artifact, a signed URL. The engine
  // has always accepted `headers` on `/api/capture`; the extension simply never
  // sent them on that path.
  if (headers) payload.headers = headers;

  // Ask the app to fetch it before cancelling anything.
  //
  // The browser's copy is cancelled the moment the app accepts, so "can the app
  // reach this URL at all" has to be answered *first*. A HEAD through the app,
  // carrying the same session, costs a few hundred milliseconds and turns the
  // worst outcome (Cancelled, nowhere) into a decision the browser keeps.
  const startedAt = Date.now();
  const probe = await probeBeforeHandoff(url, headers);
  if (probe.verdict === 'no') {
    lastCaptureFailure = `the app cannot fetch it (${probe.why})`;
    noteCapture(url, `skipped: ${lastCaptureFailure}`);
    return { accepted: false, reason: lastCaptureFailure };
  }

  let response;
  let askedDialog = ask;
  try {
    response = await engineFetch(
      { port: cachedPort || DEFAULT_PORT, notify: false },
      ask ? '/api/capture' : '/api/downloads',
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
        // The browser is held for CAPTURE_TIMEOUT_MS in total, and the probe
        // just spent part of it: whatever is left is the budget for this call,
        // never less than a few hundred milliseconds.
        signal: AbortSignal.timeout(Math.max(300, CAPTURE_TIMEOUT_MS - (Date.now() - startedAt) - 200)),
      },
    );
    if (ask && response && response.status === 404) {
      // The installed app predates the dialog. Queue it the old way rather than
      // handing the download back to the browser.
      engineMissingCapture = true;
      askedDialog = false;
      void chrome.storage.local.set({ engineNoCapture: true });
      // Paused, because the question is about to be asked here instead.
      const plain = { ...queued(), start: false };
      if (cachedSettings.dir) plain.dir = cachedSettings.dir;
      if (filename) plain.fileName = filename;
      if (headers) plain.headers = headers;
      response = await engineFetch(
        { port: cachedPort || DEFAULT_PORT, notify: false },
        '/api/downloads',
        {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(plain),
          signal: AbortSignal.timeout(CAPTURE_TIMEOUT_MS - 200),
        },
      );
    }
    if (!response || !response.ok) {
      lastCaptureFailure = response ? `HTTP ${response.status}` : 'no answer';
      return { accepted: false, reason: lastCaptureFailure };
    }
    // The app answers with the decision it took for this link:
    //   "pending" — a row exists, the save dialog decides now/later/cancel
    //   "cancel"  — it refuses outright, so the browser keeps its own copy
    const verdict = await response.json().catch(() => null);
    if (verdict && verdict.decision === 'cancel') {
      lastCaptureFailure = 'the app refused it';
      return { accepted: false, reason: lastCaptureFailure };
    }
    lastCaptureFailure = '';
    // The row's id is what makes "now / later / cancel" possible when the app
    // has no dialog of its own: each answer is an action on that row.
    let id = verdict && verdict.download && verdict.download.id ? String(verdict.download.id) : '';
    // The plain queue endpoint answers with a list, so the row it just made has
    // to be found by url — otherwise "now / later / cancel" cannot be answered.
    if (!id) id = await latestRowId(url);
    // `shouldAsk` is the user's preference; `hasDialog` says whether the app is
    // doing the asking. When the first is true and the second is false, the
    // extension puts the question itself.
    return { accepted: true, id, shouldAsk: ask, hasDialog: askedDialog };
  } catch (error) {
    lastCaptureFailure = String((error && error.message) || error);
    return { accepted: false, reason: lastCaptureFailure };
  }
}

/**
 * Hand a page to the engine's yt-dlp path.
 *
 * Sniffing a manifest tells you where the bytes are, not how to get a usable
 * file: HLS/DASH need formats merged and audio picked. That is what yt-dlp does,
 * and it is slow on purpose (probe, then resolve), so this never sits in a
 * capture hook — it runs on its own and reports through a notification.
 */
async function videoEngine(url, mode) {
  notify('GetWort', mode === 'audio' ? 'Resolving the audio…' : 'Resolving the video…');
  try {
    const response = await engineFetch(
      { notify: false },
      '/api/video/add',
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ url, mode }),
        signal: AbortSignal.timeout(180000),
      },
    );
    if (response && response.status === 404) {
      // v1.0.2, the published build, has no `/api/video/add` at all.
      notify(
        'GetWort',
        'This GetWort is older than the extension: video resolution needs a newer app. The stream list in the popup still works.',
      );
      return;
    }
    if (!response || !response.ok) {
      const detail = response ? await response.text().catch(() => '') : '';
      notify('GetWort', `The video engine refused it${detail ? `: ${detail.slice(0, 140)}` : ''}`);
      return;
    }
    notify('GetWort', 'Added by the video engine');
  } catch (error) {
    notify('GetWort', `The video engine failed: ${String((error && error.message) || error)}`);
  }
}

/**
 * Can the app fetch this URL? `yes`, `no`, or `unknown` — and unknown always
 * means "carry on": a probe that fails to answer must never cost a handoff that
 * would have worked, and the guard after the handoff still catches a failure.
 */
const PROBE_TIMEOUT_MS = 900;

async function probeBeforeHandoff(url, headers) {
  if (cachedSettings.preflight === false) return { verdict: 'unknown' };
  try {
    const response = await engineFetch(
      { port: cachedPort || DEFAULT_PORT, notify: false },
      '/api/tools/check',
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(headers ? { url, headers } : { url }),
        signal: AbortSignal.timeout(PROBE_TIMEOUT_MS),
      },
    );
    // An app too old to have the route keeps the old behaviour.
    if (!response || !response.ok) return { verdict: 'unknown' };
    const body = await response.json().catch(() => null);
    if (!body || typeof body.ok !== 'boolean') return { verdict: 'unknown' };
    if (body.ok) return { verdict: 'yes' };
    // A server that will not answer HEAD is not a server that cannot serve the
    // file: 405/501 say something about the method, nothing about the download.
    if (body.status === 405 || body.status === 501) return { verdict: 'unknown' };
    return { verdict: 'no', why: body.status ? `HTTP ${body.status}` : String(body.error || 'no answer') };
  } catch {
    return { verdict: 'unknown' };
  }
}

/**
 * The app accepted the row — check that it can still fetch it.
 *
 * Handing a download over means cancelling the browser's copy, and that is only
 * safe if the app really takes it. When the app's own fetch fails (an expired
 * signed URL, a host that wants a login, a 403 from a CDN) the browser copy is
 * already gone: the download list shows `Cancelled` and the file exists nowhere.
 * That is the worst state this extension can put a person in, so the failure is
 * watched for and the download is given back.
 */
const HANDOFF_CHECKS = [1200, 3000, 6000];

function wait(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function guardHandoff(id, url) {
  if (!id) return;
  for (const pause of HANDOFF_CHECKS) {
    await wait(pause);
    let row = null;
    try {
      const response = await engineFetch({ notify: false }, '/api/downloads');
      if (!response || !response.ok) return; // the app went away: nothing to prove
      const body = await response.json();
      const rows = Array.isArray(body) ? body : body.downloads || [];
      row = rows.find((entry) => String(entry.id) === String(id)) || null;
    } catch {
      return;
    }
    // Gone from the list: either the person deleted it, or the app dropped it.
    // A deletion must not come back; nothing here can tell them apart, so stop.
    if (!row) return;
    const status = String(row.status || '').toLowerCase();
    if (status === 'failed') {
      await handBackToBrowser(url, 'the app could not fetch it');
      return;
    }
    if (status !== 'queued' && status !== 'paused' && status !== 'waiting') return;
  }
}

/** Give a download back to the browser, because the app could not finish it. */
async function handBackToBrowser(url, why) {
  try {
    await chrome.downloads.download({ url, conflictAction: 'uniquify' });
  } catch (error) {
    lastCaptureFailure = `could not hand it back: ${String((error && error.message) || error)}`;
    return;
  }
  noteCapture(url, `handed back: ${why}`);
  void rememberDecision(url, 'restored', why);
  void flashFailure();
  if (cachedSettings.notify) {
    notify('GetWort', 'The app could not fetch that file — the browser is downloading it instead.');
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

/**
 * The id of the row that was just created, when the reply did not carry it.
 *
 * `POST /api/downloads` answers with the whole list, not with the row it just
 * made — v1.0.2 has no `/api/capture` at all, so that is the only reply there
 * is. Without an id there is nothing to start or delete, and the
 * now/later/cancel question would have no answer to act on.
 */
async function latestRowId(url) {
  for (let attempt = 0; attempt < 3; attempt += 1) {
    try {
      const response = await engineFetch({ notify: false }, '/api/downloads');
      if (response && response.ok) {
        const state = await response.json().catch(() => null);
        const list = (state && state.downloads) || [];
        const hit = list.find((item) => item && item.url === url);
        if (hit && hit.id) return String(hit.id);
      }
    } catch {
      /* the app is busy; one more try */
    }
    await new Promise((resolve) => setTimeout(resolve, 150));
  }
  return '';
}


/** Is this extension allowed to see web pages? In Firefox MV3 that is a grant. */
async function hostAccess() {
  try {
    if (!chrome.permissions || !chrome.permissions.contains) return true;
    return Boolean(await chrome.permissions.contains({ origins: ['<all_urls>'] }));
  } catch {
    return true;
  }
}

/** Firefox answers with a `moz-extension:` URL; Chromium with `chrome-extension:`. */
const IS_FIREFOX = (() => {
  try {
    return chrome.runtime.getURL('').startsWith('moz-extension');
  } catch {
    return false;
  }
})();

/** Downloads the blocking hook has already dealt with, so nothing is offered twice. */
const handledByHeaders = new Map();

function touchedByHeaders(url) {
  const at = handledByHeaders.get(url);
  if (!at) return false;
  if (Date.now() - at > 10_000) {
    handledByHeaders.delete(url);
    return false;
  }
  return true;
}

/** A response that is a file, not a page. */
function looksLikeFile(details) {
  const url = String(details.url || '');
  if (!/^https?:/i.test(url)) return false;
  const disposition = headerValue(details.responseHeaders, 'content-disposition');
  if (/attachment/i.test(disposition)) return true;
  const type = headerValue(details.responseHeaders, 'content-type').toLowerCase();
  if (/^(application\/(zip|x-7z-compressed|x-rar-compressed|vnd\.rar|octet-stream|x-iso9660-image|pdf|vnd\.android\.package-archive)|video\/|audio\/)/.test(type)) {
    return true;
  }
  return MEDIA_EXTENSION.test(url) || /\.(zip|rar|7z|iso|exe|msi|dmg|apk|pdf|tar|gz|deb|rpm)([?#]|$)/i.test(url);
}

/**
 * Firefox: decide **before** the browser writes anything.
 *
 * Chromium has `onDeterminingFilename`, which is a hook into the download the
 * browser is already preparing. Firefox has no such event, so the other way in
 * is the blocking form of `webRequest`: the response headers are ours to look
 * at, and returning `{cancel: true}` stops the download before the first byte.
 * This is what Prism does, and it is the difference between "the file appears in
 * Downloads and then disappears" and "the file never appears".
 */
/**
 * The last thing the capture path decided, kept where the interface can show it
 * without anyone opening a console.
 */
async function rememberDecision(url, outcome, reason = '') {
  try {
    await chrome.storage.local.set({
      lastDecision: { at: Date.now(), url: String(url).slice(0, 160), outcome, reason },
    });
  } catch {
    /* storage is not worth throwing over */
  }
}

let captureMode = 'none';

function initBlockingCapture() {
  if (!IS_FIREFOX || !chrome.webRequest || !chrome.webRequest.onHeadersReceived) return;
  try {
    chrome.webRequest.onHeadersReceived.addListener(
      (details) =>
        (async () => {
          try {
            if (details.tabId < 0) return {};
            if (!looksLikeFile(details)) return {};
            const refused = captureRefusal(
              details.url,
              0,
              headerValue(details.responseHeaders, 'content-type'),
            );
            if (refused) {
              void rememberDecision(details.url, 'declined', refused);
              return {};
            }
            handledByHeaders.set(details.url, Date.now());
            const verdict = await offerToEngine({
              url: details.url,
              referrer: headerValue(details.requestHeaders, 'referer') || details.originUrl || '',
            });
            if (!verdict.accepted) {
              void rememberDecision(details.url, 'declined', verdict.reason || 'the app refused it');
              return {};
            }
            await rememberDecision(details.url, 'cancelled', 'handed to the app');
            void guardHandoff(verdict.id, details.url);
            await askNowOrLater(verdict, details.url.split('/').pop() || details.url);
            // Cancelled here means the browser never wrote it: the app owns it.
            return { cancel: true };
          } catch (error) {
            void rememberDecision(details.url, 'error', String(error && error.message));
            return {};
          }
        })(),
      { urls: ['<all_urls>'], types: ['main_frame', 'object', 'other'] },
      ['blocking', 'responseHeaders'],
    );
    captureMode = 'blocking';
    void chrome.storage.local.set({ captureMode });
  } catch {
    /* a Firefox without the blocking form: onCreated still runs below */
    captureMode = 'onCreated';
    void chrome.storage.local.set({ captureMode });
  }
}
initBlockingCapture();

/**
 * Why the last capture did not happen — `HTTP 401`, `no answer`, `the app
 * refused it`. The popup prints it, so "it just downloaded in the browser" has
 * an answer without opening a console.
 */
let lastCaptureFailure = '';

const ASK_KEY = 'ask:';

/**
 * Say out loud why a download was left alone.
 *
 * A hint at the bottom of a popup nobody opened is not an explanation. Once per
 * ten minutes, the skip becomes a notification with the answer and, when the
 * answer is a setting, the button that fixes it.
 */
let lastSkipNotice = 0;

async function explainSkip(refusal, url) {
  const now = Date.now();
  if (now - lastSkipNotice < 10 * 60_000) return;
  lastSkipNotice = now;
  if (!chrome.notifications) return;
  const fixable = ['take-over is off', 'capture is paused', 'needs the bypass key'].includes(refusal);
  const where = (() => {
    try {
      return new URL(url).hostname;
    } catch {
      return 'a page';
    }
  })();
  try {
    await chrome.notifications.create(`skip:${now}`, {
      type: 'basic',
      iconUrl: 'icons/128.png',
      title: 'GetWort did not take that download',
      message: `${where}: ${refusal}.`,
      buttons: fixable ? [{ title: 'Turn capture on' }] : [],
      requireInteraction: false,
      priority: 1,
    });
  } catch {
    /* notifications are optional */
  }
}

/** The same button, from the notification instead of the popup. */
async function enableCapture() {
  await chrome.storage.local.set({ takeover: true, paused: false, holdToCapture: false });
  cachedSettings.takeover = true;
  cachedSettings.paused = false;
  cachedSettings.holdToCapture = false;
  void refreshBadge();
}

/**
 * Now, later, or not at all — asked by the extension when the app cannot ask.
 *
 * The newer app opens its own dialog (it answers `/api/capture`); the published
 * v1.0.2 has no such route, so the row is created paused and the question is
 * put here instead. Every answer is an action on that row: start it, leave it
 * paused, or delete it.
 */
async function askNowOrLater(verdict, label) {
  if (!verdict.shouldAsk) return; // the user asked for no questions
  if (verdict.hasDialog) return; // the app is asking, with its own window
  if (!verdict.id) return;
  const short = String(label || 'this file').slice(0, 90);
  if (IS_FIREFOX || !chrome.notifications) {
    // Firefox notifications have no buttons, so the question is a window.
    try {
      await chrome.windows.create({
        url: chrome.runtime.getURL(
          `ask.html?id=${encodeURIComponent(verdict.id)}&label=${encodeURIComponent(short)}`,
        ),
        type: 'popup',
        width: 400,
        height: 190,
      });
    } catch {
      /* no windows API in this context */
    }
    return;
  }
  const notificationId = `${ASK_KEY}${verdict.id}`;
  try {
    await chrome.notifications.create(notificationId, {
      type: 'basic',
      iconUrl: 'icons/128.png',
      title: 'GetWort — download now?',
      message: `${short}\nNow, later, or not at all.`,
      buttons: [{ title: 'Download now' }, { title: 'Later' }, { title: 'Cancel' }],
      requireInteraction: true,
      priority: 2,
    });
  } catch {
    /* notifications are optional; the row stays paused, which is "later" */
  }
}

if (chrome.notifications && chrome.notifications.onButtonClicked) {
  chrome.notifications.onButtonClicked.addListener(async (notificationId, index) => {
    if (String(notificationId).startsWith('skip:')) {
      if (index === 0) await enableCapture();
      try {
        await chrome.notifications.clear(notificationId);
      } catch {
        /* already gone */
      }
      return;
    }
    if (!String(notificationId).startsWith(ASK_KEY)) return;
    const id = String(notificationId).slice(ASK_KEY.length);
    try {
      if (index === 0) {
        await engineCall(`/api/downloads/${encodeURIComponent(id)}/action`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ action: 'start' }),
        });
      } else if (index === 2) {
        // Not at all: the row was ours, so it has to go.
        await engineCall(`/api/downloads/${encodeURIComponent(id)}`, { method: 'DELETE' });
      }
      // index 1 ("Later") needs nothing: a paused row waits for the app.
    } catch {
      /* the app went away; the row is still there when it comes back */
    }
    try {
      await chrome.notifications.clear(notificationId);
    } catch {
      /* already gone */
    }
  });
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
  if (alreadyDecided(item.id)) {
    release();
    return;
  }
  const refusal = captureRefusal(url, size, item.mime);
  if (refusal) {
    lastCaptureFailure = refusal;
    noteCapture(url, `skipped: ${refusal}`);
    // Release first: the browser must never be held up by our own bookkeeping.
    release();
    void chrome.action
      .setTitle({ title: `GetWort — skipped: ${refusal}` })
      .catch(() => {});
    void explainSkip(refusal, url);
    return;
  }

  markDecided(item.id);
  // Never hold the browser hostage: if the engine is slow, the browser saves it.
  const guard = setTimeout(release, CAPTURE_TIMEOUT_MS);

  const name = item.filename ? item.filename.split(/[\\/]/).pop() : undefined;
  const verdict = await offerToEngine({ url, filename: name, referrer: item.referrer });
  clearTimeout(guard);

  if (!verdict.accepted) {
    noteCapture(url, `declined: ${verdict.reason}`);
    release();
    void flashFailure();
    return;
  }
  // Taking it over means the browser writes nothing: cancel the item and never
  // call suggest(), which is precisely the signal to go ahead with its own copy.
  // The old order released first and cancelled second, so the browser could
  // start — and sometimes finish — before the cancel landed.
  settled = true;
  await dropBrowserCopy(item.id);
  noteCapture(url, 'handed off');
  void guardHandoff(verdict.id, url);
  await askNowOrLater(verdict, name || url);
  if (cachedSettings.notify) notify('GetWort', `Taking over ${url}`);
}

/**
 * Firefox: `onDeterminingFilename` does not exist, so the download has already
 * started by the time we see it. Ask first and cancel second — the same order
 * the Chromium path uses.
 *
 * Cancelling first and re-issuing `downloads.download(url)` on failure lost the
 * session: cookies, Referer and any POST body do not survive that round trip, so
 * a download behind a login failed on the retry — and with the engine closed,
 * both copies were gone. Waiting out the (bounded) capture timeout instead
 * means the browser copy simply keeps running when nobody answers.
 */
/**
 * Registered **only** where `onDeterminingFilename` does not exist. Chromium
 * fires both events, so an unconditional listener offered every download to the
 * engine twice and created two rows for it.
 */
const createdHook = chrome.downloads.onCreated;
if (createdHook && !chrome.downloads['onDeterminingFilename']) createdHook.addListener((item) => {
  const url = item.finalUrl || item.url;
  const size = item.fileSize > 0 ? item.fileSize : item.totalBytes;
  if (alreadyDecided(item.id)) return;
  if (touchedByHeaders(url)) return;
  const refusal = captureRefusal(url, size, item.mime);
  if (refusal) {
    lastCaptureFailure = refusal;
    noteCapture(url, `skipped: ${refusal}`);
    void explainSkip(refusal, url);
    return;
  }

  markDecided(item.id);

  void offerToEngine({ url, referrer: item.referrer }).then(async (verdict) => {
    if (!verdict.accepted) {
      // Nobody took it. The browser copy was never touched, so it carries on.
      noteCapture(url, `declined: ${verdict.reason}`);
      void flashFailure();
      return;
    }
    await dropBrowserCopy(item.id);
    noteCapture(url, 'handed off');
    void guardHandoff(verdict.id, url);
    await askNowOrLater(verdict, url);
    if (cachedSettings.notify) notify('GetWort', `Taking over ${url}`);
  });
});

// The one moment a user has no idea whether any of this works is right after
// loading the add-on. So the checks open themselves once, in a tab, instead of
// waiting for the first download to fail silently.
try {
  chrome.runtime.onInstalled.addListener((details) => {
    if (details && details.reason !== 'install') return;
    void (async () => {
      const { welcomeSeen } = await chrome.storage.local.get({ welcomeSeen: false });
      if (welcomeSeen) return;
      await chrome.storage.local.set({ welcomeSeen: true });
      try {
        await chrome.tabs.create({ url: chrome.runtime.getURL('welcome.html') });
      } catch {
        /* no tabs permission on this profile: the popup links to it instead */
      }
    })();
  });
} catch {
  /* an older browser without runtime.onInstalled */
}

// Chromium-only API (Firefox has no equivalent, hence the property lookup rather
// than a static member access — the AMO linter flags the latter as unsupported).
const filenameHook = chrome.downloads['onDeterminingFilename'];
if (filenameHook) {
  filenameHook.addListener((item, suggest) => {
    void onDetermining(item, suggest);
    return true; // suggest() is called later
  });
}

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  // Only this extension may drive capture: a page cannot reach an extension's
  // onMessage, but a second channel appearing later (externally_connectable,
  // another extension's content script) must not inherit the handlers. Prism
  // has the same guard in `sender.ts`.
  if (!sender || sender.id !== chrome.runtime.id) return false;
  (async () => {
    try {
      if (message.type === 'takeover-click') {
        const url = String(message.url || '');
        const filename = message.filename ? String(message.filename) : undefined;
        // A click is the only path that knows whether the bypass key was held,
        // which is what "capture only with the key" is built on.
        if (cachedSettings.holdToCapture && !message.bypass) {
          sendResponse({ accepted: false, reason: 'key' });
          return;
        }
        const refusal = captureRefusal(url, 0, message.mime, true);
        if (refusal) {
          lastCaptureFailure = refusal;
          sendResponse({ accepted: false, reason: refusal });
          return;
        }
        const verdict = await offerToEngine({ url, filename });
        if (verdict.accepted) await askNowOrLater(verdict, filename || url);
        sendResponse({ accepted: verdict.accepted, reason: verdict.reason });
        return;
      }
      if (message.type === 'selftest') {
        // One click, four answers, and nothing to read afterwards. The last
        // check actually creates a paused row in the app and deletes it again,
        // because "the app is up" and "the app can take a download" are
        // different claims.
        const steps = [];
        const host = await hostAccess();
        steps.push({
          name: 'Site access',
          ok: host,
          detail: host
            ? 'granted — the extension can see pages'
            : 'not granted — nothing can be captured; press Grant site access',
        });
        let port = cachedPort || (await discoverPort());
        let up = false;
        try {
          up = port ? await probe(port) : false;
        } catch {
          up = false;
        }
        steps.push({
          name: 'Engine',
          ok: up,
          detail: up ? `answering on 127.0.0.1:${port}` : 'nothing answered — is the app running?',
        });
        const saved = await chrome.storage.local.get({ captureMode: 'none', lastDecision: null });
        steps.push({
          name: 'Capture path',
          ok: saved.captureMode === 'blocking' || saved.captureMode === 'onCreated',
          detail:
            saved.captureMode === 'blocking'
              ? 'cancels before the first byte (webRequest blocking)'
              : saved.captureMode === 'onCreated'
                ? 'cancels after the browser starts it'
                : 'this browser gave no hook — capture cannot work here',
        });
        if (up) {
          const url = `https://example.com/getwort-selftest-${Date.now()}.bin`;
          let rowId = '';
          let failure = '';
          try {
            const posted = await engineCall('/api/downloads', {
              method: 'POST',
              headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({ urls: [url], start: false, priority: 1 }),
            });
            const list = Array.isArray(posted) ? posted : posted && posted.downloads ? posted.downloads : [];
            const match = list.find((item) => item && item.url === url);
            rowId = (match && match.id) || '';
            if (!rowId) rowId = (await latestRowId(url)) || '';
          } catch (error) {
            failure = String(error && error.message);
          }
          let removed = false;
          if (rowId) {
            try {
              await engineCall(`/api/downloads/${encodeURIComponent(rowId)}`, { method: 'DELETE' });
              removed = true;
            } catch (error) {
              failure = failure || String(error && error.message);
            }
          }
          steps.push({
            name: 'Round trip',
            ok: Boolean(rowId) && removed,
            detail: rowId
              ? removed
                ? `the app accepted a row and let it go again (${rowId})`
                : `the app made a row (${rowId}) but would not delete it`
              : `the app did not take the row${failure ? ` — ${failure}` : ''}`,
          });
        } else {
          steps.push({
            name: 'Round trip',
            ok: false,
            detail: 'skipped: no engine to talk to',
          });
        }
        sendResponse({ ok: true, steps });
        return;
      }
      if (message.type === 'diagnostics') {
        // One answer, both questions: what the app said, and what this browser
        // is or is not allowing the capture path to do.
        const port = cachedPort || (await discoverPort());
        const [host, saved] = await Promise.all([
          hostAccess(),
          chrome.storage.local.get({ captureMode: captureMode || 'none', lastDecision: null }),
        ]);
        sendResponse({
          ok: true,
          port,
          capture: engineCapture,
          recent: recentCaptures,
          firefox: IS_FIREFOX,
          hostAccess: host,
          engine: Boolean(cachedPort),
          mode: saved.captureMode,
          lastDecision: saved.lastDecision,
        });
        return;
      }
      if (message.type === 'add') {
        const added = await addDownloads([message.url], message.overrides || {});
        sendResponse({ ok: true, added });
        return;
      }
      if (message.type === 'grab') {
        lastFrameCount = 0;
        const added = await grabLinks(message.tabId, message.overrides || {});
        sendResponse({ ok: true, added, frames: lastFrameCount });
        return;
      }
      if (message.type === 'find-streams') {
        const streams = await collectInAllFrames(Number(message.tabId), collectStreams);
        sendResponse({ ok: true, streams: streams.map((entry) => entry.url) });
        return;
      }
      if (message.type === 'media') {
        const media = await listMedia(Number(message.tabId));
        sendResponse({ ok: true, media });
        return;
      }
      if (message.type === 'tab-media') {
        // The in-page button asks about its own tab; it never passes an id, so
        // the answer cannot be for a tab the caller does not own.
        const tabId = sender.tab ? sender.tab.id : 0;
        const media = tabId ? await listMedia(tabId) : [];
        sendResponse({ ok: true, media });
        return;
      }
      if (message.type === 'download-media') {
        // One stream the user picked by hand in the page overlay.
        const added = await addDownloads([String(message.url || '')], message.overrides || {});
        sendResponse({ ok: true, added });
        return;
      }
      if (message.type === 'location-changed') {
        // A single-page app changed its address without a load. The old page's
        // streams are no longer true, and `tabs.onUpdated` does not fire.
        const tabId = sender.tab ? sender.tab.id : 0;
        if (tabId) {
          try {
            await chrome.storage.session.remove(mediaKey(tabId));
          } catch {
            /* no session storage in this window */
          }
          void announceMedia(tabId, 0);
        }
        sendResponse({ ok: true });
        return;
      }
      if (message.type === 'grab-kind') {
        lastFrameCount = 0;
        const added = await grabKind(Number(message.tabId), String(message.kind || 'links'), message.overrides || {});
        sendResponse({ ok: true, added, frames: lastFrameCount });
        return;
      }
      if (message.type === 'answer-download') {
        const id = String(message.id || '');
        const choice = String(message.choice || 'later');
        if (id && choice === 'now') {
          await engineCall(`/api/downloads/${encodeURIComponent(id)}/action`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ action: 'start' }),
          }).catch(() => {});
        } else if (id && choice === 'cancel') {
          await engineCall(`/api/downloads/${encodeURIComponent(id)}`, { method: 'DELETE' }).catch(
            () => {},
          );
        }
        sendResponse({ ok: true });
        return;
      }
      if (message.type === 'set-capture') {
        // One switch, from the popup, that cannot be mistaken for the pause.
        const patch = { takeover: Boolean(message.value) };
        await chrome.storage.local.set(patch);
        Object.assign(cachedSettings, patch);
        sendResponse({ ok: true, takeover: patch.takeover });
        return;
      }
      if (message.type === 'pause-capture') {
        const value = Boolean(message.value);
        await chrome.storage.local.set({ paused: value });
        cachedSettings.paused = value;
        sendResponse({ ok: true, paused: value });
        return;
      }
      if (message.type === 'set-hold') {
        // The key-only mode, switched off from the checks page. It is a plain
        // storage flag read by the click guard and by every capture path, so one
        // write is enough.
        const value = Boolean(message.value);
        await chrome.storage.local.set({ holdToCapture: value });
        cachedSettings.holdToCapture = value;
        sendResponse({ ok: true, holdToCapture: value });
        return;
      }
      if (message.type === 'capture-state') {
        const { paused, takeover, holdToCapture } = await chrome.storage.local.get({
          paused: false,
          takeover: true,
          holdToCapture: false,
        });
        sendResponse({ ok: true, paused, takeover, holdToCapture });
        return;
      }
      if (message.type === 'open-app') {
        const port = await discoverPort();
        if (!port) {
          sendResponse({ ok: false, error: 'the app is not running' });
          return;
        }
        await chrome.tabs.create({ url: apiBase(port) });
        sendResponse({ ok: true });
        return;
      }
      if (message.type === 'count-links') {
        const config = await getSettings();
        const found = await collectInAllFrames(Number(message.tabId), collectLinks);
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
        const { unauthorized, engineVersion, lastConnectError } = await chrome.storage.local.get({
          unauthorized: false,
          engineVersion: '',
          lastConnectError: '',
        });
        // Prism's five states, collapsed onto what this extension can tell apart.
        let state = 'connected';
        if (!port) {
          state = classifyDisconnect(lastConnectError || 'did not answer').state;
        } else if (unauthorized) {
          state = 'error';
        }
        // The version comes with the health answer already; the popup shows it so
        // an old app and a new extension are visible without reading a log.
        sendResponse({
          ok: port > 0,
          port,
          summary,
          unauthorized: Boolean(unauthorized),
          version: engineVersion || '',
          state,
          hint: state === 'connected' ? '' : classifyDisconnect(lastConnectError || 'did not answer').hint,
          // The app cannot open a save dialog: say so instead of letting the
          // user think the toggle is broken.
          noCapture: Boolean(engineMissingCapture),
          // "It just downloaded in the browser" — this is the answer to why.
          lastFailure: lastCaptureFailure,
          lastCapture: recentCaptures[0] || null,
          // The two facts the popup needs to name the *first* broken link rather
          // than guessing: is capture switched on, and does this browser give us
          // a download hook at all.
          captureMode: (await chrome.storage.local.get({ captureMode: 'none' })).captureMode,
          takeover: cachedSettings.takeover !== false,
          holdToCapture: Boolean(cachedSettings.holdToCapture),
        });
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
        const state = await pairingState();
        const { engineVersion, nativeHost } = await chrome.storage.local.get({
          engineVersion: '',
          nativeHost: null,
        });
        sendResponse({
          ok: true,
          paired: Boolean(state.token),
          expiresAt: state.expiresAt,
          expired: state.expired,
          engineVersion,
          nativeHost,
        });
        return;
      }
      if (message.type === 'sync-from-app') {
        // The app knows where it saves files and how it orders the queue; asking
        // it is better than making the user retype both.
        const settings = await engineCall('/api/settings');
        const dir = String(settings.downloadDir || settings.download_dir || '');
        const priority = Number(settings.priority);
        const patch = {};
        if (dir) patch.dir = dir;
        if (Number.isFinite(priority) && priority >= 0 && priority <= 2) patch.priority = priority;
        // Where the question is asked is the app's decision, not the extension's.
        if (typeof settings.askWhereToSave === 'boolean') patch.askWhereToSave = settings.askWhereToSave;
        if (Object.keys(patch).length === 0) {
          sendResponse({ ok: false, error: 'the engine sent no folder' });
          return;
        }
        await chrome.storage.local.set(patch);
        sendResponse({ ok: true, ...patch });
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

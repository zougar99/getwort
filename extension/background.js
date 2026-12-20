// GetWort browser bridge — talks to the local engine over HTTP.
const DEFAULT_PORT = 5178;
const BADGE_COLOR = '#8b5cf6';
const LINK_LIMIT = 50;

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

async function probe(port) {
  try {
    const response = await fetch(`${apiBase(port)}/api/health`, {
      cache: 'no-store',
      signal: AbortSignal.timeout(900),
    });
    return response.ok;
  } catch {
    return false;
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
  const results = await Promise.all(ports.map(async (port) => ((await probe(port)) ? port : 0)));
  const found = results.find((port) => port > 0) || 0;

  if (found) {
    cachedPort = found;
    if (found !== saved) await chrome.storage.local.set({ port: found });
  } else {
    cachedPort = 0;
  }
  return found;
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
  let port = (await discoverPort()) || Number(config.port) || DEFAULT_PORT;
  try {
    return await fetch(`${apiBase(port)}${path}`, { cache: 'no-store', ...init });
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
    return fetch(`${apiBase(retry)}${path}`, { cache: 'no-store', ...init });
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

/** Take-over rules: engine must be up, size big enough, extension allowed. */
async function shouldTakeOver(item, config) {
  if (!config.takeover) return false;
  const url = item.finalUrl || item.url;
  if (!/^https?:/i.test(url)) return false;
  const minSize = Number(config.minSizeMb) || 0;
  if (minSize > 0) {
    const size = item.fileSize > 0 ? item.fileSize : item.totalBytes;
    if (!size || size < minSize * 1024 * 1024) return false;
  }
  if (config.extensions) {
    const [entry] = extensionFilter([{ url }], config.extensions);
    if (!entry) return false;
  }
  return engineOnline();
}

chrome.downloads.onCreated.addListener(async (item) => {
  const config = await getSettings();
  if (!(await shouldTakeOver(item, config))) return;
  try {
    await chrome.downloads.cancel(item.id);
    if (config.interrupt) {
      try {
        await chrome.downloads.erase({ id: item.id });
      } catch {
        /* erasing is best effort */
      }
    }
    await addDownloads([item.finalUrl || item.url]);
  } catch {
    /* better to leave the browser download alone than lose the file */
  }
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  (async () => {
    try {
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
        sendResponse({ ok: port > 0, port, summary });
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

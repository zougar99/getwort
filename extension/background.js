// GetWort browser bridge — talks to the local engine over HTTP.
const DEFAULT_PORT = 5178;

async function getSettings() {
  return chrome.storage.local.get({
    port: DEFAULT_PORT,
    takeover: false,
    priority: 1,
    dir: '',
    interrupt: true,
  });
}

function apiBase(port) {
  return `http://127.0.0.1:${port}`;
}

async function engineOnline(port) {
  try {
    const response = await fetch(`${apiBase(port)}/api/health`, { cache: 'no-store' });
    return response.ok;
  } catch {
    return false;
  }
}

function notify(title, message) {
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

async function addDownload(url, overrides = {}) {
  const config = { ...(await getSettings()), ...overrides };
  const payload = {
    urls: [url],
    start: true,
    priority: Number(config.priority) || 1,
  };
  if (config.dir) payload.dir = config.dir;

  const response = await fetch(`${apiBase(config.port)}/api/downloads`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  const body = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(body.error || `engine said ${response.status}`);
  const added = body.added && body.added[0];
  notify('GetWort', added ? `Downloading ${added.fileName}` : 'Download added');
  return added;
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
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  const url = info.linkUrl || info.srcUrl || info.selectionText || info.pageUrl || (tab && tab.url);
  if (!url || !/^https?:/i.test(url)) return;
  try {
    await addDownload(url);
  } catch (error) {
    notify('GetWort is not reachable', String(error.message || error));
  }
});

// Optional take-over: cancel the browser download and hand the URL to GetWort.
chrome.downloads.onCreated.addListener(async (item) => {
  const config = await getSettings();
  if (!config.takeover) return;
  const url = item.finalUrl || item.url;
  if (!/^https?:/i.test(url)) return;
  if (!(await engineOnline(config.port))) return;
  try {
    await chrome.downloads.cancel(item.id);
    if (config.interrupt) {
      try {
        await chrome.downloads.erase({ id: item.id });
      } catch {
        /* erasing is best effort */
      }
    }
    await addDownload(url);
  } catch {
    /* better to leave the browser download alone than lose the file */
  }
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  (async () => {
    if (message.type === 'add') {
      try {
        const download = await addDownload(message.url, message.overrides || {});
        sendResponse({ ok: true, download });
      } catch (error) {
        sendResponse({ ok: false, error: String(error.message || error) });
      }
      return;
    }
    if (message.type === 'status') {
      const config = await getSettings();
      sendResponse({ ok: await engineOnline(config.port), port: config.port });
      return;
    }
    if (message.type === 'recent') {
      const config = await getSettings();
      try {
        const response = await fetch(`${apiBase(config.port)}/api/downloads`, { cache: 'no-store' });
        const body = await response.json();
        sendResponse({ ok: true, downloads: (body.downloads || []).slice(-5).reverse() });
      } catch (error) {
        sendResponse({ ok: false, error: String(error) });
      }
      return;
    }
    sendResponse({ ok: false, error: 'unknown message' });
  })();
  return true;
});

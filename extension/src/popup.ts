const $ = (id) => document.getElementById(id);

/** The checks page — the one place that says which link is broken. */
function openChecks() {
  try {
    chrome.tabs.create({ url: chrome.runtime.getURL('welcome.html') });
  } catch {
    chrome.runtime.openOptionsPage();
  }
}

function formatBytes(bytes) {
  if (!bytes) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const index = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  return `${(bytes / 1024 ** index).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

/**
 * Ask the background, and treat *silence* as an answer.
 *
 * This used to resolve with whatever arrived, so a background that never
 * started (the Chromium build loaded in Firefox, the one mistake that looks
 * like nothing at all) produced `undefined` — which the page then reported as
 * "engine not found". Wrong diagnosis, sent to the one person who cannot check.
 */
function send(message, timeoutMs = 1200) {
  return new Promise((resolve) => {
    let settled = false;
    const finish = (value) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(value);
    };
    const timer = setTimeout(() => finish(undefined), timeoutMs);
    try {
      chrome.runtime.sendMessage(message, (reply) => {
        const failed = Boolean(chrome.runtime.lastError);
        finish(failed ? undefined : reply);
      });
    } catch {
      finish(undefined);
    }
  });
}

/** Host permission state: as a grant, Firefox MV3 does not include it in install. */
async function siteAccessState() {
  try {
    if (chrome.permissions && chrome.permissions.contains) {
      return Boolean(await chrome.permissions.contains({ origins: ['<all_urls>'] }));
    }
  } catch {
    /* unknown, not granted */
  }
  return null;
}

function status(text, ok) {
  $('state').textContent = text;
  $('dot').classList.toggle('on', Boolean(ok));
}

function say(text) {
  $('message').textContent = text;
}

/**
 * Paint the verdict and light up exactly one fix.
 *
 * Before this, the popup could say "engine not found" while the real problem was
 * that its own background never started — and the fix for that (load the other
 * build) did not exist anywhere in the interface.
 */
function showVerdict(verdict) {
  status(verdict.ok ? 'ready' : verdict.title, verdict.ok);
  say(verdict.ok ? verdict.why : `${verdict.why} ${verdict.fix}`.trim());
  const hostRow = $('host-row');
  const fixRow = $('fix-row');
  const setupRow = $('setup-row');
  if (hostRow) hostRow.hidden = verdict.key !== 'no-site-access';
  if (fixRow) fixRow.hidden = !['takeover-off', 'hold-to-capture'].includes(verdict.key);
  if (setupRow) setupRow.hidden = !['no-background', 'no-hook', 'engine-missing', 'engine-unpaired'].includes(verdict.key);
}

async function activeTab() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  return tab;
}

/**
 * Firefox MV3 hands out site access as a grant, not as part of installing. Until
 * it is given, `webRequest` and the content scripts see nothing — so say it here
 * rather than letting a download quietly go to the browser.
 */
async function checkHostAccess() {
  let allowed = true;
  try {
    if (chrome.permissions && chrome.permissions.contains) {
      allowed = Boolean(await chrome.permissions.contains({ origins: ['<all_urls>'] }));
    }
  } catch {
    allowed = true;
  }
  // Visibility is the verdict's job (showVerdict); this only wires the button.
  const button = $('grant-host');
  if (button && !button.dataset.wired) {
    button.dataset.wired = '1';
    button.addEventListener('click', async () => {
      try {
        const granted = await chrome.permissions.request({ origins: ['<all_urls>'] });
        if (granted) refresh();
        else say('still not granted — about:addons → GetWort → Permissions');
      } catch {
        say('this browser will not ask from here — use about:addons → Permissions');
      }
    });
  }
}

async function refresh() {
  const result = await send({ type: 'status' });
  // One verdict, computed in diagnose.js from what actually answered — the same
  // function the checks page uses, so the two can never disagree.
  const verdict = GetwortDiagnose({
    background: Boolean(result),
    siteAccess: await siteAccessState(),
    engine: !result ? 'unknown' : result.ok ? (result.unauthorized ? 'unpaired' : 'ok') : 'missing',
    takeover: result ? result.takeover !== false : true,
    holdToCapture: Boolean(result && result.holdToCapture),
    captureMode: (result && result.captureMode) || 'none',
  });
  showVerdict(verdict);
  if (!verdict.ok) return false;
  if (!result.ok) {
    status('engine not found', false);
    if (result.hint) say(result.hint);
    return false;
  }
  if (result.unauthorized) {
    // Paired engines answer every call with 401 until the code is entered.
    status(`engine :${result.port} — needs pairing`, false);
    say('Open the options page → Pairing and paste the code from Settings → Browser integration.');
    return false;
  }
  status(`engine :${result.port}${result.version ? ` · v${result.version}` : ''}`, true);
  if (result.noCapture) {
    // One sentence, because the alternative is a user toggling a setting that
    // this app version cannot honour.
    say('This app is older than the extension: downloads queue straight to your folder — it has no save dialog.');
  }
  // The last capture decision, in the popup: the answer to "why did that file
  // stay in the browser?" without opening the service worker console.
  if (result.lastCapture) {
    const when = new Date(result.lastCapture.at || Date.now()).toLocaleTimeString();
    say(`Last capture ${when}: ${result.lastCapture.result}`);
  }
  if (result.lastFailure) {
    say(`Last refusal: ${result.lastFailure}`);
  }
  // `/api/stats` answers `{ stats, history, uptime }` — the counters live one
  // level down, which is exactly why the popup used to show three zeros.
  const summary = (result.summary && result.summary.stats) || {};
  const active = Number(summary.active) || 0;
  const queued = Number(summary.queued) || 0;
  const speed = Number(summary.currentSpeed) || 0;
  $('speed').textContent = `${formatBytes(speed)}/s`;
  $('active').textContent = String(active);
  $('queued').textContent = String(queued);
  return true;
}

async function refreshRecent() {
  const result = await send({ type: 'recent' });
  if (!result || !result.ok) return;
  const list = $('recent');
  list.innerHTML = '';
  for (const item of result.downloads) {
    const row = document.createElement('li');
    const label = document.createElement('span');
    label.textContent = item.fileName;
    const meta = document.createElement('em');
    const total = Number(item.size) || 0;
    const percent = total > 0 ? Math.round((Number(item.downloaded) / total) * 100) : 0;
    meta.textContent = item.status === 'downloading' ? `${percent}%` : item.status;
    row.append(label, meta);
    list.append(row);
  }
}

/**
 * What the tab is playing, from two places: the sniffer's per-tab list (manifests
 * and big progressive files, which is what a page never shows in the DOM) and the
 * page's own resource list as a fallback when the sniffer found nothing.
 */
async function refreshMedia(tabId) {
  const box = $('streams');
  const list = $('stream-list');
  if (!box || !list) return;
  list.innerHTML = '';
  const sniffed = await send({ type: 'media', tabId });
  let entries = (sniffed && sniffed.ok && sniffed.media) || [];
  if (entries.length === 0) {
    const fallback = await send({ type: 'find-streams', tabId });
    const urls = (fallback && fallback.ok && fallback.streams) || [];
    entries = urls.map((url) => ({ url, kind: /\.mpd([?#]|$)/i.test(url) ? 'dash' : 'hls', size: 0 }));
  }
  if (entries.length === 0) {
    box.hidden = true;
    return;
  }
  $('stream-head').textContent = `Media on this page · ${entries.length}`;
  for (const entry of entries.slice(0, 8)) {
    const row = document.createElement('li');
    const name = document.createElement('span');
    const path = String(entry.url).split('?')[0];
    name.textContent = path.split('/').pop() || entry.url;
    name.title = entry.url;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'ghost';
    const kindLabel =
      entry.kind === 'dash'
        ? 'DASH'
        : entry.kind === 'hls'
          ? 'HLS'
          : entry.size
            ? formatBytes(entry.size)
            : 'file';
    // "HLS · 1080p" reads better than eight identical HLS buttons.
    button.textContent = entry.quality ? `${kindLabel} · ${entry.quality}` : kindLabel;
    button.title = 'Send this to GetWort';
    button.addEventListener('click', async () => {
      const added = await send({ type: 'add', url: entry.url });
      if (added && added.ok) {
        say('queued — the engine does the fetching');
        await refresh();
        void refreshRecent();
      } else {
        say((added && added.error) || 'engine offline');
      }
    });
    row.append(name, button);
    list.append(row);
  }
  box.hidden = false;
}

async function refreshStreams(tabId) {
  const result = await send({ type: 'find-streams', tabId });
  const box = $('streams');
  const list = $('stream-list');
  list.innerHTML = '';
  if (!result || !result.ok || !result.streams || result.streams.length === 0) {
    box.hidden = true;
    return;
  }
  for (const url of result.streams) {
    const row = document.createElement('li');
    const name = document.createElement('span');
    const path = url.split('?')[0];
    name.textContent = path.split('/').pop() || url;
    name.title = url;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'ghost';
    button.textContent = /\.mpd($|\?)/i.test(url) ? 'DASH' : 'HLS';
    button.title = 'Send this stream to GetWort';
    button.addEventListener('click', async () => {
      const added = await send({ type: 'add', url });
      if (added && added.ok) {
        say('stream queued — the engine fetches the segments');
        await refresh();
        void refreshRecent();
      } else {
        say((added && added.error) || 'engine offline');
      }
    });
    row.append(name, button);
    list.append(row);
  }
  box.hidden = false;
}

async function init() {
  const tab = await activeTab();
  const online = await refresh();
  if (online) void refreshRecent();

  void refreshCapture();
  void checkHostAccess();
  if (tab && tab.url && /^https?:/i.test(tab.url)) {
    $('url').value = tab.url;
    if (tab.id) {
      const count = await send({ type: 'count-links', tabId: tab.id });
      if (count && count.ok) $('count').textContent = count.count ? ` · ${count.count}` : '';
      if (online) void refreshMedia(tab.id);
      else void refreshStreams(tab.id);
    }
  }

  const settings = await chrome.storage.local.get({ priority: 1 });
  $('priority').value = String(settings.priority ?? 1);
}

$('add').addEventListener('click', async () => {
  const url = $('url').value.trim();
  if (!url) return;
  const result = await send({
    type: 'add',
    url,
    overrides: { priority: Number($('priority').value) },
  });
  if (result && result.ok) {
    say(`${result.added.length} download${result.added.length === 1 ? '' : 's'} added`);
    await refresh();
    void refreshRecent();
  } else {
    say(`Could not add — ${GetwortFriendlyError(result && result.error)}`);
  }
});

$('grab').addEventListener('click', async () => {
  const tab = await activeTab();
  if (!tab || !tab.id) return;
  say('Scanning the page…');
  const result = await send({ type: 'grab', tabId: tab.id });
  if (result && result.ok) {
    // "from 3 frames" is the answer to "why did it find nothing last time".
    const frames = Number(result.frames) || 0;
    const where = frames > 1 ? ` from ${frames} frames` : '';
    say(`${result.added.length} link${result.added.length === 1 ? '' : 's'} sent to GetWort${where}`);
    await refresh();
    void refreshRecent();
  } else {
    say((result && result.error) || 'No links found');
  }
});

$('pause').addEventListener('click', async () => {
  await send({ type: 'bulk', action: 'pause-all' });
  await refresh();
});

$('resume').addEventListener('click', async () => {
  await send({ type: 'bulk', action: 'resume-all' });
  await refresh();
});

/**
 * The capture switch, in the popup: pause and resume without opening the options
 * page, which is where a download-manager extension is most useful.
 */
async function refreshCapture() {
  const state = await send({ type: 'capture-state' });
  if (!state || !state.ok) return;
  const box = $('capture');
  if (!box) return;
  box.checked = !state.paused;
  const note = $('capture-note');
  if (note) {
    note.textContent = !state.takeover
      ? 'take-over is off — the browser keeps its downloads'
      : state.holdToCapture
        ? 'capture only when the bypass key is held'
        : 'take-over is on';
    // If it is off — or on but key-only, which captures nothing either — the
    // reason is on this line and the fix is one click away.
    const fix = $('fix-row');
    if (fix) fix.hidden = Boolean(state.takeover) && !state.holdToCapture;
    const label = $('enable-capture');
    if (label) {
      label.textContent = state.holdToCapture ? 'Capture every download' : 'Turn capture on';
    }
  }
}

const enable = $('enable-capture');
if (enable) {
  enable.addEventListener('click', async () => {
    // Both switches, because "capture is on" is not true while the key-only
    // mode is on: it captures nothing unless the key happens to be held.
    const reply = await send({ type: 'set-capture', value: true });
    await send({ type: 'set-hold', value: false });
    if (reply && reply.ok) {
      $('capture').checked = true;
      await refreshCapture();
      say('Capture is on for every download — click a download link to test it.');
    }
  });
}

$('capture').addEventListener('change', async (event) => {
  const on = Boolean(event.target.checked);
  await send({ type: 'pause-capture', value: !on });
  await refreshCapture();
});

$('open-app').addEventListener('click', async () => {
  const result = await send({ type: 'open-app' });
  if (!result || !result.ok) say('start the GetWort app first');
});

for (const [id, kind] of [
  ['all-links', 'links'],
  ['all-images', 'images'],
  ['all-videos', 'videos'],
]) {
  const button = $(id);
  if (!button) continue;
  button.addEventListener('click', async () => {
    const tab = await activeTab();
    if (!tab || !tab.id) return;
    say(`collecting ${kind}…`);
    const result = await send({ type: 'grab-kind', tabId: tab.id, kind });
    if (result && result.ok) {
      say(`${result.added.length} ${kind} sent to GetWort`);
      await refresh();
      void refreshRecent();
    } else {
      say((result && result.error) || `no ${kind} found`);
    }
  });
}

$('options').addEventListener('click', (event) => {
  event.preventDefault();
  chrome.runtime.openOptionsPage();
});

const checksButton = $('open-checks');
if (checksButton) checksButton.addEventListener('click', openChecks);

void initI18n(() => void init());

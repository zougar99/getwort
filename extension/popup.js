const $ = (id) => document.getElementById(id);

function formatBytes(bytes) {
  if (!bytes) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const index = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  return `${(bytes / 1024 ** index).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

function send(message) {
  return new Promise((resolve) => chrome.runtime.sendMessage(message, resolve));
}

function status(text, ok) {
  $('state').textContent = text;
  $('dot').classList.toggle('on', Boolean(ok));
}

function say(text) {
  $('message').textContent = text;
}

async function activeTab() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  return tab;
}

async function refresh() {
  const result = await send({ type: 'status' });
  if (!result || !result.ok) {
    status('engine not found — open the GetWort app', false);
    return false;
  }
  if (result.unauthorized) {
    // Paired engines answer every call with 401 until the code is entered.
    status(`engine :${result.port} — needs pairing`, false);
    say('Open the options page → Pairing and paste the code from Settings → Browser integration.');
    return false;
  }
  status(`engine :${result.port}`, true);
  const summary = result.summary || {};
  const active = summary.active || 0;
  const queued = summary.queued || 0;
  $('speed').textContent = `${formatBytes(summary.currentSpeed || 0)}/s`;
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
    const percent = item.total > 0 ? Math.round((item.downloaded / item.total) * 100) : 0;
    meta.textContent = item.status === 'downloading' ? `${percent}%` : item.status;
    row.append(label, meta);
    list.append(row);
  }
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

  if (tab && tab.url && /^https?:/i.test(tab.url)) {
    $('url').value = tab.url;
    if (tab.id) {
      const count = await send({ type: 'count-links', tabId: tab.id });
      if (count && count.ok) $('count').textContent = count.count ? ` · ${count.count}` : '';
      if (online) void refreshStreams(tab.id);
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
    say(`Could not add: ${(result && result.error) || 'engine offline'}`);
  }
});

$('grab').addEventListener('click', async () => {
  const tab = await activeTab();
  if (!tab || !tab.id) return;
  say('Scanning the page…');
  const result = await send({ type: 'grab', tabId: tab.id });
  if (result && result.ok) {
    say(`${result.added.length} link${result.added.length === 1 ? '' : 's'} sent to GetWort`);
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

$('options').addEventListener('click', (event) => {
  event.preventDefault();
  chrome.runtime.openOptionsPage();
});

void init();

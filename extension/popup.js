const $ = (id) => document.getElementById(id);

function setStatus(online, port) {
  $('dot').className = online ? 'dot on' : 'dot';
  $('state').textContent = online ? `engine :${port}` : 'engine offline';
}

async function send(message) {
  return new Promise((resolve) => chrome.runtime.sendMessage(message, resolve));
}

async function refresh() {
  const status = await send({ type: 'status' });
  setStatus(Boolean(status && status.ok), status ? status.port : '?');

  const recent = await send({ type: 'recent' });
  const list = $('recent');
  list.textContent = '';
  if (!recent || !recent.ok || !recent.downloads) return;
  for (const download of recent.downloads) {
    const item = document.createElement('li');
    const name = document.createElement('span');
    name.textContent = download.fileName;
    name.title = download.fileName;
    const state = document.createElement('em');
    state.textContent = download.status;
    item.append(name, state);
    list.append(item);
  }
}

async function init() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab && /^https?:/i.test(tab.url || '')) {
    $('url').value = tab.url;
  }
  const stored = await chrome.storage.local.get({ priority: 1 });
  $('priority').value = String(stored.priority);
  await refresh();
}

$('add').addEventListener('click', async () => {
  const url = $('url').value.trim();
  if (!/^https?:/i.test(url)) {
    $('message').textContent = 'That does not look like a link.';
    return;
  }
  const priority = Number($('priority').value);
  await chrome.storage.local.set({ priority });
  $('add').disabled = true;
  const result = await send({ type: 'add', url, overrides: { priority } });
  $('add').disabled = false;
  $('message').textContent = result && result.ok ? 'Sent to GetWort ✓' : `Failed: ${result ? result.error : 'no response'}`;
  await refresh();
});

$('url').addEventListener('keydown', (event) => {
  if (event.key === 'Enter') $('add').click();
});

$('options').addEventListener('click', (event) => {
  event.preventDefault();
  chrome.runtime.openOptionsPage();
});

void init();

const $ = (id) => document.getElementById(id);

async function load() {
  const stored = await chrome.storage.local.get({
    port: 5178,
    dir: '',
    takeover: false,
    interrupt: true,
    minSizeMb: 0,
    extensions: '',
    priority: 1,
    notify: true,
    batchLimit: 50,
    mediaButton: true,
    blockedSites: '',
  });
  $('port').value = stored.port;
  $('dir').value = stored.dir;
  $('takeover').checked = stored.takeover;
  $('interrupt').checked = stored.interrupt;
  $('minSizeMb').value = stored.minSizeMb;
  $('extensions').value = stored.extensions;
  $('priority').value = String(stored.priority);
  $('notify').checked = stored.notify;
  $('mediaButton').checked = stored.mediaButton;
  $('blockedSites').value = stored.blockedSites;
  $('batchLimit').value = stored.batchLimit;
}

async function check() {
  const port = Number($('port').value) || 5178;
  try {
    const response = await fetch(`http://127.0.0.1:${port}/api/health`, { cache: 'no-store' });
    const body = await response.json();
    $('status').textContent = response.ok ? `connected · ${body.name} ${body.version}` : `engine said ${response.status}`;
  } catch {
    $('status').textContent = 'not reachable';
  }
}

$('save').addEventListener('click', async () => {
  await chrome.storage.local.set({
    port: Number($('port').value) || 5178,
    dir: $('dir').value.trim(),
    takeover: $('takeover').checked,
    interrupt: $('interrupt').checked,
    minSizeMb: Number($('minSizeMb').value) || 0,
    extensions: $('extensions').value.trim(),
    priority: Number($('priority').value),
    notify: $('notify').checked,
    mediaButton: $('mediaButton').checked,
    blockedSites: $('blockedSites').value.trim(),
    batchLimit: Math.max(1, Number($('batchLimit').value) || 50),
  });
  $('status').textContent = 'saved';
  void check();
});

void load().then(check);

const $ = (id) => document.getElementById(id);

async function load() {
  const stored = await chrome.storage.local.get({ port: 5178, dir: '', takeover: false });
  $('port').value = stored.port;
  $('dir').value = stored.dir;
  $('takeover').checked = stored.takeover;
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
  });
  $('status').textContent = 'saved';
  void check();
});

void load().then(check);

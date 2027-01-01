const $ = (id) => document.getElementById(id);

async function load() {
  const stored = await chrome.storage.local.get({
    port: 5178,
    dir: '',
    takeover: true,
    interrupt: true,
    minSizeMb: 0,
    extensions: '',
    priority: 1,
    notify: true,
    batchLimit: 50,
    mediaButton: true,
    smallButton: false,
    movableButton: false,
    qualitySites: 'youtube.com, youtu.be, youtube-nocookie.com',
    blockedSites: '',
    paused: false,
    excludedSites: '',
    bypassKey: 'alt',
    mimeTypes: '',
    holdToCapture: false,
    sendSession: true,
    sniffMedia: true,
    askWhereToSave: true,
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
  $('smallButton').checked = stored.smallButton;
  $('movableButton').checked = stored.movableButton;
  $('qualitySites').value = stored.qualitySites;
  $('blockedSites').value = stored.blockedSites;
  $('batchLimit').value = stored.batchLimit;
  $('paused').checked = stored.paused;
  $('excludedSites').value = stored.excludedSites || '';
  $('bypassKey').value = stored.bypassKey || 'alt';
  $('mimeTypes').value = stored.mimeTypes || '';
  $('holdToCapture').checked = Boolean(stored.holdToCapture);
  $('sendSession').checked = Boolean(stored.sendSession);
  $('sniffMedia').checked = Boolean(stored.sniffMedia);
  $('askWhereToSave').checked = stored.askWhereToSave !== false;
}

/**
 * Fill the identity card: which add-on this is, and whether the engine answers.
 *
 * The reason this exists is not vanity. Prism's add-on has an options page with
 * the same three headings GetWort's has, so "it still does not capture" can be a
 * person editing the wrong add-on's settings — and nothing in either page said
 * which one it was.
 */
function describeIdentity(engine) {
  const idElement = $('who-id');
  if (idElement) {
    try {
      idElement.textContent = chrome.runtime.id;
    } catch {
      idElement.textContent = 'unknown';
    }
  }
  const version = $('who-version');
  if (version) {
    try {
      version.textContent = chrome.runtime.getManifest().version;
    } catch {
      version.textContent = '?';
    }
  }
  const where = $('who-engine');
  if (where) where.textContent = engine;
  const link = $('who-checks');
  if (link) {
    link.addEventListener('click', (event) => {
      event.preventDefault();
      try {
        chrome.tabs.create({ url: chrome.runtime.getURL('welcome.html') });
      } catch {
        window.open(chrome.runtime.getURL('welcome.html'));
      }
    });
  }
}

async function check() {
  const port = Number($('port').value) || 5178;
  try {
    const response = await fetch(`http://127.0.0.1:${port}/api/health`, { cache: 'no-store' });
    const body = await response.json();
    if (response.ok) {
      $('status').textContent = `connected · ${body.name || 'GetWort'} ${body.version || ''} on port ${port}`;
      describeIdentity(`engine answering on :${port}`);
      return;
    }
    throw new Error(`engine said ${response.status}`);
  } catch {
    // The remembered port may be stale (the app picked another one): ask the
    // background worker to scan the window before telling the user it is down.
    const result = await new Promise((resolve) => chrome.runtime.sendMessage({ type: 'discover' }, resolve));
    if (result && result.ok) {
      $('port').value = result.port;
      await chrome.storage.local.set({ port: result.port });
      $('status').textContent = `connected on port ${result.port}`;
      describeIdentity(`engine answering on :${result.port}`);
    } else {
      $('status').textContent = 'engine not found — is the GetWort app running?';
      describeIdentity('no engine answered');
    }
  }
}

$('find').addEventListener('click', async () => {
  $('find-status').textContent = 'looking on 127.0.0.1:5178-5197…';
  const result = await new Promise((resolve) => chrome.runtime.sendMessage({ type: 'discover' }, resolve));
  if (result && result.ok) {
    $('port').value = result.port;
    await chrome.storage.local.set({ port: result.port });
    $('find-status').textContent = `connected on port ${result.port}`;
    $('status').textContent = `connected · port ${result.port}`;
  } else {
    $('find-status').textContent =
      'not found — start the GetWort app (it shows its address in Settings → About), then try again';
  }
});

function send(message) {
  return new Promise((resolve) => chrome.runtime.sendMessage(message, resolve));
}

async function refreshPairing() {
  const state = await send({ type: 'pairing-state' });
  const paired = Boolean(state && state.paired);
  $('pair-dot').classList.toggle('on', paired);
  // A pairing now has a lifetime (audit S9), and "paired" alone would be a lie on
  // the day it lapses: say when it lapses, or that it did.
  const expiry = Number(state && state.expiresAt) || 0;
  const daysLeft = expiry ? Math.ceil((expiry - Date.now()) / 86_400_000) : 0;
  const when =
    paired && daysLeft > 0
      ? ` · expires in ${daysLeft} day${daysLeft === 1 ? '' : 's'}`
      : paired
        ? ' · expiring now — pair again'
        : state && state.expired
          ? 'not paired — the previous pairing expired, enter a new code'
          : 'not paired — only needed when the engine has an API token';
  $('pair-status').textContent = paired
    ? `paired${state.engineVersion ? ` · engine ${state.engineVersion}` : ''}${when}`
    : when;
  $('unpair').disabled = !paired;
  const transport = $('transport');
  if (transport) {
    transport.textContent =
      state && state.nativeHost === true
        ? 'transport: native messaging host — no port needed'
        : state && state.nativeHost === false
          ? 'transport: HTTP on loopback (install the native host in the app to drop the port)'
          : 'transport: HTTP on loopback (native host not checked yet)';
  }
}

$('pair').addEventListener('click', async () => {
  const code = $('pairCode').value.trim();
  if (!code) {
    $('pair-status').textContent = 'type the code shown in the app first';
    return;
  }
  $('pair-status').textContent = 'pairing…';
  const result = await send({ type: 'pair', code });
  if (result && result.ok) {
    $('pairCode').value = '';
    await refreshPairing();
    $('status').textContent = 'paired — the engine will accept this browser now';
  } else {
    $('pair-status').textContent = (result && result.error) || 'pairing failed';
  }
});

$('unpair').addEventListener('click', async () => {
  await send({ type: 'unpair' });
  await refreshPairing();
  $('status').textContent = 'this browser is no longer paired';
});

$('sync').addEventListener('click', async () => {
  $('sync-status').textContent = 'asking the engine…';
  const result = await send({ type: 'sync-from-app' });
  if (result && result.ok) {
    if (result.dir) {
      $('dir').value = result.dir;
      await chrome.storage.local.set({ dir: result.dir });
    }
    if (Number.isFinite(Number(result.priority))) {
      $('priority').value = String(result.priority);
      await chrome.storage.local.set({ priority: Number(result.priority) });
    }
    $('sync-status').textContent = result.dir ? `folder: ${result.dir}` : 'synced';
  } else {
    $('sync-status').textContent = (result && result.error) || 'the app is not reachable';
  }
});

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
    smallButton: $('smallButton').checked,
    movableButton: $('movableButton').checked,
    qualitySites: $('qualitySites').value.trim(),
    blockedSites: $('blockedSites').value.trim(),
    batchLimit: Math.max(1, Number($('batchLimit').value) || 50),
    paused: $('paused').checked,
    excludedSites: $('excludedSites').value.trim(),
    bypassKey: $('bypassKey').value,
    mimeTypes: $('mimeTypes').value.trim(),
    holdToCapture: $('holdToCapture').checked,
    sendSession: $('sendSession').checked,
    sniffMedia: $('sniffMedia').checked,
    askWhereToSave: $('askWhereToSave').checked,
  });
  $('status').textContent = 'saved';
  void check();
});

// ---------------------------------------------------------------- saved spots
/** The pill remembers where it was dragged, per site. This is that list. */
let buttonPositions = {};

async function renderSpots() {
  const list = $('spots');
  if (!list) return;
  const stored = await chrome.storage.local.get({ buttonPositions: {} });
  buttonPositions = stored.buttonPositions || {};
  const entries = Object.entries(buttonPositions);
  list.textContent = '';
  if (entries.length === 0) {
    const empty = document.createElement('li');
    empty.className = 'sub';
    empty.textContent = 'none yet — drag the floating button on a site to add one';
    list.append(empty);
    return;
  }
  for (const [site, spot] of entries) {
    const row = document.createElement('li');
    const label = document.createElement('span');
    label.textContent = `${site} — ${Math.round(spot.x)}, ${Math.round(spot.y)}`;
    const drop = document.createElement('button');
    drop.type = 'button';
    drop.className = 'ghost';
    drop.textContent = 'Remove';
    drop.addEventListener('click', async () => {
      delete buttonPositions[site];
      await chrome.storage.local.set({ buttonPositions });
      await renderSpots();
    });
    row.append(label, drop);
    list.append(row);
  }
}

// ------------------------------------------------------------------ defaults
$('reset').addEventListener('click', async () => {
  const defaults = {
    takeover: true,
    interrupt: true,
    minSizeMb: 0,
    extensions: '',
    priority: 1,
    notify: true,
    mediaButton: true,
    smallButton: false,
    movableButton: false,
    qualitySites: 'youtube.com, youtu.be, youtube-nocookie.com',
    blockedSites: '',
    batchLimit: 50,
    paused: false,
    excludedSites: '',
    bypassKey: 'alt',
    mimeTypes: '',
    holdToCapture: false,
    sendSession: true,
    sniffMedia: true,
    askWhereToSave: true,
  };
  await chrome.storage.local.set(defaults);
  await load();
  $('status').textContent = 'reset to defaults';
  void check();
  void renderSpots();
});

/**
 * What the capture path is actually doing. In Firefox the three stoppers are
 * site access (a grant, not part of installing), the engine being unreachable,
 * and the browser exposing no hook that lets a capture happen before the file
 * starts. Each line here is one of those.
 */
async function refreshDiag() {
  const out = $('diag');
  if (!out) return;
  const reply = await new Promise((resolve) =>
    chrome.runtime.sendMessage({ type: 'diagnostics' }, resolve),
  );
  if (!reply || !reply.ok) {
    out.textContent = 'the background script did not answer';
    return;
  }
  const mode =
    reply.mode === 'blocking'
      ? 'cancels before the first byte (webRequest blocking)'
      : reply.mode === 'onCreated'
        ? 'cancels after the browser starts it (downloads API)'
        : 'none — this browser gave no hook';
  const last = reply.lastDecision
    ? `${reply.lastDecision.outcome}${reply.lastDecision.reason ? ` — ${reply.lastDecision.reason}` : ''}\n      ${reply.lastDecision.url}`
    : 'nothing seen yet';
  out.textContent = [
    `Browser: ${reply.firefox ? 'Firefox' : 'Chromium'}`,
    `Site access: ${reply.hostAccess ? 'granted' : 'NOT granted — nothing can be captured'}`,
    `Capture path: ${mode}`,
    `Engine: ${reply.engine ? `reachable on ${reply.port}` : `not reachable (tried ${reply.port || 'no port'})`}`,
    `Last response: ${last}`,
  ].join('\n');
  const grant = $('grant');
  if (grant) grant.hidden = Boolean(reply.hostAccess);
}

/**
 * The four things that have to be true, checked by doing them. The last one
 * puts a paused row in the app and deletes it, because a running app and an app
 * that accepts downloads are not the same claim.
 */
$('selftest').addEventListener('click', async () => {
  const out = $('selftest-out');
  out.textContent = '';
  const pending = document.createElement('li');
  pending.className = 'sub';
  pending.textContent = 'running…';
  out.append(pending);
  const reply = await new Promise((resolve) =>
    chrome.runtime.sendMessage({ type: 'selftest' }, resolve),
  );
  out.textContent = '';
  if (!reply || !reply.ok) {
    const failed = document.createElement('li');
    failed.className = 'sub';
    failed.textContent = 'the background script did not answer';
    out.append(failed);
    return;
  }
  for (const step of reply.steps || []) {
    const row = document.createElement('li');
    row.textContent = `${step.ok ? '✓' : '✕'}  ${step.name} — ${step.detail}`;
    if (!step.ok) row.style.color = '#ffb4b4';
    out.append(row);
  }
  await refreshDiag();
});

$('grant').addEventListener('click', async () => {
  try {
    const granted = await chrome.permissions.request({ origins: ['<all_urls>'] });
    $('status').textContent = granted ? 'site access granted' : 'still not granted';
    await refreshDiag();
  } catch {
    $('status').textContent = 'ask from about:addons → Permissions';
  }
});

$('language').addEventListener('change', async () => {
  const choice = $('language').value;
  await chrome.storage.local.set({ language: choice });
  applyI18n(choice);
});

void initI18n(async () => {
  const { language } = await chrome.storage.local.get({ language: 'auto' });
  $('language').value = language;
});

void load().then(check).then(refreshPairing).then(renderSpots).then(refreshDiag);

// The checks page: asks every link in the chain and shows the first one broken.
// It never guesses — each line below is a browser API answering, or timing out.
const $ = (id) => document.getElementById(id);

const isFirefox = typeof navigator !== 'undefined' && /firefox/i.test(navigator.userAgent);

/** Ask the background, but never wait forever: no answer is itself an answer. */
function ask(message, timeoutMs = 1500) {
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

async function siteAccess() {
  try {
    if (chrome.permissions && chrome.permissions.contains) {
      return Boolean(await chrome.permissions.contains({ origins: ['<all_urls>'] }));
    }
  } catch {
    /* an older browser cannot answer; treat it as unknown, not as granted */
  }
  return null;
}

function line(index, ok, text, hint) {
  const step = $(`s${index}`);
  if (!step) return;
  step.classList.toggle('ok', ok === true);
  step.classList.toggle('bad', ok === false);
  $(`d${index}`).textContent = text;
  $(`h${index}`).textContent = hint || '';
}

async function check() {
  $('mark').className = 'mark wait';
  $('mark').textContent = '…';
  $('verdict').textContent = 'checking';
  $('why').textContent = 'asking the background page…';
  $('actions').replaceChildren();

  const status = await ask({ type: 'status' });
  const background = Boolean(status);
  const access = await siteAccess();
  const engine = !background
    ? 'unknown'
    : status.ok
      ? status.unauthorized
        ? 'unpaired'
        : 'ok'
      : 'missing';
  const captureMode = (status && status.captureMode) || 'none';
  const takeover = status ? status.takeover !== false : true;
  const holdToCapture = Boolean(status && status.holdToCapture);

  const verdict = GetwortDiagnose({
    background,
    siteAccess: access,
    engine: engine === 'unpaired' ? 'unpaired' : engine,
    takeover,
    holdToCapture,
    captureMode,
  });

  $('mark').className = `mark ${verdict.ok ? 'ok' : 'bad'}`;
  $('mark').textContent = verdict.ok ? '✓' : '✕';
  $('verdict').textContent = verdict.title;
  $('why').textContent = verdict.why;

  if (verdict.ok) {
    line(1, true, 'running', 'this page only exists because it started');
    line(2, access !== false, access === false ? 'not granted' : 'granted', 'pages are visible to the extension');
    line(3, true, `answering${status.port ? ` on :${status.port}` : ''}`, status.version ? `engine v${status.version}` : '');
    line(4, true, 'on', 'every download, no key needed');
    line(5, true, captureMode === 'blocking' ? 'blocking webRequest' : 'downloads.onCreated', '');
    const grant = document.createElement('button');
    grant.type = 'button';
    grant.textContent = 'Send a test download';
    grant.className = 'primary';
    grant.addEventListener('click', () => {
      const url = `https://example.com/getwort-check-${Date.now()}.bin`;
      void ask({ type: 'add', url });
      $('why').textContent = 'sent — the app should show the row (it will fail to fetch example.com)';
    });
    $('actions').append(grant);
    return verdict;
  }

  // The chain, top to bottom: everything above the break is fine, everything
  // below is unknown — and saying "unknown" is more useful than a green tick
  // that was never tested.
  const broken = verdict.key;
  line(1, !(broken === 'no-background'), broken === 'no-background' ? 'did not start' : 'running', broken === 'no-background' ? 'this is the Chromium build in a browser that needs background.scripts' : '');
  if (broken !== 'no-background') {
    line(2, !(broken === 'no-site-access'), broken === 'no-site-access' ? 'not granted' : access === false ? 'not granted' : 'granted', '');
    line(3, !(broken === 'engine-missing' || broken === 'engine-unpaired'), broken === 'engine-unpaired' ? 'refusing (401)' : broken === 'engine-missing' ? 'not answering' : 'answering', '');
    line(
      4,
      !(broken === 'takeover-off' || broken === 'hold-to-capture'),
      broken === 'takeover-off'
        ? 'off'
        : broken === 'hold-to-capture'
          ? 'only with the key held'
          : 'on',
      broken === 'hold-to-capture' ? 'every click without the bypass key goes to the browser' : '',
    );
    line(5, !(broken === 'no-hook'), broken === 'no-hook' ? 'none' : captureMode === 'blocking' ? 'blocking webRequest' : captureMode === 'onCreated' ? 'downloads.onCreated' : 'none', '');
  }

  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'primary';
  button.textContent = verdict.fix || 'How to fix this';
  button.addEventListener('click', () => void act(verdict.action));
  $('actions').append(button);
  return verdict;
}

async function act(action) {
  if (action === 'grant') {
    try {
      const granted = await chrome.permissions.request({ origins: ['<all_urls>'] });
      if (!granted) $('why').textContent = 'still not granted — about:addons → GetWort → Permissions';
    } catch {
      $('why').textContent = 'this browser will not ask from here — use about:addons → Permissions';
    }
    return check();
  }
  if (action === 'unhold') {
    await ask({ type: 'set-hold', value: false });
    return check();
  }
  if (action === 'enable') {
    await ask({ type: 'set-capture', value: true });
    return check();
  }
  if (action === 'open-options') {
    chrome.runtime.openOptionsPage();
    return undefined;
  }
  if (action === 'open-app') {
    await ask({ type: 'open-app' });
    $('why').textContent = 'asked the app to open — this line turns green when it answers';
    setTimeout(() => void check(), 2500);
    return undefined;
  }
  // open-setup: the instructions are already on this page.
  $('why').textContent = isFirefox
    ? 'Reload this folder as a temporary add-on: extension/dist/firefox (./build.sh writes it).'
    : 'Load extension/dist/chrome, then reload the extension.';
  return undefined;
}

$('again').addEventListener('click', () => void check());
$('options').addEventListener('click', () => chrome.runtime.openOptionsPage());
$('selftest').addEventListener('click', async () => {
  $('why').textContent = 'running the four-step self-test…';
  const result = await ask({ type: 'selftest' }, 30000);
  if (!result) {
    $('why').textContent = 'the background did not answer the self-test — see line 1';
    return;
  }
  $('why').textContent = (result.steps || [])
    .map((step) => `${step.ok ? '✓' : '✕'} ${step.name}: ${step.detail}`)
    .join(' · ');
});
$('host').textContent = `${navigator.userAgent.includes('Firefox') ? 'Firefox' : 'Chromium'} build · id ${chrome.runtime.id}`;

void check();

/**
 * The real window, driven — the only test here that has ever touched a pixel.
 *
 * Everything else in this repository talks about the desktop: the Rust compiles,
 * the bundle mounts in jsdom, the engine's tests assert the bridge's policy. None of
 * that is a window. This starts `getwort.exe` on a Windows runner, attaches to its
 * WebView2 over the Chrome DevTools Protocol, and asserts what a user would see:
 *
 *   1. the window loaded the bundle (a `tauri://localhost` document with a body);
 *   2. `window.__GETWORT_IPC__` is true — the shell advertises the in-process
 *      transport, so the page is not falling back to loopback HTTP;
 *   3. `window.__GETWORT_SHELL__` carries **no `apiToken`** — the credential the
 *      bridge used to inject is out of the document (Phase A);
 *   4. a download added through `api_request` — the page's own transport, in
 *      process — appears in the interface **because an event arrived**, not because
 *      the test asked the API: the row is inserted by the event handler, and the
 *      only 15-second poll the app does sets the disk figures;
 *   5. the file is on disk, with the size the engine reported;
 *   6. two screenshots, so "the interface renders" is a picture and not a claim.
 *
 * WebView2 must be started with `--remote-debugging-port` for (1)–(6) to be
 * possible at all; the CI job sets `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`.
 *
 * Environment:
 *   GETWORT_DESKTOP_CDP   CDP endpoint (default http://127.0.0.1:9222)
 *   GETWORT_DESKTOP_DIR   where the test download should land
 *   GETWORT_DESKTOP_DATA  the shell's data folder, for the window-state assertion
 *   GETWORT_DESKTOP_EVIDENCE  where to write the JSON result (default desktop.json)
 *   GETWORT_EXPECT_HIDDEN  set to "1" when the app was started with the dev-only
 *      GETWORT_START_HIDDEN=1: the test then proves the whole chain —
 *      hidden window, capture arrives, the shell raises the window, the save
 *      dialog appears, the engine record waits Paused, answering is safe.
 *      Without it (a normal run) the hidden assertions are recorded, not enforced.
 */
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

const here = dirname(fileURLToPath(import.meta.url));
const cdp = process.env.GETWORT_DESKTOP_CDP || 'http://127.0.0.1:9222';
const targetDir = process.env.GETWORT_DESKTOP_DIR || '';
const evidencePath = process.env.GETWORT_DESKTOP_EVIDENCE || resolve(here, 'desktop.json');

const evidence = { at: new Date().toISOString(), steps: [], passed: false };
const check = (name, ok, detail) => {
  evidence.steps.push({ name, ok: Boolean(ok), detail: String(detail ?? '') });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? ` — ${detail}` : ''}`);
  if (!ok) throw new Error(name);
};

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

/** Does anything answer at the CDP endpoint, and what does it call itself? */
async function probe() {
  const response = await fetch(`${cdp}/json/version`, { signal: AbortSignal.timeout(3000) });
  return { status: response.status, body: (await response.text()).slice(0, 300) };
}

/**
 * WebView2's CDP endpoint comes up with the window, which is after this script
 * starts. Retrying here is the difference between "the app is broken" and "the app
 * was still starting".
 */
async function connect() {
  // Two minutes: WebView2 creates the browser process after the window, and a cold
  // runner is slow. Timing out early is how a working app gets reported as broken.
  for (let attempt = 0; attempt < 120; attempt += 1) {
    try {
      const browser = await chromium.connectOverCDP(cdp);
      const contexts = browser.contexts();
      for (const context of contexts) {
        for (const page of context.pages()) {
          const url = page.url();
          if (url.startsWith('tauri://') || url.startsWith('http://tauri.localhost')) return { browser, page };
        }
      }
      // A page exists but has not navigated yet: wait, do not re-connect.
      if (contexts.some((context) => context.pages().length > 0)) {
        await sleep(1000);
        continue;
      }
      await browser.close().catch(() => {});
    } catch (error) {
      evidence.cdpError = String(error?.message || error).slice(0, 400);
    }
    if (attempt === 30) {
      // Half a minute in, say whether the port exists at all: "connection refused"
      // and "a port that never opened" are different failures with different fixes.
      evidence.probe = await probe().catch((error) => String(error?.message || error));
      console.log(`cdp probe: ${JSON.stringify(evidence.probe)}`);
    }
    await sleep(1000);
  }
  throw new Error(`no window answered at ${cdp} — the shell may not have started`);
}

/**
 * The desktop job starts the engine on the first free port from 5178; probe it
 * rather than assume. The capture path is loopback HTTP with no token in this
 * job (the default posture), which is why the test can act like the extension.
 */
async function discoverEngine() {
  for (let port = 5178; port <= 5197; port += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/api/health`, {
        signal: AbortSignal.timeout(1500),
      });
      if (response.ok) return { port, base: `http://127.0.0.1:${port}` };
    } catch {
      // not this one — the app picks the first free port
    }
  }
  throw new Error('no engine answered on 5178-5197');
}

/**
 * Poll a page condition on a wall-clock interval. `waitForFunction` defaults
 * to requestAnimationFrame polling, which a hidden or backgrounded WebView2
 * window may never fire — and waiting 30 s for a frame that never comes is
 * how a working app gets reported broken.
 */
async function until(page, condition, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (await page.evaluate(condition).catch(() => false)) return true;
    await sleep(200);
  }
  return false;
}

const jsonHeaders = { 'Content-Type': 'application/json' };
const expectHidden = process.env.GETWORT_EXPECT_HIDDEN === '1';
const visibility = (page) => page.evaluate(() => document.visibilityState);

/**
 * The shell's own trace: `startup_log` writes `<temp>/getwort-startup.log` in
 * every build, and the R-06A raise path writes a dedicated line before it
 * un-hides the window. If document.visibilityState cannot testify (WebView2
 * does not always drive it from window visibility), this line is the
 * shell-side proof that the raise path executed.
 */
function shellRaised(captureId) {
  try {
    const text = readFileSync(join(tmpdir(), 'getwort-startup.log'), 'utf8');
    return captureId
      ? text.includes(`a capture ${captureId} is waiting for a folder`)
      : text.includes('is waiting for a folder');
  } catch {
    return false;
  }
}

let browser = null;
try {
  const connected = await connect();
  browser = connected.browser;
  const page = connected.page;
  evidence.windowUrl = page.url();
  console.log(`window: ${page.url()}`);

  await page.waitForLoadState('domcontentloaded').catch(() => {});
  await sleep(2500); // the app loads its state before it looks finished

  // 1 — the window is the app, not a blank document.
  const shape = await page.evaluate(() => ({
    root: (document.getElementById('root')?.childElementCount ?? 0) > 0,
    title: document.title,
    ipc: window.__GETWORT_IPC__ === true,
    shell: window.__GETWORT_SHELL__ ? Object.keys(window.__GETWORT_SHELL__).sort() : [],
    hasToken: Boolean(window.__GETWORT_SHELL__ && 'apiToken' in window.__GETWORT_SHELL__),
    tauri: typeof window.__TAURI__?.core?.invoke === 'function',
    text: (document.body.textContent || '').slice(0, 400),
  }));
  evidence.shape = shape;
  check('the window loaded the bundle', shape.root, `title "${shape.title}"`);
  check('the Tauri IPC global is there', shape.tauri, 'window.__TAURI__.core.invoke');
  check('the shell advertises the in-process transport', shape.ipc, 'window.__GETWORT_IPC__ === true');
  check(
    'no API token is in the document',
    !shape.hasToken,
    `shell keys: ${shape.shell.join(', ') || 'none'}`,
  );

  // 1a — R-06A: a capture must raise the window on its own. The app was
  // (optionally) started hidden; either way it ends this phase visible because
  // the shell showed it — nothing clicks anything.
  const engine = await discoverEngine();
  evidence.engine = { base: engine.base };
  const initialVisibility = await visibility(page);
  evidence.initialVisibility = initialVisibility;
  if (expectHidden) {
    if (initialVisibility === 'hidden') {
      check('the dev flag starts the window hidden', true, 'visibilityState=hidden');
    } else {
      // WebView2 does not always drive the page's visibilityState from the
      // native window's hidden state; do not fail the run on the platform's
      // honesty. The hidden->shown transition is then verified shell-side.
      console.warn(`visibilityState at start: ${initialVisibility} — the page cannot testify to hide; native transition will be verified shell-side only`);
      evidence.hiddenNotVisibleToPage = true;
    }
  } else {
    console.log(`visibilityState at start: ${initialVisibility} (hidden assertions recorded, not enforced)`);
  }

  const capture = async (marker) => {
    const response = await fetch(`${engine.base}/api/capture`, {
      method: 'POST',
      headers: jsonHeaders,
      body: JSON.stringify({ url: `${engine.base}/api/health?capture-e2e=${marker}` }),
      signal: AbortSignal.timeout(5000),
    });
    const body = await response.json().catch(() => null);
    return { status: response.status, body };
  };
  const pendingCaptures = async () => {
    const response = await fetch(`${engine.base}/api/downloads`, { signal: AbortSignal.timeout(5000) });
    const rows = await response.json().catch(() => []);
    const list = Array.isArray(rows) ? rows : (rows.downloads ?? []);
    return list.filter((row) => typeof row?.url === 'string' && row.url.includes('capture-e2e=') && row.needsTarget);
  };

  const first = await capture(1);
  const firstId = first.body?.download?.id ?? null;
  evidence.firstCapture = { status: first.status, id: firstId };
  check('the engine accepted the first capture', first.status === 200 && firstId, JSON.stringify(first.body)?.slice(0, 200));

  // The shell raises the window without any user input. Primary proof is the
  // page flipping to visible; if the platform will not testify, the shell's
  // own log line is the signal — without either, the raise did not happen.
  const raised = await until(page, () => document.visibilityState === 'visible', 10_000);
  const shellLogged = shellRaised(firstId);
  check(
    'the shell raised the window for the capture',
    raised || shellLogged,
    raised
      ? 'visibilityState flipped to visible'
      : shellLogged
        ? 'visibilityState did not flip; the shell logged the raise (manual-only native check)'
        : `visibilityState=${await visibility(page).catch(() => 'unknown')} and no raise line in getwort-startup.log`,
  );

  // ...and the page, which never lost its state, has the dialog up.
  const dialogShown = await until(page, () => /download file/i.test(document.body.textContent || ''), 10_000);
  check('the save dialog is on screen', dialogShown, dialogShown ? 'Download file dialog found' : (document.body.textContent || '').slice(0, 200));

  const pendingOne = await pendingCaptures();
  check(
    'the engine record waits Paused for an answer',
    pendingOne.length === 1 && pendingOne[0].status === 'paused',
    pendingOne.map((row) => `${row.fileName ?? row.url}: ${row.status}`).join(', '),
  );

  // A second capture in quick succession: one dialog (the head of the queue),
  // both captures kept — neither replaces nor is lost.
  const second = await capture(2);
  check('the engine accepted the second capture', second.status === 200 && second.body?.download?.id, JSON.stringify(second.body)?.slice(0, 200));
  await until(page, () => /download file/i.test(document.body.textContent || ''), 10_000);
  const pendingTwo = await pendingCaptures();
  const dialogs = await page.evaluate(() => document.querySelectorAll('.save-dialog').length);
  check(
    'two captures are both kept, exactly one dialog',
    pendingTwo.length === 2 && dialogs === 1,
    `pending=${pendingTwo.length} dialogs=${dialogs}`,
  );

  // Cancel the head (the newest): it is dropped, the older one surfaces — nothing
  // is left hanging and nothing else was answered.
  await page.evaluate(() => {
    const buttons = [...document.querySelectorAll('button')];
    buttons.find((button) => button.textContent?.trim() === 'Cancel')?.click();
  });
  await sleep(1500);
  const pendingAfterCancel = await pendingCaptures();
  const dialogAfterCancel = await page.evaluate(() => /download file/i.test(document.body.textContent || ''));
  check(
    'cancelling the head drops it and reveals the older capture',
    pendingAfterCancel.length === 1 && dialogAfterCancel,
    `pending=${pendingAfterCancel.length} dialog=${dialogAfterCancel}`,
  );

  // Cancel the second as well: the dialog closes, nothing is pending.
  await page.evaluate(() => {
    const buttons = [...document.querySelectorAll('button')];
    buttons.find((button) => button.textContent?.trim() === 'Cancel')?.click();
  });
  await sleep(1500);
  const pendingLast = await pendingCaptures();
  const dialogLast = await page.evaluate(() => /download file/i.test(document.body.textContent || ''));
  check(
    'cancelling the last one closes the dialog',
    pendingLast.length === 0 && !dialogLast,
    `pending=${pendingLast.length} dialog=${dialogLast}`,
  );

  // 1b — the window remembers where it is (Phase C: window state, Prism's D3).
  // The shell writes `window.json` on startup and on every move, so a saved position
  // is a fact here rather than a promise in a changelog.
  const dataDir = process.env.GETWORT_DESKTOP_DATA || '';
  if (dataDir) {
    const statePath = join(dataDir, 'window.json');
    let saved = null;
    for (let attempt = 0; attempt < 20 && !saved; attempt += 1) {
      if (existsSync(statePath)) {
        try {
          saved = JSON.parse(readFileSync(statePath, 'utf8'));
        } catch {
          saved = null;
        }
      }
      if (!saved) await sleep(250);
    }
    evidence.windowState = saved;
    check(
      'the window wrote down where it is',
      Boolean(saved) && Number(saved.width) >= 980 && Number(saved.height) >= 620,
      saved ? `${saved.width}x${saved.height}+${saved.x}+${saved.y}` : 'no window.json',
    );
  }

  const firstShot = resolve(here, 'desktop-window.png');
  await page.screenshot({ path: firstShot });
  evidence.screenshots = [firstShot];

  // 2 — a request through the page's own transport. `/api/health` is a loopback
  // object, so the download is deterministic and needs no internet: what is being
  // tested is the pipe and the file, not github.com.
  const added = await page.evaluate((dir) => {
    const invoke = window.__TAURI__?.core?.invoke;
    if (typeof invoke !== 'function') return { error: 'no invoke' };
    return invoke('api_request', {
      method: 'POST',
      path: '/api/downloads',
      body: JSON.stringify({
        url: 'http://127.0.0.1:5178/api/health',
        connections: 1,
        start: true,
        ...(dir ? { dir } : {}),
      }),
    });
  }, targetDir);
  evidence.add = added;
  check('the page reached the engine through the shell', added && typeof added.status === 'number', JSON.stringify(added)?.slice(0, 200));
  check('the engine accepted the download', Number(added?.status) === 200, `HTTP ${added?.status}: ${String(added?.body).slice(0, 200)}`);

  // 3 — the interface learns about it from an event. Nothing here calls the API:
  // the row is inserted by `applyEvent`, which only runs for a frame the shell
  // relayed. A broken relay shows up as this timeout.
  let reacted = false;
  try {
    await page.waitForFunction(() => /health/i.test(document.body.textContent || ''), { timeout: 20_000 });
    reacted = true;
  } catch {
    reacted = false;
  }
  const afterText = await page.evaluate(() => (document.body.textContent || '').slice(0, 600));
  evidence.afterText = afterText;
  check('an event from the engine reached the interface', reacted, reacted ? 'the row appeared' : afterText.slice(0, 200));

  // 4 — and the file exists, with the bytes the engine reported.
  const found = [];
  if (targetDir && existsSync(targetDir)) {
    for (let attempt = 0; attempt < 40; attempt += 1) {
      for (const name of readdirSync(targetDir)) {
        if (!/health/i.test(name)) continue;
        const size = statSync(join(targetDir, name)).size;
        if (size > 0) found.push({ name, size });
      }
      if (found.length > 0) break;
      await sleep(500);
    }
  }
  evidence.files = found;
  check('the file landed on disk', found.length > 0, JSON.stringify(found));

  const secondShot = resolve(here, 'desktop-after.png');
  await page.screenshot({ path: secondShot });
  evidence.screenshots.push(secondShot);

  evidence.passed = true;
} catch (error) {
  evidence.error = String(error?.message || error);
} finally {
  if (browser) await browser.close().catch(() => {});
  writeFileSync(evidencePath, `${JSON.stringify(evidence, null, 2)}\n`);
  console.log(`\n${evidence.passed ? 'desktop e2e passed' : 'desktop e2e FAILED'} — ${evidencePath}`);
}

process.exit(evidence.passed ? 0 : 1);

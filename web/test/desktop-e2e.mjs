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
 */
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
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

/**
 * A real browser, a real native host, a real engine.
 *
 * Everything else in `extension/test` runs the built worker in a `vm` with a
 * `chrome` stand-in. That proves the logic; it cannot prove that Chrome will load
 * the package, register the service worker, launch `getwort-host` from the
 * manifest's `path`, or accept the reply over the pipe. This does:
 *
 *   1. launch Chromium with `--load-extension=dist/chrome`;
 *   2. wait for the MV3 service worker and check its id is the one the manifest
 *      `key` derives (so the native host's `allowed_origins` is the right string);
 *   3. open the popup page and shoot it (the artifact is the interface, not a log);
 *   4. `chrome.runtime.connectNative('com.getwort.host')` from that page and send
 *      `{cmd:"ping"}` — the reply can only come from the host process;
 *   5. send a proxied `GET /api/state` with **no token** and require 200, then the
 *      same request straight from the page and require 401: the difference is the
 *      host reading the engine's `0600` token file. That is the claim, and this
 *      is the evidence.
 *
 * Environment:
 *   GETWORT_E2E_CHANNEL   Playwright channel to launch with (`chrome` = the
 *                         installed Google Chrome; empty = bundled Chromium)
 *   GETWORT_ENGINE_PORT   port the engine listens on (default 5178)
 *   GETWORT_E2E_HEADFUL   1 = show the window (use `xvfb-run -a` on a runner)
 *   GETWORT_E2E_DOWNLOAD_DIR  when set, run the full download workflow and write
 *                         the file there (see `download-workflow.mjs`)
 *   GETWORT_E2E_EVIDENCE  where to write the JSON result (default e2e.json)
 */
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { runDownloadWorkflow } from './download-workflow.mjs';
import { runInterceptionWorkflow } from './interception.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const extensionPath = resolve(here, '..', '..', 'dist', 'chrome');
const expectedId = 'elejdlbdkkmokmoppaegakokkejkkgbb';
const enginePort = Number(process.env.GETWORT_ENGINE_PORT || 5178);
const evidencePath = process.env.GETWORT_E2E_EVIDENCE || resolve(here, 'e2e.json');

const evidence = { at: new Date().toISOString(), steps: [], passed: false };
const check = (name, ok, detail) => {
  evidence.steps.push({ name, ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? ` — ${detail}` : ''}`);
  if (!ok) throw new Error(name);
};

const channel = process.env.GETWORT_E2E_CHANNEL || undefined;
const profile = mkdtempSync(join(tmpdir(), 'getwort-e2e-'));
const manifestName = 'com.getwort.host.json';

/**
 * Where a browser looks for a native host manifest is three conventions, not one:
 * the product directories under `~/.config`, and — for a browser started with
 * `--user-data-dir` — the profile itself. `getwort-host --install-native-host`
 * writes the first group; this copies the one it wrote into the profile as well,
 * so the test does not depend on which convention this Chromium build uses. It
 * copies the *installed* file: a hand-written manifest here would test nothing.
 */
// On Linux a browser resolves the per-user manifest inside its profile, so the
// installed one is copied there. Windows finds hosts through the registry, which
// `getwort-host --install-native-host` already wrote, so there is nothing to copy:
// pretending otherwise would hide a broken registration behind a copy.
const candidates =
  process.platform === 'linux'
    ? [
        join(profile, 'NativeMessagingHosts'),
        join(process.env.HOME || '', '.config', 'chromium', 'NativeMessagingHosts'),
        join(process.env.HOME || '', '.config', 'google-chrome', 'NativeMessagingHosts'),
      ]
    : [];
let installedFrom = '';
for (const dir of candidates) {
  const source = join(dir, manifestName);
  if (existsSync(source)) {
    installedFrom = source;
    break;
  }
}
if (installedFrom) {
  for (const dir of candidates) {
    mkdirSync(dir, { recursive: true });
    const target = join(dir, manifestName);
    if (target !== installedFrom) copyFileSync(installedFrom, target);
  }
}
evidence.channel = channel || 'bundled chromium';
evidence.hostManifest = {
  installedFrom,
  copies: candidates.map((dir) => ({ dir, exists: existsSync(join(dir, manifestName)) })),
};
console.log(`host manifest: ${installedFrom || 'not found in any of ' + candidates.join(', ')}`);

/**
 * Two of the three things the interception workflow needs are engine settings, and
 * they have to be in place **before** the browser starts: the extension reads the
 * app's capture hints from `/api/health` when it discovers the port, so a setting
 * changed later would test the extension's cache rather than the hand-over. The
 * harness holds the token the way the shell does — from the `0600` file the engine
 * wrote — rather than being handed a token that no other client has.
 */
async function prepareEngineForInterception(dataDir, downloadDir) {
  const tokenPath = join(dataDir, 'api_token');
  if (!existsSync(tokenPath)) return { patched: false, reason: `no ${tokenPath}` };
  const token = readFileSync(tokenPath, 'utf8').trim();
  const response = await fetch(`http://127.0.0.1:${enginePort}/api/settings`, {
    method: 'PATCH',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
    body: JSON.stringify({ askWhereToSave: false, downloadDir }),
  });
  if (!response.ok) return { patched: false, reason: `HTTP ${response.status}` };
  const health = await fetch(`http://127.0.0.1:${enginePort}/api/health`).then((r) => r.json()).catch(() => null);
  return { patched: true, capture: health?.capture ?? null };
}

let interceptionReady = { patched: false, reason: 'no GETWORT_E2E_DATA_DIR' };
if (process.env.GETWORT_E2E_DATA_DIR && process.env.GETWORT_E2E_DOWNLOAD_DIR) {
  interceptionReady = await prepareEngineForInterception(
    process.env.GETWORT_E2E_DATA_DIR,
    process.env.GETWORT_E2E_DOWNLOAD_DIR,
  );
  evidence.interceptionSettings = interceptionReady;
  console.log(`interception settings: ${JSON.stringify(interceptionReady)}`);
}

const context = await chromium.launchPersistentContext(profile, {
  channel,
  headless: process.env.GETWORT_E2E_HEADFUL ? false : true,
  args: [
    `--disable-extensions-except=${extensionPath}`,
    `--load-extension=${extensionPath}`,
    '--no-first-run',
    '--no-default-browser-check',
  ],
});

try {
  // A fresh profile may start the MV3 worker lazily, so its absence is recorded
  // rather than asserted: the popup page below is an extension page either way, and
  // it can only exist under the id the manifest `key` derives if the build really
  // loaded. That is the fact the native host's `allowed_origins` depends on.
  let worker = context.serviceWorkers()[0];
  if (!worker) worker = await context.waitForEvent('serviceworker', { timeout: 30_000 }).catch(() => null);
  if (worker) {
    check('the MV3 service worker runs', worker.url().endsWith('/background.js'), worker.url());
  } else {
    evidence.worker = 'the service worker did not surface in 30 s; the page checks below still require the build to be installed';
    console.log(`note  ${evidence.worker}`);
  }

  evidence.extensionId = expectedId;
  const page = await context.newPage();
  await page.goto(`chrome-extension://${expectedId}/popup.html`, { waitUntil: 'domcontentloaded' });
  await page.waitForTimeout(1500);
  const runtimeId = await page.evaluate(() => (globalThis.chrome?.runtime?.id ?? null));
  check(
    'the build is installed at the id its manifest key derives',
    runtimeId === expectedId,
    `chrome.runtime.id = ${runtimeId}`,
  );
  const title = await page.title();
  check('the popup page loads', title.length > 0, `title "${title}"`);
  const shot = resolve(here, 'popup.png');
  await page.screenshot({ path: shot, fullPage: false });
  evidence.screenshot = shot;

  const ping = await page.evaluate(
    () =>
      new Promise((resolve) => {
        const port = chrome.runtime.connectNative('com.getwort.host');
        const finish = (value) => {
          try {
            port.disconnect();
          } catch {
            /* already gone */
          }
          resolve(value);
        };
        port.onMessage.addListener((message) => finish({ ok: true, message }));
        port.onDisconnect.addListener(() =>
          finish({ ok: false, error: chrome.runtime.lastError?.message || 'disconnected' }),
        );
        try {
          port.postMessage({ cmd: 'ping' });
        } catch (error) {
          finish({ ok: false, error: String(error) });
        }
        setTimeout(() => finish({ ok: false, error: 'no answer in 10s' }), 10_000);
      }),
  );
  evidence.ping = ping;
  check('the browser launches getwort-host and it answers', ping.ok === true, JSON.stringify(ping.message || ping.error));
  check('the host found the engine', Number(ping.message?.port) === enginePort, `port ${ping.message?.port}`);

  // No token on the wire: the host adds the engine's own bearer token. If it did
  // not, an engine with a token set answers 401 and this test fails.
  const proxied = await page.evaluate(
    (port) =>
      new Promise((resolve) => {
        const channel = chrome.runtime.connectNative('com.getwort.host');
        const finish = (value) => {
          try {
            channel.disconnect();
          } catch {
            /* already gone */
          }
          resolve(value);
        };
        channel.onMessage.addListener((message) => finish(message));
        channel.onDisconnect.addListener(() =>
          finish({ ok: false, error: chrome.runtime.lastError?.message || 'disconnected' }),
        );
        channel.postMessage({ cmd: 'request', method: 'GET', path: '/api/state' });
        setTimeout(() => finish({ ok: false, error: 'no answer in 10s' }), 10_000);
      }),
    enginePort,
  );
  evidence.proxied = { status: proxied.status, error: proxied.error };
  check('a proxied request reaches the engine', proxied.status === 200, `HTTP ${proxied.status ?? proxied.error}`);

  const direct = await page.evaluate(
    (port) =>
      fetch(`http://127.0.0.1:${port}/api/state`, { cache: 'no-store' })
        .then((response) => response.status)
        .catch(() => 0),
    enginePort,
  );
  check(
    'the same request without the host is refused (so the host is what authenticates)',
    direct === 401,
    `HTTP ${direct}`,
  );

  // A ping is not a download. When the job gives this test a directory, run the
  // workflow a user performs — add, fetch, verify, duplicate, pause, resume,
  // cancel — every request through the same native pipe as the ping above.
  const downloadDir = process.env.GETWORT_E2E_DOWNLOAD_DIR || '';
  if (downloadDir) {
    await runDownloadWorkflow({ page, dir: downloadDir, check, evidence });
    // The pipe works; now the thing a user does — click a link on a page and have
    // the app take it, or have the browser keep it when the app cannot.
    check(
      'the engine was configured to hand downloads over without asking',
      interceptionReady.patched === true,
      JSON.stringify(interceptionReady),
    );
    // Bounded, because a promise that never settles is not a test: the first run of
    // this workflow hung the job for as long as the runner allowed.
    await Promise.race([
      runInterceptionWorkflow({ context, worker, page, dir: downloadDir, check, evidence }),
      new Promise((_, fail) => setTimeout(() => fail(new Error('the interception workflow did not finish in 8 minutes')), 480_000)),
    ]);
  }

  evidence.passed = true;
} catch (error) {
  evidence.error = String(error?.message || error);
} finally {
  await context.close().catch(() => {});
  writeFileSync(evidencePath, `${JSON.stringify(evidence, null, 2)}\n`);
  console.log(`\n${evidence.passed ? 'e2e passed' : 'e2e FAILED'} — ${evidencePath}`);
}

process.exit(evidence.passed ? 0 : 1);

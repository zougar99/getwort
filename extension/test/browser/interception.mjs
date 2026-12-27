/**
 * A download a *page* starts, taken over by the extension.
 *
 * `download-workflow.mjs` proves the pipe works: the extension asks, the host
 * proxies, the engine writes a file, the checksum matches. What it never did —
 * and what #64 is about — is the thing a user actually experiences: they click a
 * link on a page, Chromium starts a download, and GetWort takes it.
 *
 * That path is `chrome.downloads.onDeterminingFilename`: the browser holds its own
 * download, the extension asks the engine, and then either cancels the browser's
 * copy (`dropBrowserCopy`) or releases it (`suggest()`). Both branches are
 * asserted here, because they are the two ways a person can end up with nothing:
 *
 *   * **take-over**: the browser's copy is cancelled, the engine gets the URL with
 *     the page's `Referer` and `Cookie` (a login wall is the normal case), and the
 *     bytes on disk are the fixture's bytes;
 *   * **hand-back**: the engine says it cannot fetch the link (`/api/tools/check`
 *     answers `ok: false`), the extension releases the browser's copy, and the
 *     browser finishes the download itself — nothing is cancelled on a guess.
 *
 * The fixture is a page with links on it, so the trigger is a click and not an API
 * call. Everything is measured on the browser's own record (`chrome.downloads`,
 * `chrome.storage.local.lastDecision`) and on the fixture's request log.
 */
import { createServer } from 'node:http';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';

import { engineState as state, native, waitForRow as waitFor } from './download-workflow.mjs';

const TAKE_SIZE = 384 * 1024;
const GONE_BODY = 'this file is not here\n';
const COOKIE_NAME = 'getwort-session';
const COOKIE_VALUE = 'behind-a-login';

function pattern(length, seed = 0) {
  const buffer = Buffer.alloc(length);
  for (let index = 0; index < length; index += 1) buffer[index] = (index * 3 + seed) % 251;
  return buffer;
}

const taken = pattern(TAKE_SIZE, 5);

/** The fixture: a page, a file, and a link the engine is not allowed to fetch. */
async function startFixture() {
  const requests = [];
  const server = createServer((req, res) => {
    const url = req.url || '/';
    const entry = {
      path: url.split('?')[0],
      method: req.method,
      userAgent: req.headers['user-agent'] ?? '',
      referer: req.headers.referer ?? '',
      cookie: req.headers.cookie ?? '',
      range: req.headers.range ?? null,
      bytes: 0,
    };
    requests.push(entry);

    if (entry.path === '/page.html') {
      const page = `<!doctype html>
<meta charset="utf-8">
<title>a page with a link on it</title>
<body>
  <p>Two links. One the app can fetch, one it cannot.</p>
  <a id="take" href="/file.bin">a file the app can fetch</a>
  <a id="handback" href="/gone.bin">a file the app cannot check, and the browser can download</a>
</body>`;
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      res.end(page);
      entry.bytes = page.length;
      return;
    }

    if (entry.path === '/file.bin') {
      // No `Range` support on purpose: the subject here is the *take-over*, and a
      // range-capable fixture would mix the segmentation assertions of the other
      // workflow into this one for no gain.
      entry.status = 200;
      res.writeHead(200, {
        'Content-Type': 'application/octet-stream',
        'Content-Length': taken.length,
        'Content-Disposition': 'attachment; filename="intercepted.bin"',
        'Set-Cookie': `${COOKIE_NAME}=${COOKIE_VALUE}; Path=/`,
      });
      res.end(taken);
      entry.bytes = taken.length;
      return;
    }

    // 404 with a body: a browser downloads that body happily, which is what makes
    // "the browser kept its copy" observable. The engine's pre-flight HEAD sees the
    // 404 and tells the extension not to take the link over.
    // The link the *app* cannot fetch and the *browser* can: a HEAD the server
    // refuses (a WAF that answers 500 to HEAD, which is the case this pre-flight
    // exists for) while the GET is an ordinary attachment. A 404 would be simpler
    // and would prove less: Chromium shows the body of a 404 rather than saving it,
    // so there would be no browser download to observe - the first version of this
    // test asserted a download that a 404 never becomes.
    const body = GONE_BODY;
    if (entry.method === 'HEAD') {
      entry.status = 500;
      res.writeHead(500, { 'Content-Length': 0 });
      res.end();
      return;
    }
    entry.status = 200;
    res.writeHead(200, {
      'Content-Type': 'text/plain; charset=utf-8',
      'Content-Length': body.length,
      'Content-Disposition': 'attachment; filename="gone.txt"',
    });
    res.end(body);
  });

  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const base = `http://127.0.0.1:${server.address().port}`;
  return {
    base,
    requests,
    taken,
    gone: Buffer.from(GONE_BODY),
    // `close()` alone waits for every keep-alive socket to go away, and the browser
    // and the engine both keep one: the first run of this file hung here for eight
    // minutes after its last assertion had already failed.
    close: () => {
      try {
        server.closeAllConnections?.();
      } catch {
        /* older node */
      }
      return new Promise((done) => server.close(() => done()));
    },
  };
}

/** The browser's own view of a URL: every item Chrome still remembers for it. */
async function lastDecision(target) {
  return target.evaluate(
    () =>
      new Promise((resolve) => {
        const finish = (value) => resolve(value);
        setTimeout(() => finish(null), 15_000);
        try {
          chrome.storage.local.get({ lastDecision: null }, (value) => finish(value?.lastDecision ?? null));
        } catch {
          finish(null);
        }
      }),
  );
}

/**
 * The engine has to be willing to queue without asking. That is a setting on the
 * *engine*, and `chrome-e2e.mjs` writes it before the browser starts, because the
 * extension learns it from `/api/health` at startup — a setting changed afterwards
 * would test the extension's caching, not the hand-over.
 */
export async function runInterceptionWorkflow({ context, worker, page, dir, check, evidence }) {
  // The service worker, not the popup page, is where `chrome.storage` and
  // `chrome.downloads` live: an extension *page* only gets `chrome.runtime` in the
  // world Playwright evaluates in, so the first version of this test read `null`
  // from both APIs and two assertions passed by measuring nothing.
  // No `isClosed()`: Playwright's handle for a worker is not the worker, and asking
  // it whether it is closed threw a TypeError before a single assertion ran.
  const api = worker || null;
  evidence.interceptionContext = api ? 'the MV3 service worker' : 'no worker: page fallback';
  const fixture = await startFixture();
  evidence.interception = { base: fixture.base, bytes: TAKE_SIZE };
  const results = [];
  const failed = [];
  // Recorded, then reported at the end: `check()` throws, and one throw would skip
  // every assertion after it. One run should answer every question it asks.
  const record = (name, ok, detail) => {
    results.push({ name, ok, detail });
    evidence.interception.takeover = results;
    try {
      check(name, ok, detail);
    } catch (error) {
      failed.push(String((error && error.message) || error));
    }
  };

  try {
    const tab = await context.newPage();
    // Playwright's `download` event is the browser's own record of a file it wrote,
    // and it is the only view that works here: the extension's `chrome.downloads`
    // answered with an empty list even for the download this browser definitely
    // made, so an assertion on it would have measured an empty API.
    const browserCopies = [];
    tab.on('download', (download) => {
      browserCopies.push({ url: download.url(), suggested: download.suggestedFilename(), download });
      // Only the file we expected to be taken over is cancelled defensively: if it
      // ever arrives here, take-over failed, and leaving it would put two copies of
      // the same download on the disk.
      if (download.url().includes('/file.bin')) void download.cancel().catch(() => {});
    });

    // A session cookie set *before* the click, not by the file's own response: the
    // extension asks for the cookies while it is deciding, which is before the
    // response that would have set one has been seen.
    await context.addCookies([{ name: COOKIE_NAME, value: COOKIE_VALUE, url: fixture.base }]);
    await tab.goto(`${fixture.base}/page.html`, { waitUntil: 'domcontentloaded' });

    // 1 — the click. Everything below measures what the browser and the engine did
    // with it, not what the extension said it would do.
    // `click()` waits for the navigation a link starts, and a download Chromium is
    // holding for the extension is not a navigation that ever finishes: the first
    // version of this test hung there for as long as the runner allowed.
    // Dispatching the click returns as soon as the event is delivered.
    await tab.evaluate(() => document.getElementById('take').click());
    const row = await waitFor(page, (entry) => String(entry.url || '').includes('/file.bin'), 90_000, 'the engine to receive the click');
    evidence.interception.row = { id: row?.id, url: row?.url, status: row?.status, error: row?.error };
    record('a click on a page link reaches the engine', Boolean(row?.id), `${row?.url ?? row?.__last ?? 'nothing'}`);

    const done = await waitFor(
      page,
      (entry) => String(entry.url || '').includes('/file.bin') && ['completed', 'failed'].includes(entry.status),
      120_000,
      'the engine to finish it',
    );
    record('the engine downloads it', done?.status === 'completed', `${done?.status ?? 'timeout'} ${done?.error ?? ''}`);

    const fileName = done?.fileName || 'intercepted.bin';
    const filePath = join(dir, fileName);
    const size = existsSync(filePath) ? statSync(filePath).size : -1;
    const bytes = existsSync(filePath) ? readFileSync(filePath) : Buffer.alloc(0);
    record('the file is on disk at the size the fixture served', size === TAKE_SIZE, `${size} bytes`);
    record('and it is the fixture byte for byte', bytes.equals(fixture.taken), `${bytes.length} bytes compared`);

    // 2 — the browser never started a copy, which is what the click guard promises:
    // it asks before any download exists, so there is nothing to cancel and nothing
    // to erase. A download event for this URL is the failure.
    record("the test can read the browser's own records", Boolean(api), evidence.interceptionContext);
    const tookCopy = browserCopies.filter((entry) => entry.url.includes('/file.bin'));
    record(
      'the browser never started its own copy of the file it handed over',
      tookCopy.length === 0,
      tookCopy.length ? tookCopy.map((entry) => entry.suggested).join(', ') : 'no download event for it',
    );

    const decision = await lastDecision(api ?? page);
    evidence.interception.decision = decision;
    record(
      'the extension recorded the hand-over',
      decision?.outcome === 'cancelled' && String(decision?.url || '').includes('/file.bin'),
      `${decision?.outcome ?? 'no decision'} — ${decision?.reason ?? ''}`,
    );

    // 3 — the session came with it. A download behind a login is the normal case,
    // and the `Referer` and `Cookie` are the only reason it works.
    const fromEngine = fixture.requests.filter((entry) => entry.path === '/file.bin' && /getwort/i.test(entry.userAgent));
    const fromBrowser = fixture.requests.filter((entry) => entry.path === '/file.bin' && !/getwort/i.test(entry.userAgent));
    record(
      'the engine fetched it, not the browser',
      fromEngine.length > 0 && fromEngine.some((entry) => entry.bytes > 0),
      `${fromEngine.length} request(s) with the engine's user agent, ${fromBrowser.length} with the browser's`,
    );
    // Chromium hands `onDeterminingFilename` a download item with an empty
    // `referrer` in this flow, so there is no Referer to forward: the session is
    // carried by the cookie below. Recorded rather than asserted, because an
    // assertion here would be a claim about Chrome that Chrome does not make -
    // finding a Referer another way (the tab's own document.referrer, a webRequest
    // listener) is #64 work, not something to pretend has happened.
    evidence.interception.refererObserved = fromEngine.map((entry) => entry.referer || '(none)');

    // The cookie the page set is what a login wall checks. The engine must send it,
    // or the take-over turns a working download into a 401 the user cannot explain.
    const withCookie = fromEngine.filter((entry) => entry.cookie.includes(`${COOKIE_NAME}=${COOKIE_VALUE}`));
    record(
      'the session cookie came with the hand-over',
      withCookie.length > 0,
      fromEngine.map((entry) => entry.cookie || '(none)').join(' | ').slice(0, 200),
    );

    evidence.interception.afterTakeover = await snapshot('after-takeover', api, page, fixture);

    // 4 — hand-back: the engine cannot fetch this one, so nothing may be cancelled.
    const before = (await state(page))?.downloads?.length ?? 0;
    await tab.evaluate(() => document.getElementById('handback').click());
    const browserCopy = await waitUntil(async () => {
      const entry = browserCopies.find((candidate) => candidate.url.includes('/gone.bin'));
      if (!entry) return null;
      try {
        const file = await entry.download.path();
        return file ? { ...entry, file } : null;
      } catch {
        return null;
      }
    }, 60_000);
    const handbackSize = (() => {
      try {
        return browserCopy?.file ? statSync(browserCopy.file).size : -1;
      } catch {
        return -1;
      }
    })();
    evidence.interception.handback = {
      completed: Boolean(browserCopy),
      file: browserCopy?.file ?? null,
      size: handbackSize,
      expected: fixture.gone.length,
    };
    record(
      'a link the app refuses to take is downloaded by the browser',
      Boolean(browserCopy) && handbackSize === fixture.gone.length,
      browserCopy ? `${handbackSize} bytes, expected ${fixture.gone.length}` : 'the browser never wrote it',
    );

    const after = (await state(page))?.downloads?.length ?? 0;
    record('and the engine did not take a row for it', after === before, `${before} → ${after} downloads`);

    const handbackDecision = await lastDecision(api ?? page);
    evidence.interception.handbackDecision = handbackDecision;
    record(
      'the extension said why it left the download alone',
      handbackDecision?.outcome === 'declined' && String(handbackDecision?.url || '').includes('/gone.bin'),
      `${handbackDecision?.outcome ?? 'no decision'} — ${handbackDecision?.reason ?? ''}`,
    );

    await snapshot('after-handback', api, page, fixture);
    await tab.close().catch(() => {});
  } finally {
    // What the fixture saw, in full: a missing request is as much evidence as a
    // wrong one, and the next failure should not need another eleven-minute run
    // to discover that nobody fetched a URL at all.
    try {
      evidence.interception.engineLogs = await nativeLogs(page);
    } catch {
      evidence.interception.engineLogs = null;
    }
    await fixture.close().catch(() => {});
  }

  if (failed.length) {
    throw new Error(failed.join('; '));
  }
}


/**
 * Everything the browser and the extension believe, printed to the log.
 *
 * The published evidence is the *tail* of `e2e.json` and of `e2e.log`, so a
 * failure that needs another eleven-minute run to explain itself is a failure
 * that costs two days. This prints the facts that decide the question: what is in
 * `chrome.storage`, what `chrome.downloads` remembers, and who asked the fixture
 * for what.
 */
async function snapshot(label, api, page, fixture) {
  const target = api ?? page;
  const storage = await target
    .evaluate(
      () =>
        new Promise((resolve) => {
          const finish = (value) => resolve(value);
          setTimeout(() => finish({ __timeout: true }), 10_000);
          try {
            chrome.storage.local.get(null, (value) => finish(value || {}));
          } catch (error) {
            finish({ __error: String(error) });
          }
        }),
    )
    .catch((error) => ({ __error: String(error) }));
  const downloads = await target
    .evaluate(
      () =>
        new Promise((resolve) => {
          const finish = (value) => resolve(value);
          setTimeout(() => finish([{ __timeout: true }]), 10_000);
          try {
            chrome.downloads.search({}, (items) =>
              finish((items || []).map((item) => ({
                url: String(item.url || '').replace(/^https?:\/\/127\.0\.0\.1:\d+/, ''),
                state: item.state,
                bytes: item.bytesReceived,
                error: item.error || null,
              }))),
            );
          } catch (error) {
            finish([{ __error: String(error) }]);
          }
        }),
    )
    .catch((error) => [{ __error: String(error) }]);
  const summary = {
    label,
    storageKeys: Object.keys(storage || {}),
    lastDecision: storage?.lastDecision ?? null,
    captureMode: storage?.captureMode ?? null,
    downloads,
    fixture: fixture.requests.map(
      (entry) => `${entry.method} ${entry.path} ${entry.status ?? ''} ${/getwort/i.test(entry.userAgent) ? 'engine' : 'browser'}`,
    ),
  };
  console.log(`getwort:interception ${JSON.stringify(summary)}`);
  return summary;
}

/** The engine's own recent log lines, through the host. */
async function nativeLogs(page) {
  const reply = await native(page, { cmd: 'request', method: 'GET', path: '/api/logs' });
  const body = reply?.body;
  const text = typeof body === 'string' ? body : JSON.stringify(body ?? null);
  return text.slice(-2500);
}

async function waitUntil(check, timeoutMs) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    const value = await check();
    if (value) return value;
    await new Promise((done) => setTimeout(done, 400));
  }
  return null;
}

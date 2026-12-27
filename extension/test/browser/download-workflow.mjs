/**
 * A download that really happens, through the browser's own pipe.
 *
 * The rest of `chrome-e2e.mjs` proves the browser can load the package and reach a
 * native host; a ping is not a download. This runs the workflow a user actually
 * performs, and asserts every step of it:
 *
 *   add (with a checksum) → the engine fetches it → the file lands on disk →
 *   the SHA-256 matches → a wrong checksum fails loudly → a duplicate is refused →
 *   pause → resume → cancel.
 *
 * Every request goes through `chrome.runtime.connectNative('com.getwort.host')` from
 * an extension page, so what is under test is the whole chain — extension, native
 * messaging frame, host, engine, disk — and not the engine's HTTP API on its own.
 *
 * The file is served by a fixture on loopback: 3 MiB of a fixed pattern, with Range
 * support, because the engine downloads in segments and a server that ignored
 * `Range` would make this a test of the fallback path. The bytes are deterministic,
 * so the SHA-256 is a constant of the fixture and not of the machine.
 */
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';

const SIZE = 3 * 1024 * 1024;
const SLOW_SIZE = 2 * 1024 * 1024;

/** The fixture's bytes: a repeating pattern, so the hash is stable everywhere. */
function pattern(length) {
  const buffer = Buffer.alloc(length);
  for (let index = 0; index < length; index += 1) buffer[index] = index % 251;
  return buffer;
}

const deterministic = pattern(SIZE);
const slow = pattern(SLOW_SIZE);
const deterministicSha = createHash('sha256').update(deterministic).digest('hex');

/**
 * Serve one file, honouring `Range` the way a real CDN does.
 *
 * `throttle` writes the body in slices with a pause, which is what gives pause,
 * resume and cancel a window to happen in.
 */
function serveFile(req, res, body, throttle = false) {
  const range = req.headers.range;
  let start = 0;
  let end = body.length - 1;
  let status = 200;
  if (typeof range === 'string') {
    const match = /bytes=(\d*)-(\d*)/.exec(range);
    if (match) {
      start = match[1] ? Number(match[1]) : 0;
      end = match[2] ? Number(match[2]) : body.length - 1;
      if (Number.isFinite(start) && Number.isFinite(end) && start <= end) {
        status = 206;
      } else {
        res.writeHead(416, { 'Content-Range': `bytes */${body.length}` });
        res.end();
        return;
      }
    }
  }
  const slice = body.subarray(start, end + 1);
  const headers = {
    'Content-Type': 'application/octet-stream',
    'Content-Length': String(slice.length),
    'Accept-Ranges': 'bytes',
  };
  if (status === 206) headers['Content-Range'] = `bytes ${start}-${end}/${body.length}`;
  res.writeHead(status, headers);

  if (!throttle) {
    res.end(slice);
    return;
  }
  // 8 KiB every 30 ms: ~8 seconds for the 2 MiB file, which is long enough for a
  // pause, a resume and a cancel to happen while it is genuinely moving.
  const step = 8 * 1024;
  let offset = 0;
  const tick = () => {
    if (res.writableEnded || res.destroyed) return;
    if (offset >= slice.length) {
      res.end();
      return;
    }
    res.write(slice.subarray(offset, offset + step));
    offset += step;
    setTimeout(tick, 30);
  };
  tick();
}

/** Start the fixture; returns `{ base, close }`. */
export async function startFixture() {
  const server = createServer((req, res) => {
    const path = (req.url || '/').split('?')[0];
    // A HEAD is how a probe asks for the size without the bytes.
    if (path === '/deterministic.bin' || path === '/slow.bin') {
      const body = path === '/slow.bin' ? slow : deterministic;
      if (req.method === 'HEAD') {
        res.writeHead(200, {
          'Content-Type': 'application/octet-stream',
          'Content-Length': String(body.length),
          'Accept-Ranges': 'bytes',
        });
        res.end();
        return;
      }
      serveFile(req, res, body, path === '/slow.bin');
      return;
    }
    res.writeHead(404, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ error: `no fixture for ${path}` }));
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address();
  return { base: `http://127.0.0.1:${port}`, close: () => server.close() };
}

/** One request through the host, from the extension page. */
async function native(page, payload) {
  return page.evaluate(
    (message) =>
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
        port.onMessage.addListener((message) => finish(message));
        port.onDisconnect.addListener(() =>
          finish({ ok: false, error: chrome.runtime.lastError?.message || 'disconnected' }),
        );
        port.postMessage(message);
        setTimeout(() => finish({ ok: false, error: 'no answer in 15s' }), 15_000);
      }),
    payload,
  );
}

/**
 * `GET /api/state` through the host, parsed.
 *
 * The host hands `body` back already parsed when the engine answered JSON, so both
 * shapes have to be accepted — the first version of this only took a string and
 * every poll returned `null`, which looked exactly like a download that never moved.
 */
async function state(page) {
  const reply = await native(page, { cmd: 'request', method: 'GET', path: '/api/state' });
  return asObject(reply?.body);
}

/** The host answers `body` parsed when it can, as a string when it cannot. */
function asObject(body) {
  if (body && typeof body === 'object') return body;
  if (typeof body === 'string' && body.trim().startsWith('{')) {
    try {
      return JSON.parse(body);
    } catch {
      return null;
    }
  }
  return null;
}

function summarise(body) {
  if (body && typeof body === 'object') return JSON.stringify(body).slice(0, 400);
  return String(body ?? '').slice(0, 400);
}

async function waitFor(page, predicate, timeoutMs, label) {
  const started = Date.now();
  let last = null;
  while (Date.now() - started < timeoutMs) {
    const snapshot = await state(page);
    last = snapshot;
    const found = snapshot?.downloads?.find(predicate);
    if (found) return found;
    await new Promise((done) => setTimeout(done, 500));
  }
  return { __timeout: label, __last: last?.downloads?.map((d) => `${d.id}:${d.status}`).join(', ') };
}

/**
 * Run the workflow. `check(name, ok, detail)` throws on failure, so the first
 * broken step stops the run with a reason.
 */
export async function runDownloadWorkflow({ page, dir, check, evidence }) {
  const fixture = await startFixture();
  evidence.fixture = { base: fixture.base, bytes: SIZE, sha256: deterministicSha, dir };
  try {
    // 1 — add, with the checksum the engine must verify.
    const added = await native(page, {
      cmd: 'request',
      method: 'POST',
      path: '/api/downloads',
      // An object, which is what the extension's own transport sends (`transport.ts`
      // parses the body before handing it to the host). The string form is exercised
      // below as well, because it was broken until this test found it.
      body: {
        url: `${fixture.base}/deterministic.bin`,
        dir,
        connections: 4,
        start: true,
        checksum: deterministicSha,
        checksumType: 'sha256',
      },
    });
    evidence.add = { status: added?.status, body: summarise(added?.body) };
    check('the host added a download for the browser', Number(added?.status) === 200, `HTTP ${added?.status}: ${summarise(added?.body).slice(0, 160)}`);

    const id = asObject(added?.body)?.added?.[0]?.id;
    check('the engine returned an id for it', typeof id === 'string' && id.length > 0, String(id));

    // 2 — it completes, on its own.
    const done = await waitFor(page, (entry) => entry.id === id && !['downloading', 'queued'].includes(entry.status), 120_000, 'completion');
    evidence.completed = done?.__timeout ? done : { id: done.id, status: done.status, size: done.size, downloaded: done.downloaded, verified: done.verified };
    check('the download completed', done?.status === 'completed', `${done?.status ?? 'timeout'} ${done?.error ?? done?.__last ?? ''}`);

    // 3 — the engine verified the checksum it was given, and so does this test.
    check('the engine reports the checksum verified', done?.verified === true, `verified=${done?.verified}`);

    const filePath = join(dir, done.fileName);
    const onDisk = existsSync(filePath) ? statSync(filePath).size : -1;
    evidence.file = { path: filePath, size: onDisk, expected: SIZE };
    check('the file is on disk with the size the engine reported', onDisk === SIZE, `${onDisk} bytes`);

    const hash = createHash('sha256').update(readFileSync(filePath)).digest('hex');
    evidence.file.sha256 = hash;
    check('the bytes are the bytes', hash === deterministicSha, `${hash.slice(0, 16)}… vs ${deterministicSha.slice(0, 16)}…`);

    // 4 — a checksum that does not match fails loudly rather than silently.
    const wrong = await native(page, {
      cmd: 'request',
      method: 'POST',
      path: '/api/downloads',
      body: JSON.stringify({
        url: `${fixture.base}/slow.bin`,
        dir,
        connections: 1,
        start: true,
        checksum: 'deadbeef'.repeat(8),
        checksumType: 'sha256',
      }),
    });
    const wrongId = asObject(wrong?.body)?.added?.[0]?.id;
    check('the mismatching download was accepted then judged', Number(wrong?.status) === 200 && typeof wrongId === 'string', `HTTP ${wrong?.status}`);
    const judged = await waitFor(page, (entry) => entry.id === wrongId && ['failed', 'completed'].includes(entry.status), 120_000, 'checksum verdict');
    evidence.checksumVerdict = { status: judged?.status, error: judged?.error, verified: judged?.verified };
    check('a wrong checksum fails the download', judged?.status === 'failed', `${judged?.status}: ${judged?.error ?? ''}`);
    check('and it says why', /checksum/i.test(String(judged?.error ?? '')), String(judged?.error ?? ''));

    // 4b — the same add, with the body as a *serialised string*: legal JSON on the
    // wire, and it returned 400 with no explanation until this test existed. The
    // host now forwards a string body as it stands instead of quoting it.
    const asString = await native(page, {
      cmd: 'request',
      method: 'POST',
      path: '/api/downloads',
      body: JSON.stringify({ url: `${fixture.base}/deterministic.bin?string=1`, dir, connections: 1, start: false }),
    });
    evidence.stringBody = { status: Number(asString?.status), body: summarise(asString?.body) };
    check(
      'a body sent as a serialised string is forwarded, not quoted',
      Number(asString?.status) === 200,
      `HTTP ${asString?.status}: ${summarise(asString?.body)}`,
    );

    // 5 — duplicates. `duplicateCheck` is **off** by default, so a test that added
    // the same link twice and expected a refusal would have been asserting the
    // opposite of what the product does. The setting is turned on first, as a user
    // does in Settings, and the refusal is checked against it.
    const settingsReply = await native(page, {
      cmd: 'request',
      method: 'PATCH',
      path: '/api/settings',
      body: { duplicateCheck: true },
    });
    evidence.duplicateCheckEnabled = Number(settingsReply?.status) === 200;

    const first = await native(page, {
      cmd: 'request',
      method: 'POST',
      path: '/api/downloads',
      body: { url: `${fixture.base}/slow.bin?dup=1`, dir, connections: 2, start: true },
    });
    const firstId = asObject(first?.body)?.added?.[0]?.id;
    const second = await native(page, {
      cmd: 'request',
      method: 'POST',
      path: '/api/downloads',
      body: { url: `${fixture.base}/slow.bin?dup=1`, dir, connections: 2, start: true },
    });
    evidence.duplicate = {
      settingOn: evidence.duplicateCheckEnabled,
      first: Number(first?.status),
      second: Number(second?.status),
      body: summarise(second?.body).slice(0, 200),
    };
    check(
      'the second identical link is refused once duplicate checking is on',
      evidence.duplicateCheckEnabled && Number(second?.status) !== 200,
      `HTTP ${second?.status}: ${summarise(second?.body).slice(0, 120)}`,
    );

    // 6 — pause, resume, cancel a download that is actually moving.
    const moving = await waitFor(
      page,
      (entry) => entry.id === firstId && entry.downloaded > 0 && entry.status === 'downloading',
      60_000,
      'movement',
    );
    check('the slow download started moving', moving?.downloaded > 0, `downloaded=${moving?.downloaded}`);

    const paused = await native(page, { cmd: 'request', method: 'POST', path: `/api/downloads/${firstId}/action`, body: { action: 'pause' } });
    const afterPause = await waitFor(page, (entry) => entry.id === firstId && entry.status === 'paused', 15_000, 'pause');
    evidence.pause = { status: Number(paused?.status), state: afterPause?.status };
    check('pause stops it', afterPause?.status === 'paused', `${afterPause?.status ?? 'timeout'}`);

    const resumed = await native(page, { cmd: 'request', method: 'POST', path: `/api/downloads/${firstId}/action`, body: { action: 'resume' } });
    const afterResume = await waitFor(page, (entry) => entry.id === firstId && entry.status === 'downloading', 15_000, 'resume');
    evidence.resume = { status: Number(resumed?.status), state: afterResume?.status };
    check('resume starts it again', afterResume?.status === 'downloading', `${afterResume?.status ?? 'timeout'}`);

    const canceled = await native(page, { cmd: 'request', method: 'POST', path: `/api/downloads/${firstId}/action`, body: { action: 'cancel' } });
    await new Promise((done) => setTimeout(done, 1500));
    const afterCancel = await state(page);
    const stillThere = afterCancel?.downloads?.some((entry) => entry.id === firstId);
    evidence.cancel = { status: Number(canceled?.status), stillThere };
    check('cancel removes it from the list', stillThere === false, `still listed: ${stillThere}`);
  } finally {
    fixture.close();
  }
}

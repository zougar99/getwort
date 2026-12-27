/**
 * A download that really happens, through the browser's own pipe.
 *
 * The rest of `chrome-e2e.mjs` proves the browser can load the package and reach a
 * native host; a ping is not a download. This runs the workflow a user actually
 * performs, and asserts every step of it — every request through
 * `chrome.runtime.connectNative('com.getwort.host')`, so the whole chain
 * (extension, frame, host, engine, disk) is under test.
 *
 * The fixture on loopback is **instrumented**, and that is the point of this file:
 * a server that merely honoures `Range` proves nothing about whether the engine used
 * more than one connection, or whether a resume continued instead of starting again.
 * So every request is recorded — its `Range`, the bytes actually written, when it
 * opened and when it closed — and the assertions are made on that record:
 *
 *   * **segmentation**: several distinct ranges, at least two of them in flight at
 *     once, and the ranges together account for the file, not for two copies of it;
 *   * **resume**: after a pause and a resume, the server sees a request that starts
 *     at an offset > 0 — proof it continued — and the total bytes it served stay
 *     close to the file's size, which is what "no re-download from zero" means;
 *   * **no `Range` support**: a route that always answers `200` with the whole body
 *     still completes, with the checksum verified;
 *   * **cancel**: the `.part` file is gone afterwards.
 */
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';

const SIZE = 3 * 1024 * 1024;
const SLOW_SIZE = 2 * 1024 * 1024;
const PLAIN_SIZE = 1024 * 1024;
// Small enough to finish quickly, long enough that four range requests are provably
// in flight together: at 8 KiB every 30 ms, a quarter of a mebibyte takes ~1 s.
const SEGMENTED_SIZE = 1024 * 1024;

/** The fixture's bytes: a repeating pattern, so the hash is stable everywhere. */
function pattern(length, seed = 0) {
  const buffer = Buffer.alloc(length);
  for (let index = 0; index < length; index += 1) buffer[index] = (index + seed) % 251;
  return buffer;
}

const deterministic = pattern(SIZE);
const slow = pattern(SLOW_SIZE, 7);
const plain = pattern(PLAIN_SIZE, 13);
const segmented = pattern(SEGMENTED_SIZE, 21);
const sha = (buffer) => createHash('sha256').update(buffer).digest('hex');
export const HASHES = {
  deterministic: sha(deterministic),
  slow: sha(slow),
  plain: sha(plain),
  segmented: sha(segmented),
};

/**
 * Serve one body, honouring `Range` the way a real CDN does, and record what was
 * actually sent: `{ start, end, bytes, at, closedAt }` per request.
 */
function buildServer() {
  /** path -> requests. One entry per HTTP request, whatever the status. */
  const log = new Map();
  /** path -> how many requests were open at the same time, at most. */
  const overlap = new Map();
  /** path -> currently open. */
  const open = new Map();

  const note = (path) => {
    if (!log.has(path)) log.set(path, []);
    return log.get(path);
  };

  const begin = (path) => {
    open.set(path, (open.get(path) || 0) + 1);
    overlap.set(path, Math.max(overlap.get(path) || 0, open.get(path)));
  };
  const end = (path) => open.set(path, Math.max(0, (open.get(path) || 0) - 1));

  const server = createServer((req, res) => {
    const url = req.url || '/';
    const path = url.split('?')[0];
    // Keyed by the **whole URL**, query included: three downloads of `/slow.bin` in
    // one run (one judged, one duplicated, one paused) must not be summed into one
    // number, or a resume looks like a re-download of the file.
    const entry = { method: req.method, range: req.headers.range ?? null, at: Date.now(), bytes: 0, start: 0, end: -1 };
    note(url).push(entry);
    begin(url);
    res.on('close', () => {
      entry.closedAt = Date.now();
      end(url);
    });

    const bodies = {
      '/deterministic.bin': deterministic,
      '/slow.bin': slow,
      '/plain.bin': plain,
      '/segmented.bin': segmented,
      // The same bytes under another name: the checksum-mismatch download needs its
      // own file name, or its `.part` file and the cancelled download's would be the
      // same file and the cancellation assertion could not tell them apart.
      '/broken.bin': slow,
    };
    const body = bodies[path];
    if (!body) {
      res.writeHead(404, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: `no fixture for ${path}` }));
      return;
    }

    // `/plain.bin` is the server that pretends `Range` was never invented: always
    // 200, always the whole body, no `Accept-Ranges`. An engine that assumed ranges
    // would work would download it in pieces and get a corrupted file.
    const ignoresRange = path === '/plain.bin';
    let start = 0;
    let stop = body.length - 1;
    let status = 200;
    if (!ignoresRange && typeof req.headers.range === 'string') {
      const match = /bytes=(\d*)-(\d*)/.exec(req.headers.range);
      if (match) {
        start = match[1] ? Number(match[1]) : 0;
        stop = match[2] ? Number(match[2]) : body.length - 1;
        if (Number.isFinite(start) && Number.isFinite(stop) && start <= stop) status = 206;
        else {
          res.writeHead(416, { 'Content-Range': `bytes */${body.length}` });
          res.end();
          return;
        }
      }
    }
    entry.start = start;
    entry.end = stop;

    const slice = body.subarray(start, stop + 1);
    entry.bytes = slice.length;
    const headers = {
      'Content-Type': 'application/octet-stream',
      'Content-Length': String(slice.length),
    };
    if (!ignoresRange) headers['Accept-Ranges'] = 'bytes';
    if (status === 206) headers['Content-Range'] = `bytes ${start}-${stop}/${body.length}`;
    if (req.method === 'HEAD') {
      res.writeHead(status, headers);
      res.end();
      return;
    }
    res.writeHead(status, headers);

    // Throttled routes: slow by design, so an action (or a second connection) has a
    // window to happen while the body is still being written.
    const throttled = path === '/slow.bin' || path === '/segmented.bin' || path === '/broken.bin';
    if (!throttled) {
      res.end(slice);
      return;
    }
    // 8 KiB every 30 ms: ~8 seconds for 2 MiB, which leaves a real window for a
    // pause, a resume and a cancel while the transfer is genuinely moving.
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
  });

  return {
    server,
    stats: {
      /** Every request for `url` (query included), in order. */
      requests: (url) => log.get(url) ?? [],
      /** Bytes the server actually sent for `url`. */
      bytes: (url) => (log.get(url) ?? []).reduce((total, entry) => total + entry.bytes, 0),
      /** The most requests that were open at the same time for `url`. */
      overlap: (url) => overlap.get(url) ?? 0,
      /** Distinct `Range` starts seen for `url`. */
      starts: (url) => [...new Set((log.get(url) ?? []).map((entry) => entry.start))],
    },
  };
}

/** Start the fixture; returns `{ base, close, stats }`. */
export async function startFixture() {
  const { server, stats } = buildServer();
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address();
  return { base: `http://127.0.0.1:${port}`, close: () => server.close(), stats };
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
  return { __timeout: label, __last: (last?.downloads ?? []).map((d) => `${d.id}:${d.status}`).join(', ') };
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

// The helpers the interception workflow needs are the ones this file already has:
// one host pipe, one state poller, one definition of "wait for the engine".
export { native, state as engineState, waitFor as waitForRow };

/**
 * Run the workflow. `check(name, ok, detail)` throws on failure, so the first
 * broken step stops the run with a reason.
 */
export async function runDownloadWorkflow({ page, dir, check, evidence }) {
  const fixture = await startFixture();
  const { stats } = fixture;
  evidence.fixture = { base: fixture.base, bytes: SIZE, sha256: HASHES.deterministic, dir };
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
        checksum: HASHES.deterministic,
        checksumType: 'sha256',
      },
    });
    evidence.add = { status: added?.status, body: summarise(added?.body) };
    check('the host added a download for the browser', Number(added?.status) === 200, `HTTP ${added?.status}: ${summarise(added?.body).slice(0, 160)}`);

    const id = asObject(added?.body)?.added?.[0]?.id;
    check('the engine returned an id for it', typeof id === 'string' && id.length > 0, String(id));

    // 2 — it completes, on its own.
    const done = await waitFor(page, (entry) => entry.id === id && !['downloading', 'queued'].includes(entry.status), 120_000, 'completion');
    evidence.completed = done?.__timeout ? done : { id: done.id, status: done.status, size: done.size, downloaded: done.downloaded, verified: done.verified, connections: done.connections };
    check('the download completed', done?.status === 'completed', `${done?.status ?? 'timeout'} ${done?.error ?? done?.__last ?? ''}`);

    // 3 — the engine verified the checksum it was given, and so does this test.
    check('the engine reports the checksum verified', done?.verified === true, `verified=${done?.verified}`);

    const filePath = join(dir, done.fileName);
    const onDisk = existsSync(filePath) ? statSync(filePath).size : -1;
    evidence.file = { path: filePath, size: onDisk, expected: SIZE };
    check('the file is on disk with the size the engine reported', onDisk === SIZE, `${onDisk} bytes`);

    const hash = sha(readFileSync(filePath));
    evidence.file.sha256 = hash;
    check('the bytes are the bytes', hash === HASHES.deterministic, `${hash.slice(0, 16)}… vs ${HASHES.deterministic.slice(0, 16)}…`);

    // 4 — segmentation, from the server's own record rather than from the engine's
    // word. A fixture that merely honours `Range` proves nothing about whether more
    // than one connection was used.
    //
    // This is a *throttled* file on purpose. The 3 MiB above finishes in a few
    // milliseconds, so "two connections at once" would be a measurement of the
    // scheduler rather than of the engine — the first version of this assertion read
    // 4 distinct ranges and a maximum overlap of 1, which says more about how short
    // each request was than about how many sockets were open.
    const segPath = '/segmented.bin';
    const segAdd = await native(page, {
      cmd: 'request',
      method: 'POST',
      path: '/api/downloads',
      body: {
        url: `${fixture.base}${segPath}`,
        dir,
        connections: 4,
        start: true,
        checksum: HASHES.segmented,
        checksumType: 'sha256',
      },
    });
    const segId = asObject(segAdd?.body)?.added?.[0]?.id;
    check('the engine accepted the segmented file', Number(segAdd?.status) === 200, `HTTP ${segAdd?.status}`);
    const segDone = await waitFor(page, (entry) => entry.id === segId && !['downloading', 'queued'].includes(entry.status), 180_000, 'segmented completion');

    const served = stats.bytes(segPath);
    const starts = stats.starts(segPath);
    const overlap = stats.overlap(segPath);
    evidence.segmentation = {
      requests: stats.requests(segPath).length,
      starts: starts.slice(0, 8),
      overlap,
      served,
      size: SEGMENTED_SIZE,
      status: segDone?.status,
      connections: stats.requests(segPath).filter((entry) => entry.method !== 'HEAD').length,
    };
    check('the segmented download completed', segDone?.status === 'completed', `${segDone?.status}: ${segDone?.error ?? segDone?.__last ?? ''}`);
    check('the engine asked for more than one range', starts.length >= 2, `starts: ${starts.join(', ')}`);
    check('at least two connections were open at once', overlap >= 2, `max overlap ${overlap}`);
    check(
      'the ranges together are the file, not two copies of it',
      served >= SEGMENTED_SIZE && served <= SEGMENTED_SIZE * 1.15,
      `served ${served} for ${SEGMENTED_SIZE}`,
    );

    // 5 — a checksum that does not match fails loudly rather than silently.
    const wrong = await native(page, {
      cmd: 'request',
      method: 'POST',
      path: '/api/downloads',
      body: JSON.stringify({
        url: `${fixture.base}/broken.bin`,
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

    // 6 — the same add, with the body as a *serialised string*: legal JSON on the
    // wire, and it returned 400 with no explanation until this test existed.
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

    // 7 — duplicates. `duplicateCheck` is **off** by default, so a test that added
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

    // 8 — pause, resume and cancel a download that is actually moving, and then
    // check what the *server* saw: a resume that starts again from zero would look
    // identical from the UI and be a bug.
    const slowPath = '/slow.bin?dup=1';
    const moving = await waitFor(
      page,
      (entry) => entry.id === firstId && entry.downloaded > 0 && entry.status === 'downloading',
      60_000,
      'movement',
    );
    check('the slow download started moving', moving?.downloaded > 0, `downloaded=${moving?.downloaded}`);

    const paused = await native(page, { cmd: 'request', method: 'POST', path: `/api/downloads/${firstId}/action`, body: { action: 'pause' } });
    const afterPause = await waitFor(page, (entry) => entry.id === firstId && entry.status === 'paused', 15_000, 'pause');
    check('pause stops it', afterPause?.status === 'paused', `${afterPause?.status ?? 'timeout'}`);

    // A paused socket is not a closed one: this server may keep writing into a
    // buffer the engine has stopped reading, and counting those bytes as "the
    // resume downloaded them" would be a measurement error, not a bug. So the
    // baseline is taken *after* the pause settles, and the comparison is against the
    // bytes the engine says it still needed.
    await sleep(1500);
    const servedAtPause = stats.bytes(slowPath);
    const remaining = Math.max(0, SLOW_SIZE - Number(afterPause?.downloaded ?? 0));
    evidence.pause = {
      status: Number(paused?.status),
      state: afterPause?.status,
      downloadedAtPause: afterPause?.downloaded,
      servedAtPause,
      remaining,
    };

    const resumeMark = Date.now();
    const resumed = await native(page, { cmd: 'request', method: 'POST', path: `/api/downloads/${firstId}/action`, body: { action: 'resume' } });
    const afterResume = await waitFor(page, (entry) => entry.id === firstId && entry.status === 'downloading', 15_000, 'resume');
    evidence.resume = { status: Number(resumed?.status), state: afterResume?.status };
    check('resume starts it again', afterResume?.status === 'downloading', `${afterResume?.status ?? 'timeout'}`);

    // Give the resumed transfer a moment to ask for something, then look at what it
    // asked for. The pause left a partial file; a resume continues from it.
    await sleep(3000);
    const afterResumeRequests = stats.requests(slowPath).filter((entry) => entry.at > resumeMark && entry.method !== 'HEAD');
    const resumedFrom = afterResumeRequests.map((entry) => entry.start);
    const servedAfterResume = stats.bytes(slowPath) - servedAtPause;
    evidence.resumeAftermath = {
      startsAfterResume: resumedFrom.slice(0, 8),
      servedAfterResume,
      remaining,
      size: SLOW_SIZE,
      downloadedAtPause: afterPause?.downloaded,
    };
    check(
      'the resume asked for a range that starts after the beginning',
      resumedFrom.some((offset) => offset > 0),
      `starts after resume: ${resumedFrom.join(', ') || 'none'}`,
    );
    check(
      'and it fetched roughly what was left, not the whole file again',
      servedAfterResume <= remaining * 1.3 + 256 * 1024,
      `served ${servedAfterResume} after the pause for ${remaining} remaining`,
    );

    const canceled = await native(page, { cmd: 'request', method: 'POST', path: `/api/downloads/${firstId}/action`, body: { action: 'cancel' } });
    await sleep(2000);
    const afterCancel = await state(page);
    const stillThere = afterCancel?.downloads?.some((entry) => entry.id === firstId);
    // The manager removes the `.part` file 300 ms after a cancel, on purpose: a
    // cancelled download must not leave a half file in the user's folder.
    // The cancelled download's own partial file, by name. A *failed* download keeps
    // its `.part` on purpose — that is what retry resumes from — so a blanket "no
    // `.part` files" assertion would be wrong for the wrong reason.
    const cancelledPart = join(dir, 'slow.bin.getwort.part');
    const leftovers = existsSync(cancelledPart) ? ['slow.bin.getwort.part'] : [];
    evidence.cancel = { status: Number(canceled?.status), stillThere, leftovers };
    check('cancel removes it from the list', stillThere === false, `still listed: ${stillThere}`);
    check('cancel leaves no partial file behind', leftovers.length === 0, `left behind: ${leftovers.join(', ')}`);

    // 9 — a server that does not support `Range` at all. The engine must fall back
    // to a single stream and still produce the right bytes; a segmented client that
    // assumed 206 would corrupt this file.
    const plainAdd = await native(page, {
      cmd: 'request',
      method: 'POST',
      path: '/api/downloads',
      body: {
        url: `${fixture.base}/plain.bin`,
        dir,
        connections: 4,
        start: true,
        checksum: HASHES.plain,
        checksumType: 'sha256',
      },
    });
    const plainId = asObject(plainAdd?.body)?.added?.[0]?.id;
    check('the engine accepted the no-Range file', Number(plainAdd?.status) === 200, `HTTP ${plainAdd?.status}: ${summarise(plainAdd?.body).slice(0, 160)}`);
    const plainDone = await waitFor(page, (entry) => entry.id === plainId && !['downloading', 'queued'].includes(entry.status), 120_000, 'no-range completion');
    const plainPath = join(dir, plainDone?.fileName ?? 'plain.bin');
    const plainHash = existsSync(plainPath) ? sha(readFileSync(plainPath)) : '';
    evidence.noRange = {
      status: plainDone?.status,
      verified: plainDone?.verified,
      sha256: plainHash,
      rangesAsked: stats.requests('/plain.bin').map((entry) => entry.range),
    };
    check('a server without Range still completes', plainDone?.status === 'completed', `${plainDone?.status}: ${plainDone?.error ?? ''}`);
    check('and its bytes are right', plainHash === HASHES.plain, `${plainHash.slice(0, 16)}… vs ${HASHES.plain.slice(0, 16)}…`);
  } finally {
    fixture.close();
  }
}

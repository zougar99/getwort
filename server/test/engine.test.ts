import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { after, before, describe, it } from 'node:test';
import type { AddressInfo } from 'node:net';
import { Manager } from '../src/manager.js';
import { Store } from '../src/store.js';
import { defaultSettings } from '../src/config.js';
import { planSegments } from '../src/job.js';
import type { Settings } from '../src/types.js';

interface TestServerOptions {
  body: Buffer;
  ranges?: boolean;
  status?: number;
  /** Write in small slices so a download is slow enough to pause. */
  throttleMs?: number;
  /** Close the socket halfway through the first response. */
  dropOnce?: boolean;
}

interface TestServer {
  url: string;
  requests: string[];
  close(): Promise<void>;
}

async function startTestServer(options: TestServerOptions): Promise<TestServer> {
  const requests: string[] = [];
  let dropped = false;
  const server = http.createServer((req, res) => {
    requests.push(String(req.headers.range ?? 'none'));
    if (options.status && options.status >= 400) {
      res.writeHead(options.status, { 'Content-Type': 'text/plain' });
      res.end('nope');
      return;
    }
    const body = options.body;
    if (options.ranges === false) {
      res.writeHead(200, { 'Content-Length': body.length, 'Content-Type': 'application/octet-stream' });
      res.end(body);
      return;
    }
    const match = /bytes=(\d+)-(\d*)/.exec(String(req.headers.range ?? ''));
    if (!match) {
      res.writeHead(200, { 'Content-Length': body.length, 'Content-Type': 'application/octet-stream' });
      res.end(body);
      return;
    }
    const start = Number(match[1]);
    const end = match[2] ? Math.min(Number(match[2]), body.length - 1) : body.length - 1;
    const slice = body.subarray(start, end + 1);
    res.writeHead(206, {
      'Content-Type': 'application/octet-stream',
      'Content-Length': slice.length,
      'Content-Range': `bytes ${start}-${end}/${body.length}`,
      'Accept-Ranges': 'bytes',
      ETag: '"getwort-test"',
    });

    if (options.dropOnce && !dropped) {
      dropped = true;
      res.write(slice.subarray(0, Math.floor(slice.length / 2)));
      setTimeout(() => res.destroy(), 20);
      return;
    }

    if (options.throttleMs) {
      let offset = 0;
      const step = 32 * 1024;
      const write = () => {
        if (res.destroyed) return;
        if (offset >= slice.length) {
          res.end();
          return;
        }
        res.write(slice.subarray(offset, offset + step));
        offset += step;
        setTimeout(write, options.throttleMs);
      };
      write();
      return;
    }

    res.end(slice);
  });

  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address() as AddressInfo;
  return {
    url: `http://127.0.0.1:${port}/file.bin`,
    requests,
    close: () => new Promise<void>((resolve, reject) => server.close((err) => (err ? reject(err) : resolve()))),
  };
}

const tempDirs: string[] = [];

function createManager(settings: Partial<Settings> = {}): { manager: Manager; dir: string } {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'getwort-test-'));
  tempDirs.push(dir);
  const store = new Store(path.join(dir, 'data'));
  store.settings = {
    ...defaultSettings(),
    downloadDir: path.join(dir, 'downloads'),
    maxConcurrent: 2,
    connections: 4,
    speedLimit: 0,
    ...settings,
  };
  store.downloads = [];
  const manager = new Manager(store);
  manager.init();
  return { manager, dir };
}

async function waitFor(predicate: () => boolean, timeoutMs = 20_000, label = 'condition'): Promise<void> {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (predicate()) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error(`Timed out waiting for ${label}`);
}

const sha256 = (buffer: Buffer) => crypto.createHash('sha256').update(buffer).digest('hex');

after(async () => {
  await Promise.all(tempDirs.map((dir) => fsp.rm(dir, { recursive: true, force: true })));
});

describe('segment planning', () => {
  it('splits large files evenly across connections', () => {
    const segments = planSegments(8 * 1024 * 1024, 8, true);
    assert.equal(segments.length, 8);
    assert.equal(segments[0]!.start, 0);
    assert.equal(segments[0]!.end, 1024 * 1024);
    assert.equal(segments.at(-1)!.end, 8 * 1024 * 1024);
    assert.equal(segments.reduce((sum, s) => sum + (s.end - s.start), 0), 8 * 1024 * 1024);
  });

  it('uses one connection for small files and for servers without ranges', () => {
    assert.equal(planSegments(100 * 1024, 8, true).length, 1);
    assert.equal(planSegments(8 * 1024 * 1024, 8, false).length, 1);
  });
});

describe('download engine', () => {
  it('downloads over several connections and verifies the checksum', async () => {
    const body = crypto.randomBytes(3 * 1024 * 1024 + 1234);
    const server = await startTestServer({ body });
    const { manager } = createManager();
    try {
      const download = manager.add({ url: server.url, connections: 4, checksum: sha256(body) });
      await waitFor(() => manager.get(download.id)?.status === 'completed', 20_000, 'completion');

      const finished = manager.get(download.id)!;
      assert.equal(finished.downloaded, body.length);
      assert.equal(finished.segments.length, 4);
      assert.equal(finished.verified, true);
      assert.equal(finished.resumable, true);
      assert.deepEqual(await fsp.readFile(finished.filePath), body);
      assert.equal(fs.existsSync(finished.partPath), false, 'part file should be renamed away');
    } finally {
      manager.shutdown();
      await server.close();
    }
  });

  it('falls back to a single stream when the server ignores ranges', async () => {
    const body = crypto.randomBytes(512 * 1024);
    const server = await startTestServer({ body, ranges: false });
    const { manager } = createManager();
    try {
      const download = manager.add({ url: server.url, connections: 8 });
      await waitFor(() => manager.get(download.id)?.status === 'completed', 20_000, 'completion');
      const finished = manager.get(download.id)!;
      assert.equal(finished.resumable, false);
      assert.equal(finished.segments.length, 1);
      assert.deepEqual(await fsp.readFile(finished.filePath), body);
    } finally {
      manager.shutdown();
      await server.close();
    }
  });

  it('pauses and resumes without losing bytes', async () => {
    const body = crypto.randomBytes(3 * 1024 * 1024);
    const server = await startTestServer({ body, throttleMs: 8 });
    const { manager } = createManager({ maxConcurrent: 2 });
    try {
      const download = manager.add({ url: server.url, connections: 4, checksum: sha256(body) });
      await waitFor(() => (manager.get(download.id)?.downloaded ?? 0) > 300 * 1024, 20_000, 'progress');

      manager.pause(download.id);
      await waitFor(() => manager.get(download.id)?.status === 'paused', 10_000, 'pause');
      await new Promise((resolve) => setTimeout(resolve, 300));
      const pausedBytes = manager.get(download.id)!.downloaded;
      assert.ok(pausedBytes > 0, 'some bytes should survive a pause');
      await new Promise((resolve) => setTimeout(resolve, 400));
      assert.equal(manager.get(download.id)!.downloaded, pausedBytes, 'no bytes move while paused');

      manager.resume(download.id);
      await waitFor(() => manager.get(download.id)?.status === 'completed', 30_000, 'completion after resume');
      const finished = manager.get(download.id)!;
      assert.equal(finished.verified, true);
      assert.equal(finished.downloaded, body.length);
      assert.deepEqual(await fsp.readFile(finished.filePath), body);
      assert.ok(
        server.requests.some((range) => !range.startsWith('bytes=0-')),
        'a resumed download should ask for a later range',
      );
    } finally {
      manager.shutdown();
      await server.close();
    }
  });

  it('retries a dropped connection instead of starting over', async () => {
    const body = crypto.randomBytes(1024 * 1024);
    const server = await startTestServer({ body, dropOnce: true });
    const { manager } = createManager();
    try {
      const download = manager.add({ url: server.url, connections: 2 });
      await waitFor(() => manager.get(download.id)?.status === 'completed', 30_000, 'completion after retry');
      assert.deepEqual(await fsp.readFile(manager.get(download.id)!.filePath), body);
    } finally {
      manager.shutdown();
      await server.close();
    }
  });

  it('marks a 404 as failed with a readable message', async () => {
    const server = await startTestServer({ body: Buffer.alloc(10), status: 404 });
    const { manager } = createManager();
    try {
      const download = manager.add({ url: server.url });
      await waitFor(() => manager.get(download.id)?.status === 'failed', 15_000, 'failure');
      const finished = manager.get(download.id)!;
      assert.match(finished.error ?? '', /404/);
    } finally {
      manager.shutdown();
      await server.close();
    }
  });

  it('keeps a queue when the concurrency limit is reached', async () => {
    const body = crypto.randomBytes(4 * 1024 * 1024);
    const server = await startTestServer({ body, throttleMs: 25 });
    const { manager } = createManager({ maxConcurrent: 1 });
    try {
      const first = manager.add({ url: `${server.url}?a`, connections: 2 });
      const second = manager.add({ url: `${server.url}?b`, connections: 2 });
      await waitFor(() => manager.get(first.id)?.status === 'downloading', 15_000, 'first start');
      assert.equal(manager.get(second.id)?.status, 'queued', 'the second download waits its turn');
      assert.equal(manager.stats().active, 1);
      manager.pause(first.id);
      await waitFor(() => manager.get(second.id)?.status === 'downloading', 15_000, 'second start');
      manager.pauseAll();
    } finally {
      manager.shutdown();
      await server.close();
    }
  });
});

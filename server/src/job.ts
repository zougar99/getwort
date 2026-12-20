import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { createHash } from 'node:crypto';
import type { Agent } from 'node:http';
import type { DownloadRecord, Segment, Settings } from './types.js';
import { createAgent, request, USER_AGENT } from './net.js';
import { probe, httpStatusMessage } from './probe.js';
import { RateLimiter } from './ratelimit.js';
import { clamp, describeError, sanitizeFileName, sleep, uniquePath } from './util.js';

export interface JobHost {
  settings: Settings;
  globalLimiter: RateLimiter;
  onStatus(job: DownloadJob): void;
  onProgress(job: DownloadJob): void;
  onComplete(job: DownloadJob): void;
  onPersist(): void;
}

const MIN_SEGMENT = 512 * 1024;
const MAX_RETRIES = 8;

/** Split a file into balanced byte ranges, one per connection. */
export function planSegments(size: number, connections: number, resumable: boolean): Segment[] {
  if (size <= 0) return [{ start: 0, end: 0, pos: 0 }];
  if (!resumable) return [{ start: 0, end: size, pos: 0 }];
  const bySize = Math.floor(size / MIN_SEGMENT);
  const count = clamp(Math.min(connections, bySize || 1), 1, 32);
  const chunk = Math.floor(size / count);
  const segments: Segment[] = [];
  for (let i = 0; i < count; i += 1) {
    const start = i * chunk;
    const end = i === count - 1 ? size : start + chunk;
    segments.push({ start, end, pos: start });
  }
  return segments;
}

/**
 * One download. Owns its file handle, worker connections and segment state.
 * A finished job writes into `<name>.getwort.part` and is renamed atomically,
 * so a crash can never leave a half-file under the final name.
 */
export class DownloadJob {
  readonly record: DownloadRecord;
  private readonly host: JobHost;
  private handle: fsp.FileHandle | null = null;
  private controllers = new Set<AbortController>();
  private aborter = new AbortController();
  private agent: Agent | null = null;
  private stopped = false;
  private stopReason: 'pause' | 'cancel' | null = null;
  private lastReport = 0;
  running = false;

  constructor(record: DownloadRecord, host: JobHost) {
    this.record = record;
    this.host = host;
  }

  get progress(): number {
    const rec = this.record;
    if (rec.size > 0) return clamp(rec.downloaded / rec.size, 0, 1);
    return 0;
  }

  async start(): Promise<void> {
    if (this.running) return;
    this.running = true;
    this.stopped = false;
    this.stopReason = null;
    this.aborter = new AbortController();
    const rec = this.record;
    rec.status = 'probing';
    rec.error = undefined;
    rec.speed = 0;
    rec.startedAt ??= Date.now();
    rec.attempts += 1;
    this.host.onStatus(this);

    try {
      await this.prepare();
      rec.status = 'downloading';
      this.host.onStatus(this);

      await this.openFile();
      const url = rec.finalUrl ?? rec.url;
      this.agent = createAgent(new URL(url).protocol, rec.connections);

      await Promise.all(rec.segments.map((segment) => this.runSegment(segment)));

      if (this.stopped) return;
      await this.finish();
    } catch (err) {
      if (!this.stopReason) {
        rec.status = 'failed';
        rec.error = describeError(err);
        rec.speed = 0;
        rec.eta = null;
        this.host.onStatus(this);
      }
    } finally {
      await this.closeFile();
      this.agent?.destroy();
      this.agent = null;
      rec.activeConnections = 0;
      rec.speed = 0;
      this.running = false;
      if (this.stopReason === 'pause') {
        rec.status = 'paused';
        rec.eta = null;
        this.host.onStatus(this);
      }
      this.host.onPersist();
    }
  }

  /** Probe the URL, pick a destination name and plan the byte ranges. */
  private async prepare(): Promise<void> {
    const rec = this.record;
    if (!rec.finalUrl) {
      const info = await probe(rec.url, rec.headers ?? {}, this.aborter.signal);

      rec.finalUrl = info.finalUrl;
      if (info.size > 0) rec.size = info.size;
      rec.resumable = info.resumable;
      rec.etag = info.etag;
      rec.lastModified = info.lastModified;
      rec.contentType = info.contentType;

      const isFresh = rec.segments.length === 0 || rec.segments.every((s) => s.pos === 0);
      if (isFresh && rec.autoNamed) {
        const suggested = info.disposition || rec.fileName || info.urlName || 'download';
        const { fileName, filePath } = uniquePath(rec.dir, sanitizeFileName(suggested));
        rec.fileName = fileName;
        rec.filePath = filePath;
        rec.partPath = `${filePath}.getwort.part`;
        rec.autoNamed = false;
      }
    }

    if (rec.segments.length === 0) {
      rec.segments = planSegments(rec.size, rec.connections, rec.resumable);
    }
    // Never trust stored progress beyond the real file size.
    if (rec.size > 0) {
      for (const s of rec.segments) s.pos = clamp(s.pos, s.start, s.end);
    }
    rec.downloaded = rec.segments.reduce((sum, s) => sum + Math.max(0, s.pos - s.start), 0);
  }

  private async openFile(): Promise<void> {
    const rec = this.record;
    await fsp.mkdir(rec.dir, { recursive: true });
    const resuming = rec.segments.some((s) => s.pos > s.start) || fs.existsSync(rec.partPath);
    this.handle = await fsp.open(rec.partPath, resuming ? 'r+' : 'w+');
    if (rec.size > 0) {
      const stat = await this.handle.stat();
      if (stat.size !== rec.size) await this.handle.truncate(rec.size);
    }
  }

  private async closeFile(): Promise<void> {
    if (!this.handle) return;
    const handle = this.handle;
    this.handle = null;
    try {
      await handle.sync().catch(() => undefined);
      await handle.close();
    } catch {
      /* already closed */
    }
  }

  /** Download a single byte range, retrying with exponential backoff. */
  private async runSegment(segment: Segment): Promise<void> {
    const rec = this.record;
    let failures = 0;

    while (!this.stopped) {
      if (segment.end > 0 && segment.pos >= segment.end) return;

      const ctrl = new AbortController();
      const onAbort = () => ctrl.abort();
      this.aborter.signal.addEventListener('abort', onAbort, { once: true });
      this.controllers.add(ctrl);
      rec.activeConnections = this.controllers.size;
      let progressed = 0;

      try {
        const url = rec.finalUrl ?? rec.url;
        const headers: Record<string, string> = {
          'User-Agent': USER_AGENT,
          Accept: '*/*',
          'Accept-Encoding': 'identity',
          ...(rec.headers ?? {}),
        };
        if (segment.end > 0) {
          headers.Range = `bytes=${segment.pos}-${segment.end - 1}`;
          // If-Range makes the server fail the range instead of mixing two
          // versions of the file when it changed since the probe.
          if (rec.etag && rec.resumable) headers['If-Range'] = rec.etag;
        } else if (segment.pos > 0) {
          headers.Range = `bytes=${segment.pos}-`;
        }

        const { res, url: finalUrl } = await request(url, {
          headers,
          signal: ctrl.signal,
          agent: this.agent ?? undefined,
          timeoutMs: 45_000,
        });
        rec.finalUrl = finalUrl;

        const status = res.statusCode ?? 0;
        if (status === 200 && segment.pos > 0) {
          res.destroy();
          throw new Error('The server did not honour the resume request — restart the download');
        }
        if (status === 416) {
          res.destroy();
          if (segment.pos >= segment.end) return;
          throw new Error('The requested byte range is not available');
        }
        if (status !== 206 && !(status === 200 && segment.pos === 0)) {
          res.destroy();
          throw new Error(httpStatusMessage(status));
        }

        for await (const chunk of res) {
          if (this.stopped) {
            res.destroy();
            break;
          }
          const buf = chunk as Buffer;
          if (buf.length === 0) continue;

          let slice = buf;
          if (segment.end > 0 && segment.pos + buf.length > segment.end) {
            slice = buf.subarray(0, segment.end - segment.pos);
          }
          await this.host.globalLimiter.consume(slice.length);
          await this.write(segment, slice);
          progressed += slice.length;
          rec.downloaded += slice.length;
          this.report(false);

          if (segment.end > 0 && segment.pos >= segment.end) {
            res.destroy();
            break;
          }
        }

        if (segment.end === 0) {
          // Unknown length: the end of the stream is the end of the file.
          segment.end = segment.pos;
          rec.size = segment.pos;
          rec.downloaded = segment.pos;
        }
        if (segment.end > 0 && segment.pos >= segment.end) return;
        if (this.stopped) return;
        throw new Error('The connection closed before the download finished');
      } catch (err) {
        if (this.stopped) return;
        failures = progressed > 0 ? 1 : failures + 1;
        if (failures > MAX_RETRIES) throw err;
        await sleep(Math.min(500 * 2 ** failures, 15_000) + Math.random() * 250);
      } finally {
        this.controllers.delete(ctrl);
        this.aborter.signal.removeEventListener('abort', onAbort);
        rec.activeConnections = this.controllers.size;
      }
    }
  }

  private async write(segment: Segment, buf: Buffer): Promise<void> {
    if (!this.handle) throw new Error('The destination file is not open');
    await this.handle.write(buf, 0, buf.length, segment.pos);
    segment.pos += buf.length;
  }

  private report(force: boolean): void {
    const now = Date.now();
    if (!force && now - this.lastReport < 250) return;
    this.lastReport = now;
    this.host.onProgress(this);
  }

  private async finish(): Promise<void> {
    const rec = this.record;
    for (const segment of rec.segments) {
      if (segment.end > 0 && segment.pos < segment.end) {
        throw new Error('The download finished with missing bytes — press retry');
      }
    }
    rec.downloaded = rec.size || rec.downloaded;
    await this.closeFile();

    if (rec.checksum) await this.verifyChecksum();

    try {
      await fsp.rename(rec.partPath, rec.filePath);
    } catch (err) {
      // Windows refuses to rename onto an existing file.
      if ((err as NodeJS.ErrnoException).code === 'EEXIST' || (err as NodeJS.ErrnoException).code === 'EPERM') {
        await fsp.rm(rec.filePath, { force: true });
        await fsp.rename(rec.partPath, rec.filePath);
      } else {
        throw err;
      }
    }

    rec.status = 'completed';
    rec.completedAt = Date.now();
    rec.downloaded = rec.size;
    rec.eta = 0;
    rec.speed = 0;
    rec.activeConnections = 0;
    rec.error = undefined;
    this.host.onComplete(this);
  }

  private async verifyChecksum(): Promise<void> {
    const rec = this.record;
    const algo = rec.checksumType ?? 'sha256';
    const hash = createHash(algo);
    await new Promise<void>((resolve, reject) => {
      const stream = fs.createReadStream(rec.partPath);
      stream.on('data', (chunk) => hash.update(chunk));
      stream.on('error', reject);
      stream.on('end', resolve);
    });
    const actual = hash.digest('hex').toLowerCase();
    const expected = rec.checksum!.trim().toLowerCase();
    rec.verified = actual === expected;
    if (!rec.verified) {
      throw new Error(`Checksum mismatch — expected ${expected.slice(0, 12)}…, got ${actual.slice(0, 12)}…`);
    }
  }

  /** Cooperative pause: stop workers, flush the part file, keep the state. */
  pause(): void {
    if (!this.running) return;
    this.stopped = true;
    this.stopReason = 'pause';
    this.aborter.abort();
    this.controllers.forEach((c) => c.abort());
    this.record.speed = 0;
    this.record.eta = null;
    this.report(true);
  }

  /** Hard stop before deleting the entry. */
  cancel(): void {
    this.stopped = true;
    this.stopReason = 'cancel';
    this.aborter.abort();
    this.controllers.forEach((c) => c.abort());
  }

  /** Remove the partial file (used by cancel/delete). */
  async removePartFile(): Promise<void> {
    await fsp.rm(this.record.partPath, { force: true }).catch(() => undefined);
  }

  suggestedPath(): string {
    return path.join(this.record.dir, this.record.fileName);
  }
}

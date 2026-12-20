import { EventEmitter } from 'node:events';
import { spawn } from 'node:child_process';
import path from 'node:path';
import type { DownloadRecord, ServerEvent, Settings, Stats } from './types.js';
import { DownloadJob, type JobHost } from './job.js';
import { RateLimiter } from './ratelimit.js';
import { Store } from './store.js';
import { diskSpace, systemInfo } from './config.js';
import { clamp, fileNameFromUrl, newId, sanitizeFileName, uniquePath } from './util.js';

export interface AddDownloadInput {
  url: string;
  dir?: string;
  fileName?: string;
  connections?: number;
  checksum?: string;
  checksumType?: 'sha256' | 'sha1' | 'md5';
  headers?: Record<string, string>;
  /** false = add to the queue but do not start it yet. */
  start?: boolean;
}

export interface ManagerOptions {
  desktop?: boolean;
}

const ACTIVE: DownloadRecord['status'][] = ['probing', 'downloading'];

/**
 * Fire-and-forget launcher. A missing handler (a headless Linux box without
 * xdg-open, for instance) must never take the whole engine down, so spawn
 * errors fall through to the next candidate and are otherwise ignored.
 */
interface Launcher {
  command: string;
  args: string[];
}

function runDetached(candidates: Launcher[]): void {
  const opts = { detached: true, stdio: 'ignore' as const, windowsHide: true };
  let index = 0;
  const attempt = (): void => {
    const next = candidates[index];
    index += 1;
    if (!next) return;
    try {
      const child = spawn(next.command, next.args, opts);
      child.on('error', attempt);
      child.unref();
    } catch {
      attempt();
    }
  };
  attempt();
}

/** Open a file or folder with the OS default handler. */
export function openExternal(target: string): void {
  if (process.platform === 'win32') {
    runDetached([{ command: 'cmd', args: ['/c', 'start', '', target] }]);
  } else if (process.platform === 'darwin') {
    runDetached([{ command: 'open', args: [target] }]);
  } else {
    runDetached([
      { command: 'xdg-open', args: [target] },
      { command: 'gio', args: ['open', target] },
    ]);
  }
}

/** Show a file in Explorer / Nautilus / Finder. */
export function revealInFolder(target: string): void {
  if (process.platform === 'win32') {
    runDetached([{ command: 'explorer.exe', args: [`/select,${target}`] }]);
  } else if (process.platform === 'darwin') {
    runDetached([{ command: 'open', args: ['-R', target] }]);
  } else {
    const folder = path.dirname(target);
    runDetached([
      { command: 'xdg-open', args: [folder] },
      { command: 'gio', args: ['open', folder] },
    ]);
  }
}

export class Manager implements JobHost {
  readonly store: Store;
  settings: Settings;
  globalLimiter: RateLimiter;
  readonly desktop: boolean;
  private jobs = new Map<string, DownloadJob>();
  private records = new Map<string, DownloadRecord>();
  private emitter = new EventEmitter();
  private timer: NodeJS.Timeout | null = null;
  private speedSamples = new Map<string, { bytes: number; at: number }>();
  private lastEmit = new Map<string, number>();

  constructor(store: Store, options: ManagerOptions = {}) {
    this.store = store;
    this.settings = store.settings;
    this.desktop = options.desktop ?? false;
    this.globalLimiter = new RateLimiter(this.settings.speedLimit);
  }

  // ---------------------------------------------------------------- lifecycle

  init(): void {
    for (const record of this.store.downloads) {
      // Anything that was mid-flight when the app died is no longer running.
      if (ACTIVE.includes(record.status) || record.status === 'queued') {
        record.status = this.settings.autoResume ? 'queued' : 'paused';
      }
      record.speed = 0;
      record.activeConnections = 0;
      record.eta = null;
      this.records.set(record.id, record);
    }
    this.timer = setInterval(() => this.tick(), 500);
    this.timer.unref?.();
    this.tick();
  }

  shutdown(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
    for (const job of this.jobs.values()) job.pause();
    this.store.flush();
  }

  // ------------------------------------------------------------------- events

  on(event: 'event', listener: (event: ServerEvent) => void): () => void {
    this.emitter.on(event, listener);
    return () => this.emitter.off(event, listener);
  }

  private emit(event: ServerEvent): void {
    this.emitter.emit('event', event);
  }

  /** Push a toast to every connected UI (used by the desktop shell). */
  notify(message: string, level: 'info' | 'success' | 'error' = 'info'): void {
    this.emit({ type: 'toast', level, message });
  }

  private emitDownload(record: DownloadRecord, reason?: string): void {
    this.emit({ type: 'download', download: this.serialize(record), reason });
  }

  serialize(record: DownloadRecord): DownloadRecord {
    return {
      ...record,
      segments: record.segments.map((s) => ({ ...s })),
      headers: record.headers ? { ...record.headers } : undefined,
    };
  }

  // ------------------------------------------------------------------- reads

  list(): DownloadRecord[] {
    return [...this.records.values()]
      .sort((a, b) => b.createdAt - a.createdAt)
      .map((r) => this.serialize(r));
  }

  get(id: string): DownloadRecord | undefined {
    const record = this.records.get(id);
    return record ? this.serialize(record) : undefined;
  }

  stats(): Stats {
    const records = [...this.records.values()];
    const active = records.filter((r) => ACTIVE.includes(r.status));
    return {
      total: records.length,
      active: active.length,
      queued: records.filter((r) => r.status === 'queued').length,
      completed: records.filter((r) => r.status === 'completed').length,
      failed: records.filter((r) => r.status === 'failed').length,
      paused: records.filter((r) => r.status === 'paused').length,
      totalDownloaded: records.reduce((sum, r) => sum + (r.status === 'completed' ? r.size : r.downloaded), 0),
      currentSpeed: active.reduce((sum, r) => sum + r.speed, 0),
    };
  }

  system() {
    return systemInfo(this.store.dataDir, this.settings, this.desktop);
  }

  // ------------------------------------------------------------------- write

  add(input: AddDownloadInput): DownloadRecord {
    let url: string;
    try {
      const parsed = new URL(input.url.trim());
      if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
        throw new Error('Only http:// and https:// links are supported');
      }
      url = parsed.toString();
    } catch {
      throw new Error(`Invalid link: ${input.url}`);
    }

    const dir = path.resolve(input.dir?.trim() || this.settings.downloadDir);
    const autoNamed = !input.fileName?.trim();
    const requestedName = autoNamed ? fileNameFromUrl(url) || 'download' : sanitizeFileName(input.fileName!);
    const { fileName, filePath } = uniquePath(dir, requestedName);
    const connections = clamp(input.connections ?? this.settings.connections, 1, 32);

    const record: DownloadRecord = {
      id: newId(),
      url,
      fileName,
      dir,
      filePath,
      partPath: `${filePath}.getwort.part`,
      size: 0,
      downloaded: 0,
      status: input.start === false ? 'paused' : 'queued',
      createdAt: Date.now(),
      speed: 0,
      eta: null,
      connections,
      activeConnections: 0,
      resumable: false,
      attempts: 0,
      segments: [],
      checksum: input.checksum?.trim() || undefined,
      checksumType: input.checksum ? input.checksumType ?? 'sha256' : undefined,
      headers: input.headers,
      autoNamed,
      manualStart: input.start === false,
    };

    this.records.set(record.id, record);
    this.store.downloads = [...this.records.values()];
    this.store.save(true);
    this.emitDownload(record, 'added');
    this.tick();
    return this.serialize(record);
  }

  addMany(inputs: AddDownloadInput[]): { added: DownloadRecord[]; errors: { url: string; error: string }[] } {
    const added: DownloadRecord[] = [];
    const errors: { url: string; error: string }[] = [];
    for (const input of inputs) {
      try {
        added.push(this.add(input));
      } catch (err) {
        errors.push({ url: input.url, error: (err as Error).message });
      }
    }
    return { added, errors };
  }

  private ensureJob(record: DownloadRecord): DownloadJob {
    let job = this.jobs.get(record.id);
    if (!job || !job.running) {
      job = new DownloadJob(record, this);
      this.jobs.set(record.id, job);
    }
    return job;
  }

  startDownload(id: string): DownloadRecord {
    const record = this.records.get(id);
    if (!record) throw new Error('Download not found');
    if (record.status === 'completed') throw new Error('This download is already complete');
    record.manualStart = false;
    if (!ACTIVE.includes(record.status)) record.status = 'queued';
    this.emitDownload(record, 'queued');
    this.tick();
    return this.serialize(record);
  }

  pause(id: string): DownloadRecord {
    const record = this.records.get(id);
    if (!record) throw new Error('Download not found');
    if (record.status === 'queued') {
      record.status = 'paused';
      this.emitDownload(record, 'paused');
      this.persist();
      return this.serialize(record);
    }
    const job = this.jobs.get(id);
    if (job) {
      job.pause();
      record.status = 'paused';
      record.activeConnections = 0;
      record.speed = 0;
      record.eta = null;
      this.emitDownload(record, 'paused');
      this.persist();
    }
    return this.serialize(record);
  }

  resume(id: string): DownloadRecord {
    const record = this.records.get(id);
    if (!record) throw new Error('Download not found');
    if (record.status === 'completed') return this.serialize(record);
    record.error = undefined;
    record.status = 'queued';
    record.manualStart = false;
    this.emitDownload(record, 'resumed');
    this.tick();
    return this.serialize(record);
  }

  retry(id: string): DownloadRecord {
    const record = this.records.get(id);
    if (!record) throw new Error('Download not found');
    if (record.attempts > 0) {
      // A retry after a failure or an interrupted file starts from scratch only
      // when the server cannot resume; otherwise the segments are reused.
      record.error = undefined;
      record.downloaded = record.segments.reduce((sum, s) => sum + Math.max(0, s.pos - s.start), 0);
    }
    record.status = 'queued';
    record.manualStart = false;
    this.emitDownload(record, 'retry');
    this.tick();
    return this.serialize(record);
  }

  private forget(id: string): DownloadRecord | undefined {
    const record = this.records.get(id);
    if (!record) return undefined;
    this.records.delete(id);
    const job = this.jobs.get(id);
    if (job) {
      job.cancel();
      this.jobs.delete(id);
    }
    this.store.downloads = [...this.records.values()];
    this.emit({ type: 'removed', id });
    return record;
  }

  async cancel(id: string): Promise<void> {
    const record = this.forget(id);
    if (record) {
      const job = new DownloadJob(record, this);
      await job.removePartFile();
      this.persist(true);
    }
  }

  async remove(id: string, deleteFile = false): Promise<void> {
    const record = this.forget(id);
    if (!record) return;
    const job = new DownloadJob(record, this);
    await job.removePartFile();
    if (deleteFile && record.status === 'completed') {
      const fs = await import('node:fs/promises');
      await fs.rm(record.filePath, { force: true }).catch(() => undefined);
    }
    this.persist(true);
  }

  pauseAll(): void {
    for (const record of this.records.values()) {
      if (ACTIVE.includes(record.status)) this.pause(record.id);
      else if (record.status === 'queued') {
        record.status = 'paused';
        this.emitDownload(record, 'paused');
      }
    }
    this.persist(true);
  }

  resumeAll(): void {
    for (const record of this.records.values()) {
      if (record.status === 'paused' || record.status === 'failed') {
        record.error = undefined;
        record.status = 'queued';
        this.emitDownload(record, 'resumed');
      }
    }
    this.tick();
  }

  clearCompleted(): void {
    for (const record of [...this.records.values()]) {
      if (record.status === 'completed' || record.status === 'canceled') this.forget(record.id);
    }
    this.persist(true);
  }

  reveal(id: string): void {
    const record = this.records.get(id);
    if (!record) throw new Error('Download not found');
    if (record.status === 'completed') revealInFolder(record.filePath);
    else revealInFolder(record.partPath);
  }

  open(id: string): void {
    const record = this.records.get(id);
    if (!record) throw new Error('Download not found');
    openExternal(record.status === 'completed' ? record.filePath : record.dir);
  }

  updateSettings(patch: Partial<Settings>): Settings {
    const next: Settings = { ...this.settings, ...patch };
    next.maxConcurrent = clamp(Math.round(next.maxConcurrent) || 1, 1, 20);
    next.connections = clamp(Math.round(next.connections) || 1, 1, 32);
    next.speedLimit = Math.max(0, Math.round(next.speedLimit) || 0);
    if (next.downloadDir) {
      try {
        new URL(`file://${next.downloadDir}`);
      } catch {
        /* ignore */
      }
      next.downloadDir = path.resolve(next.downloadDir);
    }
    this.settings = next;
    this.store.settings = next;
    this.globalLimiter.setRate(next.speedLimit);
    this.store.save(true);
    this.emit({ type: 'settings', settings: next });
    return next;
  }

  // -------------------------------------------------------------------- tick

  private tick(): void {
    const active = [...this.records.values()].filter((r) => ACTIVE.includes(r.status));
    const slots = Math.max(0, this.settings.maxConcurrent - active.length);
    if (slots > 0) {
      const queued = [...this.records.values()]
        .filter((r) => r.status === 'queued' && !r.manualStart)
        .sort((a, b) => a.createdAt - b.createdAt)
        .slice(0, slots);
      for (const record of queued) {
        record.status = 'probing';
        this.emitDownload(record, 'started');
        const job = this.ensureJob(record);
        void job.start();
      }
    }

    const now = Date.now();
    for (const record of this.records.values()) {
      const running = ACTIVE.includes(record.status);
      if (!running) {
        this.speedSamples.delete(record.id);
        continue;
      }
      const sample = this.speedSamples.get(record.id);
      if (sample) {
        const dt = (now - sample.at) / 1000;
        if (dt >= 0.2) {
          const instant = Math.max(0, (record.downloaded - sample.bytes) / dt);
          record.speed = sample.bytes === 0 && record.downloaded > 0 ? instant : record.speed * 0.65 + instant * 0.35;
          record.eta = record.size > 0 && record.speed > 1024 ? Math.round((record.size - record.downloaded) / record.speed) : null;
          this.speedSamples.set(record.id, { bytes: record.downloaded, at: now });
        }
      } else {
        this.speedSamples.set(record.id, { bytes: record.downloaded, at: now });
      }
      const last = this.lastEmit.get(record.id) ?? 0;
      if (now - last >= 400) {
        this.lastEmit.set(record.id, now);
        this.emitDownload(record, 'progress');
      }
    }
  }

  // ------------------------------------------------------------- JobHost impl

  onStatus(job: DownloadJob): void {
    this.emitDownload(job.record, 'status');
    this.persist();
  }

  onProgress(job: DownloadJob): void {
    this.emitDownload(job.record, 'progress');
    this.persist();
  }

  onComplete(job: DownloadJob): void {
    const record = job.record;
    this.jobs.delete(record.id);
    this.speedSamples.delete(record.id);
    this.store.downloads = [...this.records.values()];
    this.emitDownload(record, 'completed');
    this.emit({
      type: 'toast',
      level: 'success',
      message: `${record.fileName} finished downloading`,
    });
    this.persist(true);
    this.tick();
  }

  onPersist(): void {
    this.persist();
  }

  private persist(force = false): void {
    this.store.downloads = [...this.records.values()];
    this.store.save(force);
  }

  // -------------------------------------------------------------- extra info

  freeDisk(): { free: number; total: number } {
    return diskSpace(this.settings.downloadDir);
  }
}

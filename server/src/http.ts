import http from 'node:http';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import type { AddressInfo } from 'node:net';
import type { Manager } from './manager.js';
import { openExternal, revealInFolder } from './manager.js';
import { VERSION } from './net.js';
import type { Settings } from './types.js';

const MIME: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.ico': 'image/x-icon',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.txt': 'text/plain; charset=utf-8',
  '.map': 'application/json; charset=utf-8',
};

const STATIC_CSP = [
  "default-src 'self'",
  "img-src 'self' data: blob:",
  "style-src 'self' 'unsafe-inline'",
  "script-src 'self'",
  "connect-src 'self'",
  "font-src 'self' data:",
  "object-src 'none'",
  "base-uri 'self'",
].join('; ');

class HttpError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

export interface AppOptions {
  manager: Manager;
  /** Folder containing the built web client (index.html). */
  webDir?: string | null;
}

function sendJson(res: http.ServerResponse, status: number, data: unknown): void {
  const body = JSON.stringify(data);
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Content-Length': Buffer.byteLength(body),
    'Cache-Control': 'no-store',
  });
  res.end(body);
}

function readBody(req: http.IncomingMessage, limit = 2 * 1024 * 1024): Promise<unknown> {
  return new Promise((resolve, reject) => {
    let size = 0;
    const chunks: Buffer[] = [];
    req.on('data', (chunk: Buffer) => {
      size += chunk.length;
      if (size > limit) {
        reject(new HttpError(413, 'Request body too large'));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on('end', () => {
      if (chunks.length === 0) return resolve({});
      try {
        resolve(JSON.parse(Buffer.concat(chunks).toString('utf8')));
      } catch {
        reject(new HttpError(400, 'Invalid JSON body'));
      }
    });
    req.on('error', reject);
  });
}

function asRecord(value: unknown): Record<string, unknown> {
  return value && typeof value === 'object' ? (value as Record<string, unknown>) : {};
}

function str(value: unknown, max = 2048): string | undefined {
  return typeof value === 'string' && value.trim() ? value.trim().slice(0, max) : undefined;
}

function num(value: unknown): number | undefined {
  const n = typeof value === 'string' ? Number(value) : typeof value === 'number' ? value : NaN;
  return Number.isFinite(n) ? n : undefined;
}

/** List the sub-folders of a directory, for the in-app folder picker. */
async function browse(target?: string): Promise<Record<string, unknown>> {
  if (!target) {
    if (process.platform === 'win32') {
      const drives: { name: string; path: string }[] = [];
      for (let i = 65; i <= 90; i += 1) {
        const letter = String.fromCharCode(i);
        const drive = `${letter}:\\`;
        try {
          await fsp.access(drive);
          drives.push({ name: drive, path: drive });
        } catch {
          /* not mounted */
        }
      }
      return { path: '', parent: null, dirs: drives, roots: drives };
    }
    return { path: '/', parent: null, dirs: await listDirs('/') };
  }
  const dir = path.resolve(target);
  const stat = await fsp.stat(dir).catch(() => null);
  if (!stat || !stat.isDirectory()) throw new HttpError(404, 'Folder not found');
  const parent = path.dirname(dir);
  return {
    path: dir,
    parent: parent === dir ? null : parent,
    dirs: await listDirs(dir),
  };
}

async function listDirs(dir: string): Promise<{ name: string; path: string }[]> {
  const entries = await fsp.readdir(dir, { withFileTypes: true }).catch(() => []);
  return entries
    .filter((e) => e.isDirectory() && !e.name.startsWith('.'))
    .map((e) => ({ name: e.name, path: path.join(dir, e.name) }))
    .sort((a, b) => a.name.localeCompare(b.name))
    .slice(0, 500);
}

export function createApp({ manager, webDir }: AppOptions): http.Server {
  const server = http.createServer((req, res) => {
    const url = new URL(req.url ?? '/', `http://${req.headers.host ?? 'localhost'}`);
    const route = `${req.method} ${url.pathname}`;
    void handle(req, res, url, route, manager, webDir ?? null).catch((err: unknown) => {
      const status = err instanceof HttpError ? err.status : 500;
      const message = err instanceof Error ? err.message : 'Internal error';
      if (status >= 500) console.error('[getwort]', route, message);
      if (!res.headersSent) sendJson(res, status, { error: message });
      else res.end();
    });
  });

  // Allow the desktop shell / long downloads to stay open.
  server.requestTimeout = 0;
  server.headersTimeout = 60_000;
  server.keepAliveTimeout = 65_000;

  return server;
}

async function handle(
  req: http.IncomingMessage,
  res: http.ServerResponse,
  url: URL,
  route: string,
  manager: Manager,
  webDir: string | null,
): Promise<void> {
  const method = req.method ?? 'GET';
  const pathname = url.pathname;

  if (!pathname.startsWith('/api/')) {
    await serveStatic(req, res, pathname, webDir);
    return;
  }

  res.setHeader('Cache-Control', 'no-store');

  // ------------------------------------------------------------- API: events
  if (method === 'GET' && pathname === '/api/events') {
    res.writeHead(200, {
      'Content-Type': 'text/event-stream; charset=utf-8',
      'Cache-Control': 'no-cache, no-transform',
      Connection: 'keep-alive',
      'X-Accel-Buffering': 'no',
    });
    res.write('retry: 2000\n\n');
    const hello = {
      type: 'hello',
      downloads: manager.list(),
      settings: manager.settings,
      system: manager.system(),
    };
    res.write(`data: ${JSON.stringify(hello)}\n\n`);
    const unsubscribe = manager.on('event', (event) => {
      res.write(`data: ${JSON.stringify(event)}\n\n`);
    });
    const heartbeat = setInterval(() => res.write(': ping\n\n'), 15_000);
    heartbeat.unref?.();
    req.on('close', () => {
      clearInterval(heartbeat);
      unsubscribe();
    });
    return;
  }

  if (method === 'GET' && pathname === '/api/health') {
    sendJson(res, 200, { ok: true, name: 'GetWort', version: VERSION });
    return;
  }

  if (method === 'GET' && pathname === '/api/state') {
    sendJson(res, 200, {
      downloads: manager.list(),
      settings: manager.settings,
      system: manager.system(),
      stats: manager.stats(),
    });
    return;
  }

  if (method === 'GET' && pathname === '/api/system') {
    sendJson(res, 200, manager.system());
    return;
  }

  // ---------------------------------------------------------- API: downloads
  if (method === 'GET' && pathname === '/api/downloads') {
    sendJson(res, 200, { downloads: manager.list(), stats: manager.stats() });
    return;
  }

  if (method === 'POST' && pathname === '/api/downloads') {
    const body = asRecord(await readBody(req));
    const start = body.start === false ? false : true;
    const urls = Array.isArray(body.urls)
      ? body.urls.filter((u): u is string => typeof u === 'string')
      : [str(body.url)];
    const list = urls.filter((u): u is string => Boolean(u));
    if (list.length === 0) throw new HttpError(400, 'No URL given');

    const base = {
      dir: str(body.dir, 4096),
      connections: num(body.connections),
      checksum: str(body.checksum, 256),
      checksumType: (body.checksumType === 'md5' || body.checksumType === 'sha1' ? body.checksumType : 'sha256') as
        | 'sha256'
        | 'sha1'
        | 'md5',
      headers: asRecord(body.headers) as Record<string, string>,
      start,
    };
    const single = list.length === 1 ? str(body.fileName, 512) : undefined;
    const { added, errors } = manager.addMany(
      list.map((url, index) => ({ ...base, url, fileName: index === 0 ? single : undefined })),
    );
    if (added.length === 0) {
      throw new HttpError(400, errors[0]?.error ?? 'Could not add the download');
    }
    sendJson(res, 200, { added, errors, downloads: manager.list() });
    return;
  }

  if (method === 'POST' && pathname === '/api/downloads/actions') {
    const body = asRecord(await readBody(req));
    const action = str(body.action);
    if (action === 'pause-all') manager.pauseAll();
    else if (action === 'resume-all') manager.resumeAll();
    else if (action === 'clear-completed') manager.clearCompleted();
    else throw new HttpError(400, 'Unknown action');
    sendJson(res, 200, { ok: true, downloads: manager.list(), stats: manager.stats() });
    return;
  }

  const match = /^\/api\/downloads\/([\w-]+)(\/action)?$/.exec(pathname);
  if (match) {
    const id = match[1] as string;
    if (!manager.get(id) && method !== 'POST') throw new HttpError(404, 'Download not found');

    if (method === 'POST' && match[2]) {
      const body = asRecord(await readBody(req));
      const action = str(body.action);
      let download = null;
      switch (action) {
        case 'pause':
          download = manager.pause(id);
          break;
        case 'resume':
          download = manager.resume(id);
          break;
        case 'retry':
          download = manager.retry(id);
          break;
        case 'start':
          download = manager.startDownload(id);
          break;
        case 'cancel':
          await manager.cancel(id);
          break;
        case 'open':
          manager.open(id);
          break;
        case 'reveal':
          manager.reveal(id);
          break;
        default:
          throw new HttpError(400, 'Unknown action');
      }
      sendJson(res, 200, { ok: true, download });
      return;
    }

    if (method === 'GET') {
      sendJson(res, 200, manager.get(id));
      return;
    }

    if (method === 'DELETE') {
      const deleteFile = url.searchParams.get('file') === '1';
      await manager.remove(id, deleteFile);
      sendJson(res, 200, { ok: true });
      return;
    }
  }

  // ----------------------------------------------------------- API: settings
  if (pathname === '/api/settings') {
    if (method === 'GET') {
      sendJson(res, 200, manager.settings);
      return;
    }
    if (method === 'PATCH' || method === 'POST') {
      const body = asRecord(await readBody(req));
      const patch: Partial<Settings> = {};
      if (typeof body.downloadDir === 'string') patch.downloadDir = body.downloadDir;
      if (num(body.maxConcurrent) !== undefined) patch.maxConcurrent = num(body.maxConcurrent);
      if (num(body.connections) !== undefined) patch.connections = num(body.connections);
      if (num(body.speedLimit) !== undefined) patch.speedLimit = num(body.speedLimit);
      if (typeof body.autoResume === 'boolean') patch.autoResume = body.autoResume;
      if (body.theme === 'dark' || body.theme === 'light' || body.theme === 'system') patch.theme = body.theme;
      if (typeof body.accent === 'string') patch.accent = body.accent as Settings['accent'];
      if (typeof body.notifyOnComplete === 'boolean') patch.notifyOnComplete = body.notifyOnComplete;
      if (typeof body.clipboardWatch === 'boolean') patch.clipboardWatch = body.clipboardWatch;
      if (typeof body.launchAtLogin === 'boolean') patch.launchAtLogin = body.launchAtLogin;
      sendJson(res, 200, manager.updateSettings(patch));
      return;
    }
  }

  if (method === 'GET' && pathname === '/api/browse') {
    sendJson(res, 200, await browse(url.searchParams.get('path') ?? undefined));
    return;
  }

  if (method === 'POST' && pathname === '/api/open') {
    const body = asRecord(await readBody(req));
    const target = str(body.path, 4096);
    if (!target) throw new HttpError(400, 'No path given');
    const resolved = path.resolve(target);
    const exists = await fsp.access(resolved).then(() => true).catch(() => false);
    if (!exists) throw new HttpError(404, 'Path not found');
    if (body.reveal === true) revealInFolder(resolved);
    else openExternal(resolved);
    sendJson(res, 200, { ok: true });
    return;
  }

  throw new HttpError(404, `Unknown endpoint: ${route}`);
}

async function serveStatic(
  req: http.IncomingMessage,
  res: http.ServerResponse,
  pathname: string,
  webDir: string | null,
): Promise<void> {
  if (!webDir) {
    res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' });
    res.end('GetWort API is running. The web client is not built yet — run "npm run build" or use "npm run dev".');
    return;
  }

  let relative = decodeURIComponent(pathname);
  if (relative === '/' || relative === '') relative = '/index.html';
  const filePath = path.join(webDir, relative);
  if (!filePath.startsWith(path.resolve(webDir))) {
    res.writeHead(403);
    res.end('Forbidden');
    return;
  }

  let target = filePath;
  let stat = await fsp.stat(target).catch(() => null);
  if (!stat || stat.isDirectory()) {
    target = path.join(webDir, 'index.html');
    stat = await fsp.stat(target).catch(() => null);
  }
  const isHtml = target.endsWith('.html') || !stat;
  if (stat && !stat.isFile()) {
    res.writeHead(404);
    res.end('Not found');
    return;
  }
  if (!stat) {
    res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' });
    res.end('Not found');
    return;
  }

  const headers: http.OutgoingHttpHeaders = {
    'Content-Type': MIME[path.extname(target).toLowerCase()] ?? 'application/octet-stream',
    'Content-Length': stat.size,
    'Cache-Control': isHtml ? 'no-cache' : 'public, max-age=31536000, immutable',
  };
  if (isHtml) headers['Content-Security-Policy'] = STATIC_CSP;
  res.writeHead(200, headers);
  if (req.method === 'HEAD') {
    res.end();
    return;
  }
  const stream = fs.createReadStream(target);
  stream.pipe(res);
  stream.on('error', () => res.destroy());
}

export function listen(server: http.Server, port: number, host: string): Promise<number> {
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, host, () => {
      const address = server.address() as AddressInfo;
      resolve(address.port);
    });
  });
}

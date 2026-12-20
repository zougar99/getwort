import fs from 'node:fs';
import path from 'node:path';
import { randomUUID } from 'node:crypto';

export const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

/**
 * Windows and Linux both forbid these characters (Windows is the stricter one),
 * so the same sanitizer keeps filenames portable across platforms.
 */
export function sanitizeFileName(name: string, fallback = 'download'): string {
  let clean = path.basename(name.split('?')[0] ?? '').replace(/[\\/:*?"<>|\u0000-\u001f]/g, '_');
  clean = clean.replace(/^\.+/, '').replace(/[. ]+$/, '').trim();
  // Windows reserved device names.
  if (/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\.|$)/i.test(clean)) clean = `_${clean}`;
  if (clean.length > 180) {
    const ext = path.extname(clean).slice(0, 16);
    clean = clean.slice(0, 180 - ext.length) + ext;
  }
  return clean || fallback;
}

/** Pick a free path, appending " (1)", " (2)"… like a browser would. */
export function uniquePath(dir: string, fileName: string): { fileName: string; filePath: string } {
  const ext = path.extname(fileName);
  const base = fileName.slice(0, fileName.length - ext.length);
  let candidate = path.join(dir, fileName);
  let i = 1;
  while (fs.existsSync(candidate) || fs.existsSync(`${candidate}.getwort.part`)) {
    candidate = path.join(dir, `${base} (${i})${ext}`);
    i += 1;
    if (i > 999) break;
  }
  return { fileName: path.basename(candidate), filePath: candidate };
}

export function parseContentRange(value: string | undefined): { start: number; end: number; total: number } | null {
  if (!value) return null;
  const m = /^bytes\s+(\d+)-(\d+)\/(\d+|\*)$/i.exec(value.trim());
  if (!m) return null;
  const total = m[3] === '*' ? -1 : Number(m[3]);
  return { start: Number(m[1]), end: Number(m[2]), total };
}

export function parseContentDisposition(value: string | undefined): string | null {
  if (!value) return null;
  const star = /filename\*\s*=\s*([^;]+)/i.exec(value);
  if (star?.[1]) {
    const raw = star[1].trim().replace(/^["']|["']$/g, '');
    const parts = raw.split("''");
    const encoded = parts.length > 1 ? parts.slice(1).join("''") : raw;
    try {
      return decodeURIComponent(encoded);
    } catch {
      /* fall through to the plain filename */
    }
  }
  const plain = /filename\s*=\s*("([^"]*)"|[^;]+)/i.exec(value);
  if (plain) return (plain[2] ?? plain[1] ?? '').trim().replace(/^["']|["']$/g, '') || null;
  return null;
}

export function fileNameFromUrl(url: string): string | null {
  try {
    const u = new URL(url);
    const last = decodeURIComponent(u.pathname.split('/').filter(Boolean).pop() ?? '');
    if (last) return sanitizeFileName(last);
    return sanitizeFileName(u.hostname.split('.').slice(0, -1).join('.') || 'download');
  } catch {
    return null;
  }
}

export function newId(): string {
  return randomUUID();
}

/** Human friendly error text for the UI. */
export function describeError(err: unknown): string {
  const e = err as NodeJS.ErrnoException & { code?: string };
  if (!e) return 'Unknown error';
  if (e.name === 'AbortError') return 'Aborted';
  const map: Record<string, string> = {
    ENOSPC: 'Not enough disk space',
    EACCES: 'Permission denied',
    EPERM: 'Permission denied',
    ENOENT: 'Folder not found',
    ENOTFOUND: 'Host not found',
    ECONNREFUSED: 'Connection refused',
    ECONNRESET: 'Connection reset by the server',
    ETIMEDOUT: 'Connection timed out',
    EAI_AGAIN: 'DNS lookup failed',
    EHOSTUNREACH: 'Host unreachable',
    ENETUNREACH: 'Network unreachable',
  };
  const known = e.code ? map[e.code] : undefined;
  if (known) return known;
  return e.message || String(err);
}

export function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const i = Math.min(units.length - 1, Math.floor(Math.log(n) / Math.log(1024)));
  const v = n / 1024 ** i;
  return `${v >= 100 || i === 0 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

import type { Download } from './types';
import { fileKind, type FileKind } from './format';

/**
 * Search syntax: a few `key:value` operators plus plain words. Everything is optional:
 *   status:active  type:video  host:github  size:>1gb  size:<200mb  ubuntu
 * Plain words still match the file name and the URL.
 */
export interface ParsedQuery {
  text: string[];
  status: string[];
  kinds: FileKind[];
  hosts: string[];
  sizeMin: number | null;
  sizeMax: number | null;
}

const UNITS: Record<string, number> = {
  b: 1,
  kb: 1024,
  mb: 1024 ** 2,
  gb: 1024 ** 3,
  tb: 1024 ** 4,
};

function parseSize(raw: string): number | null {
  const match = raw.match(/^(\d+(?:\.\d+)?)\s*(b|kb|mb|gb|tb)?$/i);
  if (!match) return null;
  const value = Number(match[1]);
  if (!Number.isFinite(value)) return null;
  return Math.round(value * (UNITS[(match[2] ?? 'b').toLowerCase()] ?? 1));
}

function normalizeStatus(raw: string): string {
  const value = raw.toLowerCase();
  if (value === 'active' || value === 'downloading' || value === 'running') return 'active';
  if (value === 'done' || value === 'complete' || value === 'completed') return 'completed';
  if (value === 'fail' || value === 'failed' || value === 'error') return 'failed';
  if (value === 'pause' || value === 'paused') return 'paused';
  if (value === 'queue' || value === 'queued' || value === 'waiting') return 'queued';
  return value;
}

export function parseQuery(query: string): ParsedQuery {
  const parsed: ParsedQuery = {
    text: [],
    status: [],
    kinds: [],
    hosts: [],
    sizeMin: null,
    sizeMax: null,
  };

  for (const raw of query.trim().split(/\s+/)) {
    if (!raw) continue;
    const separator = raw.indexOf(':');
    if (separator <= 0) {
      parsed.text.push(raw.toLowerCase());
      continue;
    }
    const key = raw.slice(0, separator).toLowerCase();
    const value = raw.slice(separator + 1);
    if (!value) {
      parsed.text.push(raw.toLowerCase());
      continue;
    }

    if (key === 'status' || key === 'is') {
      parsed.status.push(normalizeStatus(value));
      continue;
    }
    if (key === 'type' || key === 'kind') {
      parsed.kinds.push(value.toLowerCase() as FileKind);
      continue;
    }
    if (key === 'host' || key === 'site') {
      parsed.hosts.push(value.toLowerCase().replace(/^www\./, ''));
      continue;
    }
    if (key === 'size') {
      const match = value.match(/^(>=|<=|>|<|=)?(.+)$/);
      const size = match ? parseSize(match[2]) : null;
      if (!match || size === null) {
        parsed.text.push(raw.toLowerCase());
        continue;
      }
      const operator = match[1] ?? '=';
      if (operator === '>' || operator === '>=') parsed.sizeMin = size;
      else if (operator === '<' || operator === '<=') parsed.sizeMax = size;
      else parsed.sizeMin = size;
      continue;
    }

    parsed.text.push(raw.toLowerCase());
  }

  return parsed;
}

function statusMatches(download: Download, wanted: string[]): boolean {
  if (wanted.length === 0) return true;
  return wanted.some((status) => {
    if (status === 'active') return download.status === 'downloading' || download.status === 'probing';
    return download.status === status;
  });
}

export function matchDownload(download: Download, parsed: ParsedQuery): boolean {
  if (!statusMatches(download, parsed.status)) return false;

  if (parsed.kinds.length > 0) {
    const kind = fileKind(download.fileName, download.contentType);
    if (!parsed.kinds.includes(kind)) return false;
  }

  if (parsed.hosts.length > 0) {
    let host = '';
    try {
      host = new URL(download.url).hostname.toLowerCase().replace(/^www\./, '');
    } catch {
      host = download.url.toLowerCase();
    }
    if (!parsed.hosts.some((wanted) => host.includes(wanted))) return false;
  }

  if (parsed.sizeMin !== null || parsed.sizeMax !== null) {
    const size = download.size || download.downloaded;
    if (parsed.sizeMin !== null && size < parsed.sizeMin) return false;
    if (parsed.sizeMax !== null && size > parsed.sizeMax) return false;
  }

  if (parsed.text.length > 0) {
    const haystack = `${download.fileName} ${download.url}`.toLowerCase();
    if (!parsed.text.every((needle) => haystack.includes(needle))) return false;
  }

  return true;
}

/** True when the query uses any `key:value` token (drives the syntax hint). */
export function hasSyntax(query: string): boolean {
  return /\b(status|is|type|kind|host|site|size):/i.test(query);
}

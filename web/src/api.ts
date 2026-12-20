import type { Download, Settings, Stats, StatsReport, SystemInfo } from './types';

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, {
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...(init?.headers ?? {}),
    },
  });
  const text = await res.text();
  let data: unknown = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = { error: text };
    }
  }
  if (!res.ok) {
    const message = (data as { error?: string } | null)?.error ?? `Request failed (${res.status})`;
    throw new Error(message);
  }
  return data as T;
}

export interface AddPayload {
  url?: string;
  urls?: string[];
  dir?: string;
  fileName?: string;
  connections?: number;
  checksum?: string;
  checksumType?: 'sha256' | 'sha1' | 'md5';
  start?: boolean;
  /** Extra sources tried when the first one fails. */
  mirrors?: string[];
  priority?: number;
  limit?: number;
  maxRetries?: number;
}

export interface BrowseResult {
  path: string;
  parent: string | null;
  dirs: { name: string; path: string }[];
}

export const api = {
  stats: () => request<StatsReport>('/api/stats'),

  exportList: () => request<unknown>('/api/downloads/export'),

  importList: (data: string, format: 'getwort' | 'aria2', start = true) =>
    request<{ added: Download[]; errors: { url: string; error: string }[] }>('/api/downloads/import', {
      method: 'POST',
      body: JSON.stringify({ data, format, start }),
    }),

  state: () =>
    request<{ downloads: Download[]; settings: Settings; system: SystemInfo; stats: Stats }>('/api/state'),

  add: (payload: AddPayload) =>
    request<{ added: Download[]; errors: { url: string; error: string }[] }>('/api/downloads', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  action: (id: string, action: string, extra?: Record<string, unknown>) =>
    request<{ ok: true; download: Download | null }>(`/api/downloads/${id}/action`, {
      method: 'POST',
      body: JSON.stringify({ ...extra, action }),
    }),

  remove: (id: string, deleteFile = false) =>
    request<{ ok: true }>(`/api/downloads/${id}${deleteFile ? '?file=1' : ''}`, { method: 'DELETE' }),

  bulk: (action: 'pause-all' | 'resume-all' | 'clear-completed') =>
    request<{ ok: true }>('/api/downloads/actions', {
      method: 'POST',
      body: JSON.stringify({ action }),
    }),

  settings: () => request<Settings>('/api/settings'),

  updateSettings: (patch: Partial<Settings>) =>
    request<{ settings: Settings; system: SystemInfo }>('/api/settings', {
      method: 'PATCH',
      body: JSON.stringify(patch),
    }),

  browse: (path?: string) =>
    request<BrowseResult>(`/api/browse${path ? `?path=${encodeURIComponent(path)}` : ''}`),

  open: (path: string, reveal = false) =>
    request<{ ok: true }>('/api/open', { method: 'POST', body: JSON.stringify({ path, reveal }) }),
};

export const eventsUrl = '/api/events';

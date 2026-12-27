import { engineBase, isDesktopShell, shellCredentialsNow } from './desktop';
import { ipcAvailable, ipcRequest, type IpcMethod } from './ipc';
import type {
  DailyReport,
  Download,
  HistoryReport,
  HostsReport,
  LinkCheck,
  LogLine,
  MissionReport,
  DnaReport,
  DnaEntry,
  NativeInstallReport,
  NativeStatus,
  Pipeline,
  PipelineTemplate,
  PilotRun,
  SecuritySummary,
  Settings,
  Stats,
  StatsReport,
  SystemInfo,
  UpdateReport,
  WebhookResult,
} from './types';

/**
 * Fold the `security` block the engine sends next to `settings` into the
 * settings object the UI already threads everywhere. The values themselves are
 * never on the wire; this is only "is there a token, is a window open".
 */
function mergeSecurity<T extends { settings: Settings; security?: SecuritySummary }>(
  payload: T,
): T {
  return {
    ...payload,
    settings: { ...payload.settings, security: payload.security ?? payload.settings.security },
  };
}

const TOKEN_KEY = 'getwort.token';

/**
 * The token the desktop shell injected, held in memory for the life of the page.
 *
 * It is read synchronously at module load, so the very first request already
 * carries it: the app used to greet its own user with `window.prompt` because the
 * page had no other way to learn a token the shell knew all along (audit S7).
 */
const shellToken = shellCredentialsNow()?.apiToken ?? '';

/** True when this page is the desktop shell, where the token is authoritative. */
const inShell = isDesktopShell();

/** The token from `localStorage` — the plain-browser path, no longer the primary one. */
function storedToken(): string {
  try {
    return localStorage.getItem(TOKEN_KEY) ?? '';
  } catch {
    return '';
  }
}

/** A token the page adopted at runtime — set, rotated or generated in Settings. */
let adoptedToken = '';

/**
 * Use `token` for every later request. Called when the user sets or generates a
 * token in Settings: without it the page would keep presenting the one it started
 * with and the engine would answer 401 to the request that saved it.
 */
export function adoptToken(token: string): void {
  adoptedToken = token.trim();
}

function currentToken(): string {
  return adoptedToken || shellToken || storedToken();
}

function authHeaders(): Record<string, string> {
  const token = currentToken();
  return token ? { Authorization: `Bearer ${token}` } : {};
}

/**
 * Where a request goes: through the shell when it advertises the command, and over
 * loopback HTTP otherwise.
 *
 * The IPC branch deliberately builds no headers at all — the shell holds the token
 * and adds it in process, so a request stops carrying a credential the page could
 * leak. The HTTP branch is the browser tab, the Vite dev server and the smoke
 * tests, unchanged. The event stream is still HTTP and still uses the injected
 * token (`EventSource` cannot send a header); `docs/architecture/DESKTOP-BRIDGE.md`
 * records that as the remaining half.
 */
/**
 * Set once when the shell fails to proxy a request, and never cleared for the life
 * of the page: a shell that cannot answer the first request will not answer the
 * twentieth, and a per-request retry would double every call in a broken app.
 */
let ipcBroken = false;

async function send(path: string, init?: RequestInit) {
  if (ipcAvailable() && !ipcBroken) {
    const method = (init?.method ?? 'GET').toUpperCase() as IpcMethod;
    const body = typeof init?.body === 'string' ? init.body : undefined;
    const reply = await ipcRequest(method, path, body);
    // Status 0 is the shell's own failure (it vanished, or the command threw).
    // Any other status is the engine's answer and is returned as it stands, so a
    // 401 stays a 401 and keeps the error the user should read.
    if (reply.status !== 0) return reply;
    ipcBroken = true;
    console.warn('[getwort] the desktop shell could not proxy a request; using HTTP instead');
  }
  return fetch(engineBase() + path, {
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...authHeaders(),
      ...(init?.headers ?? {}),
    },
  });
}

async function request<T>(path: string, init?: RequestInit, retry = true): Promise<T> {
  const res = await send(path, init);

  if (res.status === 401 && retry) {
    if (inShell) {
      // The shell injected a token and the engine refused it. Asking the user to
      // type one would be a worse guess than saying what happened: the usual
      // cause is an engine whose state.json belongs to another profile or a
      // portable folder that moved.
      throw new Error(
        'The GetWort app could not authenticate to its own engine. Restart the app; if it keeps happening, check that the data folder belongs to this install.',
      );
    }
    // A plain browser tab — the dev path — still asks once and retries.
    const token = window.prompt('This GetWort engine needs its API token:');
    if (token && token.trim()) {
      try {
        localStorage.setItem(TOKEN_KEY, token.trim());
      } catch {
        /* storage may be unavailable */
      }
      return request<T>(path, init, false);
    }
  }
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

export interface VideoFormat {
  id: string;
  ext: string;
  kind: 'video' | 'audio';
  label: string;
  height: number | null;
  fps: number | null;
  filesize: number | null;
  tbr: number | null;
}

export interface VideoInfo {
  title: string;
  uploader: string | null;
  duration: number | null;
  thumbnail: string | null;
  webpageUrl: string;
  formats: VideoFormat[];
}

export interface VideoProbe {
  available: boolean;
  bin: string;
  version?: string;
  info?: VideoInfo;
  error?: string;
}

export interface HfFile {
  path: string;
  size: number;
  sha256: string | null;
  lfs: boolean;
}

export interface HfListing {
  repo: string;
  revision: string;
  host: string;
  gated: boolean;
  file: (HfFile & { url: string | null }) | null;
  files: HfFile[];
}

export interface BrowseResult {
  path: string;
  parent: string | null;
  dirs: { name: string; path: string }[];
}

export const api = {
  stats: () => request<StatsReport>('/api/stats'),

  exportList: () => request<unknown>('/api/downloads/export'),

  logs: () => request<{ logs: LogLine[] }>('/api/logs'),

  update: () => request<UpdateReport>('/api/update'),

  turbo: (minutes: number) =>
    request<{ ok: true; until: number }>('/api/turbo', {
      method: 'POST',
      body: JSON.stringify({ minutes }),
    }),

  hashFile: (path: string, algorithm: 'sha256' | 'sha1' | 'md5') =>
    request<{ path: string; algorithm: string; hash: string }>('/api/tools/hash', {
      method: 'POST',
      body: JSON.stringify({ path, algorithm }),
    }),

  checkLink: (url: string) =>
    request<LinkCheck>('/api/tools/check', { method: 'POST', body: JSON.stringify({ url }) }),

  checkWatchers: () => request<{ ok: true }>('/api/watchers/check', { method: 'POST', body: '{}' }),

  cleanup: () =>
    request<{ ok: true; removed: string[]; bytes: number }>('/api/tools/cleanup', {
      method: 'POST',
      body: JSON.stringify({}),
    }),

  importList: (data: string, format: 'getwort' | 'aria2', start = true) =>
    request<{ added: Download[]; errors: { url: string; error: string }[] }>('/api/downloads/import', {
      method: 'POST',
      body: JSON.stringify({ data, format, start }),
    }),

  state: () =>
    request<{
      downloads: Download[];
      settings: Settings;
      security?: SecuritySummary;
      system: SystemInfo;
      stats: Stats;
    }>('/api/state').then(mergeSecurity),

  // Resolve a video/audio page with yt-dlp, then download it like anything else.
  videoProbe: (url: string) => request<VideoProbe>(`/api/video?url=${encodeURIComponent(url)}`),

  videoAdd: (payload: { url: string; formatId?: string; mode?: 'video' | 'audio'; dir?: string }) =>
    request<{
      download: Download;
      resolved: { formatId: string; fileName: string; page: string; stream: boolean };
    }>(
      '/api/video/add',
      { method: 'POST', body: JSON.stringify(payload) },
    ),

  // Hugging Face: list a repository, then queue one file (with its SHA-256).
  hfFiles: (input: string) =>
    request<HfListing>(`/api/hf?input=${encodeURIComponent(input)}`),

  hfAdd: (payload: { input: string; path?: string; dir?: string }) =>
    request<{
      download: Download;
      resolved: {
        repo: string;
        revision: string;
        path: string;
        url: string;
        size: number | null;
        sha256: string | null;
      };
    }>('/api/hf/add', { method: 'POST', body: JSON.stringify(payload) }),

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

  /**
   * The save dialog's first half: create the download Paused and ask the server
   * for its real size, MIME type, resume support and the free space behind the
   * folder. Nothing starts until `target()` answers it.
   */
  capture: (payload: { url: string; dir?: string; fileName?: string; headers?: Record<string, string> }) =>
    request<{ download: Download; dir: string; free: number; total: number; remembered: string | null }>(
      '/api/capture',
      { method: 'POST', body: JSON.stringify(payload) },
    ),

  /** The answer: folder, name, category, remember it, and whether to start now. */
  target: (
    id: string,
    payload: {
      dir?: string;
      fileName?: string;
      category?: string;
      start?: boolean;
      remember?: boolean;
      note?: string;
    },
  ) =>
    request<{ download: Download; free: number; total: number; downloads: Download[] }>(
      `/api/downloads/${id}/target`,
      { method: 'POST', body: JSON.stringify(payload) },
    ),

  remove: (id: string, deleteFile = false) =>
    request<{ ok: true }>(`/api/downloads/${id}${deleteFile ? '?file=1' : ''}`, { method: 'DELETE' }),

  bulk: (action: 'pause-all' | 'resume-all' | 'clear-completed') =>
    request<{ ok: true }>('/api/downloads/actions', {
      method: 'POST',
      body: JSON.stringify({ action }),
    }),

  // The credential *values* are not on the wire any more (audit S3); `security`
  // says whether they exist, and the desktop shell supplies the values over IPC.
  settings: () =>
    request<{ settings: Settings; security?: SecuritySummary }>('/api/settings').then(
      (payload) => ({ ...payload.settings, security: payload.security }),
    ),

  updateSettings: (patch: Partial<Settings>) =>
    request<{ settings: Settings; security?: SecuritySummary; system: SystemInfo }>(
      '/api/settings',
      {
        method: 'PATCH',
        body: JSON.stringify(patch),
      },
    ).then(mergeSecurity),

  history: () => request<HistoryReport>('/api/history'),

  clearHistory: () => request<{ ok: true }>('/api/history', { method: 'DELETE' }),

  daily: () => request<DailyReport>('/api/stats/daily'),

  testWebhook: () => request<WebhookResult>('/api/webhook/test', { method: 'POST', body: '{}' }),

  hosts: () => request<HostsReport>('/api/hosts'),

  mission: () => request<MissionReport>('/api/mission'),

  dna: () => request<DnaReport>('/api/dna'),

  verifyDna: (id?: string) =>
    request<{ checked: number; entries: DnaEntry[] }>('/api/dna/verify', {
      method: 'POST',
      body: JSON.stringify(id ? { id } : {}),
    }),

  pipelines: () =>
    request<{ pipelines: Pipeline[]; templates: PipelineTemplate[] }>('/api/pipelines'),

  savePipelines: (pipelines: Pipeline[]) =>
    request<{ settings: Settings; system: SystemInfo }>('/api/settings', {
      method: 'PATCH',
      body: JSON.stringify({ pipelines }),
    }),

  runPipeline: (pipelineId: string, downloadId?: string) =>
    request<PilotRun>('/api/pipelines/run', {
      method: 'POST',
      body: JSON.stringify({ pipelineId, downloadId }),
    }),

  pipelineRuns: () => request<{ runs: PilotRun[] }>('/api/pipelines/runs'),

  native: () => request<NativeStatus>('/api/native'),

  installNative: (extensionId: string) =>
    request<NativeInstallReport>('/api/native/install', {
      method: 'POST',
      body: JSON.stringify({ extensionId }),
    }),

  /** Rewrite the manifests this machine has, with the current ids and path. */
  repairNative: () =>
    request<{ repaired: string[] }>('/api/native/repair', { method: 'POST' }),

  forgetHost: (host?: string) =>
    request<{ cleared: number; hosts: HostsReport['hosts'] }>('/api/hosts/forget', {
      method: 'POST',
      body: JSON.stringify(host ? { host } : {}),
    }),

  /** Free space behind a folder, for the save dialog. */
  space: (path: string) => request<{ path: string; free: number; total: number }>(
    `/api/space?path=${encodeURIComponent(path)}`,
  ),

  browse: (path?: string) =>
    request<BrowseResult>(`/api/browse${path ? `?path=${encodeURIComponent(path)}` : ''}`),

  open: (path: string, reveal = false) =>
    request<{ ok: true }>('/api/open', { method: 'POST', body: JSON.stringify({ path, reveal }) }),

  openTarget: (target: 'downloads' | 'data' | 'url' | 'folder', path?: string) =>
    request<{ ok: true }>('/api/open', {
      method: 'POST',
      body: JSON.stringify({ target, path }),
    }),
};

/** EventSource cannot set headers, so the token rides in the query string. */
export function eventsUrl(): string {
  // EventSource cannot set a header, so the token rides in the query. Same order
  // as every other request: the shell's token, then the one a browser was given.
  const token = currentToken();
  const base = engineBase();
  return token
    ? `${base}/api/events?token=${encodeURIComponent(token)}`
    : `${base}/api/events`;
}

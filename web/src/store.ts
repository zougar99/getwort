import { useSyncExternalStore } from 'react';
import { api, type AddPayload } from './api';
import { subscribeEvents, type EventStream } from './stream';
import { configureSounds, playCue } from './sound';
import { formatBytes, formatDuration, formatSpeed } from './format';
import { appIsInBackground, notifyDesktop } from './notify';
import type {
  Approval,
  Download,
  SecuritySummary,
  ServerEvent,
  Settings,
  SystemInfo,
  Toast,
} from './types';

export interface AppState {
  downloads: Download[];
  settings: Settings | null;
  system: SystemInfo | null;
  connected: boolean;
  ready: boolean;
  toasts: Toast[];
  /**
   * Links captured and waiting for "where do you want it?" — one independent
   * id each, newest first. The save dialog shows the head of this list; every
   * entry stays until it is answered or dismissed, so answering one never
   * swallows another.
   */
  captures: Download[];
  /** The file that just landed: drives the "Download complete" dialog. */
  done: Download | null;
  /** SEC-08: actions waiting for the user's one-shot consent. */
  approvals: Approval[];
}

let state: AppState = {
  downloads: [],
  settings: null,
  system: null,
  connected: false,
  ready: false,
  toasts: [],
  captures: [],
  done: null,
  approvals: [],
};

const listeners = new Set<() => void>();
/** Captures the user closed by hand: reopening the window must not re-ask. */
const ignoredCaptures = new Set<string>();

/** Every download still waiting for "where?", newest first — fresh loads included. */
function pendingCaptures(downloads: Download[]): Download[] {
  return downloads.filter((download) => download.needsTarget && !ignoredCaptures.has(download.id));
}
let stream: EventStream | null = null;
let toastCounter = 0;

function set(patch: Partial<AppState>): void {
  state = { ...state, ...patch };
  if ('settings' in patch) configureSounds(patch.settings ?? null);
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useApp(): AppState {
  return useSyncExternalStore(subscribe, () => state, () => state);
}

export function getState(): AppState {
  return state;
}

// --------------------------------------------------------------------- toasts

export function pushToast(
  message: string,
  level: Toast['level'] = 'info',
  action?: Toast['action'],
  actions?: Toast['actions'],
): void {
  const id = `toast-${(toastCounter += 1)}`;
  const toast: Toast = { id, level, message, action, actions };
  set({ toasts: [...state.toasts, toast].slice(-4) });
  const sticky = Boolean(action || (actions && actions.length > 0));
  window.setTimeout(() => dismissToast(id), sticky ? 10000 : level === 'error' ? 7000 : 4200);
}

export function dismissToast(id: string): void {
  set({ toasts: state.toasts.filter((t) => t.id !== id) });
}

// ------------------------------------------------------------------ downloads

function upsert(download: Download): void {
  const index = state.downloads.findIndex((d) => d.id === download.id);
  const next = [...state.downloads];
  if (index === -1) next.unshift(download);
  else next[index] = download;
  next.sort((a, b) => b.createdAt - a.createdAt);
  set({ downloads: next });
}

/** A download that is actually moving bytes (a queued file makes no sound). */
function isRunning(download: Download): boolean {
  return download.status === 'downloading' || download.status === 'probing';
}

function runningCount(downloads: Download[]): number {
  return downloads.filter(isRunning).length;
}

// ----------------------------------------------------------------- run summary
//
// A "run" here is one stretch of work: it starts when the first download begins
// moving bytes and ends when nothing is running anymore. The summary is built
// from it, so a toast can say how much moved and how fast.

let runFiles = 0;
let runBytes = 0;
let runSeconds = 0;

function resetRun(): void {
  runFiles = 0;
  runBytes = 0;
  runSeconds = 0;
}

function secondsBetween(from: number, to: number): number {
  return Math.max(1, Math.round((to - from) / 1000));
}

/** Everything that happens when one file lands: toast, sound, OS, folder. */
function announceFinish(download: Download): void {
  const took = download.startedAt
    ? secondsBetween(download.startedAt, download.completedAt ?? Date.now())
    : null;
  const size = download.size || download.downloaded;
  const average = took ? size / took : 0;
  const detail = [
    formatBytes(size),
    took ? `in ${formatDuration(took * 1000)}` : null,
    average > 0 ? `avg ${formatSpeed(average)}` : null,
  ]
    .filter(Boolean)
    .join(' · ');

  pushToast(`${download.fileName} — ${detail}`, 'success', undefined, [
    { label: 'Open', run: () => void actions.open(download.id) },
    { label: 'Folder', run: () => void actions.reveal(download.id) },
  ]);

  if (state.settings?.openFolderOnComplete) void actions.reveal(download.id);

  if (state.settings?.notifyOnComplete && appIsInBackground()) {
    notifyDesktop('Download finished', `${download.fileName}\n${detail}`);
  }
}

/** The last file of a run is done: say what the queue achieved. */
function announceRun(): void {
  const elapsed = Math.max(1, Math.round(runSeconds));
  const average = runBytes / elapsed;
  const label = `${runFiles} file${runFiles === 1 ? '' : 's'} · ${formatBytes(runBytes)} · ${formatDuration(
    elapsed * 1000,
  )} · avg ${formatSpeed(average)}`;
  pushToast(`Queue finished — ${label}`, 'success', undefined, [
    { label: 'Open folder', run: () => void actions.openTarget('downloads') },
  ]);
  resetRun();
}

/**
 * Attach the credential facts the engine sends beside `settings` to the settings
 * object the whole UI threads around. The values are never on the wire; this is
 * only "is a token required, is a pairing window open".
 */
function withSecurity(settings: Settings, security?: SecuritySummary): Settings {
  return security ? { ...settings, security } : settings;
}

function applyEvent(event: ServerEvent): void {
  switch (event.type) {
    case 'hello':
      const helloDownloads = [...event.downloads].sort((a, b) => b.createdAt - a.createdAt);
      set({
        downloads: helloDownloads,
        settings: withSecurity(event.settings, event.security),
        system: event.system,
        connected: true,
        ready: true,
        // Captures that arrived while the window was closed are still pending — all of them.
        captures: pendingCaptures(helloDownloads),
        // ...and so is a decision waiting on the user.
        approvals: event.approvals ?? [],
      });
      break;
    case 'download': {
      const previous = state.downloads.find((d) => d.id === event.download.id);
      const before = runningCount(state.downloads);
      upsert(event.download);
      const wasRunning = previous ? isRunning(previous) : false;
      const finished = wasRunning && event.download.status === 'completed';
      const failed = wasRunning && event.download.status === 'failed';
      // The queue drained: one cue (and one summary) for the whole batch.
      const drained = finished && before > 0 && runningCount(state.downloads) === 0;

      // Captures always reflect the queue: the row is already in it (Paused),
      // the probe re-announcing changes nothing, and answering or dismissing
      // one capture reveals the next still-waiting row instead of deleting it.
      set({ captures: pendingCaptures(state.downloads) });

      if (finished) {
        runFiles += 1;
        runBytes += event.download.size || event.download.downloaded;
        if (event.download.startedAt) {
          runSeconds += secondsBetween(event.download.startedAt, event.download.completedAt ?? Date.now());
        }
        announceFinish(event.download);
        // Prism's "Download complete" sheet, on top of the toast.
        if (state.settings?.doneDialog !== false) set({ done: event.download });
      } else if (failed) {
        pushToast(
          `${event.download.fileName} failed${event.download.error ? ` — ${event.download.error}` : ''}`,
          'error',
        );
      }

      if (drained) {
        playCue('allDone');
        if (runFiles > 0) announceRun();
      } else if (finished) {
        playCue('complete');
      } else if (failed) {
        playCue('error');
      }
      break;
    }
    case 'removed':
      set({ downloads: state.downloads.filter((d) => d.id !== event.id) });
      break;
    case 'settings':
      set({ settings: withSecurity(event.settings, event.security) });
      break;
    case 'toast':
      pushToast(event.message, event.level);
      break;
    case 'awaiting_approval': {
      const approval = event.approval;
      const known = state.approvals.some((entry) => entry.id === approval.id);
      if (!known) {
        set({ approvals: [...state.approvals, approval] });
        pushToast('An action is waiting for your approval', 'info');
      }
      break;
    }
    case 'approval_resolved':
      set({ approvals: state.approvals.filter((entry) => entry.id !== event.id) });
      break;
    default:
      break;
  }
}

export async function refresh(): Promise<void> {
  try {
    const snapshot = await api.state();
    const loaded = [...snapshot.downloads].sort((a, b) => b.createdAt - a.createdAt);
    set({
      downloads: loaded,
      settings: snapshot.settings,
      system: snapshot.system,
      ready: true,
      captures: pendingCaptures(loaded),
    });
  } catch (err) {
    pushToast((err as Error).message, 'error');
  }
}

/**
 * Live updates, over IPC in the desktop and over Server-Sent Events in a browser
 * (`web/src/stream.ts` decides). Both deliver one frame's JSON at a time.
 */
export function connect(): () => void {
  if (stream) return () => undefined;
  stream = subscribeEvents(
    (payload) => {
      try {
        applyEvent(JSON.parse(payload) as ServerEvent);
      } catch (err) {
        // A malformed frame must not kill the stream, but a swallowed bug is
        // worse than a noisy console.
        console.warn('getwort: could not apply an event', err);
      }
    },
    (connected) => set({ connected }),
  );

  // The hello frame carries the pending approvals, but the frame may postdate
  // a request made while the window was closed — sync explicitly.
  void api
    .approvals()
    .then((result) => set({ approvals: result.approvals }))
    .catch(() => undefined);

  // System stats (free disk) are not part of the event stream.
  const statsTimer = window.setInterval(async () => {
    try {
      const system = await api.state().then((s) => s.system);
      if (system) set({ system });
    } catch {
      /* server offline */
    }
  }, 15_000);

  return () => {
    window.clearInterval(statsTimer);
    stream?.close();
    stream = null;
  };
}

// ------------------------------------------------------------------- actions

async function guard<T>(work: () => Promise<T>): Promise<T | null> {
  try {
    return await work();
  } catch (err) {
    pushToast((err as Error).message, 'error');
    return null;
  }
}

export const actions = {
  add: (payload: AddPayload) =>
    guard(async () => {
      const result = await api.add(payload);
      for (const error of result.errors) pushToast(`${error.url}: ${error.error}`, 'error');
      if (result.added.length === 1) pushToast(`Added ${result.added[0]!.fileName}`, 'success');
      else if (result.added.length > 1) pushToast(`Added ${result.added.length} downloads`, 'success');
      if (result.added.length > 0) playCue('add');
      return result;
    }),

  /** A link copied while the window was in front: ask where it should land. */
  addFromClipboard: (url: string) =>
    guard(async () => {
      const result = await api.capture({ url });
      upsert(result.download);
      set({ captures: pendingCaptures(state.downloads) });
      return result;
    }),

  hfFiles: (input: string) => guard(() => api.hfFiles(input)),

  hfAdd: (payload: { input: string; path?: string; dir?: string }) =>
    guard(async () => {
      const result = await api.hfAdd(payload);
      pushToast(
        result.resolved.sha256
          ? `Added ${result.resolved.path} — SHA-256 published`
          : `Added ${result.resolved.path}`,
        'success',
      );
      playCue('add');
      await refresh();
      return result;
    }),

  videoProbe: (url: string) => guard(() => api.videoProbe(url)),

  videoAdd: (payload: { url: string; formatId?: string; mode?: 'video' | 'audio'; dir?: string }) =>
    guard(async () => {
      const result = await api.videoAdd(payload);
      pushToast(
        result.resolved.stream
          ? `Added ${result.resolved.fileName} — segmented stream`
          : `Added ${result.resolved.fileName}`,
        'success',
      );
      playCue('add');
      await refresh();
      return result;
    }),

  /**
   * Answer the save dialog. `start` false = "Download later" (queued, paused).
   */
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
    guard(async () => {
      const result = await api.target(id, payload);
      ignoredCaptures.delete(id);
      upsert(result.download);
      set({ captures: pendingCaptures(state.downloads) });
      pushToast(
        payload.start === false
          ? `Queued ${result.download.fileName} — paused`
          : `Downloading ${result.download.fileName}`,
        'success',
      );
      return result;
    }),

  /** "Cancel" in the save dialog: the row was only a question, drop it. */
  cancelCapture: (id: string) =>
    guard(async () => {
      await api.remove(id);
      const next = state.downloads.filter((download) => download.id !== id);
      set({ downloads: next, captures: pendingCaptures(next) });
    }),

  /** Reopen the save dialog for a capture whose window was already closed. */
  askTarget: (download: Download) => {
    ignoredCaptures.delete(download.id);
    upsert(download);
    set({ captures: pendingCaptures(state.downloads) });
  },

  dismissCapture: (id?: string) => {
    if (id) ignoredCaptures.add(id);
    set({ captures: pendingCaptures(state.downloads) });
  },

  dismissDone: () => set({ done: null }),

  /** The "Don't show again" checkbox in the complete dialog. */
  hideDoneDialog: () =>
    guard(async () => {
      set({ done: null });
      const result = await api.updateSettings({ doneDialog: false });
      set({ settings: result.settings });
      return result;
    }),

  pause: (id: string) => guard(() => api.action(id, 'pause')),
  resume: (id: string) => guard(() => api.action(id, 'resume')),
  retry: (id: string) => guard(() => api.action(id, 'retry')),
  start: (id: string) => guard(() => api.action(id, 'start')),
  open: (id: string) => guard(() => api.action(id, 'open')),
  reveal: (id: string) => guard(() => api.action(id, 'reveal')),
  importList: (data: string, format: 'getwort' | 'aria2', start = true) =>
    guard(async () => {
      const result = await api.importList(data, format, start);
      if (result.errors.length > 0) {
        pushToast(`${result.added.length} imported, ${result.errors.length} skipped`, 'error');
      } else {
        pushToast(`${result.added.length} download${result.added.length === 1 ? '' : 's'} imported`, 'success');
      }
      await refresh();
      return result;
    }),

  turbo: (minutes: number) =>
    guard(async () => {
      const result = await api.turbo(minutes);
      await refresh();
      pushToast(
        minutes === 0 ? 'Turbo off — the limit is back' : `Turbo on for ${minutes} min`,
        'success',
      );
      return result;
    }),

  openTarget: (target: 'downloads' | 'data' | 'url' | 'folder', path?: string) =>
    guard(() => api.openTarget(target, path)),

  cleanup: () =>
    guard(async () => {
      const result = await api.cleanup();
      pushToast(
        result.removed.length === 0
          ? 'No stray part files'
          : `Removed ${result.removed.length} stray part file(s)`,
        'success',
      );
      return result;
    }),

  exportList: () =>
    guard(async () => {
      const data = await api.exportList();
      const blob = new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' });
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = `getwort-downloads-${new Date().toISOString().slice(0, 10)}.json`;
      link.click();
      URL.revokeObjectURL(url);
      pushToast('Download list exported', 'success');
    }),

  setPriority: (id: string, value: number) => guard(() => api.action(id, 'priority', { value })),
  setLimit: (id: string, value: number) => guard(() => api.action(id, 'limit', { value })),

  cancel: (id: string) => guard(() => api.remove(id)),
  remove: (id: string) => guard(() => api.remove(id)),
  removeWithFile: (id: string) => guard(() => api.remove(id, true)),

  /** Remove, but keep the URL around for a few seconds so the toast can undo it. */
  removeWithUndo: (download: Download, deleteFile = false) =>
    guard(async () => {
      await api.remove(download.id, deleteFile);
      pushToast(`Removed ${download.fileName}`, 'info', {
        label: 'Undo',
        run: () => {
          void actions.add({
            url: download.url,
            dir: download.dir,
            fileName: download.fileName,
            priority: download.priority,
            limit: download.limit,
            connections: download.connections,
            mirrors: download.urls && download.urls.length > 1 ? download.urls.slice(1) : undefined,
            start: false,
          });
        },
      });
    }),

  /** Apply the same action to a batch, one request each (the API is per-id). */
  bulkEach: (downloads: Download[], action: 'pause' | 'resume' | 'retry' | 'cancel') =>
    guard(async () => {
      if (action === 'cancel') {
        await Promise.all(downloads.map((download) => api.remove(download.id).catch(() => undefined)));
        return;
      }
      await Promise.all(downloads.map((download) => api.action(download.id, action).catch(() => undefined)));
    }),

  toggle: (download: Download) => {
    if (download.status === 'downloading' || download.status === 'probing') return actions.pause(download.id);
    if (download.status === 'queued') return actions.pause(download.id);
    if (download.status === 'completed') return actions.reveal(download.id);
    return actions.resume(download.id);
  },

  pauseAll: () => guard(() => api.bulk('pause-all')),
  resumeAll: () => guard(() => api.bulk('resume-all')),
  clearCompleted: () => guard(() => api.bulk('clear-completed')),

  updateSettings: (patch: Partial<Settings>) =>
    guard(async () => {
      // The engine answers with `{ settings, system }` — keep both in sync so
      // the theme, accent and free-disk numbers react immediately.
      const result = await api.updateSettings(patch);
      set({ settings: result.settings, system: result.system ?? state.system });
      return result.settings;
    }),

  /** SEC-08 — the human said yes to exactly one pending action. */
  approveApproval: (id: string) =>
    guard(async () => {
      await api.approveApproval(id);
      set({ approvals: state.approvals.filter((entry) => entry.id !== id) });
    }),

  /** SEC-08 — the human said no. The grant is consumed; nothing runs. */
  denyApproval: (id: string) =>
    guard(async () => {
      await api.denyApproval(id);
      set({ approvals: state.approvals.filter((entry) => entry.id !== id) });
    }),

  // Issue #56 — quarantine. Every one of these is a human decision; there is
  // no automatic path from a scanner's exit code to the store.
  quarantineList: () => api.quarantineList(),

  quarantineVerify: (id: string) => api.quarantineVerify(id),

  /** Move one finished download's file into the store. */
  quarantineDownload: (id: string) =>
    guard(async () => {
      await api.quarantineAdd(id);
      pushToast('File moved to quarantine — see Settings → Downloads', 'info');
    }),

  /** Move one entry back out (original path, or an explicit destination). */
  quarantineRestore: (id: string, dest?: string) =>
    guard(async () => {
      const result = await api.quarantineRestore(id, dest);
      pushToast(`Restored to ${result.path}`, 'success');
      return result;
    }),

  /** Delete one entry permanently. The UI asks before calling this. */
  quarantineDelete: (id: string) =>
    guard(async () => {
      await api.quarantineDelete(id);
      pushToast('Quarantine entry deleted', 'info');
    }),
};

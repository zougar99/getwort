/**
 * Every setting, in one typed object.
 *
 * The download hooks have to decide in milliseconds — a Chrome download is held
 * for as long as `onDeterminingFilename` says so — so the settings live in a
 * snapshot in memory, refreshed on start and on every change, and the decision
 * itself never awaits.
 *
 * The snapshot used to be a plain object grown by hand next to a *second* list of
 * defaults in `getSettings()`, and the two had drifted: `paused`, `excludedSites`,
 * `bypassKey`, `sniffMedia` and `preflight` were read by the code but missing from
 * one of the lists, so a reader got `undefined` and the feature quietly did
 * nothing. There is one list now, and a missing key is a compile error.
 */
import { DEFAULT_PORT, LINK_LIMIT } from './protocol';

export interface Settings {
  /** Port saved by the options page; discovery still walks the window. */
  port: number;
  /** Master switch for taking downloads over. */
  takeover: boolean;
  /** Chromium priority handed to every queued download. */
  priority: number;
  /** Default folder, empty meaning "whatever the app uses". */
  dir: string;
  /** Cancel the browser's own download once the engine has the file. */
  interrupt: boolean;
  /** Ignore anything smaller than this. */
  minSizeMb: number;
  /** Only take over these extensions, comma separated. */
  extensions: string;
  /** MIME types the engine should take over, e.g. `application/zip`. */
  mimeTypes: string;
  notify: boolean;
  /** How many links one batch may queue. */
  batchLimit: number;
  /** Send the session's cookies and the real `Referer` with the download. */
  sendSession: boolean;
  /** Capture only when the bypass key is held (the reverse of the default). */
  holdToCapture: boolean;
  /** Open the app's save dialog instead of queueing straight away. */
  askWhereToSave: boolean;
  /** Master switch: stop taking downloads over without changing anything else. */
  paused: boolean;
  /** Hosts the extension leaves alone, one substring per line (`bank.com`). */
  excludedSites: string;
  /** Modifier that hands a click back to the browser. */
  bypassKey: string;
  /** Remember the HLS/DASH/progressive media each tab plays, for the popup. */
  sniffMedia: boolean;
  /** Ask the engine whether a link is worth taking before taking it. */
  preflight: boolean;
}

export const SETTING_DEFAULTS: Settings = {
  port: DEFAULT_PORT,
  takeover: true,
  priority: 1,
  dir: '',
  interrupt: true,
  minSizeMb: 0,
  extensions: '',
  mimeTypes: '',
  notify: true,
  batchLimit: LINK_LIMIT,
  sendSession: true,
  holdToCapture: false,
  askWhereToSave: true,
  paused: false,
  excludedSites: '',
  bypassKey: 'alt',
  sniffMedia: true,
  preflight: true,
};

export const SETTING_KEYS = Object.keys(SETTING_DEFAULTS) as (keyof Settings)[];

const NUMBER_KEYS: (keyof Settings)[] = ['port', 'priority', 'minSizeMb', 'batchLimit'];
const BOOLEAN_KEYS: (keyof Settings)[] = [
  'takeover',
  'interrupt',
  'notify',
  'sendSession',
  'holdToCapture',
  'askWhereToSave',
  'paused',
  'sniffMedia',
  'preflight',
];

/**
 * Storage is shared with older builds and with the options page, so a value can
 * be the wrong type or missing entirely. Everything is coerced to the declared
 * type here rather than at each use: `minSizeMb: "5"` must not silently become a
 * string comparison, and a junk boolean must not read as truthy.
 */
export function coerceSettings(raw: Record<string, unknown> | undefined | null): Settings {
  const out: Settings = { ...SETTING_DEFAULTS };
  if (!raw) return out;
  for (const key of SETTING_KEYS) {
    if (!(key in raw)) continue;
    const value = raw[key];
    if (value === undefined || value === null) continue;
    if (NUMBER_KEYS.includes(key)) {
      const number = Number(value);
      if (Number.isFinite(number)) (out[key] as number) = number;
    } else if (BOOLEAN_KEYS.includes(key)) {
      (out[key] as boolean) = value === true || value === 'true' || value === 1;
    } else {
      (out[key] as string) = String(value);
    }
  }
  return out;
}

export interface SettingsSnapshot {
  /** The live object. Mutating it is allowed: the hooks read it synchronously. */
  readonly current: Settings;
  refresh(): Promise<Settings>;
  /** Apply a patch to the snapshot without a round trip through storage. */
  patch(patch: Partial<Settings>): void;
  applyStorageChange(key: string, value: unknown): void;
}

/**
 * One snapshot, kept in step with storage. `onChanged` covers writes from any
 * page; `patch` covers the path where the service worker itself wrote a value.
 */
export function createSettingsSnapshot(): SettingsSnapshot {
  const current: Settings = { ...SETTING_DEFAULTS };
  return {
    current,
    async refresh() {
      const stored = await chrome.storage.local.get(SETTING_DEFAULTS as unknown as Record<string, unknown>);
      Object.assign(current, coerceSettings(stored as Record<string, unknown>));
      return current;
    },
    patch(patch) {
      Object.assign(current, patch);
    },
    applyStorageChange(key, value) {
      if (!SETTING_KEYS.includes(key as keyof Settings)) return;
      Object.assign(current, coerceSettings({ [key]: value }));
    },
  };
}

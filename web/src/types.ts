/** Mirrors server/src/types.ts — kept in sync by hand. */

export type DownloadStatus =
  | 'queued'
  | 'probing'
  | 'downloading'
  | 'paused'
  | 'completed'
  | 'failed'
  | 'canceled';

export interface Segment {
  start: number;
  end: number;
  pos: number;
}

export interface Download {
  id: string;
  url: string;
  /** Every source for this file; `urls[0]` is the one that was pasted. */
  urls?: string[];
  /** Server-side bucket: video, audio, image, archive, document, program, other. */
  category?: string;
  /** 0 = high, 1 = normal, 2 = low. */
  priority?: number;
  /** Per-download ceiling in bytes/second; 0 means "use the global limit". */
  limit?: number;
  maxRetries?: number;
  finalUrl?: string;
  fileName: string;
  dir: string;
  filePath: string;
  partPath: string;
  size: number;
  downloaded: number;
  status: DownloadStatus;
  createdAt: number;
  startedAt?: number;
  completedAt?: number;
  speed: number;
  eta: number | null;
  connections: number;
  activeConnections: number;
  resumable: boolean;
  etag?: string;
  lastModified?: string;
  contentType?: string;
  checksum?: string;
  checksumType?: 'sha256' | 'sha1' | 'md5';
  verified?: boolean;
  error?: string;
  attempts: number;
  headers?: Record<string, string>;
  manualStart?: boolean;
  autoNamed?: boolean;
  /** Note typed in the save dialog. */
  note?: string;
  /** Antivirus verdict for the finished file, when scanning is on. */
  scan?: ScanVerdict;
  /** Waiting for the save dialog: a link the extension captured, going nowhere yet. */
  needsTarget?: boolean;
  segments: Segment[];
}

/**
 * The antivirus verdict for a finished file (Prism §M9). `result` is the
 * discriminator the engine writes; `detail` only exists for the two that carry it.
 */
export type ScanVerdict =
  | { result: 'clean' }
  | { result: 'infected'; detail: string }
  | { result: 'error'; detail: string }
  | { result: 'skipped' };

export interface Settings {
  downloadDir: string;
  maxConcurrent: number;
  connections: number;
  speedLimit: number;
  autoResume: boolean;
  theme: 'dark' | 'light' | 'system';
  accent: 'violet' | 'cyan' | 'emerald' | 'amber' | 'rose' | 'blue';
  notifyOnComplete: boolean;
  clipboardWatch: boolean;
  launchAtLogin: boolean;
  userAgent: string;
  proxy: string;
  maxRetries: number;
  autoSort: boolean;
  duplicateCheck: boolean;
  scheduleEnabled: boolean;
  scheduleStart: string;
  scheduleEnd: string;
  scheduleLimit: number;
  utcOffsetMinutes: number;
  shutdownWhenDone: boolean;
  onCompleteCommand: string;
  lowSpeedLimit: number;
  lowSpeedSeconds: number;
  lowSpeedAction: 'pause' | 'retry';
  rules: Rule[];
  minFreeDisk: number;
  language: 'en' | 'ar' | 'fr';
  adaptiveConnections: boolean;
  maxPerHost: number;
  soundEnabled: boolean;
  soundPack: 'chime' | 'soft' | 'blip' | 'arcade';
  /** 0-100. */
  soundVolume: number;
  soundOnComplete: boolean;
  soundOnError: boolean;
  soundOnAllDone: boolean;
  soundOnAdd: boolean;
  openFolderOnComplete: boolean;
  inboxEnabled: boolean;
  inboxDir: string;
  webhookUrl: string;
  webhookSecret: string;
  closeToTray: boolean;
  watchers: Watcher[];
  /**
   * Only present when the object is a *request* (PATCH body) or a locally built
   * draft: `/api/state` and `/api/settings` no longer carry it (audit S3), so a
   * response leaves it undefined. Use `security.tokenRequired` to ask whether one
   * is set.
   */
  apiToken?: string;
  /** Category → folder remembered by the save dialog. */
  categoryDirs?: Record<string, string>;
  /** Ask "where should this go?" when the browser captures a link. */
  askWhereToSave?: boolean;
  /** Show the "Download complete" dialog when a file finishes. */
  doneDialog?: boolean;
  /**
   * Short code the browser extension trades for the API token. Absent from every
   * HTTP response for the same reason as `apiToken`; the desktop shell injects
   * the live value instead.
   */
  pairingCode?: string;
  /** Scan finished files with an external antivirus scanner. */
  scanOnComplete?: boolean;
  /** The scanner command; empty means "use what the OS has". */
  scanCommand?: string;
  /** Comma-separated extensions to scan; empty scans everything. */
  scanExtensions?: string;
  /**
   * Unix ms when the pairing code stops working (0 or absent = no window open).
   * The engine hands out a ten-minute window and replaces the code on success.
   */
  pairingExpiresAt?: number;
  /**
   * What the engine is willing to say about the two credentials it no longer
   * sends: whether they exist, not what they are. Filled in by `api.ts` from the
   * `security` block that rides next to `settings` on the wire.
   */
  security?: SecuritySummary;
  /** Where yt-dlp lives; empty means "on PATH". */
  ytDlpBin: string;
  /**
   * Destination confinement (R-05/SEC-05): absolute roots downloads may be
   * pointed at. Empty means the gate is open (nothing confined). Armed by an
   * authenticated PATCH; never silently weakened by the editor (kept in sync
   * with the engine's `approvedDownloadRoots`).
   */
  approvedDownloadRoots: string[];
  /** Hugging Face token, for gated repositories. */
  // SEC-06: never sent to the page (the backing store owns it). Absent on
  // the wire; the Settings field starts empty and re-enters to rotate.
  hfToken?: string;
  /** Hub base URL (`https://hf-mirror.com`…); empty means huggingface.co. */
  hfMirror: string;
  pipelines?: Pipeline[];
  allowLan: boolean;
  uploadUrl: string;
  uploadUser: string;
  uploadPassword: string;
}

/**
 * The engine's answer to "is there a token, and is a pairing window open?" — see
 * `security_summary` in `engine/src/api.rs`. The values themselves only reach the
 * desktop shell, over Tauri IPC.
 */
export interface SecuritySummary {
  /** True when every `/api` call must carry the bearer token. */
  tokenRequired: boolean;
  /** True while the pairing code is set and its ten-minute window is open. */
  pairing: boolean;
  /** Whole seconds left on that window; 0 when it is closed. */
  pairingExpiresIn: number;
}

export interface HostBudget {
  host: string;
  /** Sockets held (or waiting) right now. */
  active: number;
  /** Limit in force, `null` when unlimited. */
  limit: number | null;
  /** Limit the server taught us, `null` when nothing was learned. */
  learned: number | null;
  learnedSeconds: number | null;
  /** Seconds left before a `Retry-After` parking expires. */
  parkedSeconds: number | null;
  /** Clean answers towards the next upward probe (AIMD). */
  clean?: number;
  /** Seconds since the learned limit was last raised. */
  raisedSeconds?: number | null;
  /** Clean answers needed for the next probe. */
  probeAfter?: number;
}

export interface DnaEntry {
  id: string;
  fileName: string;
  dir: string;
  path: string;
  url: string;
  host: string;
  size: number;
  sha256: string | null;
  state: 'unknown' | 'ok' | 'changed' | 'missing';
  checkedAt: number | null;
  recordedAt: number;
  versions: number;
  expected: string | null;
}

export interface DnaReport {
  entries: DnaEntry[];
  total: number;
  missing: number;
  changed: number;
}

export interface PipelineStep {
  kind: 'verify' | 'rename' | 'move' | 'extract' | 'notify' | 'command';
  value: string;
}

export interface Pipeline {
  id: string;
  name: string;
  enabled: boolean;
  extensions: string[];
  hosts: string[];
  minSize: number;
  steps: PipelineStep[];
}

export interface PipelineTemplate {
  id: string;
  name: string;
  description: string;
  extensions?: string[];
  steps: PipelineStep[];
}

export interface PilotRun {
  pipeline: string;
  pipelineName: string;
  fileName: string;
  at: number;
  outcome: 'ok' | 'partial' | 'error';
  lines: string[];
}

export interface MissionReport {
  queue: { active: number; queued: number; paused: number; failed: number; completed: number; total: number };
  speed: { now: number; limit: number };
  bytes: { session: number; allTime: number; today: number };
  hosts: HostBudget[];
  hostsTotal: number;
  disk: { free: number; total: number; floor: number };
  dna: { entries: number; missing: number; changed: number };
  automation: { pipelines: number; enabled: number; lastRun: PilotRun | null };
  alerts: { level: 'warn' | 'error'; text: string; downloadId?: string; dnaId?: string }[];
  uptime: number;
}

export interface NativeStatus {
  host: string;
  binary: string;
  firefoxId: string;
  manifests: string[];
  installed: string[];
  /** The desktop app this host would start, when it can find one. */
  app: string | null;
  /** The first port in the scan window that accepted a connection. */
  listening: number | null;
  /** Everything that would stop a browser reaching this binary, in order. */
  problems: string[];
}

/**
 * What `/api/native/install` answers. Since Stage 1 (A6) installing is a user
 * decision: the endpoint queues an approval and writes **nothing** until it is
 * approved in the Approvals dock. `pending`/`approvalId` are present in that
 * case; the full report appears only in the legacy immediate path, which the
 * engine no longer produces.
 */
export type NativeInstallReport = NativeInstallPending | NativeInstallImmediate;

export interface NativeInstallPending {
  pending: true;
  approvalId: string;
  extensionId: string;
  action: string;
  resource: string;
  expiresMs: number;
  message: string;
}

export interface NativeInstallImmediate {
  pending?: false;
  host: string;
  binary: string;
  written: string[];
  failed: string[];
  extensionId: string;
}

export interface HistoryEntry {
  id: string;
  fileName: string;
  dir: string;
  url: string;
  host: string;
  size: number;
  startedAt: number | null;
  completedAt: number;
  average: number;
  checksum: string | null;
  verified: boolean | null;
}

export interface HistoryReport {
  entries: HistoryEntry[];
  /** `YYYY-MM-DD` → bytes finished that day (UTC). */
  days: Record<string, number>;
  hosts: Record<string, { bytes: number; files: number }>;
  today: number;
}

export interface DailyReport {
  days: { day: string; bytes: number }[];
  hosts: { host: string; bytes: number; files: number }[];
}

export interface WebhookResult {
  ok: boolean;
  status: number;
  attempts: number;
}

export interface HostsReport {
  hosts: HostBudget[];
  sockets: number;
  granted: number;
  waits: number;
  maxPerHost: number;
}

export interface Watcher {
  name: string;
  url: string;
  pattern: string;
  dir: string;
  enabled: boolean;
  seen: string[];
  lastCheck: number;
}

export interface Rule {
  enabled: boolean;
  field: 'url' | 'host' | 'name' | 'ext';
  pattern: string;
  dir: string;
  priority?: number | null;
  limit?: number | null;
  connections?: number | null;
}

export interface SpeedSample {
  t: number;
  speed: number;
}

export interface StatsReport {
  stats: Stats;
  history: SpeedSample[];
  uptime: number;
}

export interface SystemInfo {
  platform: string;
  arch: string;
  hostname: string;
  cpuCount: number;
  totalMemory: number;
  freeMemory: number;
  dataDir: string;
  downloadDir: string;
  freeDisk: number;
  totalDisk: number;
  engine: string;
  version: string;
  desktop: boolean;
  uptime: number;
  stateBytes: number;
  turboUntil: number;
}

export interface LogLine {
  at: number;
  level: 'info' | 'warn' | 'error' | 'success';
  message: string;
}

export interface UpdateReport {
  ok: boolean;
  current: string;
  latest?: string;
  url?: string;
  newer?: boolean;
  /** The build in front of you is *ahead* of the newest published release. */
  ahead?: boolean;
  /** The newest published release is flagged pre-release on GitHub. */
  prerelease?: boolean;
  error?: string;
  checkedAt?: number;
}

export interface LinkCheck {
  ok: boolean;
  url: string;
  status?: number;
  size?: number;
  resumable?: boolean;
  contentType?: string | null;
  ms: number;
  error?: string;
}

export interface Stats {
  sessionDownloaded: number;
  allTimeDownloaded: number;
  total: number;
  active: number;
  queued: number;
  completed: number;
  failed: number;
  paused: number;
  totalDownloaded: number;
  currentSpeed: number;
}

export type Filter = 'all' | 'active' | 'queued' | 'completed' | 'paused' | 'failed';

export interface Toast {
  id: string;
  level: 'info' | 'success' | 'error';
  message: string;
  /** Optional inline button, e.g. "Undo" after a removal. */
  action?: ToastAction;
  /** Several buttons, e.g. "Open" and "Show in folder" after a finish. */
  actions?: ToastAction[];
}

export interface ToastAction {
  label: string;
  run: () => void;
}

/** SEC-08 — a one-shot consent the engine is waiting on. */
export interface Approval {
  id: string;
  action: 'exec' | string;
  argv: string[];
  argvDisplay: string;
  argvHash: string;
  resource: string;
  source: string;
  env: Record<string, string>;
  createdMs: number;
  expiresMs: number;
}

/** The manifest the engine keeps for one quarantined file (Issue #56). */
export interface QuarantineEntry {
  version: number;
  /** <32 lowercase hex> for real entries; `orphan-*`/`orphanmeta-*` for what the store could not account for. */
  id: string;
  originalPath: string;
  originalName: string;
  size: number;
  sha256: string;
  /** 'antivirus' | 'user' | 'unknown' — why the file was moved in. */
  reason: string;
  sourceId?: string;
  /** The scanner's words, when the reason is 'antivirus'. */
  detail?: string;
  quarantinedAt: number;
}

/** What the desktop renders: the manifest plus the store's honest verdict on the bytes. */
export interface QuarantineStatus extends QuarantineEntry {
  sizeOk: boolean;
  orphan: boolean;
  problem?: string;
}

/** The answer to "is this entry still what its manifest claims". */
export interface QuarantineIntegrity {
  sizeOk: boolean;
  sha256Ok: boolean;
  actualSize: number;
  actualSha256: string;
}

export type ServerEvent =
  | {
      type: 'hello';
      downloads: Download[];
      settings: Settings;
      /** Credential facts; the values themselves never travel over HTTP. */
      security?: SecuritySummary;
      system: SystemInfo;
      /** Pending approvals at page-load; the stream carries the deltas. */
      approvals?: Approval[];
    }
  | { type: 'download'; download: Download; reason?: string }
  | { type: 'removed'; id: string }
  | { type: 'settings'; settings: Settings; security?: SecuritySummary }
  | { type: 'toast'; level: 'info' | 'success' | 'error'; message: string }
  | { type: 'awaiting_approval'; approval: Approval }
  | { type: 'approval_resolved'; id: string; outcome: 'started' | 'denied' | 'refused' | string };

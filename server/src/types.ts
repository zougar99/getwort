/**
 * Shared domain types for the GetWort engine + API.
 * The web client mirrors these in web/src/types.ts.
 */

export type DownloadStatus =
  | 'queued'
  | 'probing'
  | 'downloading'
  | 'paused'
  | 'completed'
  | 'failed'
  | 'canceled';

/** A byte range of the remote file. `end` is exclusive. */
export interface Segment {
  start: number;
  end: number;
  /** Bytes already written to disk for this segment. */
  pos: number;
}

export interface DownloadRecord {
  id: string;
  url: string;
  /** URL after redirects; this is what the workers fetch. */
  finalUrl?: string;
  fileName: string;
  dir: string;
  /** Absolute path of the finished file. */
  filePath: string;
  /** Absolute path of the in-progress `.getwort.part` file. */
  partPath: string;
  size: number;
  downloaded: number;
  status: DownloadStatus;
  createdAt: number;
  startedAt?: number;
  completedAt?: number;
  /** Bytes per second, smoothed. */
  speed: number;
  /** Seconds remaining, or null when unknown. */
  eta: number | null;
  connections: number;
  /** Number of connections currently pulling bytes. */
  activeConnections: number;
  /** True when the server answered range requests and a resume is possible. */
  resumable: boolean;
  etag?: string;
  lastModified?: string;
  contentType?: string;
  /** Hex digest the user asked us to verify after completion. */
  checksum?: string;
  checksumType?: 'sha256' | 'sha1' | 'md5';
  verified?: boolean;
  error?: string;
  attempts: number;
  headers?: Record<string, string>;
  /** When queued, keeps the job from auto-starting. */
  manualStart?: boolean;
  /** True while the filename is still guessed from the URL. */
  autoNamed?: boolean;
  segments: Segment[];
}

export interface Settings {
  downloadDir: string;
  maxConcurrent: number;
  connections: number;
  /** Global speed limit in bytes/second. 0 = unlimited. */
  speedLimit: number;
  autoResume: boolean;
  theme: 'dark' | 'light' | 'system';
  accent: 'violet' | 'cyan' | 'emerald' | 'amber' | 'rose' | 'blue';
  notifyOnComplete: boolean;
  clipboardWatch: boolean;
  launchAtLogin: boolean;
}

export interface SystemInfo {
  platform: NodeJS.Platform;
  arch: string;
  hostname: string;
  cpuCount: number;
  totalMemory: number;
  freeMemory: number;
  dataDir: string;
  downloadDir: string;
  freeDisk: number;
  totalDisk: number;
  node: string;
  version: string;
  desktop: boolean;
  uptime: number;
}

export interface Stats {
  total: number;
  active: number;
  queued: number;
  completed: number;
  failed: number;
  paused: number;
  totalDownloaded: number;
  currentSpeed: number;
}

export type ServerEvent =
  | { type: 'hello'; downloads: DownloadRecord[]; settings: Settings; system: SystemInfo }
  | { type: 'download'; download: DownloadRecord; reason?: string }
  | { type: 'removed'; id: string }
  | { type: 'settings'; settings: Settings }
  | { type: 'toast'; level: 'info' | 'success' | 'error'; message: string };

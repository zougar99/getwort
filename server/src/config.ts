import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type { Settings, SystemInfo } from './types.js';
import { VERSION } from './net.js';

export const APP_NAME = 'GetWort';

export function resolveDataDir(): string {
  if (process.env.GETWORT_DATA_DIR) return path.resolve(process.env.GETWORT_DATA_DIR);
  if (process.env.GETWORT_DESKTOP === '1') {
    // Electron hands us the correct per-user folder.
    return path.join(os.homedir(), process.platform === 'win32' ? 'AppData/Roaming/GetWort' : '.config/getwort');
  }
  switch (process.platform) {
    case 'win32':
      return path.join(process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming'), 'GetWort');
    case 'darwin':
      return path.join(os.homedir(), 'Library', 'Application Support', 'GetWort');
    default:
      return path.join(process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config'), 'getwort');
  }
}

export function defaultDownloadDir(): string {
  const home = os.homedir();
  const downloads = process.platform === 'win32'
    ? path.join(home, 'Downloads')
    : path.join(home, 'Downloads');
  return path.join(downloads, 'GetWort');
}

export function defaultSettings(): Settings {
  return {
    downloadDir: process.env.GETWORT_DOWNLOAD_DIR
      ? path.resolve(process.env.GETWORT_DOWNLOAD_DIR)
      : defaultDownloadDir(),
    maxConcurrent: 3,
    connections: 8,
    speedLimit: 0,
    autoResume: true,
    theme: 'dark',
    accent: 'violet',
    notifyOnComplete: true,
    clipboardWatch: false,
    launchAtLogin: false,
  };
}

export function diskSpace(dir: string): { free: number; total: number } {
  // The folder may not exist yet on a fresh install: walk up to its parent.
  let candidate = path.resolve(dir);
  for (let i = 0; i < 8; i += 1) {
    try {
      const stat = fs.statfsSync(candidate);
      return { free: stat.bavail * stat.bsize, total: stat.blocks * stat.bsize };
    } catch {
      const parent = path.dirname(candidate);
      if (parent === candidate) break;
      candidate = parent;
    }
  }
  return { free: 0, total: 0 };
}

export function systemInfo(dataDir: string, settings: Settings, desktop = false): SystemInfo {
  const disk = diskSpace(settings.downloadDir);
  return {
    platform: process.platform,
    arch: process.arch,
    hostname: os.hostname(),
    cpuCount: os.cpus().length,
    totalMemory: os.totalmem(),
    freeMemory: os.freemem(),
    dataDir,
    downloadDir: settings.downloadDir,
    freeDisk: disk.free,
    totalDisk: disk.total,
    node: process.versions.node,
    version: VERSION,
    desktop,
    uptime: process.uptime(),
  };
}

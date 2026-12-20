import fs from 'node:fs';
import path from 'node:path';
import type { DownloadRecord, Settings } from './types.js';
import { defaultSettings, resolveDataDir } from './config.js';

interface PersistedState {
  version: number;
  settings: Settings;
  downloads: DownloadRecord[];
}

/**
 * The whole application state lives in one JSON file, written atomically
 * (temp file + rename) so a power cut can never corrupt the library.
 */
export class Store {
  readonly dataDir: string;
  readonly statePath: string;
  settings: Settings = defaultSettings();
  downloads: DownloadRecord[] = [];
  private lastSave = 0;
  private pending = false;

  constructor(dataDir = resolveDataDir()) {
    this.dataDir = dataDir;
    this.statePath = path.join(dataDir, 'state.json');
  }

  load(): void {
    fs.mkdirSync(this.dataDir, { recursive: true });
    try {
      const raw = fs.readFileSync(this.statePath, 'utf8');
      const parsed = JSON.parse(raw) as Partial<PersistedState>;
      if (parsed.settings && typeof parsed.settings === 'object') {
        this.settings = { ...defaultSettings(), ...parsed.settings };
      }
      if (Array.isArray(parsed.downloads)) {
        this.downloads = parsed.downloads.filter((d) => d && typeof d.id === 'string');
      }
    } catch (err) {
      const code = (err as NodeJS.ErrnoException).code;
      if (code !== 'ENOENT') {
        // Keep the broken file for debugging, start clean.
        try {
          fs.renameSync(this.statePath, `${this.statePath}.broken-${Date.now()}`);
        } catch {
          /* ignore */
        }
      }
      this.downloads = [];
    }
  }

  save(force = false): void {
    const now = Date.now();
    if (!force && now - this.lastSave < 1500) {
      this.pending = true;
      return;
    }
    this.lastSave = now;
    this.pending = false;
    const payload: PersistedState = {
      version: 1,
      settings: this.settings,
      downloads: this.downloads,
    };
    try {
      fs.mkdirSync(this.dataDir, { recursive: true });
      const tmp = `${this.statePath}.tmp`;
      fs.writeFileSync(tmp, JSON.stringify(payload), 'utf8');
      fs.renameSync(tmp, this.statePath);
    } catch (err) {
      console.error('[getwort] could not save state:', (err as Error).message);
    }
  }

  flush(): void {
    if (this.pending) this.save(true);
  }
}

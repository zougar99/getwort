import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import type http from 'node:http';
import { Store } from './store.js';
import { Manager } from './manager.js';
import { createApp, listen } from './http.js';
import { VERSION } from './net.js';

const here = path.dirname(fileURLToPath(import.meta.url));

/** Find the built web client, wherever the app was packaged. */
function findWebDir(): string | null {
  const candidates = [
    process.env.GETWORT_WEB_DIR,
    path.resolve(here, '../../web/dist'),
    path.resolve(here, '../web'),
    path.resolve(here, 'web'),
    path.resolve(process.cwd(), 'web/dist'),
  ].filter((p): p is string => Boolean(p));
  for (const candidate of candidates) {
    if (fs.existsSync(path.join(candidate, 'index.html'))) return candidate;
  }
  return null;
}

export interface StartOptions {
  port?: number;
  host?: string;
  dataDir?: string;
  desktop?: boolean;
}

export interface RunningServer {
  server: http.Server;
  manager: Manager;
  store: Store;
  port: number;
  url: string;
}

export async function startServer(options: StartOptions = {}): Promise<RunningServer> {
  const store = new Store(options.dataDir);
  store.load();

  const manager = new Manager(store, { desktop: options.desktop ?? process.env.GETWORT_DESKTOP === '1' });
  manager.init();

  const webDir = findWebDir();
  const server = createApp({ manager, webDir });
  const port = await listen(
    server,
    options.port ?? Number(process.env.GETWORT_PORT ?? process.env.PORT ?? 5178),
    options.host ?? process.env.GETWORT_HOST ?? '127.0.0.1',
  );
  const url = `http://127.0.0.1:${port}`;

  return { server, manager, store, port, url };
}

const isMain = (() => {
  const entry = process.argv[1];
  if (!entry) return false;
  return path.resolve(entry) === path.resolve(fileURLToPath(import.meta.url));
})();

if (isMain) {
  startServer()
    .then(({ server, manager, store, port }) => {
      const web = findWebDir();
      console.log('');
      console.log(`  GetWort ${VERSION}`);
      console.log(`  ────────────────────────────────────────────`);
      console.log(`  API + UI   http://127.0.0.1:${port}`);
      console.log(`  Web client ${web ?? 'not built (use: npm run dev)'}`);
      console.log(`  Data       ${store.dataDir}`);
      console.log(`  Downloads  ${manager.settings.downloadDir}`);
      console.log('');
      const shutdown = () => {
        manager.shutdown();
        server.close(() => process.exit(0));
        setTimeout(() => process.exit(0), 1500).unref();
      };
      process.on('SIGINT', shutdown);
      process.on('SIGTERM', shutdown);
    })
    .catch((err) => {
      console.error('[getwort] failed to start:', err);
      process.exit(1);
    });
}

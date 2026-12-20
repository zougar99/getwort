import { app, BrowserWindow, Notification, clipboard, shell } from 'electron';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));

if (!app.requestSingleInstanceLock()) {
  app.quit();
  process.exit(0);
}

const dataDir = app.getPath('userData');
const iconPath = [path.join(here, 'build', 'icon.png'), path.join(here, '..', 'build', 'icon.png')].find((file) =>
  fs.existsSync(file),
);

let win = null;
let server = null;
let manager = null;
let clipboardTimer = null;
let lastClipboard = '';

/** The engine is a normal Node module, so it runs inside the main process. */
async function loadEngine() {
  const candidates = ['./server/dist/index.js', '../server/dist/index.js'];
  for (const candidate of candidates) {
    try {
      return await import(candidate);
    } catch (err) {
      if (!(err instanceof Error) || !/Cannot find|ERR_MODULE_NOT_FOUND/.test(err.message)) throw err;
    }
  }
  throw new Error('The GetWort engine is not built. Run "npm run build" first.');
}

function findWebDir() {
  return [
    path.join(here, 'web', 'dist'),
    path.join(here, '..', 'web', 'dist'),
  ].find((dir) => fs.existsSync(path.join(dir, 'index.html')));
}

function setAutostart(enabled) {
  if (process.platform === 'linux') {
    const dir = path.join(app.getPath('home'), '.config', 'autostart');
    const file = path.join(dir, 'getwort.desktop');
    try {
      if (!enabled) {
        fs.rmSync(file, { force: true });
        return;
      }
      fs.mkdirSync(dir, { recursive: true });
      const exec = process.env.APPIMAGE ?? process.execPath;
      fs.writeFileSync(
        file,
        ['[Desktop Entry]', 'Type=Application', 'Name=GetWort', `Exec="${exec}"`, 'X-GNOME-Autostart-enabled=true', ''].join('\n'),
      );
    } catch {
      /* autostart is a nicety, never fatal */
    }
    return;
  }
  app.setLoginItemSettings({ openAtLogin: Boolean(enabled), openAsHidden: true });
}

function watchClipboard(settings) {
  if (clipboardTimer) {
    clearInterval(clipboardTimer);
    clipboardTimer = null;
  }
  if (!settings.clipboardWatch || !manager) return;
  lastClipboard = clipboard.readText();
  clipboardTimer = setInterval(() => {
    const text = clipboard.readText().trim();
    if (!text || text === lastClipboard) return;
    lastClipboard = text;
    if (!/^https?:\/\/\S+$/i.test(text)) return;
    try {
      const download = manager.add({ url: text });
      if (Notification.isSupported() && manager.settings.notifyOnComplete) {
        new Notification({ title: 'GetWort', body: `Added ${download.fileName}`, icon: iconPath }).show();
      }
    } catch {
      /* not a downloadable link */
    }
  }, 1200);
}

function applySettings(settings) {
  setAutostart(settings.launchAtLogin);
  watchClipboard(settings);
}

function wireNotifications() {
  manager.on('event', (event) => {
    if (event.type === 'settings') applySettings(event.settings);
    if (event.type === 'toast' && event.level === 'success' && manager.settings.notifyOnComplete) {
      if (Notification.isSupported()) {
        new Notification({ title: 'Download complete', body: event.message, icon: iconPath }).show();
      }
    }
  });
}

function createWindow(url) {
  win = new BrowserWindow({
    width: 1320,
    height: 860,
    minWidth: 980,
    minHeight: 620,
    show: false,
    backgroundColor: '#08080d',
    title: 'GetWort',
    autoHideMenuBar: true,
    icon: iconPath,
    webPreferences: {
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      spellcheck: false,
    },
  });

  win.once('ready-to-show', () => win?.show());
  win.on('closed', () => {
    win = null;
  });

  win.webContents.setWindowOpenHandler(({ url: target }) => {
    void shell.openExternal(target);
    return { action: 'deny' };
  });

  win.webContents.on('will-navigate', (event, target) => {
    if (!target.startsWith(url)) {
      event.preventDefault();
      void shell.openExternal(target);
    }
  });

  void win.loadURL(url);
}

app.on('second-instance', () => {
  if (!win) return;
  if (win.isMinimized()) win.restore();
  win.focus();
});

app.whenReady().then(async () => {
  try {
    let url = process.env.GETWORT_DEV_URL;
    if (!url) {
      const webDir = findWebDir();
      if (webDir) process.env.GETWORT_WEB_DIR = webDir;
      process.env.GETWORT_DATA_DIR = dataDir;
      process.env.GETWORT_DESKTOP = '1';
      const engine = await loadEngine();
      server = await engine.startServer({ port: 0, host: '127.0.0.1', dataDir, desktop: true });
      manager = server.manager;
      wireNotifications();
      applySettings(manager.settings);
      url = server.url;
    }
    createWindow(url);
  } catch (err) {
    const { dialog } = await import('electron');
    dialog.showErrorBox('GetWort could not start', String(err instanceof Error ? err.stack : err));
    app.quit();
  }
});

app.on('activate', () => {
  if (!win && server) createWindow(server.url);
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') app.quit();
});

app.on('before-quit', () => {
  if (clipboardTimer) clearInterval(clipboardTimer);
  try {
    manager?.shutdown();
    server?.server?.close();
  } catch {
    /* shutting down anyway */
  }
});

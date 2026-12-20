#!/usr/bin/env node
/**
 * Assembles a tiny app folder (engine + built UI + Electron main) and asks
 * electron-builder for installers. Works on Linux (AppImage, deb) and Windows
 * (NSIS installer, portable exe) — each platform builds its own targets.
 *
 *   npm run dist            # installers
 *   npm run dist -- --dir   # unpacked app, handy for a quick smoke test
 */
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const desktop = path.join(root, 'desktop');
const staging = path.join(root, 'dist-desktop', 'app');
const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
const unpacked = process.argv.includes('--dir');

const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));

function run(command, args, cwd) {
  const result = spawnSync(command, args, {
    cwd,
    stdio: 'inherit',
    shell: process.platform === 'win32',
    env: process.env,
  });
  if (result.status !== 0) process.exit(result.status ?? 1);
}

function log(message) {
  console.log(`[getwort] ${message}`);
}

const engine = path.join(root, 'server', 'dist', 'index.js');
const ui = path.join(root, 'web', 'dist', 'index.html');
if (!fs.existsSync(engine) || !fs.existsSync(ui)) {
  log('building engine and UI first…');
  run(npm, ['run', 'build'], root);
}

if (!fs.existsSync(path.join(desktop, 'node_modules', 'electron'))) {
  log('installing desktop dependencies (electron, electron-builder)…');
  run(npm, ['install'], desktop);
}

log('staging the app…');
fs.rmSync(path.join(root, 'dist-desktop'), { recursive: true, force: true });
fs.mkdirSync(staging, { recursive: true });
fs.cpSync(path.join(root, 'server', 'dist'), path.join(staging, 'server', 'dist'), { recursive: true });
fs.cpSync(path.join(root, 'web', 'dist'), path.join(staging, 'web', 'dist'), { recursive: true });
fs.copyFileSync(path.join(desktop, 'main.mjs'), path.join(staging, 'main.mjs'));
fs.mkdirSync(path.join(staging, 'build'), { recursive: true });
for (const icon of ['icon.png', 'icon.ico', 'tray.png']) {
  const source = path.join(root, 'build', icon);
  if (fs.existsSync(source)) fs.copyFileSync(source, path.join(staging, 'build', icon));
}

const desktopPackage = JSON.parse(fs.readFileSync(path.join(desktop, 'package.json'), 'utf8'));
const electronVersion = desktopPackage.devDependencies?.electron ?? '^33.0.0';

const appPackage = {
  name: 'getwort',
  productName: 'GetWort',
  version: pkg.version,
  description: 'Fast, beautiful, open-source download manager for Windows and Linux.',
  author: { name: 'GetWort', email: 'getwort@users.noreply.github.com' },
  license: 'MIT',
  type: 'module',
  main: 'main.mjs',
  // electron-builder reads the Electron version from the app package.
  devDependencies: { electron: electronVersion },
};
fs.writeFileSync(path.join(staging, 'package.json'), `${JSON.stringify(appPackage, null, 2)}\n`);
fs.writeFileSync(path.join(staging, 'LICENSE'), fs.readFileSync(path.join(root, 'LICENSE'), 'utf8'));

log('running electron-builder…');
run(npm, ['exec', '--', 'electron-builder', '--config', 'electron-builder.yml', ...(unpacked ? ['--dir'] : [])], desktop);

const release = path.join(root, 'release');
if (fs.existsSync(release)) {
  const artifacts = fs
    .readdirSync(release, { withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => entry.name);
  log(`done — ${release}`);
  for (const artifact of artifacts) console.log(`   • ${artifact}`);
}

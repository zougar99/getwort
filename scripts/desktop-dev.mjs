#!/usr/bin/env node
/** Opens GetWort in a real desktop window, using the built engine + UI. */
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const desktop = path.join(root, 'desktop');
const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
const run = (args, cwd) => spawnSync(npm, args, { cwd, stdio: 'inherit', shell: process.platform === 'win32' });

if (!fs.existsSync(path.join(desktop, 'node_modules', 'electron'))) {
  console.log('[getwort] installing Electron (first run only)…');
  if (run(['install'], desktop).status !== 0) process.exit(1);
}

if (!fs.existsSync(path.join(root, 'server', 'dist', 'index.js')) || !fs.existsSync(path.join(root, 'web', 'dist', 'index.html'))) {
  console.log('[getwort] building engine and UI…');
  if (run(['run', 'build'], root).status !== 0) process.exit(1);
}

console.log('[getwort] opening the desktop window…');
process.exit(run(['start'], desktop).status ?? 0);

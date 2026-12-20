#!/usr/bin/env node
/**
 * Runs the API/engine and the Vite dev server together.
 * The browser talks to Vite, which proxies /api to the engine on :5178.
 */
import { spawn } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
const apiPort = process.env.GETWORT_PORT ?? '5178';
const webPort = process.env.GETWORT_WEB_PORT ?? '5173';

const children = [];
let shuttingDown = false;

function run(name, args, env) {
  const child = spawn(npm, args, {
    cwd: root,
    env: { ...process.env, ...env },
    stdio: 'inherit',
    shell: process.platform === 'win32',
  });
  child.on('exit', (code) => {
    if (shuttingDown) return;
    console.log(`\n[getwort] ${name} exited with code ${code}. Shutting down.`);
    shutdown(code ?? 0);
  });
  children.push(child);
  return child;
}

function shutdown(code = 0) {
  if (shuttingDown) return;
  shuttingDown = true;
  for (const child of children) {
    try {
      if (process.platform === 'win32') spawn('taskkill', ['/pid', String(child.pid), '/f', '/t']);
      else child.kill('SIGTERM');
    } catch {
      /* already gone */
    }
  }
  setTimeout(() => process.exit(code), 250);
}

process.on('SIGINT', () => shutdown(0));
process.on('SIGTERM', () => shutdown(0));

console.log('');
console.log('  GetWort — development mode');
console.log(`  UI        http://localhost:${webPort}`);
console.log(`  Engine    http://127.0.0.1:${apiPort}/api/health`);
console.log('');

run('engine', ['run', 'dev', '--workspace', 'server'], { GETWORT_PORT: apiPort });
run('web', ['run', 'dev', '--workspace', 'web'], { GETWORT_WEB_PORT: webPort, GETWORT_API: `http://127.0.0.1:${apiPort}` });

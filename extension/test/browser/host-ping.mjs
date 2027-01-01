/**
 * The host, by hand, the way a browser starts it.
 *
 * Chromium launches a native host with the caller's origin as the first argument
 * and speaks framed JSON on stdin/stdout: a 4-byte little-endian length, then UTF-8
 * JSON. This sends one `ping` and prints the reply, so a host that cannot start -
 * or that reads its own arguments as a typo - fails here in seconds, with a reason,
 * instead of six minutes later as "Native host has exited" inside a browser.
 *
 * Run: node extension/test/browser/host-ping.mjs <path-to-getwort-host>
 */
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..', '..', '..');
const candidate = process.argv[2] || join(root, 'target', 'release', process.platform === 'win32' ? 'getwort-host.exe' : 'getwort-host');
const host = existsSync(candidate) ? candidate : `${candidate}.exe`;
if (!existsSync(host)) {
  console.error(`no host binary at ${host}`);
  process.exit(1);
}

const payload = Buffer.from(JSON.stringify({ cmd: 'ping' }), 'utf8');
const frame = Buffer.alloc(4 + payload.length);
frame.writeUInt32LE(payload.length, 0);
payload.copy(frame, 4);

const child = spawn(host, ['chrome-extension://elejdlbdkkmokmoppaegakokkejkkgbb/'], {
  stdio: ['pipe', 'pipe', 'pipe'],
});

let stdout = Buffer.alloc(0);
child.stdout.on('data', (chunk) => {
  stdout = Buffer.concat([stdout, chunk]);
});
child.stderr.on('data', (chunk) => process.stderr.write(chunk));
const timer = setTimeout(() => {
  console.error('the host did not answer within 15 s');
  child.kill();
  process.exit(1);
}, 15_000);

child.on('close', (code) => {
  clearTimeout(timer);
  if (stdout.length < 4) {
    console.error(`the host wrote ${stdout.length} bytes and exited with ${code}`);
    process.exit(1);
  }
  const length = stdout.readUInt32LE(0);
  const body = stdout.subarray(4, 4 + length).toString('utf8');
  console.log(`reply: ${body}`);
  if (!body.includes('"port"')) {
    console.error('the reply has no port: the host could not see an engine');
    process.exit(1);
  }
});

child.stdin.end(frame);

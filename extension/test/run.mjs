/**
 * Build, then test — in that order, every time.
 *
 * Three of the suites run the *built* service worker (`dist/chrome/background.js`)
 * because that is what a browser loads; testing the source instead would let a
 * bundling mistake ship. So the bundle is produced first and never cached.
 *
 * Usage: node test/run.mjs [--no-build]
 */
import { spawnSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..');

if (!process.argv.includes('--no-build')) {
  const build = spawnSync(process.execPath, [join(root, 'scripts', 'build.mjs')], {
    cwd: root,
    stdio: 'inherit',
  });
  if (build.status !== 0) process.exit(build.status ?? 1);
}

const suites = ['sniffer', 'capture', 'pairing', 'diagnose', 'i18n', 'compat'];
let failed = 0;
for (const suite of suites) {
  console.log(`\n=== ${suite} ===`);
  const run = spawnSync(process.execPath, [join(here, `${suite}.test.mjs`)], {
    cwd: root,
    stdio: 'inherit',
  });
  if (run.status !== 0) failed += 1;
}

console.log(`\n${suites.length - failed}/${suites.length} suites passed`);
process.exit(failed === 0 ? 0 : 1);

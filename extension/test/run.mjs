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
// The assertions are counted here, not in each suite: a suite that printed its own
// total ("24 passed") while the run as a whole made 169 assertions is how a
// misquote gets into a pull request. Every `PASS` and `ok` line is one assertion.
let assertions = 0;
for (const suite of suites) {
  console.log(`\n=== ${suite} ===`);
  const run = spawnSync(process.execPath, [join(here, `${suite}.test.mjs`)], {
    cwd: root,
    encoding: 'utf8',
  });
  const output = `${run.stdout || ''}${run.stderr || ''}`;
  process.stdout.write(output);
  const passed = output.match(/^(?:PASS|ok) /gm) || [];
  const broken = output.match(/^(?:FAIL|not ok) /gm) || [];
  assertions += passed.length;
  console.log(`${suite}: ${passed.length} assertions, ${broken.length} failed`);
  if (run.status !== 0 || broken.length > 0) failed += 1;
}

console.log(`\n${suites.length - failed}/${suites.length} suites, ${assertions} assertions, failed: ${failed}`);
process.exit(failed === 0 ? 0 : 1);

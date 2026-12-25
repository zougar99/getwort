/**
 * The verdict, run for real: `diagnose.js` is loaded into a VM and asked the
 * same questions the popup and the checks page ask.
 *
 * What matters here is not that each cause is recognised — it is the *order*.
 * A browser with no running background also has no site access as far as the
 * page can tell, and a closed app also fails the capture probe. Reporting the
 * later symptom instead of the first cause is exactly how "it does not work"
 * turns into a week of guessing.
 *
 * Run: node extension/test/diagnose.test.mjs
 */
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import vm from 'node:vm';

const here = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(join(here, '..', 'diagnose.js'), 'utf8');

const sandbox = { module: { exports: {} } };
vm.createContext(sandbox);
vm.runInContext(source, sandbox, { filename: 'diagnose.js' });
const diagnose = sandbox.GetwortDiagnose || sandbox.module.exports.diagnose;

let passed = 0;
let failed = 0;
function eq(actual, expected, label) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) {
    passed += 1;
    console.log(`PASS  ${label}`);
  } else {
    failed += 1;
    console.log(`FAIL  ${label}\n        expected ${JSON.stringify(expected)}\n        got      ${JSON.stringify(actual)}`);
  }
}

const healthy = { background: true, siteAccess: true, engine: 'ok', takeover: true, captureMode: 'blocking' };

eq(diagnose(healthy).key, 'ready', 'everything answering is ready');
eq(diagnose(healthy).ok, true, 'and says so with ok:true');

// The order of causes: strictly the first broken link.
eq(
  diagnose({ ...healthy, background: false, siteAccess: false, engine: 'missing' }).key,
  'no-background',
  'a dead background outranks every later symptom',
);
eq(
  diagnose({ ...healthy, background: false }).action,
  'open-setup',
  'a dead background sends you to the build instructions, not to the app',
);
eq(
  diagnose({ ...healthy, siteAccess: false, engine: 'missing' }).key,
  'no-site-access',
  'site access outranks the app being closed',
);
eq(diagnose({ ...healthy, siteAccess: null }).key, 'ready', 'unknown site access is not treated as granted-off');
eq(diagnose({ ...healthy, engine: 'missing' }).key, 'engine-missing', 'a closed app is named');
eq(diagnose({ ...healthy, engine: 'unpaired' }).action, 'open-options', 'an unpaired engine goes to Pairing');
eq(diagnose({ ...healthy, takeover: false }).action, 'enable', 'capture off offers the switch');
eq(diagnose({ ...healthy, takeover: false }).key, 'takeover-off', 'capture off is not called anything else');
eq(diagnose({ ...healthy, captureMode: 'none' }).key, 'no-hook', 'no hook at all is its own state');
eq(diagnose({ ...healthy, captureMode: 'onCreated' }).ok, true, 'the post-hoc hook still counts as working');
eq(
  diagnose({ ...healthy, captureMode: 'onCreated' }).why.includes('downloads.onCreated'),
  true,
  'and the explanation names which hook is in use',
);

// No input at all must not throw: the popup calls this before anything loaded.
eq(diagnose(undefined).key, 'ready', 'no input means defaults, not a crash');

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

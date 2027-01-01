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
const source = readFileSync(join(here, '..', 'src', 'diagnose.ts'), 'utf8');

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

// The key-only mode: capture is on, the hook exists, and nothing is captured.
const healthy2 = { ...healthy, holdToCapture: false };
eq(diagnose(healthy2).key, 'ready', 'the normal mode stays ready');
eq(
  diagnose({ ...healthy, holdToCapture: true }).key,
  'hold-to-capture',
  'key-only capture is reported as its own state, not as ready',
);
eq(
  diagnose({ ...healthy, holdToCapture: true }).action,
  'unhold',
  'and the fix is the one-click switch, not a docs link',
);
eq(
  diagnose({ ...healthy, holdToCapture: true, engine: 'missing' }).key,
  'engine-missing',
  'a closed app is still reported before the capture mode',
);
eq(
  diagnose({ ...healthy, holdToCapture: true, takeover: false }).key,
  'hold-to-capture',
  'key-only outranks "capture off" because turning it on alone would not fix it',
);

// The engine's refusals are not all failures, and one of them reads like one.
const friendly = sandbox.GetwortFriendlyError;
eq(
  friendly('Already in the list'),
  'already queued — the app has this link in its list already',
  'a duplicate is stated as "already queued", not as a failure',
);
eq(
  friendly('Only http:// and https:// links are supported').startsWith('that link is not http(s)'),
  true,
  'a non-http link says what the engine accepts',
);
eq(friendly('').includes('did not answer'), true, 'an empty error is the app not answering');
eq(friendly(undefined).includes('did not answer'), true, 'a missing error is the same thing');
eq(friendly('boom').valueOf(), 'boom', 'an unknown message is passed through untouched');
eq(friendly(401).includes('pair again'), true, 'a 401 points at pairing');

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

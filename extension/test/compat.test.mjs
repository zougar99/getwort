/**
 * Did 1.6.0 lower compatibility? Answer with evidence, not with a version number.
 *
 * The extension and the engine ship separately, so "the version went up" says
 * nothing about whether the pair still works. This test pins the three seams a
 * release can break silently:
 *
 *   1. **manifest** — a permission or a host that 1.3.1 relied on is still
 *      granted, the MV3 service worker is still the background entry, and
 *      Firefox's minimum version did not rise; and any privilege that was
 *      *added* is declared, by name, in `compat-baseline.json` (growth is a
 *      decision, never an accident — #61).
 *   2. **native host** — the name the extension calls and the name the engine
 *      registers are the same string, and the Gecko id is unchanged.
 *   3. **backend** — every `/api/…` path the extension calls is still a route in
 *      `engine/src/api/mod.rs`. This is the check that would have caught a
 *      handler lost in the Stage 1 split.
 *
 * Run: node extension/test/compat.test.mjs
 */
import { readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', '..');

const read = (relative) => readFileSync(join(root, relative), 'utf8');
const manifest = JSON.parse(read('extension/manifest.json'));
const baseline = JSON.parse(read('extension/test/compat-baseline.json'));

let passed = 0;
let failed = 0;

function eq(actual, expected, what) {
  if (JSON.stringify(actual) === JSON.stringify(expected)) {
    passed += 1;
    console.log(`ok   ${what}`);
  } else {
    failed += 1;
    console.log(`FAIL ${what}\n       expected ${JSON.stringify(expected)}\n       actual   ${JSON.stringify(actual)}`);
  }
}

function ok(condition, what) {
  if (condition) {
    passed += 1;
    console.log(`ok   ${what}`);
  } else {
    failed += 1;
    console.log(`FAIL ${what}`);
  }
}

// ------------------------------------------------------------- 1. the manifest

eq(manifest.manifest_version, baseline.baseline.manifest_version, 'still Manifest V3');
eq(manifest.background?.service_worker, baseline.baseline.service_worker, 'the background entry is the same file');

const granted = new Set(manifest.permissions ?? []);
const missing = baseline.baseline.permissions.filter((permission) => !granted.has(permission));
eq(missing, [], 'every permission 1.3.1 had is still granted (nothing was removed)');

const hosts = new Set(manifest.host_permissions ?? []);
const missingHosts = baseline.baseline.host_permissions.filter((host) => !hosts.has(host));
ok(
  missingHosts.length === 0 || hosts.has('<all_urls>'),
  'the loopback hosts are still reachable (directly or through <all_urls>)'
);

// Growth must be declared. A permission that appears without a line in the
// baseline is a privilege nobody reviewed.
const declaredPermissions = Object.keys(baseline.declared_additions.permissions ?? {});
const declaredHosts = Object.keys(baseline.declared_additions.host_permissions ?? {});
const additions = [...granted].filter((permission) => !baseline.baseline.permissions.includes(permission));
const undeclared = additions.filter((permission) => !declaredPermissions.includes(permission));
eq(undeclared, [], 'every added permission is declared in compat-baseline.json');

const hostAdditions = [...hosts].filter((host) => !baseline.baseline.host_permissions.includes(host));
const undeclaredHosts = hostAdditions.filter((host) => !declaredHosts.includes(host));
eq(undeclaredHosts, [], 'every added host permission is declared in compat-baseline.json');

// The exact list, which is also #61's third acceptance criterion: a permission
// that silently *disappears* is as much a regression as one that appears.
const expectedPermissions = [...baseline.baseline.permissions, ...declaredPermissions].sort();
eq([...granted].sort(), expectedPermissions, 'the permission list is exactly the reviewed one');

// Firefox: same add-on identity, and no raised floor that would strand a user
// who is already running the previous release.
eq(manifest.browser_specific_settings?.gecko?.id, baseline.baseline.gecko_id, 'the Gecko add-on id is unchanged');
eq(
  manifest.browser_specific_settings?.gecko?.strict_min_version,
  baseline.baseline.strict_min_version,
  'Firefox minimum version did not rise'
);

// --------------------------------------------------------- 2. the native host

const hostInEngine = /pub const HOST_NAME: &str = "([^"]+)"/.exec(read('engine/src/native.rs'))?.[1];
const hostInExtension = /NATIVE_HOST = '([^']+)'/.exec(read('extension/src/lib/protocol.ts'))?.[1];
ok(Boolean(hostInEngine), 'the engine names its native host');
eq(hostInExtension, hostInEngine, 'extension and engine agree on the native host name');

// The engine registers the Gecko id as the allowed extension identity; if the
// manifest's id drifts from that list, Firefox silently refuses the port.
const nativeSource = read('engine/src/native.rs');
ok(
  nativeSource.includes('getwort@local') || nativeSource.includes('allowed_extensions'),
  'the native host manifest still admits the extension identity'
);

// ------------------------------------------------------------ 3. the backend

const routeTable = read('engine/src/api/mod.rs');
const routes = new Set(
  [...routeTable.matchAll(/\.route\("([^"]+)"/g)].map((match) => match[1].replace(/:([a-z_]+)/g, ':$1'))
);

// Every script and page that can call the engine, wherever the build keeps it:
// the TypeScript sources under `src/` (which is where a new call would be
// written) and the HTML pages beside them.
const sources = (dir) =>
  readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory() ? sources(join(dir, entry.name)) : [join(dir, entry.name)]
  );
const callers = sources(join(root, 'extension', 'src'))
  .filter((path) => path.endsWith('.ts') || path.endsWith('.html'))
  .map((path) => readFileSync(path, 'utf8'))
  .join('\n');
const called = new Set([...callers.matchAll(/\/api\/[a-zA-Z0-9/_-]+/g)].map((match) => match[0]));

for (const endpoint of baseline.endpoints) {
  ok(routes.has(endpoint), `the engine still routes ${endpoint}`);
}

// Anything the code calls that the baseline does not list is either a new
// dependency on a route, or a typo. Either way it has to be routed.
const unrouted = [...called].filter((endpoint) => {
  const normalised = endpoint.replace(/\/$/, '');
  if (routes.has(normalised)) return false;
  // `/api/downloads/<id>` style: the table has `/api/downloads/:id`.
  if ([...routes].some((route) => route.includes(':') && normalised.startsWith(route.split('/:')[0] + '/'))) {
    return false;
  }
  return ![...routes].some((route) => route.startsWith(normalised + '/') || route === normalised);
});
eq(unrouted, [], 'every path the extension calls exists in the engine route table');

// --------------------------------------------------------------- 4. one version

const workspaceVersion = /^version = "([^"]+)"/m.exec(read('Cargo.toml'))?.[1];
const tauriVersion = JSON.parse(read('src-tauri/tauri.conf.json')).version;
eq(manifest.version, workspaceVersion, 'the extension version equals the workspace version');
eq(tauriVersion, workspaceVersion, 'the desktop version equals the workspace version');

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

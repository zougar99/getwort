/**
 * Round 4 — runtime verification against the REAL engine binary.
 *
 * This is not a fixture: it drives `getwort-server` over loopback HTTP exactly
 * as a REST client (and the CLI channel) would, exercises the native-messaging
 * host over stdio with a simulated browser peer, and proves the approval
 * lifecycle end-to-end including the moment an approved command actually runs.
 *
 * Requires: a running engine (env GETWORT_E2E_URL, default http://127.0.0.1:5197),
 * built from this tree, with a scratch data dir. NOT the default config run —
 * Phase A flips authRequired on and back off on a throwaway data dir.
 *
 * Run: node tools/e2e/real-engine.mjs
 */
import { execFileSync } from 'node:child_process';
import { existsSync, rmSync, mkdirSync, writeFileSync, readFileSync } from 'node:fs';
import http from 'node:http';

const BASE = process.env.GETWORT_E2E_URL ?? 'http://127.0.0.1:5197';
const MARKER = '/tmp/gw-e2e-data/marker-e2e.txt';
const HOME_E2E = process.env.GETWORT_E2E_HOME ?? '/tmp/gw-e2e-home';

let passed = 0;
let failed = 0;
function ok(label, condition, detail = '') {
  if (condition) {
    passed += 1;
    console.log(`PASS  ${label}`);
  } else {
    failed += 1;
    console.log(`FAIL  ${label}${detail ? `\n        ${detail}` : ''}`);
  }
}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function httpJson(method, path, { token, body } = {}) {
  const response = await fetch(`${BASE}${path}`, {
    method,
    headers: {
      ...(body ? { 'Content-Type': 'application/json' } : {}),
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: body ? JSON.stringify(body) : undefined,
  });
  let parsed = null;
  try {
    parsed = await response.json();
  } catch {
    parsed = null;
  }
  return { status: response.status, body: parsed };
}

// ---------------------------------------------------------------- Phase A
console.log('== Phase A — committed default posture (F-20 context) ==');
{
  const health = await httpJson('GET', '/api/health');
  ok('health endpoint answers (committed default)',
    health.status === 200 && health.body?.ok === true && health.body?.tokenRequired === false);

  const settings = await httpJson('GET', '/api/settings');
  const raw = JSON.stringify(settings.body ?? {});
  ok('settings redact credentials (no apiToken/hfToken anywhere)',
    settings.status === 200 && !raw.includes('apiToken') && !raw.includes('hfToken'));

  const flip = await httpJson('PATCH', '/api/settings', { body: { authRequired: true } });
  // The minted token deliberately never rides an HTTP response; it is written
  // to the 0600 api_token file at the data dir (that is the CLI/host channel).
  const token = readFileSync(`${process.env.GETWORT_E2E_DATA ?? '/tmp/gw-e2e-data'}/api_token`, 'utf8').trim();
  ok('authRequired=true accepted and a token was minted at the data dir', flip.status === 200 && token.length > 20);

  const noAuth = await httpJson('GET', '/api/approvals');
  ok('mandatory mode: unauthenticated /api/approvals refused', noAuth.status === 401 || noAuth.status === 403);
  const addNoAuth = await httpJson('POST', '/api/downloads', { body: { url: 'http://127.0.0.1:5197/api/health', start: false } });
  ok('mandatory mode: unauthenticated download refused', addNoAuth.status === 401 || addNoAuth.status === 403);
  const withAuth = await httpJson('GET', '/api/approvals', { token });
  ok('mandatory mode: authenticated /api/approvals works', withAuth.status === 200);

  // The native host supplies its own credential from the 0600 file — this is
  // the channel a paired extension actually rides on.
  const ping = execFileSync('/tmp/gw-engine-check/target/debug/getwort-host', ['chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/'], {
    env: { ...process.env, GETWORT_DATA_DIR: '/tmp/gw-e2e-data', HOME: HOME_E2E },
    input: frame({ id: 1, cmd: 'ping' }),
    timeout: 15000,
  });
  const pong = parseFrame(ping);
  ok('native host answers a simulated Chromium ping (token from 0600 file)',
    pong?.ok === true && pong?.tokenRequired === true, JSON.stringify(pong));
  const proxied = execFileSync('/tmp/gw-engine-check/target/debug/getwort-host', [], {
    env: { ...process.env, GETWORT_DATA_DIR: '/tmp/gw-e2e-data', HOME: HOME_E2E },
    input: frame({ id: 2, cmd: 'request', method: 'GET', path: '/api/approvals' }),
    timeout: 15000,
  });
  const proxiedBody = parseFrame(proxied);
  ok('native host proxies an authenticated request without a caller token',
    proxiedBody?.ok === true && proxiedBody?.status === 200, JSON.stringify(proxiedBody).slice(0, 200));
  const badPath = execFileSync('/tmp/gw-engine-check/target/debug/getwort-host', [], {
    env: { ...process.env, GETWORT_DATA_DIR: '/tmp/gw-e2e-data', HOME: HOME_E2E },
    input: frame({ id: 3, cmd: 'request', method: 'GET', path: '/etc/passwd' }),
    timeout: 15000,
  });
  const badPathBody = parseFrame(badPath);
  ok('native host refuses to proxy a non-/api path', badPathBody?.ok === false, JSON.stringify(badPathBody));

  globalThis.__e2eToken = token;
}

// ---------------------------------------------------------------- Phase B
console.log('== Phase B — download, pipeline, approval lifecycle on the real engine ==');
{
  const token = globalThis.__e2eToken;
  rmSync(MARKER, { force: true });

  const added = await httpJson('POST', '/api/downloads', {
    token,
    body: { url: 'http://127.0.0.1:5197/api/health', start: true },
  });
  const addedRecord = Array.isArray(added.body?.added) ? added.body.added[0] : null;
  ok('download record created', added.status === 200 && Boolean(addedRecord?.id), JSON.stringify(added.body).slice(0, 200));

  const id = addedRecord?.id;
  let record = null;
  for (let attempt = 0; attempt < 40; attempt += 1) {
    await sleep(250);
    const state = await httpJson('GET', '/api/state', { token });
    const downloads = Array.isArray(state.body?.downloads) ? state.body.downloads
      : Array.isArray(state.body) ? state.body : [];
    record = downloads.find((entry) => entry.id === id) ?? null;
    if (record && ['completed', 'failed'].includes(record.status)) break;
  }
  ok('download completed (engine → itself over loopback)', record?.status === 'completed',
    record ? `status=${record.status} error=${record.error ?? ''}` : 'never appeared in /api/state');

  const pipeline = {
    id: 'round4-e2e',
    name: 'round4-e2e',
    enabled: true,
    extensions: [],
    hosts: [],
    minSize: 0,
    steps: [{ kind: 'command', value: `/usr/bin/touch ${MARKER}` }],
  };
  const patched = await httpJson('PATCH', '/api/settings', { token, body: { pipelines: [pipeline] } });
  ok('pipeline rule stored', patched.status === 200, JSON.stringify(patched.body).slice(0, 120));

  const run = await httpJson('POST', '/api/pipelines/run', { token, body: { pipelineId: 'round4-e2e' } });
  const lines = run.body?.lines ?? [];
  const queued = lines.find((line) => /command: awaiting approval exec:([0-9a-f]+)/.test(line));
  ok('pipeline queued an approval instead of executing', Boolean(queued), JSON.stringify(lines));
  const approvalId = queued?.match(/exec:([0-9a-f]+)/)?.[1] ?? null;

  const approvals = await httpJson('GET', '/api/approvals', { token });
  const listed = (approvals.body?.approvals ?? []).find((entry) => entry.id === approvalId);
  ok('pending approval is listed with a bound argv', Boolean(listed) && /touch/.test(listed?.argvDisplay ?? ''),
    JSON.stringify(approvals.body));

  const denied = await httpJson('POST', `/api/approvals/${approvalId}/deny`, { token });
  const replay = await httpJson('POST', `/api/approvals/${approvalId}/deny`, { token });
  ok('deny decides once (200)', denied.status === 200);
  ok('deny replay is refused (409)', replay.status === 409);
  ok('a denied command never ran (no marker file)', !existsSync(MARKER));

  // Second run: approve for real, and watch the marker file appear.
  const run2 = await httpJson('POST', '/api/pipelines/run', { token, body: { pipelineId: 'round4-e2e' } });
  const queued2 = (run2.body?.lines ?? []).find((line) => /command: awaiting approval exec:([0-9a-f]+)/.test(line));
  const approvalId2 = queued2?.match(/exec:([0-9a-f]+)/)?.[1] ?? null;
  const approved = await httpJson('POST', `/api/approvals/${approvalId2}/approve`, { token });
  let ran = false;
  for (let attempt = 0; attempt < 20; attempt += 1) {
    await sleep(250);
    if (existsSync(MARKER)) { ran = true; break; }
  }
  ok('an approved argv actually executes (marker file appeared)', approved.status === 200 && ran,
    `approved=${approved.status} marker=${existsSync(MARKER)}`);

  // A6 native install: pending, listed, denied, nothing written.
  const install = await httpJson('POST', '/api/native/install', {
    token,
    body: { extensionId: 'b'.repeat(32) },
  });
  ok('native install queues an approval, writes nothing', install.status === 200 && install.body?.pending === true);
  const dockMatter = await httpJson('GET', '/api/approvals', { token });
  const installApproval = (dockMatter.body?.approvals ?? []).find((entry) => entry.action === 'native-install');
  ok('native-install approval listed, bound to the exact id',
    Boolean(installApproval) && (installApproval?.argvDisplay ?? '').includes('b'.repeat(32)),
    JSON.stringify(dockMatter.body));
  await httpJson('POST', `/api/approvals/${installApproval.id}/deny`, { token });
  const afterDeny = await httpJson('GET', '/api/approvals', { token });
  ok('denying the A6 approval consumes it', (afterDeny.body?.approvals ?? []).length === 0);
  const manifest = `${HOME_E2E}/.config/google-chrome/NativeMessagingHosts/com.getwort.host.json`;
  const manifestFx = `${HOME_E2E}/.mozilla/native-messaging-hosts/com.getwort.host.json`;
  ok('no browser manifest was written under the scratch HOME',
    !existsSync(manifest) && !existsSync(manifestFx));
}

// ---------------------------------------------------------------- Phase B3
console.log('== Phase B3 — A6 approved native-install really writes manifests ==');
{
  const token = globalThis.__e2eToken;
  const id = 'a'.repeat(32);
  const install = await httpJson('POST', '/api/native/install', {
    token,
    body: { extensionId: id },
  });
  const approvalId = install.body?.approvalId;
  ok('native-install queued for approval', install.status === 200 && Boolean(approvalId));

  const approved = await httpJson('POST', `/api/approvals/${approvalId}/approve`, { token });
  ok('native-install approval accepted (200)', approved.status === 200);

  const chromeManifest = `${HOME_E2E}/.config/google-chrome/NativeMessagingHosts/com.getwort.host.json`;
  const firefoxManifest = `${HOME_E2E}/.mozilla/native-messaging-hosts/com.getwort.host.json`;
  let chrome = null;
  let firefox = null;
  for (let attempt = 0; attempt < 20; attempt += 1) {
    await sleep(250);
    if (existsSync(chromeManifest) && existsSync(firefoxManifest)) break;
  }
  try { chrome = JSON.parse(readFileSync(chromeManifest, 'utf8')); } catch {}
  try { firefox = JSON.parse(readFileSync(firefoxManifest, 'utf8')); } catch {}
  const expectedHost = process.env.GETWORT_E2E_HOST_BIN ?? '/tmp/gw-engine-check/target/debug/getwort-host';
  ok('approved install wrote the chromium manifest', Boolean(chrome));
  ok('approved install made the mozilla manifest too', Boolean(firefox));
  ok('chromium manifest points at the getwort-host binary (never the server)',
    chrome?.path === expectedHost, chrome?.path);
  ok('chromium manifest carries the exact approved extension id',
    Array.isArray(chrome?.allowed_origins) && chrome.allowed_origins.includes(`chrome-extension://${id}/`),
    JSON.stringify(chrome?.allowed_origins));
  ok('mozilla manifest lists allowed_extensions (not origins)',
    Array.isArray(firefox?.allowed_extensions) && firefox.allowed_extensions.length > 0);

  const uninstall = await httpJson('POST', '/api/native/uninstall', { token });
  ok('uninstall removes the manifests again',
    uninstall.status === 200 && !existsSync(chromeManifest) && !existsSync(firefoxManifest),
    JSON.stringify(uninstall.body).slice(0, 200));
}

// ---------------------------------------------------------------- Phase B2
console.log('== Phase B2 — SEC-09 armed gate on the real engine ==');
{
  const token = globalThis.__e2eToken;
  const allowed = '/tmp/gw-e2e-data/allowed';
  mkdirSync(allowed, { recursive: true });
  writeFileSync(`${allowed}/probe.txt`, 'getwort');
  const patched = await httpJson('PATCH', '/api/settings', { token, body: { approvedDownloadRoots: [allowed] } });
  ok('approvedDownloadRoots armed', patched.status === 200);

  const hashEtc = await httpJson('POST', '/api/tools/hash', { token, body: { path: '/etc/passwd', algorithm: 'sha256' } });
  ok('armed: hashing outside the roots is refused (403)', hashEtc.status === 403);
  const hashIn = await httpJson('POST', '/api/tools/hash', { token, body: { path: `${allowed}/probe.txt`, algorithm: 'sha256' } });
  ok('armed: hashing inside the roots is allowed (200)', hashIn.status === 200);
  const browseEtc = await httpJson('GET', '/api/browse?path=/etc', { token });
  ok('armed: browse outside the roots is refused (403)', browseEtc.status === 403);
  const spaceEtc = await httpJson('GET', '/api/space?path=/etc', { token });
  ok('armed: space outside the roots is refused (403)', spaceEtc.status === 403);

  const disarmed = await httpJson('PATCH', '/api/settings', { token, body: { approvedDownloadRoots: [] } });
  ok('approvedDownloadRoots disarmed (open gate restored)', disarmed.status === 200);
}

// ---------------------------------------------------------------- Phase A2
console.log('== Phase A2 — restore the committed default ==');
{
  const token = globalThis.__e2eToken;
  const flip = await httpJson('PATCH', '/api/settings', { token, body: { authRequired: false } });
  ok('authRequired restored to the committed default (false)', flip.status === 200);
  const healthLocked = await httpJson('GET', '/api/health');
  // Documented build semantics: a set token locks /api regardless of the flag;
  // re-opening requires clearing the token. Verify that, not a wrong guess.
  ok('token stays set after flip-off, so /api stays locked (fail-safe, documented)',
    healthLocked.body?.tokenRequired === true);
  const stillLocked = await httpJson('GET', '/api/approvals');
  ok('unauthenticated /api/approvals still refused while the token exists', stillLocked.status === 401 || stillLocked.status === 403);
  const cleared = await httpJson('PATCH', '/api/settings', { token, body: { apiToken: '' } });
  ok('clearing the token re-opens the loopback API (explicit, by design)', cleared.status === 200);
  const healthOpen = await httpJson('GET', '/api/health');
  ok('engine is back to the committed default posture (tokenRequired false)', healthOpen.body?.tokenRequired === false);
}

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

// ---------------------------------------------------------------- helpers
function frame(message) {
  const payload = Buffer.from(JSON.stringify(message), 'utf8');
  const header = Buffer.alloc(4);
  header.writeUInt32LE(payload.length, 0);
  return Buffer.concat([header, payload]);
}

function parseFrame(buffer) {
  if (buffer.length < 4) return null;
  const length = buffer.readUInt32LE(0);
  try {
    return JSON.parse(buffer.subarray(4, 4 + length).toString('utf8'));
  } catch {
    return null;
  }
}

/**
 * How the extension reaches the engine — and it is the same code whether the
 * native host answers or HTTP does.
 *
 * The order is deliberate: the native messaging pipe first (no port, no CORS, no
 * scan, and the host supplies the token), then a scan of `127.0.0.1:5178…5197`
 * whose answer has to introduce itself as GetWort. If a call fails outright the
 * scan runs again once, so an app restarted on a different port costs nothing.
 *
 * It lives here, typed, instead of in the service worker because every page
 * (`popup`, `options`, `diagnose`) asks the same questions and used to ask them
 * by sending a message to the worker and hoping the reply had the same shape.
 */
import {
  DEFAULT_PORT,
  PAIRING_TTL_MS,
  PORT_WINDOW,
  PROXIED_METHODS,
  type Disconnect,
  type EngineCapture,
  type HealthReport,
  type NativeMessage,
  type NativeReply,
  type ProxyMethod,
  NATIVE_HOST,
} from './protocol';

/** Where the popup and options page get their "not connected" wording. */
export type Notifier = (title: string, message: string) => void;

/** `{ port, notify }` — anything with the settings shape is accepted. */
export interface EngineConfig {
  port?: number;
  notify?: boolean;
}

export interface PairingState {
  token: string;
  expiresAt: number;
  expired: boolean;
}

export interface PortHit {
  port: number;
  health: HealthReport | null;
}

let notifyUser: Notifier = () => {};
/** Set once the app has been missed and the user told; do not repeat it. */
let warnedOffline = false;
let nativeUsable = true;
let cachedPort = 0;
let engineCapture: EngineCapture = {};
/**
 * `null` = not read yet, `true` = the running app answers 404 on `/api/capture`.
 *
 * The published app (v1.0.2) has no such route: it exposes `/api/downloads` and
 * nothing else for starting one. Without this the extension would ask for a
 * dialog that cannot open and give every download back to the browser.
 */
let engineMissingCapture: boolean | null = null;

export function setNotifier(notifier: Notifier): void {
  notifyUser = notifier;
}

/** The port last discovered, or 0. Kept for code that must not await. */
export function enginePort(): number {
  return cachedPort;
}

export function captureHints(): EngineCapture {
  return engineCapture;
}

export function missingCapture(): boolean | null {
  return engineMissingCapture;
}

export function setMissingCapture(value: boolean | null): void {
  engineMissingCapture = value;
}

export function apiBase(port: number): string {
  return `http://127.0.0.1:${port}`;
}

/**
 * A port answering 200 is not enough: another local tool could be listening
 * there. Only an engine that introduces itself as GetWort is adopted.
 */
export async function probe(port: number): Promise<HealthReport | null> {
  try {
    const response = await fetch(`${apiBase(port)}/api/health`, {
      cache: 'no-store',
      signal: AbortSignal.timeout(900),
    });
    if (!response.ok) return null;
    const data = (await response.json().catch(() => null)) as HealthReport | null;
    if (!data) return null;
    const ours =
      data.app === 'getwort' ||
      // Older engines: no `app`, but they do send this name.
      (typeof data.name === 'string' && data.name.toLowerCase() === 'getwort');
    return ours ? data : null;
  } catch {
    return null;
  }
}

/**
 * Find the engine: the port saved in the options first, then 5178…5197 in
 * parallel. The hit is cached in memory and in storage, so a restart of the app
 * on the same port costs nothing and a restart on a new port is one scan away.
 */
export async function discoverPort({ force = false }: { force?: boolean } = {}): Promise<number> {
  if (cachedPort && !force) return cachedPort;

  const { port: saved } = await chrome.storage.local.get({ port: DEFAULT_PORT });
  const candidates = new Set<number>([Number(saved) || DEFAULT_PORT]);
  for (let offset = 0; offset < PORT_WINDOW; offset += 1) candidates.add(DEFAULT_PORT + offset);

  const ports = [...candidates];
  const results: PortHit[] = await Promise.all(
    ports.map(async (port) => ({ port, health: await probe(port) })),
  );
  const hit = results.find((result) => result.health);
  const found = hit ? hit.port : 0;

  if (!found) {
    cachedPort = 0;
    return 0;
  }

  cachedPort = found;
  // A new port may be a new app: forget what the old one could not do.
  if (force) {
    engineMissingCapture = false;
    void chrome.storage.local.set({ engineNoCapture: false });
  }
  const patch: Record<string, unknown> = { port: found };
  if (hit?.health?.version) patch.engineVersion = hit.health.version;
  // Remember whether the engine wants a token, so the options page can say so
  // before any call fails.
  patch.tokenRequired = Boolean(hit?.health?.tokenRequired);
  if (hit?.health?.capture && typeof hit.health.capture === 'object') {
    engineCapture = hit.health.capture;
  }
  if (found !== Number(saved) || hit?.health?.version) await chrome.storage.local.set(patch);
  return found;
}

/** Why the app is not answering, in words a user can act on. */
export function classifyDisconnect(message: string | null | undefined): Disconnect {
  const text = String(message || '').toLowerCase();
  if (!text) return { state: 'unknown', reason: 'no answer yet', hint: 'Open the GetWort app.' };
  if (text.includes('not installed') || text.includes('not found') || text.includes('forbidden')) {
    return {
      state: 'host_missing',
      reason: 'the native host is not registered',
      hint: 'Settings → Browser integration → install the helper, then reload the extension.',
    };
  }
  if (text.includes('did not answer') || text.includes('timeout')) {
    return { state: 'app_down', reason: 'the app did not answer in time', hint: 'Open the GetWort app.' };
  }
  if (text.includes('denied') || text.includes('401') || text.includes('token')) {
    return { state: 'error', reason: 'the app wants a pairing code', hint: 'Options → Pairing.' };
  }
  return { state: 'error', reason: text, hint: 'Check the app log.' };
}

/**
 * The paired token, if this browser has one that is still good.
 *
 * Three cases, and they are deliberately different:
 *
 * - no token → `expired: false`, nothing to say;
 * - a token with no expiry (paired before this build) → accepted once and stamped
 *   with a fresh TTL, so upgrading does not log everybody out;
 * - a token past its expiry → forgotten, `unauthorized: true` set so the popup and
 *   the diagnose page say "pair again", and `expired: true` for the caller.
 *
 * The old behaviour was the fourth case: a token with no lifetime at all.
 */
export async function pairingState(): Promise<PairingState> {
  const stored = await chrome.storage.local.get({ pairingToken: '', pairingTokenExpiresAt: 0 });
  const token = typeof stored.pairingToken === 'string' ? stored.pairingToken.trim() : '';
  if (!token) return { token: '', expiresAt: 0, expired: false };

  const expiresAt = Number(stored.pairingTokenExpiresAt) || 0;
  const now = Date.now();
  if (expiresAt > now) return { token, expiresAt, expired: false };

  if (expiresAt === 0) {
    const stamped = now + PAIRING_TTL_MS;
    await chrome.storage.local.set({ pairingTokenExpiresAt: stamped });
    return { token, expiresAt: stamped, expired: false };
  }

  // Expired: drop the token, keep the reason. A capture that quietly did nothing
  // is the failure mode this whole extension exists to avoid.
  await chrome.storage.local.set({
    pairingToken: '',
    pairingTokenExpiresAt: 0,
    unauthorized: true,
    lastPairingExpiredAt: now,
  });
  return { token: '', expiresAt: 0, expired: true };
}

/** The bearer token obtained by pairing, if the user paired this browser. */
export async function pairedToken(): Promise<string> {
  return (await pairingState()).token;
}

/**
 * One request over the browser's native messaging pipe. A fresh port per call
 * keeps this simple (the host is a short-lived child process either way).
 */
export async function nativeRequest(
  message: NativeMessage,
  timeoutMs = 5000,
): Promise<NativeReply> {
  if (!chrome.runtime.connectNative) throw new Error('native messaging unavailable');
  const port = chrome.runtime.connectNative(NATIVE_HOST);
  return new Promise<NativeReply>((resolve, reject) => {
    let settled = false;
    const finish = (fn: (value: NativeReply) => void, value: NativeReply): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      try {
        port.disconnect();
      } catch {
        // already gone
      }
      fn(value);
    };
    const timer = setTimeout(
      () => reject(new Error('native host did not answer')),
      timeoutMs,
    );
    port.onMessage.addListener((reply: NativeReply) => finish(resolve, reply));
    port.onDisconnect.addListener(() => {
      const error = chrome.runtime.lastError;
      const reason = error ? String(error.message) : 'native host is not installed';
      // Kept so the popup can name the fix instead of saying "not connected".
      void chrome.storage.local.set({ lastConnectError: reason }).catch(() => {});
      settled = true;
      clearTimeout(timer);
      reject(new Error(reason));
    });
    try {
      port.postMessage(message);
    } catch (error) {
      settled = true;
      clearTimeout(timer);
      reject(error instanceof Error ? error : new Error(String(error)));
    }
  });
}

/**
 * Try the pipe before the port scan. Returns `null` when the host is missing or
 * the engine is not reachable that way, so the caller can fall back to HTTP.
 */
export async function nativeEngine(path: string, init?: RequestInit): Promise<Response | null> {
  if (!nativeUsable) return null;
  const method = String(init?.method || 'GET').toUpperCase();
  if (!PROXIED_METHODS.includes(method as ProxyMethod)) return null;
  let body: unknown;
  if (init?.body) {
    try {
      body = JSON.parse(String(init.body));
    } catch {
      body = init.body;
    }
  }
  let reply: NativeReply;
  try {
    // Deliberately no token. The host runs as the user, reads the engine's own
    // `0600` token file, and adds the request's Authorization header itself — the
    // browser never has to be paired, and a stolen profile yields no credential.
    reply = await nativeRequest({ cmd: 'request', method: method as ProxyMethod, path, body });
  } catch {
    // No host installed is normal: remember it and never pay the round trip again.
    nativeUsable = false;
    await chrome.storage.local.set({ nativeHost: false });
    return null;
  }
  // A host from a build before the token moved into it still insists on one.
  // Pairing is the only way such a host accepts a call, so retry once with the
  // token *if this browser happens to have paired* — and never ask for a pairing
  // code because of a native call.
  if (reply.status === 401) {
    const token = await pairedToken();
    if (token) {
      try {
        reply = await nativeRequest({ cmd: 'request', method: method as ProxyMethod, path, body, token });
      } catch {
        return null;
      }
    }
  }
  if (reply.ok === false && !reply.status) {
    // The host exists but the app is not running: fall through to HTTP, whose
    // error is the one the user already knows how to fix.
    return null;
  }
  await chrome.storage.local.set({ nativeHost: true });
  if (reply.status === 401) {
    // A refused token is not worth keeping: leaving it in place means every later
    // call pays the same round trip to be told the same thing.
    await chrome.storage.local.set({ unauthorized: true, pairingToken: '', pairingTokenExpiresAt: 0 });
    throw new Error('This engine needs pairing — open the GetWort options page');
  }
  return new Response(JSON.stringify(reply.body ?? {}), {
    status: reply.status || 200,
    headers: { 'Content-Type': 'application/json' },
  });
}

/** Headers for every engine call: the token rides along when there is one. */
export async function engineHeaders(extra: Record<string, string> = {}): Promise<Record<string, string>> {
  const token = await pairedToken();
  return token ? { Authorization: `Bearer ${token}`, ...extra } : { ...extra };
}

/**
 * Trade the pairing code for an API token. The code is shown in the app under
 * Settings → Browser integration.
 */
export async function pair(code: string): Promise<string> {
  const port = await discoverPort({ force: true });
  if (!port) throw new Error('GetWort engine not found — start the app first');
  const response = await fetch(`${apiBase(port)}/api/pair`, {
    method: 'POST',
    cache: 'no-store',
    headers: { 'Content-Type': 'application/json' },
    // The engine pins this to the one origin it will serve once pairing succeeds
    // (F-03 / SEC-03); without it the engine keeps the legacy scheme-prefix grant.
    body: JSON.stringify({
      code: String(code || '').trim(),
      origin: typeof chrome !== 'undefined' && chrome?.runtime?.getURL ? chrome.runtime.getURL('').replace(/\/$/, '') : '',
    }),
  });
  const data = (await response.json().catch(() => ({}))) as { token?: string; error?: string };
  if (!response.ok) throw new Error(data.error || 'That pairing code was refused');
  const token = String(data.token || '').trim();
  if (!token) throw new Error('The engine did not return a token');
  await chrome.storage.local.set({
    pairingToken: token,
    pairingTokenExpiresAt: Date.now() + PAIRING_TTL_MS,
    tokenRequired: true,
  });
  await chrome.storage.local.set({ port });
  return token;
}

export async function unpair(): Promise<void> {
  await chrome.storage.local.set({ pairingToken: '', pairingTokenExpiresAt: 0 });
}

export async function engineOnline(): Promise<boolean> {
  return (await discoverPort()) > 0;
}

/**
 * Every engine call goes through here: the pipe first, then HTTP with one
 * re-scan on failure. This is what makes a restarted app on a different port work
 * without the user touching the options page.
 */
export async function engineFetch(
  config: EngineConfig,
  path: string,
  init?: RequestInit,
): Promise<Response> {
  // A native host, when installed, needs no port, no CORS and no scan.
  const native = await nativeEngine(path, init).catch((error: unknown) => {
    if (String((error as Error)?.message || '').includes('pairing')) throw error;
    return null;
  });
  if (native) return native;

  const port = (await discoverPort()) || Number(config.port) || DEFAULT_PORT;
  const request = async (target: number): Promise<Response> => {
    const headers = await engineHeaders((init?.headers as Record<string, string>) || {});
    const response = await fetch(`${apiBase(target)}${path}`, {
      cache: 'no-store',
      ...init,
      headers,
    });
    if (response.status === 401) {
      // The engine wants a token (or a different one): the options page is where
      // the pairing code goes, so flag it instead of failing silently.
      await chrome.storage.local.set({ unauthorized: true });
      throw new Error('This engine needs pairing — open the GetWort options page');
    }
    return response;
  };
  try {
    return await request(port);
  } catch (first) {
    const retry = await discoverPort({ force: true });
    if (!retry) {
      if (!warnedOffline && config.notify) {
        warnedOffline = true;
        notifyUser(
          'GetWort engine not found',
          'Start the GetWort app (it listens on 127.0.0.1:5178 and up), then try again.',
        );
      }
      throw new Error('GetWort engine not found on 127.0.0.1 — is the app running?');
    }
    return await request(retry);
  }
}

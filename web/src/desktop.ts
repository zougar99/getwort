/**
 * The one place that knows whether this page is running inside the GetWort
 * desktop shell.
 *
 * The engine no longer publishes `apiToken` or `pairingCode` over HTTP (audit
 * S3/C4): any page on the machine — or on the LAN once `allowLan` is on — could
 * read them off `/api/state`. A plain browser now gets `security.tokenRequired`
 * and `security.pairing` instead, and the desktop shell hands its own window the
 * real values in-process, before the page loads (`shell_credentials` in
 * `src-tauri/src/main.rs`). Nothing secret crosses the network either way.
 *
 * A browser tab, including the engine's UI opened by hand at 127.0.0.1:5178, has
 * no shell object, and the UI has to say "hidden" rather than render a blank box.
 */

/**
 * What the shell hands over, in either shape.
 *
 * `apiToken` is now only ever delivered over IPC (`pairing_secrets`), never in the
 * injected script: the desktop's requests and events both travel in process, so the
 * document has no use for it. A browser tab gets `''` here and pairs instead.
 */
export interface Credentials {
  /** The API token, or an empty string when the engine does not require one. */
  apiToken: string;
  /** The live pairing code, or an empty string when none is set. */
  pairingCode: string;
  /** Unix ms when the code stops working; 0 when no window is open. */
  pairingExpiresAt: number;
}

type Invoke = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

interface ShellGlobal extends Partial<Credentials> {
  shell?: boolean;
}

function shellGlobal(): ShellGlobal | null {
  const shell = (window as unknown as { __GETWORT_SHELL__?: ShellGlobal }).__GETWORT_SHELL__;
  return shell && typeof shell === 'object' ? shell : null;
}

/** Tauri 2 exposes `window.__TAURI__.core.invoke`; 1.x had `window.__TAURI__.invoke`. */
function invokeFn(): Invoke | null {
  const tauri = (window as unknown as {
    __TAURI__?: { core?: { invoke?: Invoke }; invoke?: Invoke };
  }).__TAURI__;
  const invoke = tauri?.core?.invoke ?? tauri?.invoke;
  return typeof invoke === 'function' ? invoke : null;
}

function coerce(reply: ShellGlobal | null): Credentials | null {
  if (!reply) return null;
  const apiToken = typeof reply.apiToken === 'string' ? reply.apiToken : '';
  const pairingCode = typeof reply.pairingCode === 'string' ? reply.pairingCode : '';
  const expires = typeof reply.pairingExpiresAt === 'number' ? reply.pairingExpiresAt : 0;
  // A shell object that carries no credential at all is still a shell: the engine
  // may simply have neither set, which is a fact worth rendering ("open").
  return { apiToken, pairingCode, pairingExpiresAt: Number.isFinite(expires) ? expires : 0 };
}

/**
 * The credentials the shell injected, read synchronously.
 *
 * Synchronous on purpose: the first HTTP request can fire before any `await`
 * resolves, and the token has to be in the very first header — otherwise the
 * engine answers 401 and the page would fall back to asking the user for a token
 * it already has. `null` in a browser, or when a future shell supplies the values
 * only over IPC (then `desktopCredentials()` is the way).
 */
export function shellCredentialsNow(): Credentials | null {
  return coerce(shellGlobal());
}

/**
 * True when the page is inside the desktop shell.
 *
 * Kept synchronous so the first render can already say "hidden" instead of
 * flashing an empty field; the values themselves arrive from
 * `desktopCredentials()`.
 */
export function isDesktopShell(): boolean {
  return shellGlobal() !== null || invokeFn() !== null;
}

/**
 * Read the credentials from the shell, or `null` in a browser.
 *
 * The initialisation script is the fast path; the Tauri command is the path for a
 * bundled UI (Stage 4 of the rebuild) and for a future shell that can refresh the
 * values after a rotation. Failures are reported as `null`: a page that cannot
 * prove it is the desktop must never be shown a secret.
 */
export async function desktopCredentials(): Promise<Credentials | null> {
  const injected = coerce(shellGlobal());
  if (injected) return injected;

  const invoke = invokeFn();
  if (!invoke) return null;
  try {
    return coerce((await invoke('pairing_secrets')) as ShellGlobal | null);
  } catch {
    return null;
  }
}

/**
 * The engine's origin, when the page did not come from the engine.
 *
 * The desktop app used to load its interface *from* the engine's HTTP server,
 * which made "desktop" and "a browser tab on 127.0.0.1" the same thing. The
 * window now loads the bundle Tauri ships (`tauri://localhost`) and the shell
 * injects `window.__GETWORT_ENGINE__ = "http://127.0.0.1:<port>"` before the page
 * runs. Every request is therefore cross-origin in the app, and same-origin
 * (`''` here) everywhere else — the browser, the Vite dev proxy and the smoke
 * tests are untouched.
 *
 * Only a loopback `http:` origin is accepted. The value comes from our own shell,
 * so this is not a trust boundary; it is there so that a future bug which points
 * the app at a remote origin fails at the first request instead of sending the
 * token to it.
 */
export function engineBase(): string {
  const injected = (window as unknown as { __GETWORT_ENGINE__?: unknown }).__GETWORT_ENGINE__;
  if (typeof injected !== 'string' || injected.length === 0) return '';
  try {
    const url = new URL(injected);
    const loopback = ['127.0.0.1', 'localhost', '[::1]', '::1'].includes(url.hostname);
    if (url.protocol !== 'http:' || !loopback) return '';
    return `${url.protocol}//${url.host}`;
  } catch {
    return '';
  }
}

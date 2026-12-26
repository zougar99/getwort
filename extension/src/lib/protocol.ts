/**
 * The contract between the three programs that have to agree: this extension, the
 * native messaging host (`getwort-host`), and the engine behind it.
 *
 * Nothing here talks to a browser or the network. It is types and constants, so a
 * rename in one place is a compile error in the others instead of a request that
 * silently 404s.
 */

/** The manifest name the host registers under; the extension asks for this string. */
export const NATIVE_HOST = 'com.getwort.host';

/** The desktop app binds this port first and walks up when it is taken. */
export const DEFAULT_PORT = 5178;
export const PORT_WINDOW = 20;

export const BADGE_COLOR = '#8b5cf6';

/** How many links one "grab the links" run may queue. */
export const LINK_LIMIT = 50;

/** How long a paired token is trusted (30 days). */
export const PAIRING_TTL_MS = 30 * 24 * 60 * 60 * 1000;

/** Methods the host is allowed to proxy. Anything else never leaves the browser. */
export const PROXIED_METHODS = ['GET', 'POST', 'PATCH', 'DELETE'] as const;
export type ProxyMethod = (typeof PROXIED_METHODS)[number];

/** What the extension sends down the pipe. */
export interface NativeRequestMessage {
  cmd: 'request';
  method: ProxyMethod;
  path: string;
  body?: unknown;
  /**
   * Only for a host from an older build, which still insists on the engine's
   * bearer token. A current host reads the token itself; the browser has none.
   */
  token?: string;
}

export interface NativePingMessage {
  cmd: 'ping';
}

export type NativeMessage = NativeRequestMessage | NativePingMessage;

/** What the host sends back: a proxied HTTP response, or a failure. */
export interface NativeReply {
  ok?: boolean;
  status?: number;
  body?: unknown;
  /** `ping` only. */
  port?: number;
  version?: string;
  error?: string;
}

/** The subset of `/api/health` this extension relies on. */
export interface HealthReport {
  app?: string;
  name?: string;
  version?: string;
  tokenRequired?: boolean;
  capture?: Record<string, unknown>;
  [key: string]: unknown;
}

/** What the engine says about capture, when it says anything. */
export type EngineCapture = Record<string, unknown>;

/**
 * Why the app is not answering, in words a user can act on. The three failures
 * look identical from the popup — "not connected" — but the fix is different for
 * each, so the reason is classified rather than flattened.
 */
export interface Disconnect {
  state: 'unknown' | 'host_missing' | 'app_down' | 'error';
  reason: string;
  hint: string;
}

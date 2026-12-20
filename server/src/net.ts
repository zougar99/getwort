import http from 'node:http';
import https from 'node:https';
import type { IncomingMessage } from 'node:http';
import type { Agent } from 'node:http';

export const VERSION = '1.0.0';
export const USER_AGENT = `GetWort/${VERSION} (Windows, Linux; +https://github.com/zougar99/getwort)`;

export interface RequestOptions {
  method?: string;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  agent?: Agent;
  timeoutMs?: number;
  maxRedirects?: number;
}

export interface NetResponse {
  res: IncomingMessage;
  /** URL of the response, after following redirects. */
  url: string;
  redirects: number;
}

const MAX_REDIRECTS = 10;

/**
 * Minimal redirect-following HTTP(S) client on top of node:http.
 * We keep it explicit (instead of fetch) because the engine needs
 * per-connection sockets, `Range` semantics and the final URL.
 */
export function request(rawUrl: string, opts: RequestOptions = {}): Promise<NetResponse> {
  const maxRedirects = opts.maxRedirects ?? MAX_REDIRECTS;
  const timeoutMs = opts.timeoutMs ?? 30_000;

  return new Promise<NetResponse>((resolve, reject) => {
    let start: URL;
    try {
      start = new URL(rawUrl);
    } catch {
      reject(new Error(`Invalid URL: ${rawUrl}`));
      return;
    }
    if (start.protocol !== 'http:' && start.protocol !== 'https:') {
      reject(new Error(`Unsupported protocol: ${start.protocol}`));
      return;
    }

    let settled = false;
    let redirects = 0;
    let currentReq: http.ClientRequest | null = null;

    const fail = (err: Error) => {
      if (settled) return;
      settled = true;
      reject(err);
    };

    const go = (target: URL) => {
      const isHttps = target.protocol === 'https:';
      const mod = isHttps ? https : http;
      const req = mod.request(
        {
          protocol: target.protocol,
          hostname: target.hostname,
          port: target.port || undefined,
          path: `${target.pathname}${target.search}`,
          method: opts.method ?? 'GET',
          headers: opts.headers,
          agent: opts.agent,
          signal: opts.signal,
        },
        (res) => {
          const status = res.statusCode ?? 0;
          const location = res.headers.location;
          if (status >= 300 && status < 400 && status < 400 && location) {
            res.resume();
            if (redirects >= maxRedirects) {
              res.destroy();
              fail(new Error('Too many redirects'));
              return;
            }
            redirects += 1;
            let next: URL;
            try {
              next = new URL(location, target);
            } catch {
              fail(new Error('Invalid redirect location'));
              return;
            }
            if (next.protocol !== 'http:' && next.protocol !== 'https:') {
              fail(new Error(`Unsupported redirect protocol: ${next.protocol}`));
              return;
            }
            go(next);
            return;
          }
          settled = true;
          resolve({ res, url: target.toString(), redirects });
        },
      );

      currentReq = req;
      req.setTimeout(timeoutMs, () => req.destroy(new Error(`Connection timed out after ${timeoutMs}ms`)));
      req.on('error', (err) => fail(err));
      req.end();
    };

    go(start);

    opts.signal?.addEventListener('abort', () => {
      currentReq?.destroy(new Error('Aborted'));
      fail(new Error('Aborted'));
    });
  });
}

/** Create a keep-alive agent so every worker gets (and reuses) its own socket. */
export function createAgent(protocol: string, sockets: number): Agent {
  const opts = { keepAlive: true, maxSockets: Math.max(1, sockets), maxFreeSockets: Math.max(1, sockets) };
  return protocol === 'https:' ? new https.Agent(opts) : new http.Agent(opts);
}

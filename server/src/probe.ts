import { request, USER_AGENT } from './net.js';
import { parseContentRange, parseContentDisposition, fileNameFromUrl } from './util.js';

export interface ProbeResult {
  finalUrl: string;
  status: number;
  size: number;
  resumable: boolean;
  etag?: string;
  lastModified?: string;
  contentType?: string;
  /** Filename advertised by Content-Disposition, if any. */
  disposition?: string;
  /** Filename guessed from the final URL. */
  urlName?: string;
}

export function httpStatusMessage(status: number): string {
  switch (status) {
    case 400:
      return 'The server rejected the request (400)';
    case 401:
      return 'Authentication required (401)';
    case 403:
      return 'Access denied by the server (403)';
    case 404:
      return 'File not found on the server (404)';
    case 410:
      return 'The file was removed from the server (410)';
    case 429:
      return 'The server is rate limiting us (429) — try fewer connections';
    case 500:
    case 502:
    case 503:
    case 504:
      return `The server had a problem (${status})`;
    default:
      return `Unexpected server response (${status})`;
  }
}

/**
 * Inspect a URL with a 1-byte range request. This tells us the total size,
 * whether the server supports resuming, and the real filename without
 * downloading the file twice.
 */
export async function probe(
  url: string,
  headers: Record<string, string> = {},
  signal?: AbortSignal,
): Promise<ProbeResult> {
  const requestHeaders: Record<string, string> = {
    'User-Agent': USER_AGENT,
    Accept: '*/*',
    'Accept-Encoding': 'identity',
    ...headers,
    Range: 'bytes=0-0',
  };

  const { res, url: finalUrl } = await request(url, {
    headers: requestHeaders,
    signal,
    timeoutMs: 25_000,
  });

  const status = res.statusCode ?? 0;
  const h = res.headers;
  const base: ProbeResult = {
    finalUrl,
    status,
    size: 0,
    resumable: false,
    etag: typeof h.etag === 'string' ? h.etag : undefined,
    lastModified: typeof h['last-modified'] === 'string' ? h['last-modified'] : undefined,
    contentType: typeof h['content-type'] === 'string' ? h['content-type'] : undefined,
    disposition: parseContentDisposition(typeof h['content-disposition'] === 'string' ? h['content-disposition'] : undefined) ?? undefined,
    urlName: fileNameFromUrl(finalUrl) ?? undefined,
  };

  const contentRange = parseContentRange(typeof h['content-range'] === 'string' ? h['content-range'] : undefined);

  if (status === 206 && contentRange && contentRange.total >= 0) {
    res.destroy();
    return { ...base, size: contentRange.total, resumable: true };
  }

  if (status === 200) {
    // No range support: single connection, and a resume means starting over.
    const length = Number(h['content-length'] ?? 0);
    res.destroy();
    return { ...base, size: Number.isFinite(length) ? length : 0, resumable: false };
  }

  if (status === 416) {
    const total = contentRange?.total ?? 0;
    res.destroy();
    return { ...base, size: total >= 0 ? total : 0, resumable: true };
  }

  res.destroy();
  throw new Error(httpStatusMessage(status));
}

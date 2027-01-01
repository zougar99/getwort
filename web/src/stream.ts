/**
 * The live interface, over whichever transport this page has.
 *
 * The engine pushes everything that changes on `/api/events`, as Server-Sent
 * Events. A page that opens that stream itself asks the engine for a short-lived,
 * single-use ticket first (`POST /api/events/ticket`) and passes only that in the
 * URL — the API token never rides in a URL. The *desktop* goes further: the
 * shell reads the stream in process and re-emits every frame as a Tauri event
 * (`getwort-event`), and this module listens for that instead. The token is
 * then needed by nothing in the document.
 *
 * A browser tab, the Vite dev server and the smoke tests have no Tauri global, and
 * keep the `EventSource` path with the ticket the engine issues. Both paths
 * hand the caller the same thing: the raw JSON of one frame.
 *
 * Status differs by transport and the difference is honest: over IPC the stream is
 * a socket in the shell, so "connected" is true as soon as the listener is
 * installed and the page learns about a dead engine from the requests it makes;
 * over `EventSource` the browser reports `onopen` and `onerror` itself.
 */

import { eventsUrl } from './api';
import { ipcUsable, onIpcFailure } from './ipc';

/** What a listener returns to stop listening. Tauri types it; we only need this. */
type UnlistenFn = () => void;
type ListenFn = (
  event: string,
  handler: (event: { payload: unknown }) => void,
) => Promise<UnlistenFn>;

/** The channel the shell re-emits every engine frame on. Mirrors `EVENT_CHANNEL`. */
export const EVENT_CHANNEL = 'getwort-event';

export interface EventStream {
  close(): void;
}

function listenFn(): ListenFn | null {
  if (typeof window === 'undefined') return null;
  const tauri = (window as unknown as { __TAURI__?: { event?: { listen?: ListenFn } } }).__TAURI__;
  const listen = tauri?.event?.listen;
  return typeof listen === 'function' ? listen : null;
}

/**
 * Subscribe to the engine's events.
 *
 * `onEvent` receives one frame's JSON, exactly as `EventSource.onmessage` would
 * have delivered it; `onStatus` receives `true` when the stream is up and `false`
 * when it drops. Neither is called after `close()`.
 */
export function subscribeEvents(
  onEvent: (payload: string) => void,
  onStatus: (connected: boolean) => void,
): EventStream {
  let closed = false;
  let stop: UnlistenFn | null = null;
  let unwatch: (() => void) | null = null;
  let source: EventSource | null = null;

  /** The browser path: the engine's own stream, opened with a single-use ticket. */
  const startOverSse = () => {
    if (closed) return;
    void (async () => {
      let url: string;
      try {
        url = await eventsUrl();
      } catch (error) {
        // A paired browser that cannot get a ticket is not told a token-shaped
        // lie: it is told the stream is unavailable, which is the truth.
        console.warn('[getwort] could not open the event stream:', error);
        if (!closed) onStatus(false);
        return;
      }
      if (closed) return;
      source = new EventSource(url);
      source.onopen = () => {
        if (!closed) onStatus(true);
      };
      source.onmessage = (message) => {
        if (!closed) onEvent(String(message.data ?? ''));
      };
      source.onerror = () => {
        if (!closed) onStatus(false);
      };
    })();
  };

  const listen = listenFn();
  if (ipcUsable() && listen) {
    // The shell could fail *after* this subscription — a command that throws on the
    // first request. When it does, the channel it promised is not answering either,
    // so stop pretending and move to the engine's own stream.
    unwatch = onIpcFailure(() => {
      stop?.();
      stop = null;
      unwatch?.();
      unwatch = null;
      startOverSse();
    });

    void listen(EVENT_CHANNEL, (event) => {
      if (closed) return;
      const payload = typeof event?.payload === 'string' ? event.payload : '';
      if (payload) onEvent(payload);
    })
      .then((unlisten) => {
        if (closed) {
          unlisten();
          return;
        }
        stop = unlisten;
        onStatus(true);
      })
      .catch(() => onStatus(false));
  } else {
    startOverSse();
  }

  return {
    close() {
      closed = true;
      stop?.();
      stop = null;
      unwatch?.();
      unwatch = null;
      source?.close();
      source = null;
    },
  };
}

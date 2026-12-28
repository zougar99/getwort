/**
 * The desktop shell's in-process transport.
 *
 * The app has always talked to its own engine over HTTP on loopback, carrying the
 * token into the page so the engine would answer. That put a credential in a
 * document — `docs/architecture/DESKTOP-BRIDGE.md` existed mostly to keep it from
 * leaking — and it made "the desktop app" and "a tab on 127.0.0.1" the same
 * client, which is the thing the desktop stopped being.
 *
 * This is the other half of that: when the shell advertises the `api_request`
 * command (by injecting `window.__GETWORT_IPC__ = true`), every `/api/...` call
 * goes through `invoke` instead and the shell adds the token in process, so a
 * *request* never carries a credential the page could leak.
 *
 * The event stream is HTTP in a plain browser, but it no longer carries the API
 * token either: the page asks the engine for a single-use, 30-second ticket
 * (`POST /api/events/ticket`) and appends that to `/api/events`. The desktop
 * remains stricter still — the shell reads the stream in process and re-emits
 * frames as Tauri events, so no URL the document can read ever holds a
 * credential. `docs/architecture/DESKTOP-BRIDGE.md` records the design.
 *
 * **Dormant unless the shell says so.** The flag is the shell's, not the bundle's:
 * a bundle whose Rust side has no `api_request` command keeps using HTTP, because
 * a flag that defaulted to "on" would turn a compile nobody has run into a blank
 * window. `web/test/ipc.mjs` asserts both halves — the IPC path makes no HTTP
 * request, and without the flag the fetch path is untouched.
 */

export type IpcMethod = 'GET' | 'POST' | 'PATCH' | 'DELETE';

/** What the shell returns, shaped like the `Response` fields `api.ts` reads. */
export interface IpcReply {
  status: number;
  ok: boolean;
  text(): Promise<string>;
}

type Invoke = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

interface TauriGlobal {
  core?: { invoke?: Invoke };
  invoke?: Invoke;
}

function invokeFn(): Invoke | null {
  if (typeof window === 'undefined') return null;
  const tauri = (window as unknown as { __TAURI__?: TauriGlobal }).__TAURI__;
  const invoke = tauri?.core?.invoke ?? tauri?.invoke;
  return typeof invoke === 'function' ? invoke : null;
}

/**
 * True when this page may talk to the engine through the shell.
 *
 * Both halves are required: the Tauri global *and* the shell's own opt-in flag.
 * One without the other is a half-finished migration, and the failure mode of
 * guessing wrong is an app that cannot load its own state.
 */
export function ipcAvailable(): boolean {
  if (typeof window === 'undefined') return false;
  const flag = (window as unknown as { __GETWORT_IPC__?: unknown }).__GETWORT_IPC__;
  return flag === true && invokeFn() !== null;
}

/**
 * One request through the shell.
 *
 * `path` is passed through as the page wrote it (`/api/state?x=1`): the shell owns
 * the engine's origin, the token, and the retry policy of a loopback socket that
 * is not up yet. Nothing here is a credential, and that is the point — the args
 * carry a method, a path and a body, and `web/test/ipc.mjs` asserts no token ever
 * appears among them.
 */
/**
 * Set for the life of the page once the shell fails to proxy a request.
 *
 * A shell that cannot answer one request will not answer the twentieth, and the
 * event channel it promised is not answering either — `web/src/stream.ts` watches
 * this and moves itself to the engine's own stream. `web/src/api.ts` watches it
 * for the same reason.
 */
let ipcFailed = false;
const failureListeners = new Set<() => void>();

/** True when this page may still use the shell: it has the command and has not failed. */
export function ipcUsable(): boolean {
  return !ipcFailed && ipcAvailable();
}

/** Record that the shell could not answer, and tell whoever is listening. */
export function noteIpcFailure(): void {
  if (ipcFailed) return;
  ipcFailed = true;
  for (const listener of failureListeners) {
    try {
      listener();
    } catch {
      /* a listener that throws must not stop the others */
    }
  }
}

/** Called once, when the shell fails. Returns the unsubscribe. */
export function onIpcFailure(listener: () => void): () => void {
  failureListeners.add(listener);
  return () => failureListeners.delete(listener);
}

export async function ipcRequest(
  method: IpcMethod,
  path: string,
  body?: string,
): Promise<IpcReply> {
  const invoke = invokeFn();
  if (!invoke) {
    // Callers check `ipcAvailable()` first; reaching here means the shell vanished
    // mid-flight (a window closing). Status 0 keeps the caller's error handling
    // ordinary instead of throwing a shape it does not know.
    return reply(0, JSON.stringify({ error: 'the desktop shell is not answering' }));
  }

  let raw: unknown;
  try {
    raw = await invoke('api_request', { method, path, body: body ?? null });
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return reply(0, JSON.stringify({ error: message }));
  }

  // The shell answers `{ status, body }`; a shell that answered a bare string is
  // treated as a 200 with that body rather than as a protocol error, because the
  // only thing that matters to the caller is what the engine said.
  if (typeof raw === 'string') return reply(200, raw);
  if (raw && typeof raw === 'object') {
    const { status, body: payload } = raw as { status?: unknown; body?: unknown };
    const code = typeof status === 'number' && status > 0 ? status : 200;
    if (typeof payload === 'string') return reply(code, payload);
    if (payload === undefined || payload === null) return reply(code, '');
    return reply(code, JSON.stringify(payload));
  }
  return reply(200, '');
}

function reply(status: number, text: string): IpcReply {
  return {
    status,
    ok: status >= 200 && status < 300,
    text: async () => text,
  };
}

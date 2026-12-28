// Issue #56 — quarantine, the honest version.
//
// The rules this card obeys, and so does the engine:
//   * nothing is quarantined, restored or deleted on its own;
//   * an entry is never "fixed" in place — restore re-proves the hash first,
//     delete asks twice, and corruption is shown, never papered over;
//   * a file the store cannot account for (an orphan) is shown, never restored.
import { useCallback, useEffect, useState } from 'react';
import { Archive, Check, Refresh, Trash } from '../Icons';
import { actions } from '../../store';
import { formatBytes, timeAgo } from '../../format';
import type { QuarantineStatus, QuarantineIntegrity } from '../../types';
import { FolderPicker } from '../FolderPicker';

type LoadState = 'loading' | 'ready' | 'error';

export function QuarantineCard() {
  const [entries, setEntries] = useState<QuarantineStatus[] | null>(null);
  const [state, setState] = useState<LoadState>('loading');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [integrity, setIntegrity] = useState<Record<string, QuarantineIntegrity | string>>({});
  const [confirming, setConfirming] = useState<string | null>(null);
  const [restoreTarget, setRestoreTarget] = useState<QuarantineStatus | null>(null);

  const refresh = useCallback(async () => {
    try {
      const result = await actions.quarantineList();
      setEntries(result.entries);
      setState('ready');
      setError(null);
    } catch (caught) {
      setState('error');
      setError((caught as Error).message);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const verify = async (id: string) => {
    setBusy(id);
    try {
      const result = await actions.quarantineVerify(id);
      setIntegrity((current) => ({ ...current, [id]: result.integrity }));
    } catch (caught) {
      setIntegrity((current) => ({ ...current, [id]: (caught as Error).message }));
    } finally {
      setBusy(null);
    }
  };

  const restore = async (entry: QuarantineStatus, dest?: string) => {
    setBusy(entry.id);
    try {
      await actions.quarantineRestore(entry.id, dest);
      setIntegrity((current) => {
        const next = { ...current };
        delete next[entry.id];
        return next;
      });
      setRestoreTarget(null);
      await refresh();
    } catch {
      // The API already surfaces the refusal as a toast; the list stays as it is.
    } finally {
      setBusy(null);
    }
  };

  const remove = async (id: string) => {
    setBusy(id);
    try {
      await actions.quarantineDelete(id);
      setConfirming(null);
      await refresh();
    } catch {
      // A failed delete keeps the entry listed — the user sees it again.
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="settings-card">
      <div className="card-title">Quarantine</div>
      <div className="card-note quarantine-note">
        Files you move here stay exactly as they were — nothing is deleted, nothing is uploaded.{' '}
        <b>Verify</b> re-hashes the bytes against the manifest, <b>Restore</b> refuses corrupted
        bytes and never overwrites, and <b>Delete</b> is permanent. Entries the store cannot
        account for are listed and cannot be restored.
      </div>

      {state === 'loading' ? <div className="quarantine-empty">Reading the store…</div> : null}
      {state === 'error' ? (
        <div className="quarantine-empty">
          <span className="quarantine-problem">The quarantine store could not be read: {error}</span>
          <button className="btn btn-sm" onClick={() => void refresh()} type="button">
            <Refresh size={13} /> Try again
          </button>
        </div>
      ) : null}
      {state === 'ready' && entries !== null && entries.length === 0 ? (
        <div className="quarantine-empty">The store is empty — nothing has been moved.</div>
      ) : null}
      {state === 'ready' && entries !== null && entries.length > 0 ? (
        <ul className="quarantine-list" aria-label="Quarantined files">
          {entries.map((entry) => {
            const busyThis = busy === entry.id;
            const verdict = integrity[entry.id];
            const realEntry = !entry.id.startsWith('orphan-') && !entry.id.startsWith('orphanmeta-') && !entry.id.startsWith('unrecognized-');
            return (
              <li className="quarantine-item" key={entry.id + entry.originalName}>
                <div className="quarantine-head">
                  <span className="quarantine-name" title={entry.originalPath || entry.originalName}>
                    {entry.originalName}
                  </span>
                  <span className="quarantine-meta">
                    {formatBytes(entry.size)}
                    <i className="sep" />
                    {entry.quarantinedAt > 0 ? timeAgo(entry.quarantinedAt) : 'unknown time'}
                    <i className="sep" />
                    <span className={`quarantine-reason quarantine-reason-${entry.reason}`}>{entry.reason}</span>
                  </span>
                </div>
                {entry.detail ? <div className="quarantine-detail">{entry.detail}</div> : null}
                {entry.problem ? <div className="quarantine-problem">{entry.problem}</div> : null}
                {!entry.sizeOk && !entry.problem ? (
                  <div className="quarantine-problem">The stored file does not match its manifest size.</div>
                ) : null}
                {verdict ? (
                  <div className="quarantine-verdict" role="status">
                    {typeof verdict === 'string' ? (
                      <span className="quarantine-problem">Verify failed: {verdict}</span>
                    ) : verdict.sizeOk && verdict.sha256Ok ? (
                      <span className="quarantine-ok"><Check size={12} /> Hash matches the manifest</span>
                    ) : (
                      <span className="quarantine-problem">Hash mismatch — this entry must not be restored</span>
                    )}
                  </div>
                ) : null}
                <div className="quarantine-actions">
                  {realEntry ? (
                    <>
                      <button
                        className="btn btn-sm"
                        onClick={() => void verify(entry.id)}
                        disabled={busyThis}
                        type="button"
                      >
                        Verify
                      </button>
                      <button
                        className="btn btn-sm"
                        onClick={() => void restore(entry)}
                        disabled={busyThis}
                        type="button"
                        title="Move the file back to where it came from"
                      >
                        Restore
                      </button>
                      <button
                        className="btn btn-sm"
                        onClick={() => setRestoreTarget(entry)}
                        disabled={busyThis}
                        type="button"
                        title="Restore to a different folder"
                      >
                        Restore to folder…
                      </button>
                    </>
                  ) : (
                    <span className="quarantine-orphan-note">
                      <Archive size={12} /> Unaccountable entry — restore is not available
                    </span>
                  )}
                  {confirming === entry.id ? (
                    <span className="quarantine-confirm" role="alert">
                      <span>Delete forever?</span>
                      <button
                        className="btn btn-sm btn-danger"
                        onClick={() => void remove(entry.id)}
                        disabled={busyThis}
                        type="button"
                      >
                        Yes, delete
                      </button>
                      <button className="btn btn-sm" onClick={() => setConfirming(null)} disabled={busyThis} type="button">
                        Keep it
                      </button>
                    </span>
                  ) : (
                    <button
                      className="icon-btn danger"
                      onClick={() => setConfirming(entry.id)}
                      disabled={busyThis}
                      type="button"
                      title="Delete this entry permanently"
                      aria-label={`Delete ${entry.originalName} permanently`}
                    >
                      <Trash size={15} />
                    </button>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      ) : null}

      {restoreTarget ? (
        <FolderPicker
          initial={restoreTarget.originalPath.replace(/[^/\\]+$/, '') || undefined}
          onSelect={(dir) => {
            const separator = dir.includes('\\') ? '\\' : '/';
            const clean = dir.replace(/[/\\]+$/, '');
            const name = restoreTarget.originalName || 'restored-file';
            void restore(restoreTarget, `${clean}${separator}${name}`);
          }}
          onClose={() => setRestoreTarget(null)}
        />
      ) : null}
    </div>
  );
}

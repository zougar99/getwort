import { useEffect, useMemo, useState } from 'react';
import type { DnaEntry, HistoryEntry, HistoryReport } from '../types';
import { api } from '../api';
import { actions, pushToast } from '../store';
import { formatBytes, formatDuration, formatSpeed, timeAgo } from '../format';
import { Check, Clock, Copy, Dna, Download, FolderOpen, HardDrive, Trash } from './Icons';

/**
 * Everything that finished, not just the last toast: the engine keeps a capped
 * `history.json` (500 entries) plus the day buckets and per-host totals the
 * calendar and the Statistics page read.
 */
export function FinishedPage() {
  const [report, setReport] = useState<HistoryReport | null>(null);
  /** download id → what File DNA knows about the file, if anything. */
  const [dna, setDna] = useState<Record<string, DnaEntry>>({});
  const [hashing, setHashing] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    const load = async () => {
      try {
        const next = await api.history();
        if (alive) setReport(next);
      } catch {
        /* the banner in the list already reports a dead engine */
      }
    };
    void load();
    const loadDna = async () => {
      try {
        const next = await api.dna();
        if (!alive) return;
        const map: Record<string, DnaEntry> = {};
        for (const entry of next.entries) map[entry.id] = entry;
        setDna(map);
      } catch {
        /* DNA is a bonus: the page works without it */
      }
    };
    void loadDna();
    const timer = window.setInterval(() => void load(), 10_000);
    const dnaTimer = window.setInterval(() => void loadDna(), 20_000);
    return () => {
      alive = false;
      window.clearInterval(timer);
      window.clearInterval(dnaTimer);
    };
  }, []);

  const verify = async (id: string, fileName: string) => {
    setHashing(id);
    try {
      const result = await api.verifyDna(id);
      const entry = result.entries[0];
      if (entry) setDna((current) => ({ ...current, [entry.id]: entry }));
      pushToast(
        entry
          ? entry.state === 'ok'
            ? `${fileName} still matches its hash`
            : entry.state === 'missing'
              ? `${fileName} is no longer there`
              : `${fileName} changed on disk`
          : 'Nothing to check',
        entry && entry.state === 'ok' ? 'success' : 'info',
      );
    } catch (error) {
      pushToast((error as Error).message, 'error');
    } finally {
      setHashing(null);
    }
  };

  const entries = useMemo(() => {
    const rows = report?.entries ?? [];
    const needle = query.trim().toLowerCase();
    if (!needle) return rows;
    return rows.filter(
      (entry) =>
        entry.fileName.toLowerCase().includes(needle) ||
        entry.host.toLowerCase().includes(needle) ||
        entry.url.toLowerCase().includes(needle),
    );
  }, [report, query]);

  const totals = useMemo(() => {
    const rows = report?.entries ?? [];
    const bytes = rows.reduce((sum, entry) => sum + entry.size, 0);
    const average =
      rows.length === 0 ? 0 : rows.reduce((sum, entry) => sum + (entry.average || 0), 0) / rows.length;
    return { bytes, average, count: rows.length };
  }, [report]);

  const clear = async () => {
    setBusy(true);
    try {
      await api.clearHistory();
      setReport(await api.history());
      pushToast('Finished list cleared — the daily totals stay', 'success');
    } catch (err) {
      pushToast((err as Error).message, 'error');
    } finally {
      setBusy(false);
    }
  };

  const copy = (entry: HistoryEntry) => {
    void navigator.clipboard
      ?.writeText(entry.url)
      .then(() => pushToast('Link copied', 'success'))
      .catch(() => pushToast('Could not copy the link', 'error'));
  };

  return (
    <div className="finished-page">
      <div className="finished-head">
        <div className="finished-tiles">
          <div className="tile">
            <Check size={15} />
            <span className="k">Files</span>
            <span className="v">{totals.count}</span>
          </div>
          <div className="tile">
            <HardDrive size={15} />
            <span className="k">Bytes</span>
            <span className="v">{formatBytes(totals.bytes)}</span>
          </div>
          <div className="tile">
            <Download size={15} />
            <span className="k">Average</span>
            <span className="v">{formatSpeed(totals.average)}</span>
          </div>
          <div className="tile">
            <Clock size={15} />
            <span className="k">Today</span>
            <span className="v">{formatBytes(report?.today ?? 0)}</span>
          </div>
        </div>
        <div className="finished-actions">
          <input
            className="input"
            placeholder="Filter by name, host or URL…"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            aria-label="Filter the finished list"
          />
          <button
            className="btn btn-ghost"
            type="button"
            disabled={busy || (report?.entries.length ?? 0) === 0}
            onClick={() => void clear()}
          >
            <Trash size={14} /> Clear list
          </button>
        </div>
      </div>

      {entries.length === 0 ? (
        <div className="empty-state">
          <Check size={22} />
          <p>{report && report.entries.length > 0 ? 'Nothing matches that filter.' : 'Nothing has finished yet.'}</p>
          <span className="hint-text">Finished downloads land here, with their size, duration and average speed.</span>
        </div>
      ) : (
        <div className="finished-table" role="table" aria-label="Finished downloads">
          <div className="finished-row head" role="row">
            <span role="columnheader">File</span>
            <span role="columnheader">Size</span>
            <span role="columnheader">Took</span>
            <span role="columnheader">Average</span>
            <span role="columnheader">Finished</span>
            <span role="columnheader">DNA</span>
            <span role="columnheader" />
          </div>
          {entries.map((entry) => (
            <div className="finished-row" role="row" key={`${entry.id}-${entry.completedAt}`}>
              <span className="finished-file" role="cell">
                <b title={entry.fileName}>{entry.fileName}</b>
                <small className="mono">
                  {entry.host || 'local'} · {entry.verified ? 'checksum verified' : entry.checksum ? 'checksum set' : 'no checksum'}
                  {dna[entry.id]?.sha256 ? ` · ${dna[entry.id].sha256!.slice(0, 8)}` : ''}
                </small>
              </span>
              <span className="mono" role="cell">
                {formatBytes(entry.size)}
              </span>
              <span className="mono" role="cell">
                {entry.startedAt ? formatDuration(entry.completedAt - entry.startedAt) : '—'}
              </span>
              <span className="mono" role="cell">
                {entry.average > 0 ? formatSpeed(entry.average) : '—'}
              </span>
              <span className="hint-text" role="cell">
                {timeAgo(entry.completedAt)}
              </span>
              <span className="finished-dna" role="cell">
                {(() => {
                  const known = dna[entry.id];
                  const state = known?.state ?? 'unknown';
                  const label =
                    state === 'ok'
                      ? 'verified'
                      : state === 'changed'
                        ? 'changed'
                        : state === 'missing'
                          ? 'missing'
                          : known?.sha256
                            ? 'hashed'
                            : 'not hashed';
                  return (
                    <button
                      type="button"
                      className={`dna-chip ${state}`}
                      title={
                        known?.sha256
                          ? `sha256 ${known.sha256}\nchecked ${timeAgo(known.checkedAt ?? 0)}`
                          : 'File DNA: no hash recorded yet — click to check this file'
                      }
                      disabled={hashing === entry.id}
                      onClick={() => void verify(entry.id, entry.fileName)}
                    >
                      <Dna size={12} />
                      {hashing === entry.id ? 'hashing…' : label}
                    </button>
                  );
                })()}
              </span>
              <span className="finished-tools" role="cell">
                <button
                  className="icon-btn"
                  type="button"
                  title="Show in folder"
                  onClick={() => void actions.openTarget('folder', entry.dir)}
                >
                  <FolderOpen size={14} />
                </button>
                <button className="icon-btn" type="button" title="Copy link" onClick={() => copy(entry)}>
                  <Copy size={14} />
                </button>
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

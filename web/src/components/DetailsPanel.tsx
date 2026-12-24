import { useEffect, useRef, useState } from 'react';
import type { Download } from '../types';
import {
  formatBytes,
  formatDuration,
  formatEta,
  formatLimit,
  formatSpeed,
  hostOf,
  priorityLabel,
  progressOf,
  statusLabel,
} from '../format';
import { actions, pushToast } from '../store';
import {
  Copy,
  External,
  FolderOpen,
  Pause,
  Play,
  Refresh,
  Trash,
  Wifi,
  X,
} from './Icons';

interface Props {
  download: Download;
  onClose: () => void;
  onRemove: () => void;
}

function Donut({ progress, size }: { progress: number; size: number }) {
  const radius = 38;
  const circumference = 2 * Math.PI * radius;
  const percent = Math.round(progress * 100);
  return (
    <div className="donut">
      <svg width="92" height="92" viewBox="0 0 92 92" aria-hidden="true">
        <circle cx="46" cy="46" r={radius} fill="none" stroke="rgba(255,255,255,0.07)" strokeWidth="8" />
        <circle
          cx="46"
          cy="46"
          r={radius}
          fill="none"
          stroke="url(#donut-grad)"
          strokeWidth="8"
          strokeLinecap="round"
          strokeDasharray={circumference}
          strokeDashoffset={circumference * (1 - progress)}
          style={{ transition: 'stroke-dashoffset 0.4s linear' }}
        />
        <defs>
          <linearGradient id="donut-grad" x1="0" y1="0" x2="1" y2="1">
            <stop offset="0%" stopColor="var(--accent-bright)" />
            <stop offset="100%" stopColor="var(--accent)" />
          </linearGradient>
        </defs>
      </svg>
      <div className="donut-center">
        <div>
          {percent}%
          <small>{size > 0 ? formatBytes(size) : 'size unknown'}</small>
        </div>
      </div>
    </div>
  );
}

function Sparkline({ download }: { download: Download }) {
  const [history, setHistory] = useState<number[]>([]);
  const speedRef = useRef(download.speed);
  speedRef.current = download.speed;

  useEffect(() => {
    setHistory([]);
  }, [download.id]);

  useEffect(() => {
    if (download.status === 'completed') return;
    const timer = window.setInterval(() => {
      setHistory((previous) => [...previous, Math.max(0, speedRef.current)].slice(-70));
    }, 500);
    return () => window.clearInterval(timer);
  }, [download.id, download.status]);

  if (history.length < 2) {
    return <div className="spark-empty">Collecting speed samples…</div>;
  }

  const max = Math.max(...history, 1);
  const width = 100;
  const height = 54;
  const step = width / (history.length - 1);
  const points = history.map((value, index) => {
    const x = index * step;
    const y = height - (value / max) * (height - 6) - 3;
    return `${x.toFixed(2)},${y.toFixed(2)}`;
  });
  const area = `0,${height} ${points.join(' ')} ${width},${height}`;

  return (
    <svg className="spark" viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" aria-hidden="true">
      <defs>
        <linearGradient id="spark-fill" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="var(--accent)" stopOpacity="0.35" />
          <stop offset="100%" stopColor="var(--accent)" stopOpacity="0" />
        </linearGradient>
      </defs>
      <polygon points={area} fill="url(#spark-fill)" />
      <polyline
        points={points.join(' ')}
        fill="none"
        stroke="var(--accent-bright)"
        strokeWidth="1.6"
        strokeLinecap="round"
        strokeLinejoin="round"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  );
}

export function DetailsPanel({ download, onClose, onRemove }: Props) {
  const progress = progressOf(download);
  const active = download.status === 'downloading' || download.status === 'probing';
  const done = download.status === 'completed';

  const copyLink = async () => {
    try {
      await navigator.clipboard.writeText(download.url);
      pushToast('Link copied to clipboard', 'success');
    } catch {
      pushToast('Could not access the clipboard', 'error');
    }
  };

  return (
    <aside className="details" aria-label="Download details">
      <header className="details-head">
        <h2>Details</h2>
        <button className="icon-btn" onClick={onClose} aria-label="Close details" type="button">
          <X size={16} />
        </button>
      </header>

      <div className="details-scroll">
        <div className="donut-wrap">
          <Donut progress={progress} size={download.size} />
          <div className="donut-meta">
            <div className="name">{download.fileName}</div>
            <div className="host">
              <Wifi size={12} />
              {hostOf(download.url)}
            </div>
            <span className="pill" data-status={download.status} style={{ alignSelf: 'flex-start', marginTop: 2 }}>
              {statusLabel(download.status)}
            </span>
          </div>
        </div>

        <div className="detail-actions">
          {active ? (
            <button className="btn" onClick={() => void actions.pause(download.id)} type="button">
              <Pause size={16} />
              <span>Pause</span>
            </button>
          ) : done ? (
            <button className="btn" onClick={() => void actions.open(download.id)} type="button">
              <External size={16} />
              <span>Open</span>
            </button>
          ) : (
            <button
              className="btn"
              onClick={() => void (download.status === 'failed' ? actions.retry(download.id) : actions.resume(download.id))}
              type="button"
            >
              {download.status === 'failed' ? <Refresh size={16} /> : <Play size={16} />}
              <span>{download.status === 'failed' ? 'Retry' : 'Resume'}</span>
            </button>
          )}
          <button className="btn" onClick={() => void actions.reveal(download.id)} type="button">
            <FolderOpen size={16} />
            <span>In folder</span>
          </button>
          <button className="btn" onClick={() => void copyLink()} type="button">
            <Copy size={16} />
            <span>Copy link</span>
          </button>
          <button className="btn btn-danger" onClick={onRemove} type="button">
            <Trash size={16} />
            <span>{done ? 'Remove' : 'Cancel'}</span>
          </button>
        </div>

        <div className="panel">
          <div className="panel-title">
            <span>Connections</span>
            <span className="value">
              {download.activeConnections || (active ? download.connections : 0)} / {download.connections}
            </span>
          </div>
          <div className="seg-map">
            {download.segments.length > 0 ? (
              download.segments.map((segment, index) => {
                const length = Math.max(1, segment.end - segment.start);
                const ratio = Math.min(1, Math.max(0, (segment.pos - segment.start) / length));
                return (
                  <div className={`seg-row${ratio >= 1 ? ' done' : ''}`} key={index}>
                    <span>#{index + 1}</span>
                    <div className="seg-bar">
                      <div className="seg-fill" style={{ width: `${ratio * 100}%` }} />
                    </div>
                    <span style={{ textAlign: 'right' }}>{Math.round(ratio * 100)}%</span>
                  </div>
                );
              })
            ) : (
              <div className="seg-row">
                <span>#1</span>
                <div className="seg-bar">
                  <div className="seg-fill" style={{ width: `${progress * 100}%` }} />
                </div>
                <span style={{ textAlign: 'right' }}>{Math.round(progress * 100)}%</span>
              </div>
            )}
          </div>
        </div>

        <div className="panel">
          <div className="panel-title">
            <span>Speed</span>
            <span className="value">{active ? formatSpeed(download.speed) : '—'}</span>
          </div>
          <Sparkline download={download} />
        </div>

        <div className="panel">
          <div className="panel-title">
            <span>Queue &amp; speed</span>
            <span className="value">{priorityLabel(download.priority)}</span>
          </div>
          <div className="segmented" role="radiogroup" aria-label="Priority" style={{ marginBottom: 10 }}>
            {[0, 1, 2].map((value) => (
              <button
                key={value}
                className={(download.priority ?? 1) === value ? 'active' : ''}
                onClick={() => void actions.setPriority(download.id, value)}
                role="radio"
                aria-checked={(download.priority ?? 1) === value}
                type="button"
              >
                {value === 0 ? 'High' : value === 1 ? 'Normal' : 'Low'}
              </button>
            ))}
          </div>
          <div className="input-row">
            <input
              className="input mono"
              inputMode="decimal"
              defaultValue={download.limit ? (download.limit / 1048576).toFixed(1) : ''}
              placeholder="Global"
              aria-label="Per-download speed limit in MB/s"
              style={{ maxWidth: 110 }}
              onKeyDown={(event) => {
                if (event.key !== 'Enter') return;
                const value = Number((event.target as HTMLInputElement).value.replace(',', '.'));
                void actions.setLimit(download.id, Number.isFinite(value) && value > 0 ? Math.round(value * 1048576) : 0);
              }}
            />
            <span className="hint-text" style={{ alignSelf: 'center' }}>
              MB/s for this file — {download.limit ? formatLimit(download.limit) : 'global limit'}
            </span>
          </div>
        </div>

        <div className="panel">
          <div className="panel-title">
            <span>Overview</span>
          </div>
          <dl className="detail-list">
            <div>
              <dt>Size</dt>
              <dd>{download.size > 0 ? formatBytes(download.size) : 'Unknown'}</dd>
            </div>
            <div>
              <dt>Downloaded</dt>
              <dd>{formatBytes(download.downloaded)}</dd>
            </div>
            <div>
              <dt>Remaining</dt>
              <dd>{done ? '—' : formatEta(download.eta)}</dd>
            </div>
            <div>
              <dt>Category</dt>
              <dd>{download.category ? download.category : '—'}</dd>
            </div>
            <div>
              <dt>Sources</dt>
              <dd>{download.urls && download.urls.length > 1 ? `${download.urls.length} mirrors` : '1'}</dd>
            </div>
            <div>
              <dt>Priority</dt>
              <dd>{priorityLabel(download.priority)}</dd>
            </div>
            <div>
              <dt>Resumable</dt>
              <dd className={download.resumable ? 'ok' : 'bad'}>{download.resumable ? 'Yes' : 'No'}</dd>
            </div>
            <div>
              <dt>Checksum</dt>
              <dd className={download.verified ? 'ok' : ''}>
                {download.checksum ? (download.verified ? 'Verified' : download.checksumType?.toUpperCase() ?? 'SHA-256') : 'Not set'}
              </dd>
            </div>
            {download.note ? (
              <div>
                <dt>Note</dt>
                <dd>{download.note}</dd>
              </div>
            ) : null}
            <div>
              <dt>Added</dt>
              <dd>{new Date(download.createdAt).toLocaleString()}</dd>
            </div>
            {download.completedAt ? (
              <>
                <div>
                  <dt>Finished</dt>
                  <dd>{new Date(download.completedAt).toLocaleString()}</dd>
                </div>
                {download.startedAt ? (
                  <div>
                    <dt>Took</dt>
                    <dd>{formatDuration(download.completedAt - download.startedAt)}</dd>
                  </div>
                ) : null}
                {download.startedAt && download.size > 0 ? (
                  <div>
                    <dt>Average</dt>
                    <dd>
                      {formatSpeed(
                        download.size /
                          Math.max(1, (download.completedAt - download.startedAt) / 1000),
                      )}
                    </dd>
                  </div>
                ) : null}
              </>
            ) : null}
          </dl>
        </div>

        {download.needsTarget ? (
          <button className="btn btn-primary btn-sm" onClick={() => actions.askTarget(download)} type="button">
            <FolderOpen size={14} />
            Choose where to save it
          </button>
        ) : null}

        <div className="path-box">
          <FolderOpen size={14} />
          <span>{done ? download.filePath : download.partPath}</span>
        </div>
      </div>
    </aside>
  );
}

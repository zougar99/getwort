import type { Download } from '../types';
import { formatBytes, formatEta, formatLimit, formatSpeed, fileKind, hostOf, priorityLabel, progressOf, statusLabel, timeAgo } from '../format';
import { actions } from '../store';
import {
  App as AppIcon,
  Archive,
  Audio,
  Check,
  ChevronRight,
  Document,
  Download as DownloadIcon,
  External,
  File,
  Folder,
  FolderOpen,
  Image as ImageIcon,
  Pause,
  Play,
  Refresh,
  Trash,
  Video,
} from './Icons';

const KIND_ICON = {
  archive: Archive,
  video: Video,
  audio: Audio,
  image: ImageIcon,
  document: Document,
  code: File,
  app: AppIcon,
  file: File,
} as const;

interface Props {
  download: Download;
  selected: boolean;
  checked?: boolean;
  selecting?: boolean;
  onSelect: (id: string, modifiers?: { toggle?: boolean; range?: boolean }) => void;
}

export function DownloadRow({ download, selected, checked = false, selecting = false, onSelect }: Props) {
  const kind = fileKind(download.fileName, download.contentType);
  const KindIcon = KIND_ICON[kind] ?? File;
  const progress = progressOf(download);
  const percent = Math.round(progress * 100);
  const isActive = download.status === 'downloading' || download.status === 'probing';
  const isDone = download.status === 'completed';
  const canResume = download.status === 'paused' || download.status === 'failed';

  const meta = (() => {
    if (download.status === 'failed' && download.error) {
      return <span className="row-error">{download.error}</span>;
    }
    if (isDone) {
      const when = download.completedAt ? timeAgo(download.completedAt) : 'Completed';
      return (
        <>
          <span>{formatBytes(download.size)}</span>
          <i className="sep" />
          <span>{when}</span>
          {download.verified ? (
            <>
              <i className="sep" />
              <span style={{ color: 'var(--success)' }}>Checksum verified</span>
            </>
          ) : null}
          {download.scan && download.scan.result !== 'skipped' ? (
            <>
              <i className="sep" />
              <span
                className="scan-verdict"
                style={{
                  color:
                    download.scan.result === 'infected'
                      ? 'var(--danger, #e5534b)'
                      : download.scan.result === 'error'
                        ? 'var(--warning, #d29922)'
                        : 'var(--success)',
                }}
                title={
                  'detail' in download.scan ? download.scan.detail : 'Scanned on completion'
                }
              >
                {download.scan.result === 'infected'
                  ? 'Scanner found a threat'
                  : download.scan.result === 'error'
                    ? 'Scan failed'
                    : 'Scanned clean'}
              </span>
            </>
          ) : null}
        </>
      );
    }
    if (download.status === 'queued') {
      return <span>Waiting for a free slot</span>;
    }
    if (download.status === 'paused') {
      return (
        <>
          <span>{formatBytes(download.downloaded)}</span>
          {download.size > 0 ? (
            <>
              <i className="sep" />
              <span>of {formatBytes(download.size)}</span>
            </>
          ) : null}
          <i className="sep" />
          <span>Paused</span>
        </>
      );
    }
    return (
      <>
        <span>{formatBytes(download.downloaded)}</span>
        <i className="sep" />
        <span>{download.size > 0 ? `of ${formatBytes(download.size)}` : 'size unknown'}</span>
        {download.connections > 1 ? (
          <>
            <i className="sep" />
            <span>{download.activeConnections || download.connections} connections</span>
          </>
        ) : null}
      </>
    );
  })();

  const numbers = (() => {
    if (isDone) return { primary: formatBytes(download.size), secondary: 'Done' };
    if (download.status === 'queued') return { primary: 'Queued', secondary: '—' };
    if (download.needsTarget) return { primary: 'Choose folder', secondary: 'Captured' };
    if (download.status === 'paused') return { primary: `${percent}%`, secondary: 'Paused' };
    if (download.status === 'failed') return { primary: `${percent}%`, secondary: 'Stopped' };
    return { primary: formatSpeed(download.speed), secondary: isActive ? `${formatEta(download.eta)} left` : '—' };
  })();

  return (
    <article
      className={`row${selected ? ' selected' : ''}${checked ? ' checked' : ''}`}
      data-status={download.status}
      tabIndex={0}
      aria-selected={selected}
      onMouseDown={(event) => {
        onSelect(download.id, {
          toggle: event.metaKey || event.ctrlKey,
          range: event.shiftKey,
        });
      }}
      onKeyDown={(event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          onSelect(download.id);
        }
        if (event.key === 'o' && isDone) void actions.open(download.id);
        // `x` ticks the row the focus is on, so a multi-selection can be built without a mouse:
        // Tab to a row, x, Tab on, x. Shift+x extends from the last ticked row, like Shift+click.
        if (event.key.toLowerCase() === 'x' && !event.ctrlKey && !event.metaKey && !event.altKey) {
          event.preventDefault();
          onSelect(download.id, { toggle: true, range: event.shiftKey });
        }
      }}
      onDoubleClick={() => {
        if (isDone) void actions.open(download.id);
        else void actions.reveal(download.id);
      }}
    >
      <button
        className={`row-check${checked || selecting ? ' visible' : ''}`}
        role="checkbox"
        aria-checked={checked}
        aria-label={`Select ${download.fileName}`}
        type="button"
        onMouseDown={(event) => event.stopPropagation()}
        onClick={(event) => {
          event.stopPropagation();
          onSelect(download.id, { toggle: true });
        }}
      >
        {checked ? <Check size={12} /> : null}
      </button>

      <div className="row-kind" data-kind={kind} aria-hidden="true">
        <KindIcon size={19} />
      </div>

      <div className="row-main">
        <div className="row-name" title={download.fileName}>
          {download.fileName}
        </div>
        <div className="row-meta">
          <span className="host">
            <DownloadIcon size={11} />
            {hostOf(download.url)}
          </span>
          <i className="sep" />
          {meta}
          {download.priority === 0 ? (
            <>
              <i className="sep" />
              <span className="row-chip hi" title="High priority">{priorityLabel(0)}</span>
            </>
          ) : null}
          {download.limit ? (
            <>
              <i className="sep" />
              <span className="row-chip" title="This download has its own speed limit">
                {formatLimit(download.limit)}
              </span>
            </>
          ) : null}
          {/\.m3u8?($|\?)/i.test(download.url) ? (
            <>
              <i className="sep" />
              <span
                className="row-chip hls"
                title="Streamed playlist: segments are fetched one by one and joined into one file"
              >
                HLS
              </span>
            </>
          ) : null}
          {download.urls && download.urls.length > 1 ? (
            <>
              <i className="sep" />
              <span className="row-chip" title="Extra sources are tried when the first one fails">
                {download.urls.length}×
              </span>
            </>
          ) : null}
        </div>
        <div className="row-progress" role="progressbar" aria-valuenow={percent} aria-valuemin={0} aria-valuemax={100}>
          <div className="row-progress-fill" style={{ width: `${Math.max(percent, download.size ? 0 : 0)}%` }} />
        </div>
      </div>

      <div className="row-numbers">
        <span className="row-speed">{numbers.primary}</span>
        <span className="row-eta">{numbers.secondary}</span>
      </div>

      <div className="row-status">
        <span className="pill" data-status={download.status}>
          {statusLabel(download.status)}
        </span>
      </div>

      <div className="row-actions">
        {download.needsTarget ? (
          <button
            className="icon-btn accent"
            title="Choose where to save it"
            aria-label="Choose where to save it"
            type="button"
            onClick={(event) => {
              event.stopPropagation();
              actions.askTarget(download);
            }}
          >
            <Folder size={15} />
          </button>
        ) : isActive ? (
          <button
            className="icon-btn"
            title="Pause"
            aria-label="Pause"
            type="button"
            onClick={(event) => {
              event.stopPropagation();
              void actions.pause(download.id);
            }}
          >
            <Pause size={15} />
          </button>
        ) : canResume ? (
          <button
            className="icon-btn accent"
            title={download.status === 'failed' ? 'Retry' : 'Resume'}
            aria-label={download.status === 'failed' ? 'Retry' : 'Resume'}
            type="button"
            onClick={(event) => {
              event.stopPropagation();
              void (download.status === 'failed' ? actions.retry(download.id) : actions.resume(download.id));
            }}
          >
            {download.status === 'failed' ? <Refresh size={15} /> : <Play size={15} />}
          </button>
        ) : download.status === 'queued' ? (
          <button
            className="icon-btn accent"
            title="Start now"
            aria-label="Start now"
            type="button"
            onClick={(event) => {
              event.stopPropagation();
              void actions.start(download.id);
            }}
          >
            <Play size={15} />
          </button>
        ) : (
          <button
            className="icon-btn"
            title="Open file"
            aria-label="Open file"
            type="button"
            onClick={(event) => {
              event.stopPropagation();
              void actions.open(download.id);
            }}
          >
            <External size={15} />
          </button>
        )}

        {isDone && download.scan?.result === 'infected' ? (
          <button
            className="icon-btn danger"
            title="Move the file to quarantine"
            aria-label={`Move ${download.fileName} to quarantine`}
            type="button"
            onClick={(event) => {
              event.stopPropagation();
              void actions.quarantineDownload(download.id);
            }}
          >
            <Archive size={15} />
          </button>
        ) : null}

        <button
          className="icon-btn"
          title="Show in folder"
          aria-label="Show in folder"
          type="button"
          onClick={(event) => {
            event.stopPropagation();
            void actions.reveal(download.id);
          }}
        >
          <FolderOpen size={15} />
        </button>

        <button
          className="icon-btn danger"
          title={isDone ? 'Remove from list' : 'Cancel download'}
          aria-label={isDone ? 'Remove from list' : 'Cancel download'}
          type="button"
          onClick={(event) => {
            event.stopPropagation();
            void actions.cancel(download.id);
          }}
        >
          <Trash size={15} />
        </button>

        <button
          className="icon-btn"
          title="Details"
          aria-label="Details"
          type="button"
          onClick={(event) => {
            event.stopPropagation();
            onSelect(download.id);
          }}
        >
          <ChevronRight size={15} />
        </button>
      </div>
    </article>
  );
}

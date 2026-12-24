import { useMemo, useState } from 'react';
import type { Download } from '../types';
import { actions, pushToast } from '../store';
import { formatBytes, formatDuration, formatSpeed } from '../format';
import { Modal } from './Modal';
import { Check, Copy, External, FolderOpen } from './Icons';

/**
 * Prism's "Download complete" sheet: the file, its real numbers, and the three
 * things anyone actually wants next — open it, show it, or copy its path.
 */
interface Props {
  download: Download;
  onClose: () => void;
}

export function DoneDialog({ download, onClose }: Props) {
  const [busy, setBusy] = useState(false);

  const size = download.size || download.downloaded;
  const seconds = download.startedAt
    ? Math.max(1, Math.round(((download.completedAt ?? Date.now()) - download.startedAt) / 1000))
    : null;
  const detail = useMemo(() => {
    const parts = [formatBytes(size)];
    if (seconds !== null) parts.push(`finished in ${formatDuration(seconds * 1000)}`);
    if (seconds !== null && size > 0) parts.push(`average ${formatSpeed(size / seconds)}`);
    return parts.join(' · ');
  }, [size, seconds]);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(download.filePath);
      pushToast('Path copied', 'success');
    } catch {
      pushToast('The clipboard was blocked by the browser', 'error');
    }
  };

  const open = async (kind: 'open' | 'folder') => {
    if (busy) return;
    setBusy(true);
    if (kind === 'open') await actions.open(download.id);
    else await actions.reveal(download.id);
    setBusy(false);
    onClose();
  };

  return (
    <Modal
      title="Download complete"
      subtitle={download.note ? download.note : undefined}
      icon={
        <span className="done-ring">
          <Check size={20} />
        </span>
      }
      onClose={onClose}
      width={520}
      className="done-dialog"
      footer={
        <>
          <label className="check-row done-remember">
            <input
              type="checkbox"
              onChange={(event) => {
                if (event.target.checked) void actions.hideDoneDialog();
              }}
            />
            <span>Don&apos;t show again</span>
          </label>
          <span className="spacer" />
          <button className="icon-btn" onClick={() => void copy()} type="button" title="Copy the path" aria-label="Copy the path">
            <Copy size={16} />
          </button>
          <button className="btn" onClick={() => void open('folder')} disabled={busy} type="button">
            <FolderOpen size={15} />
            Open folder
          </button>
          <button className="btn btn-primary" onClick={() => void open('open')} disabled={busy} type="button">
            <External size={15} />
            Open
          </button>
        </>
      }
    >
      <div className="done-body">
        <div className="done-name">{download.fileName}</div>
        <div className="done-detail">{detail}</div>
        <div className="path-box mono" title={download.filePath}>
          {download.filePath}
        </div>
        {download.verified ? (
          <div className="done-verified">
            <Check size={13} />
            Checksum verified
            {download.checksumType ? ` (${download.checksumType})` : ''}
          </div>
        ) : null}
      </div>
    </Modal>
  );
}

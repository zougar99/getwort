import { useEffect, useMemo, useState } from 'react';
import type { Download } from '../types';
import { api } from '../api';
import { actions, pushToast } from '../store';
import { formatBytes } from '../format';
import { Modal } from './Modal';
import { FolderPicker } from './FolderPicker';
import {
  Check,
  Copy,
  Download as DownloadIcon,
  File as FileIcon,
  Folder,
  Globe,
  HardDrive,
  Link as LinkIcon,
} from './Icons';

/**
 * Prism's "Download file" dialog, fed by the engine instead of by a mockup.
 *
 * A link the extension captured arrives here as a Paused record marked
 * `needsTarget` — with the real size, MIME type and range support the engine
 * learned from its one-byte probe. The answer goes back to
 * `POST /api/downloads/:id/target`, which is what actually picks the path.
 */

const CATEGORIES: { id: string; label: string }[] = [
  { id: 'video', label: 'Video' },
  { id: 'audio', label: 'Audio' },
  { id: 'image', label: 'Images' },
  { id: 'archive', label: 'Compressed' },
  { id: 'document', label: 'Documents' },
  { id: 'program', label: 'Programs' },
  { id: 'other', label: 'Other' },
];

function categoryLabel(id: string): string {
  return CATEGORIES.find((entry) => entry.id === id)?.label ?? 'Other';
}

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return 'unknown host';
  }
}

async function copyText(text: string, what: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    pushToast(`${what} copied`, 'success');
  } catch {
    pushToast('The clipboard was blocked by the browser', 'error');
  }
}

interface Props {
  download: Download;
  onClose: () => void;
}

export function SaveDialog({ download, onClose }: Props) {
  const [dir, setDir] = useState(download.dir);
  const [name, setName] = useState(download.fileName);
  const [category, setCategory] = useState(
    CATEGORIES.some((entry) => entry.id === download.category) ? (download.category as string) : 'other',
  );
  const [remember, setRemember] = useState(false);
  const [note, setNote] = useState(download.note ?? '');
  const [noteOpen, setNoteOpen] = useState(false);
  const [picking, setPicking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [free, setFree] = useState<{ free: number; total: number } | null>(null);
  const [nameTouched, setNameTouched] = useState(false);
  const [categoryTouched, setCategoryTouched] = useState(false);

  // The probe lands after the dialog opened: follow what it learned until the
  // user has typed over it, then leave their text alone.
  useEffect(() => {
    if (!nameTouched && download.fileName) setName(download.fileName);
  }, [download.fileName, nameTouched]);

  useEffect(() => {
    if (categoryTouched) return;
    if (CATEGORIES.some((entry) => entry.id === download.category)) setCategory(download.category as string);
  }, [download.category, categoryTouched]);

  // Free space follows the folder, like Prism's "2.7 TB free" line.
  useEffect(() => {
    let live = true;
    void api
      .space(dir)
      .then((result) => {
        if (live) setFree({ free: result.free, total: result.total });
      })
      .catch(() => {
        if (live) setFree(null);
      });
    return () => {
      live = false;
    };
  }, [dir]);

  const size = download.size || 0;
  const mime = download.contentType ?? 'unknown type';
  const host = useMemo(() => hostOf(download.finalUrl ?? download.url), [download.finalUrl, download.url]);

  const save = async (start: boolean) => {
    if (busy) return;
    setBusy(true);
    const result = await actions.target(download.id, {
      dir,
      fileName: name.trim() || undefined,
      category,
      start,
      remember,
      note: note.trim() || undefined,
    });
    setBusy(false);
    if (result) onClose();
  };

  const cancel = async () => {
    if (busy) return;
    setBusy(true);
    await actions.cancelCapture(download.id);
    setBusy(false);
    onClose();
  };

  return (
    <>
      <Modal
        title="Download file"
        subtitle="A link came in from your browser. Say where it should land."
        icon={<DownloadIcon size={19} />}
        onClose={() => void cancel()}
        width={620}
        className="save-dialog"
        footer={
          <>
            <button className="btn btn-ghost btn-sm" onClick={() => void save(false)} disabled={busy} type="button">
              Download later
            </button>
            <span className="spacer" />
            <button className="btn" onClick={() => void cancel()} disabled={busy} type="button">
              Cancel
            </button>
            <button className="btn btn-primary" onClick={() => void save(true)} disabled={busy} type="button">
              <DownloadIcon size={16} />
              {busy ? 'Working…' : 'Start download'}
            </button>
          </>
        }
      >
        <div className="field">
          <div className="label">
            <LinkIcon size={13} />
            Address
            <span className="hint">
              {download.headers ? 'with the browser session headers' : 'as the browser sent it'}
            </span>
          </div>
          <div className="input-row">
            <input className="input mono" value={download.url} readOnly spellCheck={false} aria-label="Address" />
            <button
              className="btn"
              onClick={() => void copyText(download.url, 'Link')}
              type="button"
              title="Copy the link"
            >
              <Copy size={15} />
              Copy
            </button>
          </div>
        </div>

        <div className="save-head">
          <div className="save-icon">
            <FileIcon size={22} />
          </div>
          <div className="save-meta">
            <input
              className="input save-name"
              value={name}
              onChange={(event) => {
                setNameTouched(true);
                setName(event.target.value);
              }}
              spellCheck={false}
              aria-label="File name"
            />
            <div className="save-chips">
              {download.resumable ? (
                <span className="chip chip-ok">
                  <Check size={12} />
                  Resumable
                </span>
              ) : (
                <span className="chip" title="The server does not accept byte ranges">
                  No resume
                </span>
              )}
              <span className="chip mono">{mime}</span>
              <span className="chip">
                <Globe size={12} />
                {host}
              </span>
            </div>
          </div>
          <div className="save-size">
            <b>{size > 0 ? formatBytes(size) : 'checking…'}</b>
            <span>
              {free ? `${formatBytes(free.free)} free` : size > 0 ? 'probing the disk…' : ' '}
            </span>
          </div>
        </div>

        <div className="field">
          <div className="label">
            Save to
            {free ? (
              <span className="hint">
                <HardDrive size={11} /> {formatBytes(free.free)} free
              </span>
            ) : null}
          </div>
          <div className="input-row">
            <input
              className="input mono"
              value={dir}
              spellCheck={false}
              onChange={(event) => setDir(event.target.value)}
              aria-label="Download folder"
            />
            <button className="btn" onClick={() => setPicking(true)} type="button">
              <Folder size={15} />
              Browse…
            </button>
          </div>
        </div>

        <div className="field">
          <div className="label">
            Category
            <span className="hint">decides the bucket in the list</span>
          </div>
          <select
            className="input"
            value={category}
            onChange={(event) => {
              setCategoryTouched(true);
              setCategory(event.target.value);
            }}
            aria-label="Category"
          >
            {CATEGORIES.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.label}
              </option>
            ))}
          </select>
        </div>

        <label className="check-row">
          <input type="checkbox" checked={remember} onChange={(event) => setRemember(event.target.checked)} />
          <span>
            Remember this folder for <b>{categoryLabel(category)}</b>
            <span className="hint-text">
              {' '}
              — from now on, files of that kind skip the question and go straight there.
            </span>
          </span>
        </label>

        <div className="field">
          <button className="link-btn" onClick={() => setNoteOpen((value) => !value)} type="button">
            {noteOpen ? 'Hide description' : 'Description'}
          </button>
          {noteOpen ? (
            <textarea
              className="textarea"
              rows={2}
              placeholder="Optional note shown in the list"
              value={note}
              maxLength={500}
              onChange={(event) => setNote(event.target.value)}
            />
          ) : null}
        </div>
      </Modal>

      {picking ? (
        <FolderPicker
          initial={dir}
          onClose={() => setPicking(false)}
          onSelect={(selected) => {
            setDir(selected);
            setPicking(false);
          }}
        />
      ) : null}
    </>
  );
}

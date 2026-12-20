import { useEffect, useMemo, useState } from 'react';
import type { Settings } from '../types';
import { actions, pushToast } from '../store';
import { Modal } from './Modal';
import { FolderPicker } from './FolderPicker';
import { Download, Folder, Link, Sliders } from './Icons';
import { PRIORITY_LABELS } from '../format';

interface Props {
  settings: Settings;
  onClose: () => void;
  initialText?: string;
}

export function AddDownloadModal({ settings, onClose, initialText = '' }: Props) {
  const [text, setText] = useState(initialText);
  const [dir, setDir] = useState(settings.downloadDir);
  const [fileName, setFileName] = useState('');
  const [connections, setConnections] = useState(settings.connections);
  const [checksum, setChecksum] = useState('');
  const [advanced, setAdvanced] = useState(false);
  const [priority, setPriority] = useState(1);
  const [limitMb, setLimitMb] = useState('');
  const [mirrorText, setMirrorText] = useState('');
  const [picking, setPicking] = useState(false);
  const [busy, setBusy] = useState(false);

  const urls = useMemo(() => {
    const seen = new Set<string>();
    const result: string[] = [];
    for (const raw of text.split(/\s+/)) {
      const candidate = raw.trim().replace(/^[<(]+|[>)]+$/g, '');
      if (!/^https?:\/\//i.test(candidate)) continue;
      if (seen.has(candidate)) continue;
      seen.add(candidate);
      result.push(candidate);
    }
    return result;
  }, [text]);

  const mirrors = useMemo(
    () =>
      mirrorText
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => /^https?:\/\//i.test(line) && !urls.includes(line)),
    [mirrorText, urls],
  );

  const invalid = text.trim().length > 0 && urls.length === 0;

  useEffect(() => {
    if (!dir) setDir(settings.downloadDir);
  }, [dir, settings.downloadDir]);

  const submit = async () => {
    if (urls.length === 0 || busy) return;
    setBusy(true);
    const parsedLimit = Number(limitMb.replace(',', '.'));
    const result = await actions.add({
      urls,
      dir,
      connections,
      checksum: checksum.trim() || undefined,
      fileName: urls.length === 1 ? fileName.trim() || undefined : undefined,
      priority,
      limit: Number.isFinite(parsedLimit) && parsedLimit > 0 ? Math.round(parsedLimit * 1048576) : undefined,
      mirrors: urls.length === 1 && mirrors.length > 0 ? mirrors : undefined,
    });
    setBusy(false);
    if (result && result.added.length > 0) onClose();
  };

  const paste = async () => {
    try {
      const clip = await navigator.clipboard.readText();
      if (!clip.trim()) {
        pushToast('Your clipboard is empty', 'info');
        return;
      }
      setText((current) => (current.trim() ? `${current.trim()}\n${clip.trim()}` : clip.trim()));
    } catch {
      pushToast('Clipboard access was blocked — paste with Ctrl+V', 'error');
    }
  };

  return (
    <>
      <Modal
        title="New download"
        subtitle="One link per line. GetWort splits each file across several connections."
        icon={<Download size={19} />}
        onClose={onClose}
        width={580}
        footer={
          <>
            <button className="btn btn-ghost btn-sm" onClick={() => setAdvanced((value) => !value)} type="button">
              <Sliders size={15} />
              {advanced ? 'Hide options' : 'More options'}
            </button>
            <span className="spacer" />
            <button className="btn" onClick={onClose} type="button">
              Cancel
            </button>
            <button
              className="btn btn-primary"
              onClick={() => void submit()}
              disabled={urls.length === 0 || busy}
              type="button"
            >
              <Download size={16} />
              {busy ? 'Adding…' : urls.length > 1 ? `Add ${urls.length} downloads` : 'Start download'}
            </button>
          </>
        }
      >
        <div className="field">
          <div className="label">
            <Link size={13} />
            Links
            <span className="hint">
              {urls.length > 0 ? `${urls.length} link${urls.length > 1 ? 's' : ''} detected` : 'http or https'}
            </span>
          </div>
          <textarea
            className="textarea"
            spellCheck={false}
            autoFocus
            placeholder={'https://example.com/ubuntu-24.04-desktop-amd64.iso\nhttps://example.com/another-file.zip'}
            value={text}
            onChange={(event) => setText(event.target.value)}
            onKeyDown={(event) => {
              if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') void submit();
            }}
            rows={4}
          />
          <div className="input-row">
            <button className="btn btn-sm" onClick={() => void paste()} type="button">
              Paste from clipboard
            </button>
            <span className="hint-text" style={{ alignSelf: 'center', marginLeft: 'auto', color: invalid ? 'var(--danger)' : undefined }}>
              {invalid ? 'That does not look like a link.' : 'Ctrl + Enter starts the download'}
            </span>
          </div>
        </div>

        <div className="field">
          <div className="label">Save to</div>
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
              Browse
            </button>
          </div>
        </div>

        {advanced ? (
          <>
            {urls.length <= 1 ? (
              <div className="field">
                <div className="label">
                  File name
                  <span className="hint">optional</span>
                </div>
                <input
                  className="input"
                  placeholder="Keep the server's filename"
                  value={fileName}
                  onChange={(event) => setFileName(event.target.value)}
                />
              </div>
            ) : null}

            <div className="field">
              <div className="label">
                Connections per file
                <span className="hint">more is not always faster</span>
              </div>
              <div className="slider-row">
                <input
                  type="range"
                  min={1}
                  max={32}
                  step={1}
                  value={connections}
                  onChange={(event) => setConnections(Number(event.target.value))}
                  style={{ ['--fill' as string]: `${((connections - 1) / 31) * 100}%` }}
                  aria-label="Connections"
                />
                <span className="slider-value">{connections}×</span>
              </div>
            </div>

            <div className="field">
              <div className="label">
                Queue priority
                <span className="hint">high runs before everything else</span>
              </div>
              <div className="segmented" role="radiogroup" aria-label="Priority">
                {[0, 1, 2].map((value) => (
                  <button
                    key={value}
                    className={priority === value ? 'active' : ''}
                    onClick={() => setPriority(value)}
                    role="radio"
                    aria-checked={priority === value}
                    type="button"
                  >
                    {PRIORITY_LABELS[value]}
                  </button>
                ))}
              </div>
            </div>

            <div className="field">
              <div className="label">
                Speed limit for this download
                <span className="hint">MB/s, empty = global limit</span>
              </div>
              <div className="input-row">
                <input
                  className="input mono"
                  inputMode="decimal"
                  placeholder="0.0"
                  value={limitMb}
                  onChange={(event) => setLimitMb(event.target.value)}
                  style={{ maxWidth: 120 }}
                  aria-label="Per-download speed limit"
                />
                <span className="hint-text" style={{ alignSelf: 'center' }}>MB/s</span>
              </div>
            </div>

            {urls.length === 1 ? (
              <div className="field">
                <div className="label">
                  Alternative sources
                  <span className="hint">one mirror per line, tried in order</span>
                </div>
                <textarea
                  className="textarea mono"
                  spellCheck={false}
                  rows={2}
                  placeholder="https://mirror.example.com/same-file.iso"
                  value={mirrorText}
                  onChange={(event) => setMirrorText(event.target.value)}
                />
              </div>
            ) : null}

            <div className="field">
              <div className="label">
                Checksum
                <span className="hint">SHA-256, SHA-1 or MD5</span>
              </div>
              <input
                className="input mono"
                placeholder="Verify the file after download (optional)"
                value={checksum}
                spellCheck={false}
                onChange={(event) => setChecksum(event.target.value)}
              />
            </div>
          </>
        ) : null}
      </Modal>

      {picking ? (
        <FolderPicker
          initial={dir || settings.downloadDir}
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

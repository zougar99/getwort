import { useEffect, useMemo, useState } from 'react';
import type { Settings } from '../types';
import { actions, pushToast } from '../store';
import { Modal } from './Modal';
import { FolderPicker } from './FolderPicker';
import { Archive, Download, Folder, Link, Sliders, Video } from './Icons';
import { formatBytes, PRIORITY_LABELS } from '../format';
import type { HfListing, VideoFormat, VideoProbe } from '../api';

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
  // Video pages: yt-dlp resolves a quality, the engine downloads it.
  const [video, setVideo] = useState<VideoProbe | null>(null);
  const [videoBusy, setVideoBusy] = useState(false);
  const [formatId, setFormatId] = useState('');
  // Hugging Face repositories: list the files, then queue one.
  const [listing, setListing] = useState<HfListing | null>(null);
  const [hfPath, setHfPath] = useState('');
  const [hfBusy, setHfBusy] = useState(false);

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

  // A Hub reference is not a link but it is not a mistake either.
  const invalid = text.trim().length > 0 && urls.length === 0 && !/^hf:|huggingface\.co\/|hf-mirror\.com\//i.test(text);

  useEffect(() => {
    if (!dir) setDir(settings.downloadDir);
  }, [dir, settings.downloadDir]);

  // A probe answers for one link only: drop it when the link changes.
  const singleUrl = urls.length === 1 ? urls[0]! : '';
  useEffect(() => {
    setVideo(null);
    setFormatId('');
    setListing(null);
    setHfPath('');
  }, [singleUrl]);

  // A Hub reference is recognisable without asking the network — and it may be
  // written as `hf:owner/repo`, which is not a URL, so it is picked out of the
  // text instead of out of the parsed link list.
  const hubInput = useMemo(() => {
    for (const raw of text.split(/\s+/)) {
      const candidate = raw.trim().replace(/^[<(]+|[>)]+$/g, '');
      if (!candidate) continue;
      if (/^hf:/i.test(candidate)) return candidate;
      if (/huggingface\.co\/|hf-mirror\.com\//i.test(candidate)) return candidate;
    }
    return '';
  }, [text]);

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

  const probeVideo = async () => {
    if (!singleUrl || videoBusy) return;
    setVideoBusy(true);
    setVideo(null);
    const result = await actions.videoProbe(singleUrl);
    setVideoBusy(false);
    if (!result) return;
    setVideo(result);
    setFormatId(result.info?.formats[0]?.id ?? '');
  };

  const listRepo = async () => {
    if (!hubInput || hfBusy) return;
    setHfBusy(true);
    const result = await actions.hfFiles(hubInput);
    setHfBusy(false);
    if (!result) return;
    setListing(result);
    const first = result.file?.path ?? result.files[0]?.path ?? '';
    setHfPath(first);
  };

  const addHf = async () => {
    if (!hubInput || hfBusy || !hfPath) return;
    setHfBusy(true);
    const result = await actions.hfAdd({ input: hubInput, path: hfPath, dir: dir || undefined });
    setHfBusy(false);
    if (result) onClose();
  };

  const addVideo = async () => {
    if (!singleUrl || videoBusy) return;
    setVideoBusy(true);
    const result = await actions.videoAdd({
      url: singleUrl,
      formatId: formatId || undefined,
      dir: dir || undefined,
    });
    setVideoBusy(false);
    if (result) onClose();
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

        {singleUrl ? (
          <div className="field">
            <div className="label">
              <Video size={13} />
              Video or audio page
              <span className="hint">yt-dlp resolves it, GetWort downloads it</span>
            </div>
            {video === null ? (
              <div className="input-row">
                <button className="btn btn-sm" onClick={() => void probeVideo()} disabled={videoBusy} type="button">
                  <Video size={15} />
                  {videoBusy ? 'Asking yt-dlp…' : 'Check qualities'}
                </button>
                <span className="hint-text" style={{ alignSelf: 'center' }}>
                  Optional — a plain file link needs none of this.
                </span>
              </div>
            ) : !video.available ? (
              <div className="hint-text" style={{ color: 'var(--warning, #f59e0b)' }}>
                {video.error ?? 'yt-dlp is not available'}{' '}
                <a href="https://github.com/yt-dlp/yt-dlp#installation" target="_blank" rel="noreferrer">
                  Installation
                </a>
              </div>
            ) : video.error || !video.info ? (
              <div className="hint-text" style={{ color: 'var(--danger)' }}>
                {video.error ?? 'Nothing to download on that page'}
              </div>
            ) : (
              <>
                <div className="hint-text">
                  {video.info.title}
                  {video.info.uploader ? ` — ${video.info.uploader}` : ''}
                  {video.info.formats.length > 0
                    ? ` · ${video.info.formats.length} formats`
                    : ''}
                </div>
                <div className="input-row">
                  <select
                    className="input"
                    value={formatId}
                    aria-label="Video quality"
                    onChange={(event) => setFormatId(event.target.value)}
                  >
                    {(['video', 'audio'] as const).map((kind) => {
                      const group = video.info?.formats.filter((format) => format.kind === kind) ?? [];
                      if (group.length === 0) return null;
                      return (
                        <optgroup key={kind} label={kind === 'video' ? 'Video' : 'Audio'}>
                          {group.map((format: VideoFormat) => (
                            <option key={format.id} value={format.id}>
                              {format.label} · {format.ext}
                              {format.filesize ? ` · ${formatBytes(format.filesize)}` : ''}
                            </option>
                          ))}
                        </optgroup>
                      );
                    })}
                  </select>
                  <button
                    className="btn btn-primary"
                    onClick={() => void addVideo()}
                    disabled={videoBusy || !formatId}
                    type="button"
                  >
                    <Download size={15} />
                    {videoBusy ? 'Resolving…' : 'Download this quality'}
                  </button>
                </div>
                <span className="hint-text">
                  The engine downloads the resolved URL with {settings.connections} connections, resume and checksum —
                  yt-dlp is only used to look the page up.
                </span>
              </>
            )}
          </div>
        ) : null}

        {hubInput ? (
          <div className="field">
            <div className="label">
              <Archive size={13} />
              Hugging Face repository
              <span className="hint">the Hub&apos;s SHA-256 becomes the checksum</span>
            </div>
            {listing === null ? (
              <div className="input-row">
                <button className="btn btn-sm" onClick={() => void listRepo()} disabled={hfBusy} type="button">
                  <Archive size={15} />
                  {hfBusy ? 'Listing…' : 'List files'}
                </button>
                <span className="hint-text" style={{ alignSelf: 'center' }}>
                  Gated repositories need a token in Settings → Automation.
                </span>
              </div>
            ) : (
              <>
                <div className="hint-text">
                  {listing.repo} @ {listing.revision} · {listing.files.length} files
                </div>
                <div className="input-row">
                  <select
                    className="input"
                    value={hfPath}
                    aria-label="Model file"
                    onChange={(event) => setHfPath(event.target.value)}
                  >
                    {(listing.file ? [listing.file] : listing.files).map((file) => (
                      <option key={file.path} value={file.path}>
                        {file.path} · {formatBytes(file.size)}
                        {file.sha256 ? ' · sha256' : ''}
                      </option>
                    ))}
                  </select>
                  <button
                    className="btn btn-primary"
                    onClick={() => void addHf()}
                    disabled={hfBusy || !hfPath}
                    type="button"
                  >
                    <Download size={15} />
                    {hfBusy ? 'Queueing…' : 'Download file'}
                  </button>
                </div>
                <span className="hint-text">
                  The file is fetched from {listing.host} like any other download — connections, resume, and the
                  published hash verified at the end.
                </span>
              </>
            )}
          </div>
        ) : null}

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

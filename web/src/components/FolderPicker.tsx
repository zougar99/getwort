import { useCallback, useEffect, useState } from 'react';
import { api } from '../api';
import { Modal } from './Modal';
import { ChevronLeft, Folder, FolderOpen, HardDrive } from './Icons';

interface Props {
  initial?: string;
  onSelect: (dir: string) => void;
  onClose: () => void;
}

export function FolderPicker({ initial, onSelect, onClose }: Props) {
  const [current, setCurrent] = useState(initial ?? '');
  const [parent, setParent] = useState<string | null>(null);
  const [dirs, setDirs] = useState<{ name: string; path: string }[]>([]);
  const [typed, setTyped] = useState(initial ?? '');
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const go = useCallback(async (target?: string) => {
    setLoading(true);
    setError(null);
    try {
      const result = await api.browse(target);
      setCurrent(result.path);
      setParent(result.parent);
      setDirs(result.dirs);
      setTyped(result.path);
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void go(initial);
  }, [go, initial]);

  return (
    <Modal
      title="Choose a folder"
      subtitle="Pick where GetWort should save your downloads."
      icon={<FolderOpen size={18} />}
      onClose={onClose}
      width={520}
      footer={
        <>
          <span className="hint-text truncate" style={{ flex: 1 }}>
            {current || '—'}
          </span>
          <button className="btn" onClick={onClose} type="button">
            Cancel
          </button>
          <button
            className="btn btn-primary"
            disabled={!current || loading}
            onClick={() => onSelect(current)}
            type="button"
          >
            Use this folder
          </button>
        </>
      }
    >
      <div className="field">
        <div className="input-row">
          <button
            className="icon-btn"
            onClick={() => parent && go(parent)}
            disabled={!parent}
            aria-label="Parent folder"
            type="button"
          >
            <ChevronLeft size={17} />
          </button>
          <input
            className="input mono"
            value={typed}
            spellCheck={false}
            onChange={(event) => setTyped(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter') void go(typed);
            }}
            placeholder={current || 'Path'}
            aria-label="Folder path"
          />
          <button className="btn btn-sm" onClick={() => void go(typed)} type="button">
            Go
          </button>
        </div>
        {error ? <span className="hint-text" style={{ color: 'var(--danger)' }}>{error}</span> : null}
      </div>

      <div className="browse-list" role="listbox" aria-label="Folders">
        {loading ? (
          <div className="hint-text" style={{ padding: 12 }}>
            Loading…
          </div>
        ) : dirs.length === 0 ? (
          <div className="hint-text" style={{ padding: 12 }}>
            No sub-folders here.
          </div>
        ) : (
          dirs.map((dir) => (
            <button className="browse-item" key={dir.path} onClick={() => void go(dir.path)} type="button">
              {dir.name.length <= 3 && /^[A-Z]:\\$/.test(dir.name) ? <HardDrive size={14} /> : <Folder size={14} />}
              <span className="truncate">{dir.name}</span>
            </button>
          ))
        )}
      </div>
    </Modal>
  );
}

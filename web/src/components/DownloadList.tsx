import type { Download } from '../types';
import { DownloadRow } from './DownloadRow';
import { Download as DownloadIcon, Link, Plus, Search } from './Icons';

interface Props {
  downloads: Download[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  onAdd: () => void;
  hasAny: boolean;
  query: string;
}

export function DownloadList({ downloads, selectedId, onSelect, onAdd, hasAny, query }: Props) {
  if (downloads.length === 0) {
    return (
      <div className="empty">
        <div className="empty-art">{hasAny ? <Search size={34} /> : <DownloadIcon size={34} />}</div>
        <h2>{hasAny ? 'Nothing matches' : 'Your downloads live here'}</h2>
        <p>
          {hasAny
            ? `No download matches ${query ? `“${query}”` : 'this filter'}. Try another search or switch back to all downloads.`
            : 'Paste a link and GetWort grabs it with up to 32 parallel connections, pauses when you want, and resumes exactly where it stopped.'}
        </p>
        {hasAny ? null : (
          <>
            <div className="empty-actions">
              <button className="btn btn-primary" onClick={onAdd} type="button">
                <Plus size={16} />
                Add a download
              </button>
            </div>
            <div className="empty-hint">
              <span>
                <Link size={12} /> Paste a link anywhere
              </span>
              <span>Drop a link onto the window</span>
              <span>Ctrl + V</span>
            </div>
          </>
        )}
      </div>
    );
  }

  return (
    <div className="rows">
      {downloads.map((download) => (
        <DownloadRow
          key={download.id}
          download={download}
          selected={download.id === selectedId}
          onSelect={onSelect}
        />
      ))}
    </div>
  );
}

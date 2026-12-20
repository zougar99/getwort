import type { Filter, Stats, SystemInfo } from '../types';
import type { FileKind } from '../format';
import { CATEGORY_LABELS, formatBytes } from '../format';
import {
  Alert,
  App as AppIcon,
  Archive,
  Audio,
  Check,
  Clock,
  Document,
  Download,
  File,
  HardDrive,
  Image as ImageIcon,
  Logo,
  Pause,
  Plus,
  Settings,
  Sparkle,
  Video,
  Zap,
} from './Icons';

interface Props {
  view: 'list' | 'stats';
  onView: (view: 'list' | 'stats') => void;
  filter: Filter;
  onFilter: (filter: Filter) => void;
  category: FileKind | null;
  onCategory: (kind: FileKind | null) => void;
  categories: { kind: FileKind; count: number }[];
  stats: Stats;
  system: SystemInfo | null;
  connected: boolean;
  onAdd: () => void;
  onSettings: () => void;
}

const ITEMS: { id: Filter; label: string; icon: typeof Download; count: (stats: Stats) => number }[] = [
  { id: 'all', label: 'All downloads', icon: Download, count: (stats) => stats.total },
  { id: 'active', label: 'Downloading', icon: Zap, count: (stats) => stats.active },
  { id: 'queued', label: 'Queued', icon: Clock, count: (stats) => stats.queued },
  { id: 'completed', label: 'Completed', icon: Check, count: (stats) => stats.completed },
  { id: 'paused', label: 'Paused', icon: Pause, count: (stats) => stats.paused },
  { id: 'failed', label: 'Failed', icon: Alert, count: (stats) => stats.failed },
];

const CATEGORY_ICONS: Record<FileKind, typeof Download> = {
  video: Video,
  audio: Audio,
  image: ImageIcon,
  archive: Archive,
  document: Document,
  code: File,
  app: AppIcon,
  file: File,
};

export function Sidebar({
  view,
  onView,
  filter,
  onFilter,
  category,
  onCategory,
  categories,
  stats,
  system,
  connected,
  onAdd,
  onSettings,
}: Props) {
  const used = system && system.totalDisk > 0 ? 1 - system.freeDisk / system.totalDisk : 0;

  return (
    <aside className="sidebar">
      <div className="brand">
        <Logo size={32} />
        <div className="brand-text">
          <span className="brand-name">
            Get<span>Wort</span>
          </span>
          <span className="brand-tag">download manager</span>
        </div>
      </div>

      <button className="new-btn" onClick={onAdd} type="button" title="New download (Ctrl + N)">
        <span className="icon">
          <Plus size={15} />
        </span>
        <span>New download</span>
        <kbd>Ctrl N</kbd>
      </button>

      <nav className="nav" aria-label="Filters">
        <div className="nav-label">Library</div>
        {ITEMS.map((item) => {
          const Icon = item.icon;
          const count = item.count(stats);
          const active = view === 'list' && filter === item.id && category === null;
          return (
            <button
              key={item.id}
              className={`nav-item${active ? ' active' : ''}`}
              onClick={() => {
                onView('list');
                onCategory(null);
                onFilter(item.id);
              }}
              aria-current={active ? 'page' : undefined}
              type="button"
            >
              <Icon size={16} />
              <span>{item.label}</span>
              {item.id === 'active' && count > 0 ? <i className="nav-dot" /> : <span className="nav-count">{count}</span>}
            </button>
          );
        })}

        <button
          className={`nav-item${view === 'stats' ? ' active' : ''}`}
          onClick={() => onView('stats')}
          aria-current={view === 'stats' ? 'page' : undefined}
          type="button"
        >
          <Sparkle size={16} />
          <span>Statistics</span>
        </button>

        {categories.length > 0 ? (
          <>
            <div className="nav-label" style={{ marginTop: 14 }}>
              Types
            </div>
            {categories.map((entry) => {
              const Icon = CATEGORY_ICONS[entry.kind] ?? File;
              const active = category === entry.kind;
              return (
                <button
                  key={entry.kind}
                  className={`nav-item${active ? ' active' : ''}`}
                  onClick={() => {
                    onView('list');
                    onCategory(active ? null : entry.kind);
                  }}
                  aria-current={active ? 'page' : undefined}
                  type="button"
                >
                  <Icon size={16} />
                  <span>{CATEGORY_LABELS[entry.kind]}</span>
                  <span className="nav-count">{entry.count}</span>
                </button>
              );
            })}
          </>
        ) : null}
      </nav>

      <div className="storage-card">
        <div className="storage-top">
          <HardDrive size={14} />
          <span>Storage</span>
        </div>
        <div className="storage-bar">
          <div className="storage-fill" style={{ width: `${Math.min(100, Math.max(2, used * 100))}%` }} />
        </div>
        <div className="storage-text">
          <span>{system ? `${formatBytes(system.freeDisk)} free` : '—'}</span>
          <span>{system ? `of ${formatBytes(system.totalDisk)}` : ''}</span>
        </div>
      </div>

      <div className="sidebar-footer">
        <button className="btn btn-ghost btn-sm" onClick={onSettings} type="button">
          <Settings size={16} />
          <span>Settings</span>
        </button>
        <span className="conn" title={connected ? 'Connected to the engine' : 'Reconnecting to the engine…'}>
          <i className={`conn-dot${connected ? '' : ' off'}`} />
        </span>
      </div>
    </aside>
  );
}

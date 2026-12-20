import type { Filter, Stats, SystemInfo } from '../types';
import type { FileKind } from '../format';
import { formatBytes } from '../format';
import { useT } from '../i18n';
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
  Radar,
  Settings,
  Sparkle,
  Video,
  Zap,
} from './Icons';

interface Props {
  view: 'list' | 'stats' | 'finished' | 'mission';
  onView: (view: 'list' | 'stats' | 'finished' | 'mission') => void;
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

const ITEMS: { id: Filter; key: string; icon: typeof Download; count: (stats: Stats) => number }[] = [
  { id: 'all', key: 'nav.all', icon: Download, count: (stats) => stats.total },
  { id: 'active', key: 'nav.active', icon: Zap, count: (stats) => stats.active },
  { id: 'queued', key: 'nav.queued', icon: Clock, count: (stats) => stats.queued },
  { id: 'completed', key: 'nav.completed', icon: Check, count: (stats) => stats.completed },
  { id: 'paused', key: 'nav.paused', icon: Pause, count: (stats) => stats.paused },
  { id: 'failed', key: 'nav.failed', icon: Alert, count: (stats) => stats.failed },
];

const KIND_KEYS: Record<FileKind, string> = {
  video: 'kind.video',
  audio: 'kind.audio',
  image: 'kind.image',
  archive: 'kind.archive',
  document: 'kind.document',
  code: 'kind.code',
  app: 'kind.program',
  file: 'kind.file',
};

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
  const t = useT();
  const used = system && system.totalDisk > 0 ? 1 - system.freeDisk / system.totalDisk : 0;

  return (
    <aside className="sidebar">
      <div className="brand">
        <Logo size={32} />
        <div className="brand-text">
          <span className="brand-name">
            Get<span>Wort</span>
          </span>
          <span className="brand-tag">{t('brand.tagline')}</span>
        </div>
      </div>

      <button className="new-btn" onClick={onAdd} type="button" title={`${t('nav.new')} (Ctrl + N)`}>
        <span className="icon">
          <Plus size={15} />
        </span>
        <span>{t('nav.new')}</span>
        <kbd>Ctrl N</kbd>
      </button>

      <nav className="nav" aria-label="Filters">
        <div className="nav-label">{t('nav.library')}</div>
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
              <span>{t(item.key)}</span>
              {item.id === 'active' && count > 0 ? <i className="nav-dot" /> : <span className="nav-count">{count}</span>}
            </button>
          );
        })}

        <button
          className={`nav-item${view === 'mission' ? ' active' : ''}`}
          onClick={() => onView('mission')}
          aria-current={view === 'mission' ? 'page' : undefined}
          type="button"
        >
          <Radar size={16} />
          <span>{t('nav.mission')}</span>
        </button>

        <button
          className={`nav-item${view === 'finished' ? ' active' : ''}`}
          onClick={() => onView('finished')}
          aria-current={view === 'finished' ? 'page' : undefined}
          type="button"
        >
          <Check size={16} />
          <span>{t('nav.finished')}</span>
        </button>

        <button
          className={`nav-item${view === 'stats' ? ' active' : ''}`}
          onClick={() => onView('stats')}
          aria-current={view === 'stats' ? 'page' : undefined}
          type="button"
        >
          <Sparkle size={16} />
          <span>{t('nav.stats')}</span>
        </button>

        {categories.length > 0 ? (
          <>
            <div className="nav-label" style={{ marginTop: 14 }}>
              {t('nav.types')}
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
                  <span>{t(KIND_KEYS[entry.kind] ?? 'kind.file')}</span>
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
          <span>{t('nav.storage')}</span>
        </div>
        <div className="storage-bar">
          <div className="storage-fill" style={{ width: `${Math.min(100, Math.max(2, used * 100))}%` }} />
        </div>
        <div className="storage-text">
          <span>{system ? `${formatBytes(system.freeDisk)} ${t('nav.free')}` : '—'}</span>
          <span>{system ? `${t('nav.of')} ${formatBytes(system.totalDisk)}` : ''}</span>
        </div>
      </div>

      <div className="sidebar-footer">
        <button className="btn btn-ghost btn-sm" onClick={onSettings} type="button">
          <Settings size={16} />
          <span>{t('nav.settings')}</span>
        </button>
        <span className="conn" title={connected ? 'Connected to the engine' : 'Reconnecting to the engine…'}>
          <i className={`conn-dot${connected ? '' : ' off'}`} />
        </span>
      </div>
    </aside>
  );
}

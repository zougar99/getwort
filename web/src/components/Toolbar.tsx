import { useEffect, useRef } from 'react';
import type { Filter, Stats } from '../types';
import { formatSpeed } from '../format';
import { useT } from '../i18n';
import { Pause, Play, Plus, Search, Settings, Sort, Zap } from './Icons';

export type SortKey = 'newest' | 'oldest' | 'name' | 'size' | 'progress';

const TITLE_KEYS: Record<Filter, string> = {
  all: 'nav.all',
  active: 'nav.active',
  queued: 'nav.queued',
  completed: 'nav.completed',
  paused: 'nav.paused',
  failed: 'nav.failed',
};

const SORT_LABEL: Record<SortKey, string> = {
  newest: 'Newest first',
  oldest: 'Oldest first',
  name: 'Name A–Z',
  size: 'Largest first',
  progress: 'Least complete',
};

const SORT_ORDER: SortKey[] = ['newest', 'oldest', 'name', 'size', 'progress'];

interface Props {
  filter: Filter;
  categoryLabel: string | null;
  stats: Stats;
  total: number;
  query: string;
  onQuery: (value: string) => void;
  onAdd: () => void;
  onPauseAll: () => void;
  onResumeAll: () => void;
  onSettings: () => void;
  sort: SortKey;
  onSort: () => void;
  turboMinutes: number;
  onTurbo: (minutes: number) => void;
}

export function Toolbar({
  filter,
  categoryLabel,
  stats,
  total,
  query,
  onQuery,
  onAdd,
  onPauseAll,
  onResumeAll,
  onSettings,
  sort,
  onSort,
  turboMinutes,
  onTurbo,
}: Props) {
  const t = useT();
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f') {
        event.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  const subtitle =
    stats.active > 0
      ? `${stats.active} downloading · ${formatSpeed(stats.currentSpeed)} total`
      : stats.queued > 0
        ? `${stats.queued} waiting in the queue`
        : stats.total > 0
          ? `${stats.total} download${stats.total > 1 ? 's' : ''} in your library`
          : 'Nothing downloading right now';

  return (
    <header className="topbar">
      <div className="page-head">
        <h1 className="page-title">
          {categoryLabel ?? t(TITLE_KEYS[filter])}
          <span className="count">{total}</span>
        </h1>
        <span className="page-sub">{subtitle}</span>
      </div>

      <div className="topbar-spacer" />

      <div className="search-field">
        <Search size={15} />
        <input
          ref={searchRef}
          type="search"
          placeholder={t('toolbar.search')}
          value={query}
          onChange={(event) => onQuery(event.target.value)}
          aria-label="Search downloads"
        />
        <kbd>Ctrl F</kbd>
      </div>

      {turboMinutes > 0 ? (
        <button
          className="turbo-pill"
          onClick={() => onTurbo(0)}
          title="Turbo is on — every limit is lifted. Click to restore."
          type="button"
        >
          <Zap size={13} />
          Turbo {turboMinutes}m
        </button>
      ) : (
        <button
          className="icon-btn"
          onClick={() => onTurbo(30)}
          title="Turbo: lift every speed limit for 30 minutes"
          aria-label="Turn on turbo mode"
          type="button"
        >
          <Zap size={15} />
        </button>
      )}

      <div className="icon-group">
        <button className="icon-btn" onClick={onPauseAll} title={t('toolbar.pauseAll')} aria-label={t('toolbar.pauseAll')} type="button">
          <Pause size={15} />
        </button>
        <button className="icon-btn" onClick={onResumeAll} title={t('toolbar.resumeAll')} aria-label={t('toolbar.resumeAll')} type="button">
          <Play size={15} />
        </button>
        <button className="icon-btn" onClick={onSort} title={`Sort: ${SORT_LABEL[sort]}`} aria-label="Change sorting" type="button">
          <Sort size={15} />
        </button>
      </div>

      <button className="icon-btn" onClick={onSettings} title="Settings" aria-label="Settings" type="button">
        <Settings size={17} />
      </button>

      <button className="btn btn-primary btn-sm" onClick={onAdd} type="button">
        <Plus size={15} />
        {t('toolbar.new')}
      </button>
    </header>
  );
}

export { SORT_LABEL, SORT_ORDER };

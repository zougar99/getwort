import { useEffect, useMemo, useRef, useState } from 'react';
import type { Download, Filter, Stats } from './types';
import { CATEGORY_LABELS, fileKind, type FileKind } from './format';
import { actions, connect, getState, refresh, useApp } from './store';
import { startClipboardWatch } from './clipboard';
import { AddDownloadModal } from './components/AddDownloadModal';
import { DoneDialog } from './components/DoneDialog';
import { SaveDialog } from './components/SaveDialog';
import { CommandPalette, type Command } from './components/CommandPalette';
import { DetailsPanel } from './components/DetailsPanel';
import { DownloadList } from './components/DownloadList';
import { SettingsModal } from './components/SettingsModal';
import { StatsPage } from './components/StatsPage';
import { FinishedPage } from './components/FinishedPage';
import { MissionControl } from './components/MissionControl';
import { Sidebar } from './components/Sidebar';
import { SORT_ORDER, Toolbar, type SortKey } from './components/Toolbar';
import { ApprovalsDock } from './components/ApprovalsDock';
import { Toasts } from './components/Toasts';
import { hasSyntax, matchDownload, parseQuery } from './search';
import { isRtl, resolveLang, useT } from './i18n';
import { BINDINGS, matches, type ActionId } from './shortcuts';
import {
  Command as CommandIcon,
  Download as DownloadIcon,
  Logo,
  Pause,
  Play,
  Refresh,
  Trash,
  Wifi,
  X,
} from './components/Icons';

function computeStats(downloads: Download[]): Stats {
  const active = downloads.filter((d) => d.status === 'downloading' || d.status === 'probing');
  return {
    total: downloads.length,
    active: active.length,
    queued: downloads.filter((d) => d.status === 'queued').length,
    completed: downloads.filter((d) => d.status === 'completed').length,
    failed: downloads.filter((d) => d.status === 'failed').length,
    paused: downloads.filter((d) => d.status === 'paused').length,
    totalDownloaded: downloads.reduce((sum, d) => sum + (d.status === 'completed' ? d.size : d.downloaded), 0),
    currentSpeed: active.reduce((sum, d) => sum + d.speed, 0),
    // Filled in by the engine's /api/stats; the list only needs the header.
    sessionDownloaded: 0,
    allTimeDownloaded: 0,
  };
}

export default function App() {
  const { downloads, settings, system, connected, ready, captures, done } = useApp();

  // The clipboard watcher lives and dies with the setting. The browser only
  // lets a focused page read the clipboard, so this runs while the window is in
  // front — the settings row is worded to match.
  useEffect(() => {
    if (!settings?.clipboardWatch) return;
    return startClipboardWatch((url) => {
      // One dialog at a time: a second link arriving mid-answer would replace
      // the question the user is already looking at.
      if (getState().captures.length > 0) return;
      void actions.addFromClipboard(url);
    });
  }, [settings?.clipboardWatch]);

  const t = useT();
  const [filter, setFilter] = useState<Filter>('all');
  const [category, setCategory] = useState<FileKind | null>(null);
  const [view, setView] = useState<'list' | 'stats' | 'finished' | 'mission'>('list');
  const [query, setQuery] = useState('');
  const [sort, setSort] = useState<SortKey>('newest');
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [addOpen, setAddOpen] = useState(false);
  const [addText, setAddText] = useState('');
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [clock, setClock] = useState(() => Date.now());
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [checkedIds, setCheckedIds] = useState<string[]>([]);
  const lastChecked = useRef<string | null>(null);

  useEffect(() => {
    const disconnect = connect();
    void refresh();
    return disconnect;
  }, []);

  // Turbo counts down in the engine; this only refreshes the readout.
  useEffect(() => {
    const timer = window.setInterval(() => setClock(Date.now()), 15_000);
    return () => window.clearInterval(timer);
  }, []);

  const turboMinutes = system?.turboUntil ? Math.max(0, Math.ceil((system.turboUntil - clock) / 60_000)) : 0;

  // Theme + accent are applied on the document so the whole UI reacts.
  useEffect(() => {
    if (!settings) return;
    const media = window.matchMedia('(prefers-color-scheme: light)');
    const apply = () => {
      const theme = settings.theme === 'system' ? (media.matches ? 'light' : 'dark') : settings.theme;
      document.documentElement.dataset.theme = theme;
    };
    apply();
    if (settings.theme === 'system') {
      media.addEventListener('change', apply);
      return () => media.removeEventListener('change', apply);
    }
    return undefined;
  }, [settings]);

  useEffect(() => {
    document.documentElement.dataset.accent = settings?.accent ?? 'violet';
  }, [settings?.accent]);

  // Language: Arabic flips the whole layout to right-to-left.
  useEffect(() => {
    const lang = resolveLang(settings?.language);
    document.documentElement.lang = lang;
    document.documentElement.dir = isRtl(lang) ? 'rtl' : 'ltr';
    localStorage.setItem('getwort.lang', lang);
  }, [settings?.language]);

  // The engine keeps the schedule window in UTC; hand it our offset once.
  useEffect(() => {
    if (!settings) return;
    const offset = -new Date().getTimezoneOffset();
    if (settings.utcOffsetMinutes !== offset) {
      void actions.updateSettings({ utcOffsetMinutes: offset });
    }
  }, [settings?.utcOffsetMinutes]);

  // Optional clipboard monitoring (Settings → Automation).
  useEffect(() => {
    if (!settings?.clipboardWatch) return;
    let lastSeen = '';
    const timer = window.setInterval(async () => {
      try {
        const text = (await navigator.clipboard.readText()).trim();
        if (!text || text === lastSeen) return;
        lastSeen = text;
        const match = text.match(/https?:\/\/\S+/i);
        if (!match) return;
        setAddText(match[0]);
        setAddOpen(true);
      } catch {
        /* the browser can refuse clipboard reads without a user gesture */
      }
    }, 1500);
    return () => window.clearInterval(timer);
  }, [settings?.clipboardWatch]);

  const stats = useMemo(() => computeStats(downloads), [downloads]);

  const categories = useMemo(() => {
    const counts = new Map<FileKind, number>();
    for (const download of downloads) {
      const kind = fileKind(download.fileName, download.contentType);
      counts.set(kind, (counts.get(kind) ?? 0) + 1);
    }
    return [...counts.entries()]
      .map(([kind, count]) => ({ kind, count }))
      .sort((a, b) => b.count - a.count);
  }, [downloads]);

  const filtered = useMemo(() => {
    let list = downloads;
    if (filter === 'active') list = list.filter((d) => d.status === 'downloading' || d.status === 'probing');
    else if (filter !== 'all') list = list.filter((d) => d.status === filter);

    if (category) list = list.filter((d) => fileKind(d.fileName, d.contentType) === category);

    if (query.trim()) {
      const parsed = parseQuery(query);
      list = list.filter((download) => matchDownload(download, parsed));
    }

    const sorted = [...list];
    switch (sort) {
      case 'oldest':
        sorted.sort((a, b) => a.createdAt - b.createdAt);
        break;
      case 'name':
        sorted.sort((a, b) => a.fileName.localeCompare(b.fileName));
        break;
      case 'size':
        sorted.sort((a, b) => b.size - a.size);
        break;
      case 'progress':
        sorted.sort((a, b) => {
          const pa = a.size ? a.downloaded / a.size : 0;
          const pb = b.size ? b.downloaded / b.size : 0;
          return pa - pb;
        });
        break;
      default:
        sorted.sort((a, b) => b.createdAt - a.createdAt);
    }
    return sorted;
  }, [downloads, filter, category, query, sort]);

  const selected = useMemo(
    () => downloads.find((d) => d.id === selectedId) ?? null,
    [downloads, selectedId],
  );

  // Keep the details panel honest when a download disappears.
  useEffect(() => {
    if (selectedId && !selected) setSelectedId(null);
  }, [selectedId, selected]);

  // ------------------------------------------------------------- selection
  const checked = useMemo(
    () => downloads.filter((download) => checkedIds.includes(download.id)),
    [downloads, checkedIds],
  );

  useEffect(() => {
    // Drop ids that no longer exist (removed elsewhere) without churning state.
    setCheckedIds((current) => {
      const next = current.filter((id) => downloads.some((download) => download.id === id));
      return next.length === current.length ? current : next;
    });
  }, [downloads]);

  const toggleCheck = (id: string, range: boolean) => {
    const ids = filtered.map((download) => download.id);
    setCheckedIds((current) => {
      if (range && lastChecked.current) {
        const from = ids.indexOf(lastChecked.current);
        const to = ids.indexOf(id);
        if (from >= 0 && to >= 0) {
          const span = ids.slice(Math.min(from, to), Math.max(from, to) + 1);
          return [...new Set([...current, ...span])];
        }
      }
      lastChecked.current = id;
      return current.includes(id) ? current.filter((existing) => existing !== id) : [...current, id];
    });
  };

  const openAdd = (text = '') => {
    setAddText(text);
    setAddOpen(true);
  };

  /**
   * One handler per action in `shortcuts.ts`. The `Record<ActionId, …>` type is the
   * point: a binding added to the table without an action here fails `tsc`, so the
   * settings list cannot promise a key the window does not answer.
   */
  const shortcutActions: Record<ActionId, () => void> = {
    new: () => openAdd(),
    palette: () => setPaletteOpen((open) => !open),
    search: () => {
      const field = document.querySelector('.search-field input') as HTMLInputElement | null;
      field?.focus();
      field?.select();
    },
    'select-all': () => setCheckedIds(filtered.map((download) => download.id)),
    escape: () => {
      if (paletteOpen) setPaletteOpen(false);
      else if (addOpen) setAddOpen(false);
      else if (settingsOpen) setSettingsOpen(false);
      else if (selectedId) setSelectedId(null);
      else if (checkedIds.length) setCheckedIds([]);
    },
  };
  const shortcutActionsRef = useRef(shortcutActions);
  shortcutActionsRef.current = shortcutActions;

  // Read inside the window listener, which is registered once: a dialog being open has to be read
  // from a ref, or the handler would close over the state as it was when the effect first ran.
  const dialogOpen = paletteOpen || addOpen || settingsOpen;
  const dialogOpenRef = useRef(dialogOpen);
  dialogOpenRef.current = dialogOpen;

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const typing = Boolean(target && /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));
      for (const binding of BINDINGS) {
        if (!matches(event, binding)) continue;
        // Escape is the one key a dialog answers itself; the window only hears it when no
        // dialog is open, because `Modal` stops the propagation of its own Escape.
        // A field keeps the keys that belong to a field (Ctrl+A, `/`) and the window keeps the rest.
        if (typing && !binding.whileTyping) continue;
        // A dialog owns the keyboard while it is open: only Escape (handled by `Modal` itself) gets
        // through, so Ctrl+A inside the add dialog selects the URL being typed, not the list behind it.
        if (dialogOpenRef.current && binding.action !== 'escape') continue;
        event.preventDefault();
        shortcutActionsRef.current[binding.action]();
        return;
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  // Paste a link anywhere → offer to download it.
  useEffect(() => {
    const onPaste = (event: ClipboardEvent) => {
      const target = event.target as HTMLElement | null;
      if (target && /^(INPUT|TEXTAREA)$/.test(target.tagName)) return;
      const text = event.clipboardData?.getData('text/plain') ?? '';
      if (!/https?:\/\//i.test(text)) return;
      event.preventDefault();
      openAdd(text.trim());
    };
    document.addEventListener('paste', onPaste);
    return () => document.removeEventListener('paste', onPaste);
  }, []);

  // Drag a link (or a link list) onto the window.
  useEffect(() => {
    let depth = 0;
    const onDragEnter = (event: DragEvent) => {
      if (!event.dataTransfer) return;
      depth += 1;
      setDragging(true);
    };
    const onDragOver = (event: DragEvent) => {
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
    };
    const onDragLeave = () => {
      depth = Math.max(0, depth - 1);
      if (depth === 0) setDragging(false);
    };
    const onDrop = (event: DragEvent) => {
      event.preventDefault();
      depth = 0;
      setDragging(false);
      const transfer = event.dataTransfer;
      if (!transfer) return;
      const text = transfer.getData('text/uri-list') || transfer.getData('text/plain') || '';
      const urls = text
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => /^https?:\/\//i.test(line) && !line.startsWith('#'))
        .join('\n');
      if (urls) openAdd(urls);
    };

    window.addEventListener('dragenter', onDragEnter);
    window.addEventListener('dragover', onDragOver);
    window.addEventListener('dragleave', onDragLeave);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragenter', onDragEnter);
      window.removeEventListener('dragover', onDragOver);
      window.removeEventListener('dragleave', onDragLeave);
      window.removeEventListener('drop', onDrop);
    };
  }, []);

  const toggleTheme = () => {
    if (!settings) return;
    const next = document.documentElement.dataset.theme === 'light' ? 'dark' : 'light';
    void actions.updateSettings({ theme: next });
  };

  const commands = useMemo<Command[]>(() => {
    const list: Command[] = [
      { id: 'add', group: 'Go', label: 'New download', hint: 'Ctrl N', icon: <DownloadIcon size={15} />, run: () => openAdd() },
      { id: 'settings', group: 'Go', label: 'Open settings', icon: <CommandIcon size={15} />, run: () => setSettingsOpen(true) },
      { id: 'mission', group: 'Go', label: 'Mission Control', run: () => { setView('mission'); setSelectedId(null); } },
      { id: 'finished', group: 'Go', label: 'Finished downloads', run: () => { setView('finished'); setSelectedId(null); } },
      { id: 'stats', group: 'Go', label: 'Statistics', run: () => { setView('stats'); setSelectedId(null); } },
      { id: 'all', group: 'Go', label: 'All downloads', run: () => { setView('list'); setFilter('all'); setCategory(null); } },
      { id: 'f-active', group: 'Filter', label: 'Downloading', run: () => { setView('list'); setFilter('active'); } },
      { id: 'f-queued', group: 'Filter', label: 'Queued', run: () => { setView('list'); setFilter('queued'); } },
      { id: 'f-completed', group: 'Filter', label: 'Completed', run: () => { setView('list'); setFilter('completed'); } },
      { id: 'f-paused', group: 'Filter', label: 'Paused', run: () => { setView('list'); setFilter('paused'); } },
      { id: 'f-failed', group: 'Filter', label: 'Failed', run: () => { setView('list'); setFilter('failed'); } },
      { id: 'pause-all', group: 'Actions', label: 'Pause all downloads', icon: <Pause size={15} />, run: () => void actions.pauseAll() },
      { id: 'resume-all', group: 'Actions', label: 'Resume all downloads', icon: <Play size={15} />, run: () => void actions.resumeAll() },
      {
        id: 'retry-failed',
        group: 'Actions',
        label: 'Retry every failed download',
        icon: <Refresh size={15} />,
        run: () => {
          const failed = downloads.filter((download) => download.status === 'failed');
          if (failed.length === 0) return;
          void actions.bulkEach(failed, 'retry');
        },
      },
      { id: 'clear-done', group: 'Actions', label: 'Clear completed downloads', icon: <Trash size={15} />, run: () => void actions.clearCompleted() },
      { id: 'cleanup', group: 'Actions', label: 'Clean up stray part files', run: () => void actions.cleanup() },
      { id: 'turbo', group: 'Speed', label: 'Turbo for 30 minutes', keywords: 'unlimited boost', run: () => void actions.turbo(30) },
      ...(turboMinutes > 0
        ? [{ id: 'turbo-off', group: 'Speed', label: 'Turn turbo off', run: () => void actions.turbo(0) }]
        : []),
      { id: 'theme', group: 'Appearance', label: 'Toggle dark / light theme', run: toggleTheme },
    ];

    for (const download of downloads.slice(0, 12)) {
      list.push({
        id: `open-${download.id}`,
        group: 'Downloads',
        label: download.fileName,
        hint: download.status,
        keywords: download.url,
        run: () => {
          setView('list');
          setSelectedId(download.id);
        },
      });
    }
    return list;
  }, [downloads, turboMinutes, settings]);

  if (!ready) {
    return (
      <div className="empty" style={{ height: '100vh' }}>
        <div className="empty-art">
          <Logo size={44} />
        </div>
        <h2>{t('app.starting')}</h2>
        <p>{t('app.waking')}</p>
      </div>
    );
  }

  return (
    <>
      <div className={`app${selected ? ' has-details' : ''}`}>
        {/* The toolbar, the sidebar and the counts come before the list in the tab order, which is
            a lot of Tab presses to reach the thing the app is for. This jumps the focus to the
            content; it stays out of sight until it has the focus itself. */}
        <a
          className="skip-link"
          href="#main"
          onClick={(event) => {
            event.preventDefault();
            document.getElementById('main')?.focus();
          }}
        >
          {t('a11y.skipToContent')}
        </a>
        <Sidebar
          view={view}
          onView={setView}
          filter={filter}
          onFilter={setFilter}
          category={category}
          onCategory={setCategory}
          categories={categories}
          stats={stats}
          system={system}
          connected={connected}
          onAdd={() => openAdd()}
          onSettings={() => setSettingsOpen(true)}
        />

        <main className="main" id="main" tabIndex={-1}>
          {view === 'mission' ? (
            <>
              <header className="topbar">
                <div className="page-head">
                  <h1 className="page-title">Mission Control</h1>
                  <span className="page-sub">The queue, the network, the disk and the automation in one place</span>
                </div>
                <span className="spacer" />
              </header>
              <div className="list-scroll">
                <MissionControl
                  onOpenList={() => {
                    setView('list');
                    setFilter('all');
                    setCategory(null);
                  }}
                />
              </div>
            </>
          ) : view === 'finished' ? (
            <>
              <header className="topbar">
                <div className="page-head">
                  <h1 className="page-title">Finished</h1>
                  <span className="page-sub">Everything that landed, with its real numbers</span>
                </div>
                <span className="spacer" />
              </header>
              <div className="list-scroll">
                <FinishedPage />
              </div>
            </>
          ) : view === 'stats' ? (
            <>
              <header className="topbar">
                <div className="page-head">
                  <h1 className="page-title">{t('stats.title')}</h1>
                  <span className="page-sub">{t('stats.sub')}</span>
                </div>
                <span className="spacer" />
              </header>
              <div className="list-scroll">
                <StatsPage downloads={downloads} currentSpeed={stats.currentSpeed} connected={connected} />
              </div>
            </>
          ) : (
          <>
          <Toolbar
            filter={filter}
            categoryLabel={category ? CATEGORY_LABELS[category] : null}
            stats={stats}
            total={filtered.length}
            query={query}
            onQuery={setQuery}
            onAdd={() => openAdd()}
            onPauseAll={() => void actions.pauseAll()}
            onResumeAll={() => void actions.resumeAll()}
            onSettings={() => setSettingsOpen(true)}
            turboMinutes={turboMinutes}
            onTurbo={(minutes) => void actions.turbo(minutes)}
            sort={sort}
            onSort={() => {
              const index = SORT_ORDER.indexOf(sort);
              setSort(SORT_ORDER[(index + 1) % SORT_ORDER.length]!);
            }}
          />

          <div className="list-scroll">
            {hasSyntax(query) ? (
              <div className="syntax-hint">
                <span>
                  Filtering with <b>status:</b> <b>type:</b> <b>host:</b> <b>size:&gt;1gb</b>
                </span>
                <button className="link-btn" onClick={() => setQuery('')} type="button">
                  Clear
                </button>
              </div>
            ) : null}
            {!connected ? (
              <div
                className="panel"
                style={{ margin: '4px 0 12px', flexDirection: 'row', alignItems: 'center', gap: 10 }}
                role="status"
              >
                <Wifi size={15} style={{ color: 'var(--danger)' }} />
                <span className="hint-text">{t('common.offline')}</span>
              </div>
            ) : null}

            {checked.length > 0 ? (
              <div className="bulk-bar" role="region" aria-label={t('bulk.label')}>
                <span className="bulk-count" aria-live="polite">
                  {checked.length} {t('common.selected')}
                </span>
                <div className="bulk-actions">
                  <button className="btn btn-sm" onClick={() => void actions.bulkEach(checked, 'pause')} type="button">
                    <Pause size={13} />
                    {t('common.pause')}
                  </button>
                  <button className="btn btn-sm" onClick={() => void actions.bulkEach(checked, 'resume')} type="button">
                    <Play size={13} />
                    {t('common.resume')}
                  </button>
                  <button className="btn btn-sm" onClick={() => void actions.bulkEach(checked, 'retry')} type="button">
                    <Refresh size={13} />
                    {t('common.retry')}
                  </button>
                  <select
                    className="input mono select-inline"
                    aria-label={t('bulk.priority')}
                    value=""
                    onChange={(event) => {
                      const value = Number(event.target.value);
                      if (!Number.isNaN(value)) {
                        checked.forEach((download) => void actions.setPriority(download.id, value));
                      }
                      event.currentTarget.value = '';
                    }}
                  >
                    <option value="">Priority…</option>
                    <option value="0">High</option>
                    <option value="1">Normal</option>
                    <option value="2">Low</option>
                  </select>
                  <button
                    className="btn btn-sm btn-danger"
                    onClick={() => {
                      if (checked.length === 1) void actions.removeWithUndo(checked[0]!);
                      else {
                        void actions.bulkEach(checked, 'cancel');
                      }
                      setCheckedIds([]);
                    }}
                    type="button"
                  >
                    <Trash size={13} />
                    {t('common.remove')}
                  </button>
                </div>
                <button
                  className="icon-btn"
                  onClick={() => setCheckedIds([])}
                  aria-label="Clear selection"
                  title="Clear selection"
                  type="button"
                >
                  <X size={14} />
                </button>
              </div>
            ) : null}

            <DownloadList
              downloads={filtered}
              selectedId={selectedId}
              onSelect={setSelectedId}
              onAdd={() => openAdd()}
              hasAny={downloads.length > 0}
              query={query}
              checkedIds={checkedIds}
              onToggleCheck={toggleCheck}
            />
          </div>
          </>
          )}
        </main>

        {selected ? (
          <DetailsPanel
            download={selected}
            onClose={() => setSelectedId(null)}
            onRemove={async () => {
              await actions.removeWithUndo(selected);
              setSelectedId(null);
            }}
          />
        ) : null}
      </div>

      {addOpen && settings ? (
        <AddDownloadModal settings={settings} initialText={addText} onClose={() => setAddOpen(false)} />
      ) : null}

      {/* One dialog at a time, but the queue is real: answering the head
          surfaces the next still-waiting capture — nothing is replaced or
          dropped. `key` forces a remount so a different id never shows stale
          name/dir state from the previous dialog. */}
      {captures.length > 0 && settings ? (
        <SaveDialog
          key={captures[0]!.id}
          download={captures[0]!}
          onClose={() => actions.dismissCapture(captures[0]!.id)}
        />
      ) : null}

      {done && settings && settings.doneDialog !== false ? (
        <DoneDialog download={done} onClose={() => actions.dismissDone()} />
      ) : null}

      {settingsOpen && settings ? (
        <SettingsModal settings={settings} system={system} onClose={() => setSettingsOpen(false)} />
      ) : null}

      {dragging ? (
        <div className="drop-overlay">
          <div className="drop-card">
            <DownloadIcon size={34} />
            <h3>{t('drop.title')}</h3>
            <p>{t('drop.body')}</p>
          </div>
        </div>
      ) : null}

      {paletteOpen ? <CommandPalette commands={commands} onClose={() => setPaletteOpen(false)} /> : null}

      <ApprovalsDock />
      <Toasts />
    </>
  );
}

import { useEffect, useMemo, useState } from 'react';
import type { Download, Filter, Stats } from './types';
import { CATEGORY_LABELS, fileKind, type FileKind } from './format';
import { actions, connect, refresh, useApp } from './store';
import { AddDownloadModal } from './components/AddDownloadModal';
import { DetailsPanel } from './components/DetailsPanel';
import { DownloadList } from './components/DownloadList';
import { SettingsModal } from './components/SettingsModal';
import { StatsPage } from './components/StatsPage';
import { Sidebar } from './components/Sidebar';
import { SORT_ORDER, Toolbar, type SortKey } from './components/Toolbar';
import { Toasts } from './components/Toasts';
import { Download as DownloadIcon, Logo, Wifi } from './components/Icons';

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
  const { downloads, settings, system, connected, ready } = useApp();
  const [filter, setFilter] = useState<Filter>('all');
  const [category, setCategory] = useState<FileKind | null>(null);
  const [view, setView] = useState<'list' | 'stats'>('list');
  const [query, setQuery] = useState('');
  const [sort, setSort] = useState<SortKey>('newest');
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [addOpen, setAddOpen] = useState(false);
  const [addText, setAddText] = useState('');
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [clock, setClock] = useState(() => Date.now());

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

    const needle = query.trim().toLowerCase();
    if (needle) {
      list = list.filter(
        (d) => d.fileName.toLowerCase().includes(needle) || d.url.toLowerCase().includes(needle),
      );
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

  const openAdd = (text = '') => {
    setAddText(text);
    setAddOpen(true);
  };

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const typing = target && /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName);
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'n') {
        event.preventDefault();
        openAdd();
        return;
      }
      if (event.key === 'Escape') {
        if (addOpen) setAddOpen(false);
        else if (settingsOpen) setSettingsOpen(false);
        else if (selectedId) setSelectedId(null);
        return;
      }
      if (!typing && event.key === '/') {
        event.preventDefault();
        (document.querySelector('.search-field input') as HTMLInputElement | null)?.focus();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [addOpen, settingsOpen, selectedId]);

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

  if (!ready) {
    return (
      <div className="empty" style={{ height: '100vh' }}>
        <div className="empty-art">
          <Logo size={44} />
        </div>
        <h2>Starting GetWort</h2>
        <p>Waking up the download engine…</p>
      </div>
    );
  }

  return (
    <>
      <div className={`app${selected ? ' has-details' : ''}`}>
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

        <main className="main">
          {view === 'stats' ? (
            <>
              <header className="topbar">
                <div className="page-head">
                  <h1 className="page-title">Statistics</h1>
                  <span className="page-sub">Everything GetWort has pulled down on this machine</span>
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
            {!connected ? (
              <div
                className="panel"
                style={{ margin: '4px 0 12px', flexDirection: 'row', alignItems: 'center', gap: 10 }}
                role="status"
              >
                <Wifi size={15} style={{ color: 'var(--danger)' }} />
                <span className="hint-text">
                  Reconnecting to the GetWort engine… downloads keep running on the server.
                </span>
              </div>
            ) : null}

            <DownloadList
              downloads={filtered}
              selectedId={selectedId}
              onSelect={setSelectedId}
              onAdd={() => openAdd()}
              hasAny={downloads.length > 0}
              query={query}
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
              await actions.cancel(selected.id);
              setSelectedId(null);
            }}
          />
        ) : null}
      </div>

      {addOpen && settings ? (
        <AddDownloadModal settings={settings} initialText={addText} onClose={() => setAddOpen(false)} />
      ) : null}

      {settingsOpen && settings ? (
        <SettingsModal settings={settings} system={system} onClose={() => setSettingsOpen(false)} />
      ) : null}

      {dragging ? (
        <div className="drop-overlay">
          <div className="drop-card">
            <DownloadIcon size={34} />
            <h3>Drop the link to download it</h3>
            <p>GetWort will grab it with every connection it can get.</p>
          </div>
        </div>
      ) : null}

      <Toasts />
    </>
  );
}

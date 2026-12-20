import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import type { Settings, SystemInfo } from '../types';
import { formatBytes } from '../format';
import { actions } from '../store';
import { Modal } from './Modal';
import { FolderPicker } from './FolderPicker';
import {
  Clock,
  Download,
  External,
  Folder,
  Globe,
  HardDrive,
  Link,
  Moon,
  Refresh,
  Search,
  Server,
  Settings as SettingsIcon,
  Wifi,
  X,
  Zap,
} from './Icons';

interface Props {
  settings: Settings;
  system: SystemInfo | null;
  onClose: () => void;
}

const ACCENTS: { id: Settings['accent']; color: string; name: string }[] = [
  { id: 'violet', color: '#8b5cf6', name: 'Violet' },
  { id: 'cyan', color: '#06b6d4', name: 'Cyan' },
  { id: 'emerald', color: '#10b981', name: 'Emerald' },
  { id: 'amber', color: '#f59e0b', name: 'Amber' },
  { id: 'rose', color: '#f43f5e', name: 'Rose' },
  { id: 'blue', color: '#3b82f6', name: 'Blue' },
];

type SectionId =
  | 'general'
  | 'appearance'
  | 'downloads'
  | 'speed'
  | 'connection'
  | 'scheduler'
  | 'automation'
  | 'browser'
  | 'data'
  | 'about';

interface Section {
  id: SectionId;
  label: string;
  icon: ReactNode;
  title: string;
  subtitle: string;
  keywords: string;
}

const SECTIONS: Section[] = [
  {
    id: 'general',
    label: 'General',
    icon: <SettingsIcon size={15} />,
    title: 'General',
    subtitle: 'Where files land and how many downloads run at once.',
    keywords: 'folder directory concurrency connections resume launch start',
  },
  {
    id: 'appearance',
    label: 'Appearance',
    icon: <Moon size={15} />,
    title: 'Appearance',
    subtitle: 'Changes apply instantly, everywhere in the window.',
    keywords: 'theme dark light system accent colour color',
  },
  {
    id: 'downloads',
    label: 'Downloads',
    icon: <Download size={15} />,
    title: 'Downloads',
    subtitle: 'What happens when a link is added, and how files are stored.',
    keywords: 'auto sort folders duplicate retries clipboard watch notifications',
  },
  {
    id: 'speed',
    label: 'Speed & queues',
    icon: <Zap size={15} />,
    title: 'Speed & queues',
    subtitle: 'Keep bandwidth free for calls and games without stopping the queue.',
    keywords: 'limit bandwidth throttle queue concurrent',
  },
  {
    id: 'connection',
    label: 'Connection',
    icon: <Globe size={15} />,
    title: 'Connection',
    subtitle: 'How GetWort talks to the servers it downloads from.',
    keywords: 'proxy user agent network http socks',
  },
  {
    id: 'scheduler',
    label: 'Scheduler',
    icon: <Clock size={15} />,
    title: 'Scheduler',
    subtitle: 'A quieter speed during the hours you choose — in your own timezone.',
    keywords: 'schedule night window time limit',
  },
  {
    id: 'automation',
    label: 'Automation',
    icon: <Refresh size={15} />,
    title: 'Automation',
    subtitle: 'Run something when a download finishes, or shut the machine down.',
    keywords: 'command hook script shutdown power off after queue empty',
  },
  {
    id: 'browser',
    label: 'Browser integration',
    icon: <External size={15} />,
    title: 'Browser integration',
    subtitle: 'Send links straight from Chrome, Edge or Firefox to the engine.',
    keywords: 'extension chrome firefox edge capture port',
  },
  {
    id: 'data',
    label: 'Data',
    icon: <HardDrive size={15} />,
    title: 'Data',
    subtitle: 'Move a download list between machines, or keep a backup.',
    keywords: 'import export json aria2 backup state',
  },
  {
    id: 'about',
    label: 'About',
    icon: <Server size={15} />,
    title: 'About GetWort',
    subtitle: 'One Rust engine, one React UI, a thin Tauri shell.',
    keywords: 'version system engine data folder uptime',
  },
];

function Row({
  title,
  description,
  children,
}: {
  title: string;
  description?: string;
  children: ReactNode;
}) {
  return (
    <div className="card-row">
      <div className="row-copy">
        <b>{title}</b>
        {description ? <small>{description}</small> : null}
      </div>
      <div className="row-control">{children}</div>
    </div>
  );
}

function Switch({ checked, onChange, label }: { checked: boolean; onChange: (value: boolean) => void; label: string }) {
  return (
    <button
      className="switch"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      onClick={() => onChange(!checked)}
      type="button"
    />
  );
}

export function SettingsModal({ settings, system, onClose }: Props) {
  const [section, setSection] = useState<SectionId>('general');
  const [query, setQuery] = useState('');
  const [dir, setDir] = useState(settings.downloadDir);
  const [picking, setPicking] = useState(false);
  const [concurrent, setConcurrent] = useState(settings.maxConcurrent);
  const [connections, setConnections] = useState(settings.connections);
  const [limitMb, setLimitMb] = useState(
    settings.speedLimit > 0 ? Math.max(0.1, Number((settings.speedLimit / (1024 * 1024)).toFixed(1))) : 0,
  );
  const [proxy, setProxy] = useState(settings.proxy);
  const [agent, setAgent] = useState(settings.userAgent);
  const [command, setCommand] = useState(settings.onCompleteCommand);
  const [scheduleLimitMb, setScheduleLimitMb] = useState(
    settings.scheduleLimit > 0 ? Number((settings.scheduleLimit / (1024 * 1024)).toFixed(1)) : 1,
  );
  const fileInput = useRef<HTMLInputElement | null>(null);
  const dirty = useRef(false);

  useEffect(() => {
    setDir(settings.downloadDir);
    setConcurrent(settings.maxConcurrent);
    setConnections(settings.connections);
    setLimitMb(settings.speedLimit > 0 ? Math.max(0.1, Number((settings.speedLimit / (1024 * 1024)).toFixed(1))) : 0);
    setProxy(settings.proxy);
    setAgent(settings.userAgent);
    setCommand(settings.onCompleteCommand);
    setScheduleLimitMb(
      settings.scheduleLimit > 0 ? Number((settings.scheduleLimit / (1024 * 1024)).toFixed(1)) : 1,
    );
  }, [
    settings.downloadDir,
    settings.maxConcurrent,
    settings.connections,
    settings.speedLimit,
    settings.proxy,
    settings.userAgent,
    settings.onCompleteCommand,
    settings.scheduleLimit,
  ]);

  // Sliders fire a lot; save once the user stops moving them.
  useEffect(() => {
    if (!dirty.current) return;
    const timer = window.setTimeout(() => {
      void actions.updateSettings({
        maxConcurrent: concurrent,
        connections,
        speedLimit: Math.round(limitMb * 1024 * 1024),
      });
    }, 320);
    return () => window.clearTimeout(timer);
  }, [concurrent, connections, limitMb]);

  const change = (patch: Partial<Settings>) => {
    void actions.updateSettings(patch);
  };

  const matches = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return SECTIONS;
    return SECTIONS.filter(
      (entry) =>
        entry.label.toLowerCase().includes(needle) ||
        entry.title.toLowerCase().includes(needle) ||
        entry.keywords.includes(needle),
    );
  }, [query]);

  // A search that narrows to one section should open it.
  useEffect(() => {
    if (!query.trim()) return;
    if (matches.length > 0 && !matches.some((entry) => entry.id === section)) {
      setSection(matches[0]!.id);
    }
  }, [matches, query, section]);

  const saveDir = (value: string) => {
    setDir(value);
    change({ downloadDir: value });
  };

  const importFile = async (file: File) => {
    const text = await file.text();
    const trimmed = text.trimStart();
    const format: 'getwort' | 'aria2' = trimmed.startsWith('{') || trimmed.startsWith('[') ? 'getwort' : 'aria2';
    await actions.importList(text, format);
  };

  const active = SECTIONS.find((entry) => entry.id === section) ?? SECTIONS[0]!;

  return (
    <>
      <Modal
        title="Settings"
        icon={<SettingsIcon size={18} />}
        onClose={onClose}
        width={1040}
        className="settings-modal"
        label="Settings"
      >
        <div className="settings-shell">
          <aside className="settings-nav" aria-label="Settings sections">
            <div className="settings-search">
              <Search size={14} />
              <input
                value={query}
                placeholder="Search settings"
                aria-label="Search settings"
                onChange={(event) => setQuery(event.target.value)}
              />
              {query ? (
                <button className="icon-btn tiny" onClick={() => setQuery('')} aria-label="Clear search" type="button">
                  <X size={13} />
                </button>
              ) : null}
            </div>
            <div className="settings-nav-list">
              {matches.length === 0 ? (
                <p className="hint-text" style={{ padding: '6px 10px' }}>
                  Nothing matches “{query}”.
                </p>
              ) : (
                matches.map((entry) => (
                  <button
                    key={entry.id}
                    className={`settings-nav-item${entry.id === section ? ' active' : ''}`}
                    onClick={() => setSection(entry.id)}
                    aria-current={entry.id === section ? 'page' : undefined}
                    type="button"
                  >
                    {entry.icon}
                    <span>{entry.label}</span>
                  </button>
                ))
              )}
            </div>
            <div className="settings-nav-foot">
              <span className="hint-text">Saved automatically</span>
            </div>
          </aside>

          <div className="settings-content">
            <header className="settings-content-head">
              <h3>{active.title}</h3>
              <p>{active.subtitle}</p>
            </header>

            {section === 'general' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Save location</div>
                  <div className="card-row">
                    <div className="row-copy" style={{ flex: 1 }}>
                      <div className="input-row">
                        <input
                          className="input mono"
                          value={dir}
                          spellCheck={false}
                          aria-label="Download folder"
                          onChange={(event) => setDir(event.target.value)}
                          onBlur={() => saveDir(dir)}
                          onKeyDown={(event) => {
                            if (event.key === 'Enter') saveDir(dir);
                          }}
                        />
                        <button className="btn" onClick={() => setPicking(true)} type="button">
                          <Folder size={15} />
                          Browse
                        </button>
                      </div>
                      {system ? (
                        <small>
                          {formatBytes(system.freeDisk)} free on this drive ·{' '}
                          {system.downloadDir === settings.downloadDir ? 'active folder' : 'not created yet'}
                        </small>
                      ) : null}
                    </div>
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Queue</div>
                  <Row title="Simultaneous downloads" description="How many files may run at the same time.">
                    <div className="slider-row compact">
                      <input
                        type="range"
                        min={1}
                        max={10}
                        value={concurrent}
                        aria-label="Simultaneous downloads"
                        onChange={(event) => {
                          dirty.current = true;
                          setConcurrent(Number(event.target.value));
                        }}
                        style={{ ['--fill' as string]: `${((concurrent - 1) / 9) * 100}%` }}
                      />
                      <span className="slider-value">{concurrent}</span>
                    </div>
                  </Row>
                  <Row title="Connections per file" description="More is not always faster — 8 is a good default.">
                    <div className="slider-row compact">
                      <input
                        type="range"
                        min={1}
                        max={32}
                        value={connections}
                        aria-label="Connections per file"
                        onChange={(event) => {
                          dirty.current = true;
                          setConnections(Number(event.target.value));
                        }}
                        style={{ ['--fill' as string]: `${((connections - 1) / 31) * 100}%` }}
                      />
                      <span className="slider-value">{connections}×</span>
                    </div>
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Startup</div>
                  <Row
                    title="Resume unfinished downloads on launch"
                    description="Picks up exactly where you left off, even after a crash."
                  >
                    <Switch
                      checked={settings.autoResume}
                      onChange={(value) => change({ autoResume: value })}
                      label="Resume unfinished downloads on launch"
                    />
                  </Row>
                  <Row title="Start with the system" description="Launch the desktop app when you log in.">
                    <Switch
                      checked={settings.launchAtLogin}
                      onChange={(value) => change({ launchAtLogin: value })}
                      label="Start with the system"
                    />
                  </Row>
                </div>
              </>
            ) : null}

            {section === 'appearance' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Theme</div>
                  <div className="theme-tiles" role="radiogroup" aria-label="Theme">
                    {(['light', 'dark', 'system'] as const).map((option) => (
                      <button
                        key={option}
                        className={`theme-tile${settings.theme === option ? ' active' : ''}`}
                        role="radio"
                        aria-checked={settings.theme === option}
                        onClick={() => change({ theme: option })}
                        type="button"
                      >
                        <span className={`theme-preview ${option}`} aria-hidden="true">
                          <i className="bar" />
                          <i className="line" />
                          <i className="line short" />
                        </span>
                        <span className="theme-name">
                          {option === 'light' ? 'Light' : option === 'dark' ? 'Dark' : 'Match system'}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Accent colour</div>
                  <div className="swatches">
                    {ACCENTS.map((accent) => (
                      <button
                        key={accent.id}
                        className="swatch"
                        role="radio"
                        aria-checked={settings.accent === accent.id}
                        aria-label={accent.name}
                        title={accent.name}
                        onClick={() => change({ accent: accent.id })}
                        style={{ background: accent.color }}
                        type="button"
                      />
                    ))}
                    <span className="hint-text" style={{ alignSelf: 'center', marginLeft: 6 }}>
                      Tints buttons, progress bars and the window glow.
                    </span>
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Notifications</div>
                  <Row title="Notify me when a download finishes" description="A quiet toast, plus a desktop notification.">
                    <Switch
                      checked={settings.notifyOnComplete}
                      onChange={(value) => change({ notifyOnComplete: value })}
                      label="Notify me when a download finishes"
                    />
                  </Row>
                </div>
              </>
            ) : null}

            {section === 'downloads' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">When a link is added</div>
                  <Row
                    title="Watch the clipboard for links"
                    description="Copy a link anywhere and the new-download dialog opens by itself."
                  >
                    <Switch
                      checked={settings.clipboardWatch}
                      onChange={(value) => change({ clipboardWatch: value })}
                      label="Watch the clipboard for links"
                    />
                  </Row>
                  <Row
                    title="Skip links that are already in the list"
                    description="Stops you from downloading the same file twice."
                  >
                    <Switch
                      checked={settings.duplicateCheck}
                      onChange={(value) => change({ duplicateCheck: value })}
                      label="Skip links that are already in the list"
                    />
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Storage</div>
                  <Row
                    title="Sort downloads into folders"
                    description="Video/, Audio/, Images/, Archives/, Documents/ and Programs/."
                  >
                    <Switch
                      checked={settings.autoSort}
                      onChange={(value) => change({ autoSort: value })}
                      label="Sort downloads into folders"
                    />
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Reliability</div>
                  <Row
                    title="Retries per download"
                    description="Consecutive failures without progress before a file is marked failed."
                  >
                    <div className="slider-row compact">
                      <input
                        type="range"
                        min={1}
                        max={20}
                        value={settings.maxRetries}
                        aria-label="Retries"
                        onChange={(event) => change({ maxRetries: Number(event.target.value) })}
                        style={{ ['--fill' as string]: `${((settings.maxRetries - 1) / 19) * 100}%` }}
                      />
                      <span className="slider-value">{settings.maxRetries}</span>
                    </div>
                  </Row>
                </div>
              </>
            ) : null}

            {section === 'speed' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Global limit</div>
                  <Row
                    title="Limit download speed"
                    description="Keeps bandwidth free for calls, games and streams. Each file can still have a lower limit of its own."
                  >
                    <Switch
                      checked={limitMb > 0}
                      onChange={(enabled) => {
                        dirty.current = true;
                        setLimitMb(enabled ? 5 : 0);
                        if (!enabled) change({ speedLimit: 0 });
                      }}
                      label="Limit download speed"
                    />
                  </Row>
                  {limitMb > 0 ? (
                    <Row title="Maximum speed" description="Applied to the sum of every connection.">
                      <div className="slider-row compact">
                        <input
                          type="range"
                          min={0.5}
                          max={50}
                          step={0.5}
                          value={limitMb}
                          aria-label="Speed limit"
                          onChange={(event) => {
                            dirty.current = true;
                            setLimitMb(Number(event.target.value));
                          }}
                          style={{ ['--fill' as string]: `${((limitMb - 0.5) / 49.5) * 100}%` }}
                        />
                        <span className="slider-value">{limitMb.toFixed(1)} MB/s</span>
                      </div>
                    </Row>
                  ) : null}
                </div>

                <div className="settings-card">
                  <div className="card-title">How it works</div>
                  <div className="card-note">
                    Every worker asks a shared token bucket for permission before it writes a chunk, so the limit is
                    honest across all connections. Change it while a download runs — the next chunk respects it.
                  </div>
                </div>
              </>
            ) : null}

            {section === 'connection' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Proxy</div>
                  <Row
                    title="Use a proxy"
                    description="http://host:port, or leave empty to connect directly. Applied immediately."
                  >
                    <span className="hint-text">{proxy ? 'enabled' : 'direct'}</span>
                  </Row>
                  <div className="card-field">
                    <input
                      className="input mono"
                      placeholder="http://127.0.0.1:8080"
                      spellCheck={false}
                      value={proxy}
                      aria-label="Proxy"
                      onChange={(event) => setProxy(event.target.value)}
                      onBlur={() => change({ proxy })}
                      onKeyDown={(event) => {
                        if (event.key === 'Enter') change({ proxy });
                      }}
                    />
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Identity</div>
                  <Row
                    title="User-Agent"
                    description="Some servers hand out better speeds to a browser. Empty means GetWort's own agent."
                  >
                    <span className="hint-text">{agent ? 'custom' : 'default'}</span>
                  </Row>
                  <div className="card-field">
                    <input
                      className="input mono"
                      placeholder="Mozilla/5.0 (…)"
                      spellCheck={false}
                      value={agent}
                      aria-label="User-Agent"
                      onChange={(event) => setAgent(event.target.value)}
                      onBlur={() => change({ userAgent: agent })}
                      onKeyDown={(event) => {
                        if (event.key === 'Enter') change({ userAgent: agent });
                      }}
                    />
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Downloads</div>
                  <Row title="20 s connect timeout" description="A dead server fails fast, then the retry policy takes over.">
                    <span className="hint-text">fixed</span>
                  </Row>
                  <Row title="Redirects" description="Up to ten hops, so short links and CDNs work.">
                    <span className="hint-text">10</span>
                  </Row>
                </div>
              </>
            ) : null}

            {section === 'scheduler' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Night speed</div>
                  <Row
                    title="Use a different limit in a time window"
                    description="Outside the window the normal global limit applies."
                  >
                    <Switch
                      checked={settings.scheduleEnabled}
                      onChange={(value) => change({ scheduleEnabled: value })}
                      label="Use a different limit in a time window"
                    />
                  </Row>
                  {settings.scheduleEnabled ? (
                    <>
                      <div className="card-grid">
                        <div className="card-field">
                          <span className="field-label">From</span>
                          <input
                            className="input mono"
                            type="time"
                            value={settings.scheduleStart}
                            aria-label="Schedule start"
                            onChange={(event) => change({ scheduleStart: event.target.value })}
                          />
                        </div>
                        <div className="card-field">
                          <span className="field-label">To</span>
                          <input
                            className="input mono"
                            type="time"
                            value={settings.scheduleEnd}
                            aria-label="Schedule end"
                            onChange={(event) => change({ scheduleEnd: event.target.value })}
                          />
                        </div>
                      </div>
                      <Row title="Speed in that window" description="A window that wraps midnight is fine (23:00 → 07:00).">
                        <div className="slider-row compact">
                          <input
                            type="range"
                            min={0.2}
                            max={50}
                            step={0.2}
                            value={scheduleLimitMb}
                            aria-label="Scheduled speed limit"
                            onChange={(event) => {
                              const value = Number(event.target.value);
                              setScheduleLimitMb(value);
                              change({ scheduleLimit: Math.round(value * 1024 * 1024) });
                            }}
                            style={{ ['--fill' as string]: `${((scheduleLimitMb - 0.2) / 49.8) * 100}%` }}
                          />
                          <span className="slider-value">{scheduleLimitMb.toFixed(1)} MB/s</span>
                        </div>
                      </Row>
                    </>
                  ) : null}
                </div>
                <div className="settings-card">
                  <div className="card-title">Clock</div>
                  <Row
                    title="Time zone"
                    description="The window follows the UI's local clock; the engine stores UTC."
                  >
                    <span className="hint-text">
                      UTC{settings.utcOffsetMinutes >= 0 ? '+' : '−'}
                      {Math.floor(Math.abs(settings.utcOffsetMinutes) / 60)}:
                      {String(Math.abs(settings.utcOffsetMinutes) % 60).padStart(2, '0')}
                    </span>
                  </Row>
                </div>
              </>
            ) : null}

            {section === 'automation' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">When a file finishes</div>
                  <div className="card-field">
                    <span className="field-label">Shell command</span>
                    <input
                      className="input mono"
                      placeholder="notify-send GetWort &quot;$GETWORT_FILE done&quot;"
                      spellCheck={false}
                      value={command}
                      aria-label="Command after each download"
                      onChange={(event) => setCommand(event.target.value)}
                      onBlur={() => change({ onCompleteCommand: command })}
                      onKeyDown={(event) => {
                        if (event.key === 'Enter') change({ onCompleteCommand: command });
                      }}
                    />
                    <small className="hint-text">
                      Runs through <code>sh -c</code> (<code>cmd /C</code> on Windows) with GETWORT_FILE, GETWORT_NAME,
                      GETWORT_DIR, GETWORT_URL and GETWORT_SIZE in the environment.
                    </small>
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">After the queue</div>
                  <Row
                    title="Shut the computer down when the queue is empty"
                    description="One shot: the switch turns itself off again once the shutdown is triggered."
                  >
                    <Switch
                      checked={settings.shutdownWhenDone}
                      onChange={(value) => change({ shutdownWhenDone: value })}
                      label="Shut down when the queue is empty"
                    />
                  </Row>
                </div>
              </>
            ) : null}

            {section === 'browser' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Extension</div>
                  <div className="card-note">
                    The <b>extension/</b> folder in the repository is a Manifest V3 add-on with no build step:
                    right-click a link → “Download with GetWort”, and optionally take over the browser's own downloads.
                  </div>
                  <Row title="Chrome / Edge" description="chrome://extensions → Developer mode → Load unpacked.">
                    <span className="hint-text">extension/</span>
                  </Row>
                  <Row title="Firefox" description="about:debugging → Load Temporary Add-on → extension/manifest.json.">
                    <span className="hint-text">temporary</span>
                  </Row>
                </div>
                <div className="settings-card">
                  <div className="card-title">Engine address</div>
                  <Row
                    title="Port"
                    description="The extension options must match. The desktop app uses a random port; run the engine with GETWORT_PORT=5178 to have a fixed one."
                  >
                    <span className="hint-text mono">
                      {typeof window !== 'undefined' ? window.location.port || '5178' : '5178'}
                    </span>
                  </Row>
                  <Row title="CORS" description="Only extension origins are allowed to call the API.">
                    <span className="hint-text">loopback only</span>
                  </Row>
                </div>
              </>
            ) : null}

            {section === 'data' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Move a list</div>
                  <Row
                    title="Export the download list"
                    description="A portable JSON with every URL, mirror, priority and limit."
                  >
                    <button className="btn" onClick={() => void actions.exportList()} type="button">
                      <Download size={15} />
                      Export
                    </button>
                  </Row>
                  <Row
                    title="Import a list"
                    description="GetWort JSON or an aria2 input file (dir=, out=, split=, max-download-limit=…)."
                  >
                    <button className="btn" onClick={() => fileInput.current?.click()} type="button">
                      <Link size={15} />
                      Choose file…
                    </button>
                  </Row>
                  <input
                    ref={fileInput}
                    type="file"
                    accept=".json,.txt,.aria2,.conf"
                    hidden
                    onChange={(event) => {
                      const file = event.target.files?.[0];
                      if (file) void importFile(file);
                      event.target.value = '';
                    }}
                  />
                </div>
                <div className="settings-card">
                  <div className="card-title">Engine data</div>
                  <Row title="State file" description="Downloads, settings and lifetime counters.">
                    <span className="hint-text mono">{system?.dataDir ?? '—'}/state.json</span>
                  </Row>
                  <Row title="Downloads folder" description="Where the finished files live.">
                    <span className="hint-text mono">{settings.downloadDir}</span>
                  </Row>
                </div>
              </>
            ) : null}

            {section === 'about' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Build</div>
                  <Row title="Version" description="GetWort engine and UI ship together in one binary.">
                    <span className="hint-text">GetWort {system?.version ?? '1.0.0'}</span>
                  </Row>
                  <Row title="Engine" description="axum + tokio + reqwest, the UI embedded with include_dir!.">
                    <span className="hint-text">{system?.engine ?? 'Rust engine'}</span>
                  </Row>
                  <Row title="Desktop shell" description="Tauri 2 with the system webview — no bundled Chromium.">
                    <span className="hint-text">{system?.desktop ? 'Tauri' : 'browser'}</span>
                  </Row>
                </div>
                <div className="settings-card">
                  <div className="card-title">Machine</div>
                  <Row title="System" description="Where this build is running.">
                    <span className="hint-text">
                      {system ? `${system.platform} ${system.arch}` : '—'}
                    </span>
                  </Row>
                  <Row title="Data folder" description="Crash-safe state.json lives here.">
                    <span className="hint-text mono">{system?.dataDir ?? '—'}</span>
                  </Row>
                  <div className="card-row">
                    <div className="row-copy">
                      <b>
                        <Wifi size={12} style={{ verticalAlign: -1 }} /> Keyboard shortcuts
                      </b>
                      <small>Ctrl+N new download · Ctrl+F search · Ctrl+Enter start · / focus search · Esc close</small>
                    </div>
                  </div>
                </div>
                <div className="settings-card">
                  <div className="card-title">Credits</div>
                  <div className="card-note">
                    Feature ideas borrowed from aria2, Gopeed, AB Download Manager, Motrix and Prism — with an original
                    Rust engine and React UI. MIT licensed.
                  </div>
                </div>
              </>
            ) : null}
          </div>
        </div>
      </Modal>

      {picking ? (
        <FolderPicker
          initial={dir}
          onClose={() => setPicking(false)}
          onSelect={(selected) => {
            saveDir(selected);
            setPicking(false);
          }}
        />
      ) : null}
    </>
  );
}

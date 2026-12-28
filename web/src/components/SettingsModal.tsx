import { useEffect, useMemo, useRef, useState } from 'react';
import type {
  HostsReport,
  LinkCheck,
  LogLine,
  NativeStatus,
  Rule,
  Settings,
  SystemInfo,
  UpdateReport,
  Watcher,
} from '../types';
import { formatBytes, timeAgo } from '../format';
import { actions, pushToast } from '../store';
import { adoptToken, api } from '../api';
import { AutoPilotCard } from './AutoPilotCard';
import { SOUND_PACKS, previewCue } from '../sound';
import { notificationPermission, requestNotificationPermission } from '../notify';
import { LANGUAGES, useT } from '../i18n';
import { BINDINGS, SCOPED_BINDINGS, keyLabel } from '../shortcuts';
import { Modal } from './Modal';
import { Row, Switch } from './settings/controls';
import { QuarantineCard } from './settings/QuarantineCard';
import { SECTIONS, type SectionId } from './settings/sections';
import { FolderPicker } from './FolderPicker';
import { desktopCredentials, isDesktopShell, type Credentials } from '../desktop';
import {
  Check,
  Copy,
  Download,
  External,
  Folder,
  Link,
  Search,
  Settings as SettingsIcon,
  X,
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



/** Same alphabet as the engine: no 0/O/1/I so it survives being read out loud. */
const PAIR_ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';

function randomPairingCode(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(8));
  return Array.from(bytes, (byte) => PAIR_ALPHABET[byte % PAIR_ALPHABET.length]).join('');
}

/**
 * Minutes left on the pairing window, `0` when it has run out, `null` when the
 * engine never opened one. Rounded up so "1" means "still good".
 */
function pairingMinutesLeft(expiresAt: number | undefined, now: number): number | null {
  if (!expiresAt) return null;
  const left = expiresAt - now;
  return left <= 0 ? 0 : Math.ceil(left / 60_000);
}

function formatAgo(at: number): string {
  const seconds = Math.max(0, Math.round((Date.now() - at) / 1000));
  if (seconds < 90) return 'just now';
  if (seconds < 3600) return `${Math.round(seconds / 60)} min ago`;
  if (seconds < 86_400) return `${Math.round(seconds / 3600)} h ago`;
  return `${Math.round(seconds / 86_400)} days ago`;
}

function formatUptime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return '—';
  if (seconds < 60) return `${Math.round(seconds)}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  const hours = Math.floor(seconds / 3600);
  return `${hours}h ${Math.round((seconds % 3600) / 60)}m`;
}


export function SettingsModal({ settings, system, onClose }: Props) {
  const t = useT();
  const [section, setSection] = useState<SectionId>('general');
  const [query, setQuery] = useState('');
  const [dir, setDir] = useState(settings.downloadDir);
  const [rootsDraft, setRootsDraft] = useState((settings.approvedDownloadRoots ?? []).join('\n'));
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
  const [update, setUpdate] = useState<UpdateReport | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [checkUrl, setCheckUrl] = useState('');
  const [checkingLink, setCheckingLink] = useState(false);
  const [linkResult, setLinkResult] = useState<LinkCheck | null>(null);
  const [hashPath, setHashPath] = useState('');
  const [hashAlgo, setHashAlgo] = useState<'sha256' | 'sha1' | 'md5'>('sha256');
  const [hashBusy, setHashBusy] = useState(false);
  const [hashResult, setHashResult] = useState('');
  const [logs, setLogs] = useState<LogLine[]>([]);
  const [rules, setRules] = useState<Rule[]>(settings.rules ?? []);
  const [watchers, setWatchers] = useState<Watcher[]>(settings.watchers ?? []);
  const [tokenDraft, setTokenDraft] = useState(settings.apiToken ?? '');
  const [pairCopied, setPairCopied] = useState(false);
  // The engine redacts both credentials from every HTTP response (audit S3).
  // Inside the desktop shell the real values arrive over Tauri IPC; in a plain
  // browser `credentials` stays null and the UI says so instead of showing blank.
  const [credentials, setCredentials] = useState<Credentials | null>(null);
  // A code this page generated a moment ago. The shell's copy is a snapshot from
  // page load and cannot follow a rotation, so the page remembers its own.
  const [pairOverride, setPairOverride] = useState<string | null>(null);
  const [secretState, setSecretState] = useState<'loading' | 'desktop' | 'browser'>(
    isDesktopShell() ? 'loading' : 'browser',
  );
  const [native, setNative] = useState<NativeStatus | null>(null);
  const [nativeId, setNativeId] = useState('');
  const [nativeBusy, setNativeBusy] = useState(false);
  const [nativeHint, setNativeHint] = useState('');

  useEffect(() => {
    let alive = true;
    void api
      .native()
      .then((status) => {
        if (!alive) return;
        setNative(status);
        setNativeHint(
          status.problems.length === 0
            ? `Correct: ${status.installed.length} manifest(s), binary ${status.binary}`
            : status.problems.length === status.manifests.length
              ? 'Not installed yet. The engine writes these on its next start — or press Repair now.'
              : `Needs repair — ${status.problems[0]}`,
        );
      })
      .catch(() => {
        if (alive) setNativeHint('Could not read the native host status from this engine.');
      });
    return () => {
      alive = false;
    };
  }, []);

  const installNative = async () => {
    setNativeBusy(true);
    try {
      const report = await api.installNative(nativeId.trim());
      // A6: the engine writes nothing until the human approves the request in
      // the Approvals dock — saying "installed" here would be a lie.
      if ('pending' in report && report.pending) {
        setNativeHint(
          'Approval requested — nothing is written until you approve it in the Approvals dock.',
        );
        pushToast('Approval requested in the Approvals dock — nothing written yet', 'info');
      } else {
        const immediate = report as Exclude<typeof report, { pending: true }>;
        setNative(await api.native());
        setNativeHint(
          `${immediate.written.length} manifest(s) written${immediate.failed.length ? `, ${immediate.failed.length} failed` : ''} — restart the browser.`,
        );
        pushToast(`Native host installed for ${immediate.extensionId}`, 'success');
      }
    } catch (error) {
      setNativeHint((error as Error).message);
      pushToast((error as Error).message, 'error');
    } finally {
      setNativeBusy(false);
    }
  };
  /** Rewrite the manifests in place: current path, every id this build uses. */
  const repairNative = async () => {
    setNativeBusy(true);
    try {
      const report = await api.repairNative();
      setNative(await api.native());
      setNativeHint(
        report.repaired.length
          ? `${report.repaired.length} file(s) rewritten — restart the browser.`
          : 'Nothing to repair: every manifest already matches this build.',
      );
      pushToast(
        report.repaired.length ? 'Browser integration repaired' : 'Nothing to repair',
        'success',
      );
    } catch (error) {
      setNativeHint((error as Error).message);
      pushToast((error as Error).message, 'error');
    } finally {
      setNativeBusy(false);
    }
  };

  const [uploadDraft, setUploadDraft] = useState(settings.uploadUrl ?? '');
  const [webhookDraft, setWebhookDraft] = useState(settings.webhookUrl ?? '');
  const [webhookTesting, setWebhookTesting] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const fileInput = useRef<HTMLInputElement | null>(null);
  const dirty = useRef(false);

  useEffect(() => {
    setDir(settings.downloadDir);
    setRootsDraft((settings.approvedDownloadRoots ?? []).join('\n'));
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

  // Turbo countdown + the activity list only matter on their own sections.
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 15_000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    // The shell hands the page its credentials once, before the page loads. There
    // is nothing to poll, and re-reading on every settings change would overwrite
    // a token the user had just generated with the value the page started with.
    let alive = true;
    void desktopCredentials().then((found) => {
      if (!alive) return;
      setCredentials(found);
      setSecretState(found ? 'desktop' : 'browser');
      // Deliberately not prefilled: the field is for *replacing* the token, and a
      // token rendered into an input is a token in a screenshot (audit S7).
    });
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    if (section !== 'tools') return;
    let alive = true;
    const load = () => {
      api
        .logs()
        .then((result) => {
          if (alive) setLogs([...result.logs].reverse().slice(0, 40));
        })
        .catch(() => undefined);
    };
    load();
    const timer = window.setInterval(load, 4000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [section]);

  const turboLeft = system?.turboUntil ? Math.max(0, Math.ceil((system.turboUntil - now) / 60_000)) : 0;
  // Inside the desktop shell the real values come from IPC; in a browser they do
  // not exist at all, and the UI has to say so rather than render an empty box.
  const tokenRequired = settings.security?.tokenRequired ?? Boolean(settings.apiToken);
  const pairingOpen = settings.security?.pairing ?? Boolean(settings.pairingCode);
  const pairCode = pairOverride ?? credentials?.pairingCode ?? settings.pairingCode;
  const pairMinutes =
    pairOverride !== null
      ? pairingMinutesLeft(now + 10 * 60_000, now)
      : pairingMinutesLeft(credentials?.pairingExpiresAt || settings.pairingExpiresAt, now);

  const saveRules = (next: Rule[]) => {
    setRules(next);
    change({ rules: next });
  };

  const updateRule = (index: number, patch: Partial<Rule>) => {
    saveRules(rules.map((rule, position) => (position === index ? { ...rule, ...patch } : rule)));
  };

  const saveWatchers = (next: Watcher[]) => {
    setWatchers(next);
    change({ watchers: next });
  };

  const updateWatcher = (index: number, patch: Partial<Watcher>) => {
    saveWatchers(
      watchers.map((watcher, position) => (position === index ? { ...watcher, ...patch } : watcher)),
    );
  };

  const runLinkCheck = async () => {
    if (!checkUrl.trim()) return;
    setCheckingLink(true);
    try {
      setLinkResult(await api.checkLink(checkUrl.trim()));
    } catch (error) {
      pushToast((error as Error).message, 'error');
    } finally {
      setCheckingLink(false);
    }
  };

  const runHash = async () => {
    if (!hashPath.trim()) return;
    setHashBusy(true);
    try {
      const result = await api.hashFile(hashPath.trim(), hashAlgo);
      setHashResult(result.hash);
    } catch (error) {
      pushToast((error as Error).message, 'error');
      setHashResult('');
    } finally {
      setHashBusy(false);
    }
  };

  const runUpdateCheck = async () => {
    setCheckingUpdate(true);
    try {
      setUpdate(await api.update());
    } catch (error) {
      pushToast((error as Error).message, 'error');
    } finally {
      setCheckingUpdate(false);
    }
  };

  const openUrl = (url: string) => {
    void actions.openTarget('url', url).then((result) => {
      if (!result) window.open(url, '_blank', 'noopener');
    });
  };

  const copyDiagnostics = async () => {
    const report = [
      `GetWort ${system?.version ?? '?'} (${system?.engine ?? 'engine'})`,
      `platform: ${system?.platform ?? '?'} ${system?.arch ?? '?'} · host: ${system?.hostname ?? '?'} · cpus: ${system?.cpuCount ?? '?'}`,
      `desktop: ${system?.desktop ? 'yes' : 'no (browser)'} · uptime: ${system?.uptime ?? 0}s`,
      `data: ${system?.dataDir ?? '?'}`,
      `downloads: ${system?.downloadDir ?? '?'}`,
      `connections/file: ${settings.connections} · concurrent: ${settings.maxConcurrent} · limit: ${settings.speedLimit}`,
      '',
      ...logs.slice(0, 10).map((line) => `${new Date(line.at).toISOString()} [${line.level}] ${line.message}`),
    ].join('\n');
    try {
      await navigator.clipboard.writeText(report);
      pushToast('Diagnostics copied to the clipboard', 'success');
    } catch {
      pushToast('Could not access the clipboard', 'error');
    }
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

  const cleanRoots = (value: string): string[] => {
    return value
      .split('\n')
      .map((line) => line.trim())
      .filter((line) => line !== '')
      .slice(0, 32);
  };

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
        label={t('settings.title')}
      >
        <div className="settings-shell">
          <aside className="settings-nav" aria-label="Settings sections">
            <div className="settings-search">
              <Search size={14} />
              <input
                value={query}
                placeholder={t('settings.search')}
                aria-label={t('settings.search')}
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
                    <span>{t(`section.${entry.id}`)}</span>
                  </button>
                ))
              )}
            </div>
            <div className="settings-nav-foot">
              <span className="hint-text">{t('settings.saved')}</span>
            </div>
          </aside>

          <div className="settings-content">
            <header className="settings-content-head">
              <h3>{t(`section.${active.id}`)}</h3>
              <p>{active.subtitle}</p>
            </header>

            {section === 'general' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Approved roots</div>
                  <div className="card-field">
                    <textarea
                      className="input mono"
                      rows={3}
                      spellCheck={false}
                      placeholder="one absolute path per line — empty means every folder is allowed"
                      aria-label="Approved download roots"
                      value={rootsDraft}
                      onChange={(event) => setRootsDraft(event.target.value)}
                      onBlur={() => change({ approvedDownloadRoots: cleanRoots(rootsDraft) })}
                    />
                    <small className="hint-text">
                      Where downloads are allowed to be pointed at. One directory per line, e.g.{' '}
                      <code>/srv/downloads</code> or <code>D:\Downloads</code>. Empty keeps the default behaviour —
                      any folder. Arming this refuses any <code>dir</code> outside the list with a 400, and the same
                      check guards “open folder”. Changes apply immediately.
                    </small>
                  </div>
                </div>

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

                <div className="settings-card">
                  <div className="card-title">Window and tray</div>
                  <Row
                    title="Keep running when the window is closed"
                    description="Closing the window hides it to the system tray instead of quitting, so downloads keep going. Left-click the tray icon, or start GetWort again — a second launch brings the hidden window back instead of doing nothing; Quit lives in the tray menu."
                  >
                    <Switch
                      checked={settings.closeToTray}
                      onChange={(value) => change({ closeToTray: value })}
                      label="Keep running when the window is closed"
                    />
                  </Row>
                  <div className="card-note">
                    Portable build: put a file named <span className="mono">getwort.portable</span> next to the
                    executable (the portable archives already have one) and GetWort keeps its settings and
                    <span className="mono"> state.json</span> in a <span className="mono">data</span> folder beside
                    it — nothing is written to your profile, so the whole folder can be copied on a USB stick.
                  </div>
                </div>
              </>
            ) : null}

            {section === 'appearance' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Language</div>
                  <div className="language-row">
                    {LANGUAGES.map((entry) => (
                      <button
                        key={entry.id}
                        className={`language-tile${settings.language === entry.id ? ' active' : ''}`}
                        onClick={() => change({ language: entry.id })}
                        aria-pressed={settings.language === entry.id}
                        type="button"
                      >
                        <span className="language-native">{entry.native}</span>
                        <span className="language-label">{entry.label}</span>
                        {entry.rtl ? <span className="language-tag">RTL</span> : null}
                      </button>
                    ))}
                  </div>
                  <div className="card-note">
                    Arabic flips the whole interface to right-to-left (sidebar, lists, dialogs). It applies immediately.
                  </div>
                </div>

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
                  <Row
                    title="Notify me when a download finishes"
                    description={
                      notificationPermission() === 'unsupported'
                        ? 'A toast inside the app, with Open and Folder buttons. This platform has no system notifications.'
                        : notificationPermission() === 'denied'
                          ? 'A toast inside the app. System notifications are blocked for this app in the OS settings.'
                          : 'A toast inside the app, with Open and Folder buttons — plus a system notification when the window is in the background.'
                    }
                  >
                    <Switch
                      checked={settings.notifyOnComplete}
                      onChange={(value) => {
                        change({ notifyOnComplete: value });
                        // Permission needs a gesture; toggling the switch is one.
                        if (value) void requestNotificationPermission();
                      }}
                      label="Notify me when a download finishes"
                    />
                  </Row>
                  <Row
                    title="Open the folder when a file finishes"
                    description="Reveals each finished file in the file manager, as soon as it lands. Off by default: a long queue would open a lot of windows."
                  >
                    <Switch
                      checked={settings.openFolderOnComplete}
                      onChange={(value) => change({ openFolderOnComplete: value })}
                      label="Open the folder when a file finishes"
                    />
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Sound</div>
                  <Row
                    title="Cues for finished downloads"
                    description="Short tones synthesised in the app, so nothing ships as audio files. The switches below pick which moments make a sound."
                  >
                    <Switch
                      checked={settings.soundEnabled}
                      onChange={(value) => change({ soundEnabled: value })}
                      label="Play sound cues"
                    />
                  </Row>
                  <Row
                    title="Cue set"
                    description={
                      SOUND_PACKS.find((pack) => pack.id === settings.soundPack)?.hint ??
                      'A bright two-note rise.'
                    }
                  >
                    <div className="inline-control">
                      <select
                        className="input select-inline"
                        aria-label="Cue set"
                        value={settings.soundPack}
                        onChange={(event) =>
                          change({ soundPack: event.target.value as Settings['soundPack'] })
                        }
                      >
                        {SOUND_PACKS.map((pack) => (
                          <option key={pack.id} value={pack.id}>
                            {pack.name}
                          </option>
                        ))}
                      </select>
                      <button
                        className="btn btn-ghost"
                        type="button"
                        onClick={() =>
                          previewCue('complete', settings.soundPack, settings.soundVolume)
                        }
                      >
                        Preview
                      </button>
                    </div>
                  </Row>
                  <Row title="Volume" description="0 mutes the cues without switching them off.">
                    <div className="inline-control">
                      <input
                        type="range"
                        min={0}
                        max={100}
                        step={5}
                        value={settings.soundVolume}
                        aria-label="Cue volume"
                        onChange={(event) => change({ soundVolume: Number(event.target.value) })}
                      />
                      <b className="mono">{settings.soundVolume}%</b>
                    </div>
                  </Row>
                  <Row title="When a download finishes" description="The main cue: one file done.">
                    <Switch
                      checked={settings.soundOnComplete}
                      onChange={(value) => change({ soundOnComplete: value })}
                      label="Cue when a download finishes"
                    />
                  </Row>
                  <Row title="When a download fails" description="A lower, slower tone.">
                    <Switch
                      checked={settings.soundOnError}
                      onChange={(value) => change({ soundOnError: value })}
                      label="Cue when a download fails"
                    />
                  </Row>
                  <Row
                    title="When the queue drains"
                    description="Plays once when the last running download ends, in place of the single cue."
                  >
                    <Switch
                      checked={settings.soundOnAllDone}
                      onChange={(value) => change({ soundOnAllDone: value })}
                      label="Cue when the queue drains"
                    />
                  </Row>
                  <Row title="When a link is added" description="Off by default — it gets old fast.">
                    <Switch
                      checked={settings.soundOnAdd}
                      onChange={(value) => change({ soundOnAdd: value })}
                      label="Cue when a link is added"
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
                    description="Copy a link while this window is in front and the save dialog opens by itself. A background page cannot read the clipboard."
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
                  <Row
                    title="Keep free space"
                    description="Stop starting new downloads when the disk drops below this. Empty or 0 = no guard."
                  >
                    <div className="input-suffix">
                      <input
                        className="input mono"
                        type="number"
                        min={0}
                        step={1}
                        aria-label="Minimum free disk space in gigabytes"
                        placeholder="off"
                        value={settings.minFreeDisk ? Math.round(settings.minFreeDisk / 1_073_741_824) : ''}
                        onChange={(event) =>
                          change({
                            minFreeDisk:
                              event.target.value === ''
                                ? 0
                                : Math.round(Number(event.target.value) * 1_073_741_824),
                          })
                        }
                      />
                      <span>GB</span>
                    </div>
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Dialogs</div>
                  <Row
                    title="Ask where to save a link from the browser"
                    description="The extension hands the link over instead of queuing it, and this window asks for the folder, the name and the category — with the real size, MIME type and free space."
                  >
                    <Switch
                      checked={settings.askWhereToSave !== false}
                      onChange={(value) => change({ askWhereToSave: value })}
                      label="Ask where to save a link from the browser"
                    />
                  </Row>
                  <Row
                    title="Show the Download complete dialog"
                    description="A sheet with Open, Open folder and the path every time a file lands. The toast keeps working either way."
                  >
                    <Switch
                      checked={settings.doneDialog !== false}
                      onChange={(value) => change({ doneDialog: value })}
                      label="Show the Download complete dialog"
                    />
                  </Row>
                  {Object.entries(settings.categoryDirs ?? {}).length > 0 ? (
                    <Row
                      title="Remembered folders"
                      description="Set by the save dialog: a folder kept for one kind of file, so the question is skipped next time."
                    >
                      <div className="remember-list">
                        {Object.entries(settings.categoryDirs ?? {}).map(([kind, dir]) => (
                          <span className="chip" key={kind} title={dir}>
                            <b>{kind}</b>
                            <span className="remember-path">{dir}</span>
                            <button
                              className="icon-btn remember-x"
                              type="button"
                              aria-label={`Forget the folder for ${kind}`}
                              title="Forget this folder"
                              onClick={() => {
                                const next = { ...(settings.categoryDirs ?? {}) };
                                delete next[kind];
                                change({ categoryDirs: next });
                              }}
                            >
                              ×
                            </button>
                          </span>
                        ))}
                      </div>
                    </Row>
                  ) : null}
                </div>

                <div className="settings-card">
                  <div className="card-title">Antivirus</div>
                  <Row
                    title="Scan finished files"
                    description="Runs an external scanner on the file once it is complete. Nothing is deleted and nothing is uploaded — an infected verdict is recorded on the row and the file is left for you to decide about."
                  >
                    <Switch
                      checked={Boolean(settings.scanOnComplete)}
                      onChange={(value) => change({ scanOnComplete: value })}
                      label="Scan finished files"
                    />
                  </Row>
                  <div className="card-field">
                    <span className="field-label">Scanner command</span>
                    <input
                      className="input mono"
                      placeholder="leave empty: Windows Defender, or clamscan on PATH"
                      spellCheck={false}
                      value={settings.scanCommand ?? ''}
                      aria-label="Scanner command"
                      onChange={(event) => change({ scanCommand: event.target.value })}
                    />
                    <small className="hint-text">
                      <b>{'{file}'}</b> is replaced by the path; with no placeholder the path is
                      appended. Exit codes: 0 clean, 1 infected (ClamAV), 2 infected on{' '}
                      <b>MpCmdRun.exe</b> — anything else is recorded as a scan error, never as
                      clean.
                    </small>
                  </div>
                  <div className="card-field">
                    <span className="field-label">Only these extensions</span>
                    <input
                      className="input mono"
                      placeholder=".exe, .zip, .msi — empty scans everything"
                      spellCheck={false}
                      value={settings.scanExtensions ?? ''}
                      aria-label="Extensions to scan"
                      onChange={(event) => change({ scanExtensions: event.target.value })}
                    />
                  </div>
                </div>

                <QuarantineCard />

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

            {section === 'rules' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">How it works</div>
                  <div className="card-note">
                    Rules run when a link is added, top to bottom. The <b>field</b> is matched as a
                    case-insensitive substring — <span className="mono">host:github.com</span>,{' '}
                    <span className="mono">ext:mkv</span>, <span className="mono">name:ubuntu</span> — and{' '}
                    <span className="mono">*</span> works as a wildcard. Fields you leave empty keep the normal
                    behaviour.
                  </div>
                </div>

                {rules.length === 0 ? (
                  <div className="settings-card">
                    <div className="card-note">No rules yet. Add one to send, say, every <span className="mono">.mkv</span> to a media drive with a slower limit.</div>
                  </div>
                ) : null}

                {rules.map((rule, index) => (
                  <div className="settings-card rule-card" key={`rule-${index}`}>
                    <div className="rule-head">
                      <Switch
                        checked={rule.enabled}
                        onChange={(value) => updateRule(index, { enabled: value })}
                        label={`Rule ${index + 1} enabled`}
                      />
                      <select
                        className="input mono select-inline"
                        aria-label="Field"
                        value={rule.field}
                        onChange={(event) => updateRule(index, { field: event.target.value as Rule['field'] })}
                      >
                        <option value="host">host</option>
                        <option value="url">url</option>
                        <option value="name">name</option>
                        <option value="ext">ext</option>
                      </select>
                      <input
                        className="input mono"
                        placeholder="github.com, mkv, ubuntu*"
                        value={rule.pattern}
                        aria-label="Pattern"
                        onChange={(event) => updateRule(index, { pattern: event.target.value })}
                      />
                      <button
                        className="icon-btn danger"
                        aria-label={`Delete rule ${index + 1}`}
                        title="Delete this rule"
                        type="button"
                        onClick={() => saveRules(rules.filter((_, position) => position !== index))}
                      >
                        <X size={14} />
                      </button>
                    </div>

                    <div className="rule-grid">
                      <label className="rule-field">
                        <span className="field-label">Save to (empty = default)</span>
                        <input
                          className="input mono"
                          placeholder="/mnt/media/video"
                          value={rule.dir}
                          onChange={(event) => updateRule(index, { dir: event.target.value })}
                        />
                      </label>
                      <label className="rule-field">
                        <span className="field-label">Priority</span>
                        <select
                          className="input"
                          value={rule.priority ?? ''}
                          onChange={(event) =>
                            updateRule(index, {
                              priority: event.target.value === '' ? null : Number(event.target.value),
                            })
                          }
                        >
                          <option value="">Keep</option>
                          <option value="0">High</option>
                          <option value="1">Normal</option>
                          <option value="2">Low</option>
                        </select>
                      </label>
                      <label className="rule-field">
                        <span className="field-label">Limit (MB/s)</span>
                        <input
                          className="input mono"
                          type="number"
                          min={0}
                          step={0.5}
                          placeholder="0 = global"
                          value={rule.limit ? rule.limit / 1_048_576 : ''}
                          onChange={(event) =>
                            updateRule(index, {
                              limit: event.target.value === '' ? null : Math.round(Number(event.target.value) * 1_048_576),
                            })
                          }
                        />
                      </label>
                      <label className="rule-field">
                        <span className="field-label">Connections</span>
                        <input
                          className="input mono"
                          type="number"
                          min={1}
                          max={32}
                          placeholder="default"
                          value={rule.connections ?? ''}
                          onChange={(event) =>
                            updateRule(index, {
                              connections: event.target.value === '' ? null : Number(event.target.value),
                            })
                          }
                        />
                      </label>
                    </div>
                  </div>
                ))}

                <button
                  className="btn"
                  type="button"
                  onClick={() =>
                    saveRules([
                      ...rules,
                      { enabled: true, field: 'host', pattern: '', dir: '', priority: null, limit: null, connections: null },
                    ])
                  }
                >
                  Add a rule
                </button>
              </>
            ) : null}

            {section === 'watchers' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">How it works</div>
                  <div className="card-note">
                    GetWort re-reads each source every ten minutes (and whenever you press
                    <b> Check now</b>), picks the links that match the pattern and adds the ones it has
                    never queued before. Point it at an RSS/Atom feed for a series, or at any page that
                    lists files.
                  </div>
                  <Row title="Run every watcher now" description="Same as waiting for the next poll.">
                    <button
                      className="btn"
                      type="button"
                      onClick={() => {
                        void api.checkWatchers().then(
                          () => pushToast('Watchers polled', 'success'),
                          (error: Error) => pushToast(error.message, 'error'),
                        );
                      }}
                    >
                      Check now
                    </button>
                  </Row>
                </div>

                {watchers.length === 0 ? (
                  <div className="settings-card">
                    <div className="card-note">
                      No watchers yet. A good first one is a podcast or a release feed with a
                      <span className="mono"> .mp3</span> or <span className="mono"> .zip</span> pattern.
                    </div>
                  </div>
                ) : null}

                {watchers.map((watcher, index) => (
                  <div className="settings-card rule-card" key={`watcher-${index}`}>
                    <div className="rule-head">
                      <Switch
                        checked={watcher.enabled}
                        onChange={(value) => updateWatcher(index, { enabled: value })}
                        label={`Watcher ${index + 1} enabled`}
                      />
                      <input
                        className="input"
                        placeholder="Name (podcast, ubuntu nightly…)"
                        value={watcher.name}
                        aria-label="Watcher name"
                        onChange={(event) => updateWatcher(index, { name: event.target.value })}
                      />
                      <button
                        className="icon-btn danger"
                        aria-label={`Delete watcher ${index + 1}`}
                        title="Delete this watcher"
                        type="button"
                        onClick={() => saveWatchers(watchers.filter((_, position) => position !== index))}
                      >
                        <X size={14} />
                      </button>
                    </div>
                    <div className="rule-grid watcher-grid">
                      <label className="rule-field">
                        <span className="field-label">Feed or page URL</span>
                        <input
                          className="input mono"
                          placeholder="https://example.com/feed.xml"
                          spellCheck={false}
                          value={watcher.url}
                          onChange={(event) => updateWatcher(index, { url: event.target.value })}
                        />
                      </label>
                      <label className="rule-field">
                        <span className="field-label">Must contain</span>
                        <input
                          className="input mono"
                          placeholder=".mp3"
                          value={watcher.pattern}
                          onChange={(event) => updateWatcher(index, { pattern: event.target.value })}
                        />
                      </label>
                      <label className="rule-field">
                        <span className="field-label">Save to (empty = default)</span>
                        <input
                          className="input mono"
                          placeholder="/mnt/media/podcasts"
                          value={watcher.dir}
                          onChange={(event) => updateWatcher(index, { dir: event.target.value })}
                        />
                      </label>
                    </div>
                    <div className="card-note">
                      {watcher.lastCheck
                        ? `Last checked ${formatAgo(watcher.lastCheck)} · ${watcher.seen.length} link(s) remembered`
                        : 'Never checked yet.'}
                    </div>
                  </div>
                ))}

                <button
                  className="btn"
                  type="button"
                  onClick={() =>
                    saveWatchers([
                      ...watchers,
                      { name: '', url: '', pattern: '', dir: '', enabled: true, seen: [], lastCheck: 0 },
                    ])
                  }
                >
                  Add a watcher
                </button>
              </>
            ) : null}

            {section === 'speed' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Global limit</div>
                  <Row
                    title="Limit download speed"
                    description="Keeps bandwidth free for calls, games and streams. A single file can still have a lower limit of its own."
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
                    <>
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
                      <div className="preset-row">
                        {[0.5, 1, 2, 5, 10, 20].map((value) => (
                          <button
                            key={value}
                            className={`chip${Math.abs(limitMb - value) < 0.05 ? ' active' : ''}`}
                            onClick={() => {
                              setLimitMb(value);
                              change({ speedLimit: Math.round(value * 1024 * 1024) });
                            }}
                            type="button"
                          >
                            {value} MB/s
                          </button>
                        ))}
                      </div>
                    </>
                  ) : null}
                </div>

                <div className="settings-card">
                  <div className="card-title">Turbo</div>
                  <Row
                    title="Drop every limit for a while"
                    description="Useful for one big file: the global and scheduled limits are ignored until the timer ends."
                  >
                    <div className="btn-row">
                      <button className="btn btn-sm" onClick={() => void actions.turbo(15)} type="button">
                        15 min
                      </button>
                      <button className="btn btn-primary btn-sm" onClick={() => void actions.turbo(30)} type="button">
                        30 min
                      </button>
                      {turboLeft > 0 ? (
                        <button className="btn btn-danger btn-sm" onClick={() => void actions.turbo(0)} type="button">
                          Stop
                        </button>
                      ) : null}
                    </div>
                  </Row>
                  <Row title="Status" description="Counts down in the engine, not in this window.">
                    <span className={`hint-text${turboLeft > 0 ? ' turbo-text' : ''}`}>
                      {turboLeft > 0 ? `${turboLeft} min left — no limit` : 'off'}
                    </span>
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Connections</div>
                  <Row
                    title="Adapt connections to the server"
                    description="When the throughput collapses against its own peak, GetWort trims the parallel connections instead of hammering a busy origin."
                  >
                    <Switch
                      checked={settings.adaptiveConnections}
                      onChange={(value) => change({ adaptiveConnections: value })}
                      label="Adapt connections to the server"
                    />
                  </Row>
                  <Row
                    title="Connections per server"
                    description="Sockets allowed to one host, shared by every download. Servers that answer 503/429 with many sockets teach GetWort a lower number for that host for half an hour. 0 = no cap."
                  >
                    <div className="inline-control">
                      <input
                        type="range"
                        min={0}
                        max={32}
                        step={1}
                        value={settings.maxPerHost ?? 8}
                        aria-label="Connections per server"
                        onChange={(event) => change({ maxPerHost: Number(event.target.value) })}
                      />
                      <b className="mono">
                        {settings.maxPerHost === 0 ? 'off' : `${settings.maxPerHost ?? 8}×`}
                      </b>
                    </div>
                  </Row>
                  <div className="card-note">
                    Sixteen connections to one file are pointless if the server also serves three
                    other files — this cap is what keeps the total honest.
                  </div>
                  <ServersList />
                </div>

                <div className="settings-card">
                  <div className="card-title">Stuck downloads</div>
                  <Row
                    title="Watch for slow downloads"
                    description="If a file stays under the threshold for long enough, GetWort pauses it or restarts it instead of waiting forever."
                  >
                    <Switch
                      checked={settings.lowSpeedLimit > 0}
                      onChange={(value) => change({ lowSpeedLimit: value ? 51_200 : 0 })}
                      label="Watch for slow downloads"
                    />
                  </Row>
                  {settings.lowSpeedLimit > 0 ? (
                    <>
                      <div className="card-grid">
                        <div className="card-field">
                          <span className="field-label">Below (KB/s)</span>
                          <input
                            className="input mono"
                            type="number"
                            min={1}
                            max={100_000}
                            value={Math.max(1, Math.round(settings.lowSpeedLimit / 1024))}
                            onChange={(event) =>
                              change({ lowSpeedLimit: Math.max(1, Number(event.target.value)) * 1024 })
                            }
                          />
                        </div>
                        <div className="card-field">
                          <span className="field-label">For (seconds)</span>
                          <input
                            className="input mono"
                            type="number"
                            min={5}
                            max={3600}
                            value={settings.lowSpeedSeconds}
                            onChange={(event) => change({ lowSpeedSeconds: Number(event.target.value) })}
                          />
                        </div>
                      </div>
                      <Row title="Then" description="Pausing keeps the bytes; restarting re-probes and starts from zero.">
                        <div className="segmented small">
                          <button
                            className={settings.lowSpeedAction === 'pause' ? 'active' : ''}
                            onClick={() => change({ lowSpeedAction: 'pause' })}
                            type="button"
                          >
                            Pause
                          </button>
                          <button
                            className={settings.lowSpeedAction === 'retry' ? 'active' : ''}
                            onClick={() => change({ lowSpeedAction: 'retry' })}
                            type="button"
                          >
                            Restart
                          </button>
                        </div>
                      </Row>
                    </>
                  ) : null}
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
                  <div className="card-title">API access</div>
                  <Row
                    title="Require a token"
                    description="Every /api call then needs Authorization: Bearer <token>. The UI asks once and remembers it. Leave empty to keep the loopback API open."
                  >
                    <span className={`hint-text${tokenRequired ? ' turbo-text' : ''}`}>
                      {tokenRequired ? 'enabled' : 'open'}
                    </span>
                  </Row>
                  <div className="card-field">
                    <div className="btn-row token-row">
                      <input
                        className="input mono"
                        placeholder={
                          tokenRequired
                            ? 'a token is set — paste a new one to replace it'
                            : secretState === 'desktop'
                              ? 'paste or generate a token'
                              : 'hidden — open the desktop app to set one'
                        }
                        spellCheck={false}
                        readOnly={secretState === 'browser'}
                        value={tokenDraft}
                        aria-label="API token"
                        onChange={(event) => setTokenDraft(event.target.value)}
                        onBlur={() => {
                          // The field replaces the token, so leaving it empty is not
                          // an instruction to remove one: that would silently switch
                          // authentication off (audit S3).
                          if (tokenDraft.trim() === '') return;
                          adoptToken(tokenDraft);
                          change({ apiToken: tokenDraft.trim() });
                        }}
                      />
                      <button
                        className="btn btn-sm"
                        type="button"
                        disabled={secretState === 'browser'}
                        title={
                          secretState === 'browser'
                            ? 'Generate it in the desktop app, or paste one you already have'
                            : undefined
                        }
                        onClick={() => {
                          const generated = Array.from(
                            crypto.getRandomValues(new Uint8Array(16)),
                            (byte) => byte.toString(16).padStart(2, '0'),
                          ).join('');
                          setTokenDraft(generated);
                          adoptToken(generated);
                          change({ apiToken: generated });
                        }}
                      >
                        Generate
                      </button>
                      <button
                        className="btn btn-sm ghost"
                        type="button"
                        disabled={!tokenRequired}
                        title="Stop requiring a token. The loopback API becomes open again."
                        onClick={() => {
                          setTokenDraft('');
                          adoptToken('');
                          change({ apiToken: '' });
                          pushToast('Token removed — the loopback API is open again', 'info');
                        }}
                      >
                        Remove
                      </button>
                    </div>
                    <small className="hint-text">
                      {secretState === 'browser'
                        ? 'The token is not sent to browsers any more, so this page cannot show it. A browser can only learn that one is required; use the GetWort app to set it.'
                        : 'Shown as a status, never as text: the field above only replaces the token. Stored in state.json in clear text and in a 0600 api_token file for the CLI — a local convenience, not a vault.'}
                    </small>
                  </div>
                  <Row
                    title="Listen on the local network"
                    description="Binds 0.0.0.0 instead of 127.0.0.1 so a phone or another machine can open the UI. Restart the engine to apply."
                  >
                    <Switch
                      checked={settings.allowLan}
                      onChange={(value) => change({ allowLan: value })}
                      label="Listen on the local network"
                    />
                  </Row>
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
                <AutoPilotCard />

                <div className="settings-card">
                  <div className="card-title">Upload after finishing</div>
                  <Row
                    title="Send finished files to a WebDAV folder"
                    description="Nextcloud, ownCloud, a NAS… One PUT per file, with optional basic auth. Leave empty to keep everything local."
                  >
                    <span className="hint-text">{settings.uploadUrl ? 'on' : 'off'}</span>
                  </Row>
                  <div className="card-field">
                    <input
                      className="input mono"
                      placeholder="https://cloud.example.com/remote.php/dav/files/me/GetWort"
                      spellCheck={false}
                      value={uploadDraft}
                      aria-label="WebDAV folder"
                      onChange={(event) => setUploadDraft(event.target.value)}
                      onBlur={() => change({ uploadUrl: uploadDraft.trim() })}
                    />
                    <div className="card-grid" style={{ marginTop: 8 }}>
                      <div className="card-field">
                        <span className="field-label">User</span>
                        <input
                          className="input"
                          placeholder="me"
                          autoComplete="off"
                          value={settings.uploadUser}
                          onChange={(event) => change({ uploadUser: event.target.value })}
                        />
                      </div>
                      <div className="card-field">
                        <span className="field-label">Password / app token</span>
                        <input
                          className="input"
                          type="password"
                          placeholder="••••••"
                          autoComplete="new-password"
                          value={settings.uploadPassword}
                          onChange={(event) => change({ uploadPassword: event.target.value })}
                        />
                      </div>
                    </div>
                  </div>
                </div>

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
                      Runs as a program with arguments — never through a shell — and only after you approve it,
                      once per run. GETWORT_FILE, GETWORT_NAME, GETWORT_DIR, GETWORT_URL and GETWORT_SIZE are in
                      the environment.
                    </small>
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Video and audio</div>
                  <div className="card-field">
                    <span className="field-label">yt-dlp path</span>
                    <input
                      className="input mono"
                      placeholder="yt-dlp (found on PATH)"
                      spellCheck={false}
                      value={settings.ytDlpBin}
                      aria-label="yt-dlp path"
                      onChange={(event) => change({ ytDlpBin: event.target.value })}
                    />
                    <small className="hint-text">
                      Optional, never bundled. yt-dlp looks a page up and returns a direct link; the engine does the
                      downloading, so a video gets the same connections, resume and checksums as any other file.
                    </small>
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Hugging Face</div>
                  <div className="card-field">
                    <span className="field-label">Token (gated repositories)</span>
                    <input
                      className="input mono"
                      type="password"
                      placeholder="hf_… — stored securely, re-enter to rotate"
                      autoComplete="new-password"
                      value={settings.hfToken ?? ''}
                      aria-label="Hugging Face token"
                      onChange={(event) => change({ hfToken: event.target.value })}
                    />
                    <small className="hint-text">
                      Sent only to the Hub — as a bearer header on the file listing and on the download itself.
                      Stored in the OS credential store (or a 0600 secrets file on Linux), never in state.json and
                      never shown to this page again — re-enter to rotate.
                    </small>
                  </div>
                  <div className="card-field" style={{ marginTop: 8 }}>
                    <span className="field-label">Mirror</span>
                    <input
                      className="input mono"
                      placeholder="https://huggingface.co"
                      spellCheck={false}
                      value={settings.hfMirror}
                      aria-label="Hugging Face mirror"
                      onChange={(event) => change({ hfMirror: event.target.value })}
                    />
                    <small className="hint-text">
                      Another base URL with the same layout (for example <code>https://hf-mirror.com</code>).
                    </small>
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Webhook</div>
                  <Row
                    title="POST a JSON body when a download ends"
                    description="One request on finish and on failure, retried twice. The body is signed with HMAC-SHA256 so the receiver can trust it (X-GetWort-Signature: sha256=…)."
                  >
                    <span className="hint-text">{settings.webhookUrl ? 'on' : 'off'}</span>
                  </Row>
                  <div className="card-field">
                    <input
                      className="input mono"
                      placeholder="https://hooks.example.com/getwort"
                      spellCheck={false}
                      value={webhookDraft}
                      aria-label="Webhook URL"
                      onChange={(event) => setWebhookDraft(event.target.value)}
                      onBlur={() => change({ webhookUrl: webhookDraft.trim() })}
                    />
                  </div>
                  <div className="card-field" style={{ marginTop: 8 }}>
                    <span className="field-label">Signing secret (optional)</span>
                    <input
                      className="input mono"
                      type="password"
                      placeholder="••••••••"
                      autoComplete="new-password"
                      value={settings.webhookSecret}
                      aria-label="Webhook secret"
                      onChange={(event) => change({ webhookSecret: event.target.value })}
                    />
                  </div>
                  <Row title="Test it" description="Sends one payload with event: “test” and reports what came back.">
                    <button
                      className="btn btn-ghost"
                      type="button"
                      disabled={webhookTesting || !settings.webhookUrl}
                      onClick={() => {
                        setWebhookTesting(true);
                        void api
                          .testWebhook()
                          .then((result) =>
                            pushToast(
                              result.ok
                                ? `Webhook answered ${result.status} on attempt ${result.attempts}`
                                : `Webhook failed (status ${result.status || 'none'})`,
                              result.ok ? 'success' : 'error',
                            ),
                          )
                          .catch((err: Error) => pushToast(err.message, 'error'))
                          .finally(() => setWebhookTesting(false));
                      }}
                    >
                      {webhookTesting ? 'Sending…' : 'Send test'}
                    </button>
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Inbox folder</div>
                  <Row
                    title="Queue every link list dropped in a folder"
                    description="Put a .txt, .url or .m3u8 file with one link per line in the inbox; the ticker queues it within a minute and files it under .done/. JSON and metalink files still go through the import dialog."
                  >
                    <Switch
                      checked={settings.inboxEnabled}
                      onChange={(value) => change({ inboxEnabled: value })}
                      label="Watch the inbox folder"
                    />
                  </Row>
                  <div className="card-field">
                    <input
                      className="input mono"
                      placeholder="Leave empty for <downloads>/inbox"
                      spellCheck={false}
                      value={settings.inboxDir}
                      aria-label="Inbox folder"
                      onChange={(event) => change({ inboxDir: event.target.value })}
                    />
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
                  <div className="card-title">Pairing</div>
                  <div className="card-note">
                    Type this code into <b>extension options → Pairing</b> once. The extension trades
                    it for the API token, so the token itself never leaves the app unless you paste it.
                    The code works for ten minutes and is replaced as soon as it is used — pair one
                    browser, then read the next code if you have a second one.
                  </div>
                  <Row
                    title="Pairing code"
                    description={
                      secretState === 'browser'
                        ? 'Hidden in a plain browser — the engine no longer sends it over HTTP. Open the GetWort app to read it here; you can still type a new one below.'
                        : pairMinutes === null
                          ? 'No window is open — press New code to get one that works.'
                          : pairMinutes === 0
                            ? 'This code has expired. Press New code to open a fresh ten-minute window.'
                            : `Works for another ${pairMinutes} minute${pairMinutes === 1 ? '' : 's'}. Regenerating signs every paired browser out.`
                    }
                  >
                    <span className="hint-text mono">
                      {secretState === 'browser' ? 'hidden' : pairCode || '—'}
                    </span>
                  </Row>
                  <div className="card-field">
                    <div className="btn-row token-row">
                      <button
                        className="btn btn-sm"
                        type="button"
                        disabled={!pairCode}
                        onClick={() => {
                          if (!pairCode) return;
                          void navigator.clipboard?.writeText(pairCode).then(
                            () => setPairCopied(true),
                            () => setPairCopied(false),
                          );
                          window.setTimeout(() => setPairCopied(false), 1500);
                        }}
                      >
                        {pairCopied ? 'Copied' : 'Copy code'}
                      </button>
                      <button
                        className="btn btn-sm ghost"
                        type="button"
                        onClick={() => {
                          const next = randomPairingCode();
                          setPairOverride(next);
                          change({ pairingCode: next });
                        }}
                      >
                        New code
                      </button>
                    </div>
                    <small className="hint-text">
                      {tokenRequired
                        ? 'A token is set — the extension must pair (or carry the token) before it can add downloads.'
                        : 'No token set yet: the browser can add downloads without pairing, but pairing still works.'}
                      {pairingOpen ? '' : ' No pairing window is open right now.'}
                    </small>
                  </div>
                </div>
                <div className="settings-card">
                  <div className="card-title">Native messaging host</div>
                  <div className="card-note">
                    Optional. Instead of scanning ports, the extension can ask the browser to launch
                    the engine itself and talk over a pipe. Leave the field empty to install for the
                    ids this repository builds — <b>elejdlbdkkmokmoppaegakokkejkkgbb</b> on Chromium
                    (fixed by the public key in the manifest, so an unpacked reload keeps it) and{' '}
                    <b>getwort@local</b> on Firefox — or paste another id. The manifest lands in every
                    browser profile this machine has.
                  </div>
                  <div className="card-field">
                    <div className="btn-row token-row">
                      <input
                        className="input mono"
                        placeholder="extension id, 32 letters"
                        spellCheck={false}
                        value={nativeId}
                        aria-label="Extension ID"
                        onChange={(event) => setNativeId(event.target.value)}
                      />
                      <button
                        className="btn btn-sm"
                        type="button"
                        disabled={nativeBusy || !nativeId.trim()}
                        onClick={() => void installNative()}
                      >
                        {nativeBusy ? 'Installing…' : 'Install host'}
                      </button>
                      <button
                        className="btn btn-sm"
                        type="button"
                        disabled={nativeBusy}
                        onClick={() => void repairNative()}
                      >
                        {nativeBusy ? 'Working…' : 'Repair now'}
                      </button>
                    </div>
                    <small className="hint-text">{nativeHint}</small>
                  </div>
                  {native ? (
                    <div className="card-field">
                      <div className="hint-text">
                        Manifests on disk — {native.installed.length}/{native.manifests.length}
                      </div>
                      <ul className="native-paths">
                        {native.manifests.map((path) => (
                          <li
                            key={path}
                            className={native.installed.includes(path) ? 'ok' : ''}
                            title={path}
                          >
                            {path}
                          </li>
                        ))}
                      </ul>
                      {native.problems.length ? (
                        <ul className="native-paths">
                          {native.problems.map((problem) => (
                            <li key={problem}>{problem}</li>
                          ))}
                        </ul>
                      ) : (
                        <small className="hint-text">
                          Every manifest is present, points at {native.binary} and lists the ids this
                          build ships.
                        </small>
                      )}
                    </div>
                  ) : null}
                </div>
                <div className="settings-card">
                  <div className="card-title">Engine address</div>
                  <Row
                    title="Port"
                    description={`The app tries 5178 first and walks up to 5197 if it is taken. The engine publishes whichever it got in ipc.json, so the extension follows it without you typing a number.`}
                  >
                    <span className="hint-text mono">
                      {typeof window !== 'undefined' ? window.location.port || '5178' : '5178'}
                    </span>
                  </Row>
                  <Row
                    title="CORS"
                    description="Only extension origins may call the API, so a page you visit cannot drive your downloads. This is a boundary, not a setting — the extension does not need cross-origin permission when the host is installed."
                  >
                    <span className="hint-text">extension origins only</span>
                  </Row>
                  <Row
                    title="Firefox add-on id"
                    description="Your add-on is getwort@zougar99.github.io. A temporary add-on keeps that id across reloads, so the host stays paired with it."
                  >
                    <span className="hint-text mono">{native?.firefoxId ?? 'getwort@zougar99.github.io'}</span>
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

            {section === 'tools' ? (
              <>
                <div className="settings-card">
                  <div className="card-title">Check a link</div>
                  <div className="card-field">
                    <input
                      className="input mono"
                      placeholder="https://example.com/file.iso"
                      spellCheck={false}
                      value={checkUrl}
                      aria-label="Link to check"
                      onChange={(event) => setCheckUrl(event.target.value)}
                      onKeyDown={(event) => {
                        if (event.key === 'Enter') void runLinkCheck();
                      }}
                    />
                    <small className="hint-text">
                      Sends a HEAD request: status, size, range support and latency — nothing is downloaded.
                    </small>
                  </div>
                  <Row title="Probe now" description="A dead link fails here in a second instead of in the queue.">
                    <button
                      className="btn"
                      onClick={() => void runLinkCheck()}
                      disabled={checkingLink || !checkUrl.trim()}
                      type="button"
                    >
                      {checkingLink ? 'Checking…' : 'Check'}
                    </button>
                  </Row>
                  {linkResult ? (
                    <div className="card-note">
                      {linkResult.ok ? (
                        <span className="mono">
                          {linkResult.status} · {linkResult.size ? formatBytes(linkResult.size) : 'size unknown'} ·{' '}
                          {linkResult.resumable ? 'resumable' : 'single stream'} · {linkResult.ms} ms
                        </span>
                      ) : (
                        <span className="mono" style={{ color: 'var(--danger)' }}>
                          {linkResult.error ?? `HTTP ${linkResult.status}`} · {linkResult.ms} ms
                        </span>
                      )}
                    </div>
                  ) : null}
                </div>

                <div className="settings-card">
                  <div className="card-title">Checksum tool</div>
                  <div className="card-field">
                    <input
                      className="input mono"
                      placeholder="/home/me/Downloads/file.iso"
                      spellCheck={false}
                      value={hashPath}
                      aria-label="File to hash"
                      onChange={(event) => setHashPath(event.target.value)}
                      onKeyDown={(event) => {
                        if (event.key === 'Enter') void runHash();
                      }}
                    />
                    <small className="hint-text">Hashes a file that is already on this machine.</small>
                  </div>
                  <Row title="Algorithm" description="Compare the result with the hash the site published.">
                    <div className="btn-row">
                      <select
                        className="input mono select-inline"
                        value={hashAlgo}
                        aria-label="Hash algorithm"
                        onChange={(event) => setHashAlgo(event.target.value as 'sha256' | 'sha1' | 'md5')}
                      >
                        <option value="sha256">SHA-256</option>
                        <option value="sha1">SHA-1</option>
                        <option value="md5">MD5</option>
                      </select>
                      <button className="btn" onClick={() => void runHash()} disabled={hashBusy || !hashPath.trim()} type="button">
                        {hashBusy ? 'Hashing…' : 'Compute'}
                      </button>
                    </div>
                  </Row>
                  {hashResult ? (
                    <div className="card-note">
                      <span className="mono break">{hashResult}</span>
                      <button
                        className="icon-btn tiny"
                        style={{ marginLeft: 8 }}
                        onClick={() => {
                          void navigator.clipboard.writeText(hashResult);
                          pushToast('Hash copied', 'success');
                        }}
                        aria-label="Copy hash"
                        type="button"
                      >
                        <Copy size={12} />
                      </button>
                    </div>
                  ) : null}
                </div>

                <div className="settings-card">
                  <div className="card-title">Maintenance</div>
                  <Row
                    title="Remove stray part files"
                    description="Deletes *.getwort.part files that no download in the list owns."
                  >
                    <button className="btn" onClick={() => void actions.cleanup()} type="button">
                      Clean up
                    </button>
                  </Row>
                  <Row title="Open folders" description="Where finished files and the state file live.">
                    <div className="btn-row">
                      <button className="btn btn-sm" onClick={() => void actions.openTarget('downloads')} type="button">
                        Downloads
                      </button>
                      <button className="btn btn-sm" onClick={() => void actions.openTarget('data')} type="button">
                        Data
                      </button>
                    </div>
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Recent activity</div>
                  <div className="log-list">
                    {logs.length === 0 ? (
                      <p className="hint-text">Nothing logged yet.</p>
                    ) : (
                      logs.map((line, index) => (
                        <div className={`log-line ${line.level}`} key={`${line.at}-${index}`}>
                          <span className="log-time">{timeAgo(line.at)}</span>
                          <span className="log-message">{line.message}</span>
                        </div>
                      ))
                    )}
                  </div>
                </div>
              </>
            ) : null}

            {section === 'about' ? (
              <>
                <div className="about-hero">
                  <img src="/logo.png" alt="" width={60} height={60} />
                  <div>
                    <h4>
                      GetWort <span className="about-version">v{system?.version ?? '1.0.0'}</span>
                    </h4>
                    <p>A fast, open-source download manager — Rust engine, React UI, thin Tauri shell.</p>
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Updates</div>
                  <Row
                    title="Look for a newer release"
                    description="Asks GitHub for the latest tag. Nothing is downloaded or installed automatically."
                  >
                    <button className="btn" onClick={() => void runUpdateCheck()} disabled={checkingUpdate} type="button">
                      {checkingUpdate ? 'Checking…' : 'Check now'}
                    </button>
                  </Row>
                  {update ? (
                    <div className="card-note">
                      {!update.ok ? (
                        <span style={{ color: 'var(--danger)' }}>Could not check: {update.error}</span>
                      ) : update.newer ? (
                        <>
                          <b>v{update.latest}</b> is available (you have v{update.current}) —{' '}
                          <button className="link-btn" onClick={() => openUrl(update.url ?? '#')} type="button">
                            open the release page
                          </button>
                          .
                        </>
                      ) : update.ahead ? (
                        <span style={{ color: 'var(--warning, #b8860b)' }}>
                          Your build (v{update.current}) is <b>ahead</b> of the newest published release (v
                          {update.latest}) — this is a development build, not a downgrade.
                        </span>
                      ) : (
                        <span style={{ color: 'var(--success)' }}>
                          <Check size={12} style={{ verticalAlign: -1 }} /> You are on the latest version (v{update.current}).
                        </span>
                      )}
                    </div>
                  ) : null}
                </div>

                <div className="settings-card">
                  <div className="card-title">Build</div>
                  <Row title="Engine" description="axum + tokio + reqwest, the UI embedded with include_dir!.">
                    <span className="hint-text">{system?.engine ?? 'Rust engine'}</span>
                  </Row>
                  <Row title="Desktop shell" description="Tauri 2 with the system webview — no bundled Chromium.">
                    <span className="hint-text">{system?.desktop ? 'Tauri 2' : 'browser'}</span>
                  </Row>
                  <Row title="Profile" description="Release builds use thin LTO and are stripped.">
                    <span className="hint-text">{system?.desktop ? 'release' : 'dev server'}</span>
                  </Row>
                  <Row title="Uptime" description="Since this engine process started.">
                    <span className="hint-text">{formatUptime(system?.uptime ?? 0)}</span>
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Machine</div>
                  <Row title="System" description="Where this build is running.">
                    <span className="hint-text">
                      {system ? `${system.platform} ${system.arch}` : '—'}
                    </span>
                  </Row>
                  <Row title="Host" description="CPU threads available to the engine.">
                    <span className="hint-text">
                      {system?.hostname ?? '—'} · {system?.cpuCount ?? '?'} threads
                    </span>
                  </Row>
                  <Row title="Data folder" description="Crash-safe state.json lives here.">
                    <span className="hint-text mono break">{system?.dataDir ?? '—'}</span>
                  </Row>
                  <Row title="State file" description="Small enough to back up by hand.">
                    <span className="hint-text">{formatBytes(system?.stateBytes ?? 0)}</span>
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Links</div>
                  <div className="link-row">
                    {[
                      { label: 'GitHub', url: 'https://github.com/zougar99/getwort' },
                      { label: 'Releases', url: 'https://github.com/zougar99/getwort/releases' },
                      { label: 'Issues', url: 'https://github.com/zougar99/getwort/issues' },
                      { label: 'Architecture', url: 'https://github.com/zougar99/getwort/blob/main/docs/ARCHITECTURE.md' },
                      { label: 'MIT licence', url: 'https://github.com/zougar99/getwort/blob/main/LICENSE' },
                    ].map((link) => (
                      <button key={link.label} className="chip" onClick={() => openUrl(link.url)} type="button">
                        {link.label}
                        <External size={11} />
                      </button>
                    ))}
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Diagnostics</div>
                  <Row
                    title="Copy a bug report"
                    description="Version, system details, current limits and the last log lines, ready to paste into an issue."
                  >
                    <button className="btn" onClick={() => void copyDiagnostics()} type="button">
                      <Copy size={15} />
                      Copy
                    </button>
                  </Row>
                  <Row title="Open the logs" description="The full activity list lives in Tools.">
                    <button className="btn btn-sm" onClick={() => setSection('tools')} type="button">
                      Tools →
                    </button>
                  </Row>
                </div>

                <div className="settings-card">
                  <div className="card-title">Keyboard shortcuts</div>
                  <div className="shortcut-grid">
                    {/* Rendered from the table the key handler is typed against, so this list
                        cannot name a key the window does not answer. */}
                    {BINDINGS.map((binding) => (
                      <div className="shortcut" key={`${binding.action}-${binding.key}`}>
                        <kbd>{keyLabel(binding)}</kbd>
                        <span>{t(binding.label)}</span>
                      </div>
                    ))}
                    {SCOPED_BINDINGS.map((entry) => (
                      <div className="shortcut" key={entry.keys}>
                        <kbd>{entry.keys}</kbd>
                        <span>{t(entry.label)}</span>
                      </div>
                    ))}
                  </div>
                </div>

                <div className="settings-card">
                  <div className="card-title">Built with</div>
                  <div className="card-note">
                    One Rust engine (axum, tokio, reqwest, serde) and one React UI, wrapped in a thin Tauri shell —
                    MIT licensed.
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

/**
 * What the per-host budget looks like right now: sockets in flight, the limit
 * in force and anything a server taught us since the app started. Polls while
 * it is on screen; a learned limit can be forgotten from here.
 */
function ServersList() {
  const [report, setReport] = useState<HostsReport | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    const load = async () => {
      try {
        const next = await api.hosts();
        if (alive) setReport(next);
      } catch {
        if (alive) setReport(null);
      }
    };
    void load();
    const timer = window.setInterval(() => void load(), 4000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, []);

  const forget = async (host?: string) => {
    setBusy(true);
    try {
      const result = await api.forgetHost(host);
      pushToast(
        result.cleared > 0
          ? host
            ? `Forgot the limit learned for ${host}`
            : `Forgot ${result.cleared} learned limit(s)`
          : 'Nothing was learned, nothing to forget',
        result.cleared > 0 ? 'success' : 'info',
      );
      setReport(await api.hosts());
    } catch (err) {
      pushToast((err as Error).message, 'error');
    } finally {
      setBusy(false);
    }
  };

  const hosts = report?.hosts ?? [];
  const learned = hosts.filter((entry) => entry.learned !== null).length;

  return (
    <div className="server-panel">
      <div className="server-head">
        <div>
          <div className="server-title">Servers in use</div>
          <div className="hint-text">
            {report
              ? `${report.sockets} socket${report.sockets === 1 ? '' : 's'} open · cap ${
                  report.maxPerHost === 0 ? 'off' : report.maxPerHost
                } · ${learned} learned`
              : 'Waiting for the engine…'}
          </div>
        </div>
        {learned > 0 ? (
          <button className="btn btn-ghost" type="button" disabled={busy} onClick={() => void forget()}>
            Forget learned limits
          </button>
        ) : null}
      </div>

      {hosts.length === 0 ? (
        <div className="hint-text">No server has been contacted yet.</div>
      ) : (
        <div className="server-list">
          {hosts.slice(0, 8).map((entry) => {
            const cap = entry.limit ?? Math.max(entry.active, 1);
            const used = Math.min(entry.active, cap);
            return (
              <div className="server-row" key={entry.host}>
                <span className="server-name mono" title={entry.host}>
                  {entry.host}
                </span>
                <span className="server-bars" aria-label={`${entry.active} of ${entry.limit ?? '∞'}`}>
                  {Array.from({ length: Math.min(cap, 12) }, (_, index) => (
                    <i key={index} className={index < used ? 'on' : ''} />
                  ))}
                </span>
                <span className="mono server-usage">
                  {entry.active}/{entry.limit ?? '∞'}
                </span>
                {entry.learned !== null ? (
                  <span
                    className="pill"
                    title={
                      entry.clean
                        ? `${entry.clean}/${entry.probeAfter ?? 12} clean answers until it climbs by one`
                        : 'Learned from a refusal — clears itself after 30 minutes'
                    }
                  >
                    capped {entry.learned} · {Math.max(1, Math.round((entry.learnedSeconds ?? 0) / 60))}m
                    {entry.clean ? ` · ↑${entry.clean}/${entry.probeAfter ?? 12}` : ''}
                  </span>
                ) : (
                  <span className="server-spacer" />
                )}
                {entry.learned !== null ? (
                  <button
                    className="btn btn-ghost btn-tiny"
                    type="button"
                    disabled={busy}
                    onClick={() => void forget(entry.host)}
                  >
                    Forget
                  </button>
                ) : null}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

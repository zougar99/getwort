import { useEffect, useRef, useState } from 'react';
import type { Settings, SystemInfo } from '../types';
import { formatBytes } from '../format';
import { actions } from '../store';
import { Modal } from './Modal';
import { FolderPicker } from './FolderPicker';
import { Download, Folder, Globe, HardDrive, Moon, Server, Settings as SettingsIcon, Sliders, Sun, Zap } from './Icons';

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

function Switch({
  checked,
  onChange,
  title,
  description,
}: {
  checked: boolean;
  onChange: (value: boolean) => void;
  title: string;
  description: string;
}) {
  return (
    <div className="switch-row">
      <div className="switch-copy">
        <div className="switch-title">{title}</div>
        <div className="switch-desc">{description}</div>
      </div>
      <button
        className="switch"
        role="switch"
        aria-checked={checked}
        aria-label={title}
        onClick={() => onChange(!checked)}
        type="button"
      />
    </div>
  );
}

export function SettingsModal({ settings, system, onClose }: Props) {
  const fileInput = useRef<HTMLInputElement | null>(null);
  const [proxy, setProxy] = useState(settings.proxy);
  const [agent, setAgent] = useState(settings.userAgent);
  const [command, setCommand] = useState(settings.onCompleteCommand);
  const [scheduleLimitMb, setScheduleLimitMb] = useState(
    settings.scheduleLimit > 0 ? Number((settings.scheduleLimit / (1024 * 1024)).toFixed(1)) : 1,
  );

  const importFile = async (file: File) => {
    const text = await file.text();
    const trimmed = text.trimStart();
    const format: 'getwort' | 'aria2' = trimmed.startsWith('{') || trimmed.startsWith('[') ? 'getwort' : 'aria2';
    await actions.importList(text, format);
  };

  const [dir, setDir] = useState(settings.downloadDir);
  const [picking, setPicking] = useState(false);
  const [concurrent, setConcurrent] = useState(settings.maxConcurrent);
  const [connections, setConnections] = useState(settings.connections);
  const [limitMb, setLimitMb] = useState(
    settings.speedLimit > 0 ? Math.max(0.1, Number((settings.speedLimit / (1024 * 1024)).toFixed(1))) : 0,
  );
  const dirty = useRef(false);

  useEffect(() => {
    setDir(settings.downloadDir);
    setConcurrent(settings.maxConcurrent);
    setConnections(settings.connections);
    setLimitMb(settings.speedLimit > 0 ? Math.max(0.1, Number((settings.speedLimit / (1024 * 1024)).toFixed(1))) : 0);
  }, [settings.downloadDir, settings.maxConcurrent, settings.connections, settings.speedLimit]);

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

  const saveDir = (value: string) => {
    setDir(value);
    change({ downloadDir: value });
  };

  return (
    <>
      <Modal
        title="Settings"
        subtitle="Tune how GetWort downloads, saves and looks."
        icon={<SettingsIcon size={18} />}
        onClose={onClose}
        width={600}
        footer={
          <>
            <span className="hint-text">Changes are saved automatically.</span>
            <span className="spacer" />
            <button className="btn btn-primary" onClick={onClose} type="button">
              Done
            </button>
          </>
        }
      >
        <div className="settings-section">
          <div className="settings-title">Downloads</div>
          <div className="field">
            <div className="label">
              <Folder size={13} />
              Download folder
            </div>
            <div className="input-row">
              <input
                className="input mono"
                value={dir}
                spellCheck={false}
                onChange={(event) => setDir(event.target.value)}
                onBlur={() => saveDir(dir)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') saveDir(dir);
                }}
              />
              <button className="btn" onClick={() => setPicking(true)} type="button">
                Browse
              </button>
            </div>
            {system ? (
              <span className="hint-text">
                {formatBytes(system.freeDisk)} free on this drive · {system.downloadDir === settings.downloadDir ? 'active folder' : ''}
              </span>
            ) : null}
          </div>

          <div className="settings-grid">
            <div className="field">
              <div className="label">
                Simultaneous downloads
                <span className="hint">1–10</span>
              </div>
              <div className="slider-row">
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
            </div>
            <div className="field">
              <div className="label">
                Connections per file
                <span className="hint">1–32</span>
              </div>
              <div className="slider-row">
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
            </div>
          </div>
        </div>

        <div className="settings-section">
          <div className="settings-title">Speed</div>
          <Switch
            checked={limitMb > 0}
            onChange={(enabled) => {
              dirty.current = true;
              setLimitMb(enabled ? 5 : 0);
              if (!enabled) change({ speedLimit: 0 });
            }}
            title="Limit download speed"
            description="Keeps bandwidth free for calls, games and streams."
          />
          {limitMb > 0 ? (
            <div className="field">
              <div className="label">
                <Zap size={13} />
                Maximum speed
              </div>
              <div className="slider-row">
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
            </div>
          ) : null}
        </div>

        <div className="settings-section">
          <div className="settings-title">Behaviour</div>
          <Switch
            checked={settings.autoResume}
            onChange={(value) => change({ autoResume: value })}
            title="Resume unfinished downloads on launch"
            description="Picks up exactly where you left off, even after a crash."
          />
          <Switch
            checked={settings.notifyOnComplete}
            onChange={(value) => change({ notifyOnComplete: value })}
            title="Notify me when a download finishes"
            description="A quiet toast, plus a desktop notification in the app."
          />
        </div>

        <div className="settings-section">
          <div className="settings-title">Appearance</div>
          <div className="field">
            <div className="label">
              Theme
              <span className="hint">follows your system by default</span>
            </div>
            <div className="segmented" role="radiogroup" aria-label="Theme">
              <button
                className={settings.theme === 'dark' ? 'active' : ''}
                onClick={() => change({ theme: 'dark' })}
                role="radio"
                aria-checked={settings.theme === 'dark'}
                type="button"
              >
                <Moon size={13} style={{ marginRight: 5, verticalAlign: -2 }} />
                Dark
              </button>
              <button
                className={settings.theme === 'light' ? 'active' : ''}
                onClick={() => change({ theme: 'light' })}
                role="radio"
                aria-checked={settings.theme === 'light'}
                type="button"
              >
                <Sun size={13} style={{ marginRight: 5, verticalAlign: -2 }} />
                Light
              </button>
              <button
                className={settings.theme === 'system' ? 'active' : ''}
                onClick={() => change({ theme: 'system' })}
                role="radio"
                aria-checked={settings.theme === 'system'}
                type="button"
              >
                System
              </button>
            </div>
          </div>
          <div className="field">
            <div className="label">
              <Sliders size={13} />
              Accent colour
            </div>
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
            </div>
          </div>
        </div>

        <div className="settings-section">
          <div className="settings-title">Network</div>
          <div className="field">
            <div className="label">
              <Globe size={13} />
              Proxy
              <span className="hint">http://host:port — empty means direct</span>
            </div>
            <input
              className="input mono"
              placeholder="http://127.0.0.1:8080"
              spellCheck={false}
              value={proxy}
              onChange={(event) => setProxy(event.target.value)}
              onBlur={() => change({ proxy })}
              onKeyDown={(event) => {
                if (event.key === 'Enter') change({ proxy });
              }}
            />
          </div>
          <div className="field">
            <div className="label">
              User-Agent
              <span className="hint">some sites hand out better speeds to a browser</span>
            </div>
            <input
              className="input mono"
              placeholder="GetWort (default)"
              spellCheck={false}
              value={agent}
              onChange={(event) => setAgent(event.target.value)}
              onBlur={() => change({ userAgent: agent })}
              onKeyDown={(event) => {
                if (event.key === 'Enter') change({ userAgent: agent });
              }}
            />
          </div>
          <div className="field">
            <div className="label">
              Retries per download
              <span className="hint">consecutive failures without progress</span>
            </div>
            <div className="slider-row">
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
          </div>
        </div>

        <div className="settings-section">
          <div className="settings-title">Automation</div>
          <Switch
            checked={settings.clipboardWatch}
            onChange={(value) => change({ clipboardWatch: value })}
            title="Watch the clipboard for links"
            description="Copy a link anywhere and the new-download dialog opens by itself."
          />
          <Switch
            checked={settings.autoSort}
            onChange={(value) => change({ autoSort: value })}
            title="Sort downloads into folders"
            description="Video, Audio, Archives, Documents and Programs get their own subfolder."
          />
          <Switch
            checked={settings.duplicateCheck}
            onChange={(value) => change({ duplicateCheck: value })}
            title="Skip links that are already in the list"
            description="Stops you from downloading the same file twice."
          />
          <Switch
            checked={settings.scheduleEnabled}
            onChange={(value) => change({ scheduleEnabled: value })}
            title="Different speed limit at night"
            description="During the window below the scheduled limit is used instead of the global one."
          />
          {settings.scheduleEnabled ? (
            <div className="settings-grid">
              <div className="field">
                <div className="label">From</div>
                <input
                  className="input mono"
                  type="time"
                  value={settings.scheduleStart}
                  onChange={(event) => change({ scheduleStart: event.target.value })}
                />
              </div>
              <div className="field">
                <div className="label">To</div>
                <input
                  className="input mono"
                  type="time"
                  value={settings.scheduleEnd}
                  onChange={(event) => change({ scheduleEnd: event.target.value })}
                />
              </div>
              <div className="field" style={{ gridColumn: '1 / -1' }}>
                <div className="label">
                  Speed in that window
                  <span className="hint">MB/s</span>
                </div>
                <div className="slider-row">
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
              </div>
            </div>
          ) : null}
          <Switch
            checked={settings.shutdownWhenDone}
            onChange={(value) => change({ shutdownWhenDone: value })}
            title="Shut the computer down when the queue is empty"
            description="One shot: it turns itself off again after the shutdown."
          />
          <div className="field">
            <div className="label">
              Command after each download
              <span className="hint">GETWORT_FILE, GETWORT_DIR and GETWORT_URL are exported</span>
            </div>
            <input
              className="input mono"
              placeholder="notify-send 'GetWort' &quot;$GETWORT_FILE done&quot;"
              spellCheck={false}
              value={command}
              onChange={(event) => setCommand(event.target.value)}
              onBlur={() => change({ onCompleteCommand: command })}
              onKeyDown={(event) => {
                if (event.key === 'Enter') change({ onCompleteCommand: command });
              }}
            />
          </div>
        </div>

        <div className="settings-section">
          <div className="settings-title">Data</div>
          <div className="settings-actions">
            <button className="btn" onClick={() => fileInput.current?.click()} type="button">
              <Download size={15} />
              Import list…
            </button>
            <button className="btn" onClick={() => void actions.exportList()} type="button">
              <Server size={15} />
              Export list
            </button>
            <span className="hint-text" style={{ alignSelf: 'center' }}>
              GetWort JSON or an aria2 input file (one URL per line)
            </span>
          </div>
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

        <div className="settings-section">
          <div className="settings-title">About</div>
          <div className="meta-grid">
            <div>
              <span className="k">Version</span>
              <span className="v">GetWort {system?.version ?? '1.0.0'}</span>
            </div>
            <div>
              <span className="k">System</span>
              <span className="v">
                {system ? `${system.platform} ${system.arch}` : '—'}
              </span>
            </div>
            <div>
              <span className="k">
                <HardDrive size={11} style={{ verticalAlign: -1 }} /> Data folder
              </span>
              <span className="v">{system?.dataDir ?? '—'}</span>
            </div>
            <div>
              <span className="k">
                <Server size={11} style={{ verticalAlign: -1 }} /> Engine
              </span>
              <span className="v">{system?.engine ?? 'Rust engine'}</span>
            </div>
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

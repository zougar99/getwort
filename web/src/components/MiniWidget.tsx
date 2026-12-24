import { useEffect } from 'react';
import { actions, connect, refresh, useApp } from '../store';
import { formatSpeed } from '../format';
import { Logo, Pause, Play, X } from './Icons';

/**
 * The tiny always-on-top window the tray opens: speed, two buttons, nothing
 * else. Rendered when the page is loaded with `?mini=1`.
 */
export function MiniWidget() {
  const { downloads, settings, connected } = useApp();

  useEffect(() => {
    const disconnect = connect();
    void refresh();
    return disconnect;
  }, []);

  useEffect(() => {
    if (!settings) return;
    const theme = settings.theme === 'system' ? 'dark' : settings.theme;
    document.documentElement.dataset.theme = theme;
    document.documentElement.dataset.accent = settings.accent ?? 'violet';
  }, [settings]);

  const active = downloads.filter((d) => d.status === 'downloading' || d.status === 'probing');
  const speed = active.reduce((sum, d) => sum + d.speed, 0);
  const queued = downloads.filter((d) => d.status === 'queued').length;
  const current = active[0];

  return (
    <div className="mini">
      <div className="mini-head" data-tauri-drag-region>
        <Logo size={20} />
        <span className="mini-speed">{formatSpeed(speed)}</span>
        <span className={`mini-dot${connected ? ' on' : ''}`} title={connected ? 'Engine connected' : 'Engine offline'} />
        <button
          className="mini-close"
          onClick={() => window.close()}
          aria-label="Close the mini widget"
          type="button"
        >
          <X size={12} />
        </button>
      </div>

      <div className="mini-body">
        {current ? (
          <>
            <div className="mini-name" title={current.fileName}>
              {current.fileName}
            </div>
            <div className="mini-bar">
              <i
                style={{
                  width: `${current.size > 0 ? Math.min(100, (current.downloaded / current.size) * 100) : 0}%`,
                }}
              />
            </div>
          </>
        ) : (
          <div className="mini-name">{queued > 0 ? `${queued} waiting in the queue` : 'Nothing downloading'}</div>
        )}
      </div>

      <div className="mini-actions">
        <button className="mini-btn" onClick={() => void actions.pauseAll()} type="button">
          <Pause size={12} />
          Pause
        </button>
        <button className="mini-btn primary" onClick={() => void actions.resumeAll()} type="button">
          <Play size={12} />
          Resume
        </button>
      </div>
    </div>
  );
}

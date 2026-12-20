import { useEffect, useMemo, useState } from 'react';
import type { DailyReport, Download, StatsReport } from '../types';
import { api } from '../api';
import { CATEGORY_LABELS, fileKind, formatBytes, formatSpeed, type FileKind } from '../format';
import { Clock, HardDrive, Server, Wifi, Zap } from './Icons';

interface Props {
  downloads: Download[];
  currentSpeed: number;
  connected: boolean;
}

function Spark({ samples }: { samples: { t: number; speed: number }[] }) {
  if (samples.length < 2) {
    return <div className="spark-empty">Collecting speed samples…</div>;
  }
  const width = 100;
  const height = 42;
  const max = Math.max(...samples.map((sample) => sample.speed), 1);
  const step = width / (samples.length - 1);
  const points = samples.map((sample, index) => {
    const x = index * step;
    const y = height - (sample.speed / max) * (height - 6) - 3;
    return `${x.toFixed(2)},${y.toFixed(2)}`;
  });
  const area = `0,${height} ${points.join(' ')} ${width},${height}`;
  return (
    <svg className="spark stats-spark" viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" aria-hidden="true">
      <defs>
        <linearGradient id="stats-fill" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="var(--accent)" stopOpacity="0.4" />
          <stop offset="100%" stopColor="var(--accent)" stopOpacity="0" />
        </linearGradient>
      </defs>
      <polygon points={area} fill="url(#stats-fill)" />
      <polyline
        points={points.join(' ')}
        fill="none"
        stroke="var(--accent-bright)"
        strokeWidth="1.8"
        strokeLinecap="round"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  );
}

function formatUptime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return '—';
  if (seconds < 60) return `${Math.round(seconds)}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  const hours = Math.floor(seconds / 3600);
  return `${hours}h ${Math.round((seconds % 3600) / 60)}m`;
}

function dayKey(offsetDays: number): string {
  return new Date(Date.now() - offsetDays * 86_400_000).toISOString().slice(0, 10);
}

export function StatsPage({ downloads, currentSpeed, connected }: Props) {
  const [report, setReport] = useState<StatsReport | null>(null);
  const [daily, setDaily] = useState<DailyReport | null>(null);

  useEffect(() => {
    let alive = true;
    const load = async () => {
      try {
        const next = await api.stats();
        if (alive) setReport(next);
      } catch {
        /* the banner in the list already reports a dead engine */
      }
    };
    void load();
    const timer = window.setInterval(() => void load(), 2500);

    // The calendar and the host totals move slowly: once every ten seconds.
    const loadDaily = async () => {
      try {
        const next = await api.daily();
        if (alive) setDaily(next);
      } catch {
        /* keep the previous numbers */
      }
    };
    void loadDaily();
    const dailyTimer = window.setInterval(() => void loadDaily(), 10_000);

    return () => {
      alive = false;
      window.clearInterval(timer);
      window.clearInterval(dailyTimer);
    };
  }, []);

  const categories = useMemo(() => {
    const counts = new Map<FileKind, { count: number; bytes: number }>();
    for (const download of downloads) {
      const kind = fileKind(download.fileName, download.contentType);
      const entry = counts.get(kind) ?? { count: 0, bytes: 0 };
      entry.count += 1;
      entry.bytes += download.status === 'completed' ? download.size : download.downloaded;
      counts.set(kind, entry);
    }
    return [...counts.entries()]
      .map(([kind, value]) => ({ kind, ...value }))
      .sort((a, b) => b.bytes - a.bytes);
  }, [downloads]);

  const totalBytes = categories.reduce((sum, entry) => sum + entry.bytes, 0) || 1;
  const stats = report?.stats;

  const calendar = useMemo(() => {
    const byDay = new Map((daily?.days ?? []).map((entry) => [entry.day, entry.bytes]));
    return Array.from({ length: 30 }, (_, index) => {
      const day = dayKey(29 - index);
      return { day, bytes: byDay.get(day) ?? 0 };
    });
  }, [daily]);
  const peakDay = Math.max(...calendar.map((entry) => entry.bytes), 1);
  const monthBytes = calendar.reduce((sum, entry) => sum + entry.bytes, 0);
  const hostRows = (daily?.hosts ?? []).slice().sort((a, b) => b.bytes - a.bytes).slice(0, 8);
  const hostPeak = Math.max(...hostRows.map((row) => row.bytes), 1);

  return (
    <div className="stats-page">
      <div className="stats-hero">
        <div>
          <div className="stats-kicker">All-time downloaded</div>
          <div className="stats-big">{formatBytes(stats?.allTimeDownloaded ?? 0)}</div>
          <div className="hint-text">
            {formatBytes(stats?.sessionDownloaded ?? 0)} in this session · engine up {formatUptime(report?.uptime ?? 0)}
          </div>
        </div>
        <div className="stats-tiles">
          <div className="tile">
            <Zap size={15} />
            <span className="k">Right now</span>
            <span className="v">{formatSpeed(currentSpeed)}</span>
          </div>
          <div className="tile">
            <Wifi size={15} />
            <span className="k">Active</span>
            <span className="v">{stats?.active ?? 0}</span>
          </div>
          <div className="tile">
            <Clock size={15} />
            <span className="k">Queued</span>
            <span className="v">{stats?.queued ?? 0}</span>
          </div>
          <div className="tile">
            <HardDrive size={15} />
            <span className="k">Finished</span>
            <span className="v">{stats?.completed ?? 0}</span>
          </div>
        </div>
      </div>

      <div className="panel">
        <div className="panel-title">
          <span>Total speed</span>
          <span className="value">{connected ? 'live' : 'offline'}</span>
        </div>
        <Spark samples={report?.history ?? []} />
      </div>

      <div className="panel">
        <div className="panel-title">
          <span>By type</span>
          <span className="value">{formatBytes(stats?.totalDownloaded ?? 0)}</span>
        </div>
        <div className="category-bars">
          {categories.length === 0 ? (
            <span className="hint-text">Nothing in the library yet.</span>
          ) : (
            categories.map((entry) => (
              <div className="category-row" key={entry.kind}>
                <span className="category-name">{CATEGORY_LABELS[entry.kind]}</span>
                <div className="category-bar">
                  <div
                    className="category-fill"
                    style={{ width: `${Math.max(2, (entry.bytes / totalBytes) * 100)}%` }}
                  />
                </div>
                <span className="category-value">
                  {entry.count} · {formatBytes(entry.bytes)}
                </span>
              </div>
            ))
          )}
        </div>
      </div>

      <div className="panel">
        <div className="panel-title">
          <span>Last 30 days</span>
          <span className="value">{formatBytes(monthBytes)}</span>
        </div>
        <div className="calendar">
          {calendar.map((entry, index) => (
            <div className="cal-cell" key={entry.day} title={`${entry.day} · ${formatBytes(entry.bytes)}`}>
              <div
                className="cal-fill"
                style={{ height: `${Math.max(entry.bytes > 0 ? 6 : 0, (entry.bytes / peakDay) * 100)}%` }}
              />
              <span className="cal-label">{index % 5 === 0 ? entry.day.slice(5) : ''}</span>
            </div>
          ))}
        </div>
      </div>

      <div className="panel">
        <div className="panel-title">
          <span>Hosts</span>
          <span className="value">{daily?.hosts.length ?? 0}</span>
        </div>
        {hostRows.length === 0 ? (
          <span className="hint-text">No finished download yet.</span>
        ) : (
          <div className="category-bars">
            {hostRows.map((row) => (
              <div className="category-row host-row" key={row.host}>
                <span className="category-name mono host-name" title={row.host}>
                  {row.host || 'local'}
                </span>
                <div className="category-bar">
                  <div className="category-fill" style={{ width: `${Math.max(2, (row.bytes / hostPeak) * 100)}%` }} />
                </div>
                <span className="category-value">
                  {row.files} · {formatBytes(row.bytes)}
                </span>
              </div>
            ))}
          </div>
        )}
      </div>

      <div className="panel">
        <div className="panel-title">
          <span>Engine</span>
          <span className="value">{stats ? `${stats.failed} failed` : '—'}</span>
        </div>
        <div className="meta-grid">
          <div>
            <span className="k">
              <Server size={11} style={{ verticalAlign: -1 }} /> Downloads
            </span>
            <span className="v">{stats?.total ?? 0}</span>
          </div>
          <div>
            <span className="k">Paused</span>
            <span className="v">{stats?.paused ?? 0}</span>
          </div>
          <div>
            <span className="k">Session bytes</span>
            <span className="v">{formatBytes(stats?.sessionDownloaded ?? 0)}</span>
          </div>
          <div>
            <span className="k">Uptime</span>
            <span className="v">{formatUptime(report?.uptime ?? 0)}</span>
          </div>
        </div>
      </div>
    </div>
  );
}

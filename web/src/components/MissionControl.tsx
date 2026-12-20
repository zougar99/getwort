import { useCallback, useEffect, useMemo, useState } from 'react';
import { api } from '../api';
import { formatBytes, timeAgo } from '../format';
import { pushToast } from '../store';
import type { MissionReport } from '../types';
import { Alert, Check, Clock, Dna, Download, HardDrive, Pause, Radar, Server, Zap } from './Icons';

/**
 * Mission Control: one screen that answers "what is happening right now?".
 *
 * Everything here is a view over `/api/mission`, which aggregates the queue, the
 * bytes, the hosts, the disk guard, the DNA verdicts and the last AutoPilot run.
 * It refreshes on its own and never writes anything: actions live where they
 * belong (the list, the settings dialog), this is the map.
 */
export function MissionControl({ onOpenList }: { onOpenList: () => void }) {
  const [report, setReport] = useState<MissionReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const next = await api.mission();
      setReport(next);
      setError(null);
    } catch (err) {
      setError((err as Error).message);
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), 2500);
    return () => window.clearInterval(timer);
  }, [load]);

  const verifyAll = async () => {
    setBusy(true);
    try {
      const result = await api.verifyDna();
      pushToast(
        result.checked === 0 ? 'Every file was already hashed' : `${result.checked} file(s) hashed and checked`,
        result.checked === 0 ? 'info' : 'success',
      );
      await load();
    } catch (err) {
      pushToast((err as Error).message, 'error');
    } finally {
      setBusy(false);
    }
  };

  const queue = report?.queue;
  const peak = useMemo(() => {
    if (!report) return 1;
    return Math.max(report.speed.now, report.speed.limit, 1);
  }, [report]);

  if (!report) {
    return (
      <div className="mission">
        <div className="panel mission-empty">
          <Radar size={20} />
          <div>
            <b>{error ? 'Mission Control cannot read the engine' : 'Warming up…'}</b>
            <div className="hint-text">{error ?? 'One request brings the whole picture back.'}</div>
          </div>
        </div>
      </div>
    );
  }

  const diskUsed = report.disk.total > 0 ? report.disk.total - report.disk.free : 0;
  const diskRatio = report.disk.total > 0 ? diskUsed / report.disk.total : 0;
  const diskLow = report.disk.floor > 0 && report.disk.free < report.disk.floor;
  const dnaBad = report.dna.missing + report.dna.changed;
  const speedRatio = Math.min(1, report.speed.now / peak);
  const totalFiles = queue?.total ?? 0;

  return (
    <div className="mission">
      <div className="mission-grid">
        {/* Live speed: the biggest number on the screen, with a ring that fills. */}
        <div className="panel mission-speed">
          <div className="mission-speed-head">
            <span className="mission-label">Throughput</span>
            <span className={`mission-chip${report.speed.now > 0 ? ' live' : ''}`}>
              {report.speed.now > 0 ? 'live' : 'idle'}
            </span>
          </div>
          <div className="mission-speed-body">
            <svg viewBox="0 0 120 120" className="mission-ring" aria-hidden="true">
              <circle cx="60" cy="60" r="52" className="ring-track" />
              <circle
                cx="60"
                cy="60"
                r="52"
                className="ring-fill"
                strokeDasharray={`${(speedRatio * 327).toFixed(1)} 327`}
              />
            </svg>
            <div className="mission-speed-value">
              <b>{formatBytes(report.speed.now)}</b>
              <span>/s</span>
            </div>
          </div>
          <div className="mission-speed-foot">
            <span>
              Tonight’s limit <b>{report.speed.limit > 0 ? `${formatBytes(report.speed.limit)}/s` : 'off'}</b>
            </span>
            <span>
              Uptime <b>{Math.floor(report.uptime / 60)}m</b>
            </span>
          </div>
        </div>

        {/* The queue as one stacked bar plus counters. */}
        <div className="panel mission-queue">
          <div className="mission-head">
            <span className="mission-label">Queue</span>
            <button className="btn btn-ghost btn-tiny" type="button" onClick={onOpenList}>
              Open the list
            </button>
          </div>
          <div className="queue-bar" aria-hidden="true">
            {[
              ['active', queue?.active ?? 0, 'q-active'],
              ['queued', queue?.queued ?? 0, 'q-queued'],
              ['paused', queue?.paused ?? 0, 'q-paused'],
              ['failed', queue?.failed ?? 0, 'q-failed'],
              ['completed', queue?.completed ?? 0, 'q-done'],
            ].map(([label, count, className]) => (
              <i
                key={String(label)}
                className={String(className)}
                style={{ flexGrow: Number(count) || 0 }}
                title={`${count} ${label}`}
              />
            ))}
            {totalFiles === 0 ? <i className="q-empty" style={{ flexGrow: 1 }} /> : null}
          </div>
          <div className="queue-legend">
            <span>
              <i className="q-active" /> {queue?.active ?? 0} downloading
            </span>
            <span>
              <i className="q-queued" /> {queue?.queued ?? 0} queued
            </span>
            <span>
              <i className="q-paused" /> {queue?.paused ?? 0} paused
            </span>
            <span>
              <i className="q-failed" /> {queue?.failed ?? 0} failed
            </span>
            <span>
              <i className="q-done" /> {queue?.completed ?? 0} done
            </span>
          </div>
        </div>

        {/* Bytes: today / session / lifetime. */}
        <div className="panel mission-bytes">
          <span className="mission-label">Bytes moved</span>
          <div className="byte-rows">
            <div className="byte-row">
              <span>Today</span>
              <b>{formatBytes(report.bytes.today)}</b>
            </div>
            <div className="byte-row">
              <span>This session</span>
              <b>{formatBytes(report.bytes.session)}</b>
            </div>
            <div className="byte-row">
              <span>All time</span>
              <b>{formatBytes(report.bytes.allTime)}</b>
            </div>
          </div>
        </div>

        {/* Disk guard. */}
        <div className="panel mission-disk">
          <div className="mission-head">
            <span className="mission-label">Storage</span>
            <HardDrive size={15} />
          </div>
          <div className="disk-bar" aria-hidden="true">
            <i style={{ width: `${Math.min(100, diskRatio * 100).toFixed(1)}%` }} className={diskLow ? 'low' : ''} />
          </div>
          <div className="disk-rows">
            <span>
              <b>{formatBytes(report.disk.free)}</b> free
            </span>
            <span>{report.disk.total > 0 ? `of ${formatBytes(report.disk.total)}` : 'unknown'}</span>
          </div>
          {report.disk.floor > 0 ? (
            <div className={`hint-text${diskLow ? ' mission-warn' : ''}`}>
              Guard at {formatBytes(report.disk.floor)} — new downloads wait below it.
            </div>
          ) : null}
        </div>

        {/* Hosts: the busiest servers, with their caps and any parking. */}
        <div className="panel mission-hosts">
          <div className="mission-head">
            <span className="mission-label">Servers</span>
            <Server size={15} />
          </div>
          {report.hosts.length === 0 ? (
            <div className="hint-text">Nothing contacted yet.</div>
          ) : (
            <div className="host-dots">
              {report.hosts.map((host) => {
                const cap = host.limit ?? Math.max(host.active, 1);
                const parked = host.parkedSeconds ?? 0;
                return (
                  <div className="host-dot" key={host.host} title={`${host.host} · ${host.active}/${host.limit ?? '∞'}`}>
                    <span className="host-dot-name mono">{host.host}</span>
                    <span className="host-dot-bars" aria-hidden="true">
                      {Array.from({ length: Math.min(cap, 10) }, (_, index) => (
                        <i key={index} className={index < host.active ? 'on' : ''} />
                      ))}
                    </span>
                    {parked > 0 ? (
                      <span className="pill mission-warn">
                        <Pause size={11} /> {parked}s
                      </span>
                    ) : host.learned !== null ? (
                      <span className="pill">cap {host.learned}</span>
                    ) : null}
                  </div>
                );
              })}
            </div>
          )}
          {report.hostsTotal > report.hosts.length ? (
            <div className="hint-text">+{report.hostsTotal - report.hosts.length} more in Settings → Speed &amp; queues</div>
          ) : null}
        </div>

        {/* File DNA + AutoPilot: what the platform knows and does after a finish. */}
        <div className="panel mission-dna">
          <div className="mission-head">
            <span className="mission-label">File DNA</span>
            <Dna size={15} />
          </div>
          <div className="dna-numbers">
            <div>
              <b>{report.dna.entries}</b>
              <span>files on record</span>
            </div>
            <div className={dnaBad > 0 ? 'bad' : ''}>
              <b>{dnaBad}</b>
              <span>need attention</span>
            </div>
          </div>
          <div className="hint-text">
            {report.dna.entries === 0
              ? 'Nothing finished yet — the ledger fills as files land.'
              : dnaBad === 0
                ? 'Every recorded file still matches the hash it was checked with.'
                : `${report.dna.missing} missing, ${report.dna.changed} changed since they were verified.`}
          </div>
          <button
            className="btn btn-sm"
            type="button"
            disabled={busy || report.dna.entries === 0}
            onClick={() => void verifyAll()}
          >
            {busy ? 'Hashing…' : 'Verify unhashed files'}
          </button>
        </div>

        <div className="panel mission-pilot">
          <div className="mission-head">
            <span className="mission-label">AutoPilot</span>
            <Zap size={15} />
          </div>
          <div className="pilot-numbers">
            <span>
              <b>{report.automation.enabled}</b> of {report.automation.pipelines} pipelines on
            </span>
          </div>
          {report.automation.lastRun ? (
            <div className={`pilot-last ${report.automation.lastRun.outcome}`}>
              <div>
                <b>{report.automation.lastRun.pipelineName}</b>
                <span className="hint-text"> · {timeAgo(report.automation.lastRun.at)}</span>
              </div>
              <div className="hint-text">{report.automation.lastRun.lines[0] ?? 'no steps ran'}</div>
            </div>
          ) : (
            <div className="hint-text">
              {report.automation.pipelines === 0
                ? 'No pipeline yet — Settings → Automation has three templates.'
                : 'No run yet: the next finished file triggers one.'}
            </div>
          )}
        </div>

        {/* Alerts: everything asking for a decision, in one column. */}
        <div className="panel mission-alerts">
          <div className="mission-head">
            <span className="mission-label">Needs attention</span>
            <Alert size={15} />
          </div>
          {report.alerts.length === 0 ? (
            <div className="alert-empty">
              <Check size={16} /> Nothing is broken.
            </div>
          ) : (
            <ul className="alert-list">
              {report.alerts.slice(0, 6).map((alert, index) => (
                <li key={`${alert.text}-${index}`} className={alert.level}>
                  {alert.level === 'error' ? <Alert size={13} /> : <Clock size={13} />}
                  <span>{alert.text}</span>
                </li>
              ))}
            </ul>
          )}
          <button className="btn btn-ghost btn-tiny" type="button" onClick={onOpenList}>
            <Download size={13} /> Go to downloads
          </button>
        </div>
      </div>
    </div>
  );
}

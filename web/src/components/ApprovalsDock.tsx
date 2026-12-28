import { useEffect, useState } from 'react';
import { useApp, actions } from '../store';
import { useT } from '../i18n';
import { Alert, Check, X, Clock } from './Icons';

/** Ticks once a second while the dock is visible. */
function useNow(stepMs: number, enabled: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!enabled) return undefined;
    const timer = window.setInterval(() => setNow(Date.now()), stepMs);
    return () => window.clearInterval(timer);
  }, [stepMs, enabled]);
  return now;
}

const SOURCE_LABELS: Record<string, string> = {
  'on-complete-command': 'When a download finishes',
  'native-install': 'Browser extension — native messaging host',
};

function sourceLabel(source: string): string {
  const autopilot = /^autopilot:(.+)$/.exec(source);
  if (autopilot?.[1]) return `AutoPilot pipeline “${autopilot[1]}”`;
  return SOURCE_LABELS[source] ?? source;
}

/**
 * SEC-08 — the one surface that shows a pending command for consent. Every
 * card is an exact argv (never a shell string), the environment the process
 * would see, a slice of the argv hash the engine verified, and two buttons.
 * The grant is single-use and expires; there is no "allow always".
 */
export function ApprovalsDock() {
  const { approvals } = useApp();
  const t = useT();
  const now = useNow(1000, approvals.length > 0);
  if (approvals.length === 0) return null;
  return (
    <div className="approval-dock" role="region" aria-label={t('approvals.title')}>
      {approvals.map((approval) => {
        const secondsLeft = Math.max(0, Math.ceil((approval.expiresMs - now) / 1000));
        const envEntries = Object.entries(approval.env ?? {});
        return (
          <div className="approval-card" key={approval.id} role="alertdialog" aria-label={t('approvals.title')} aria-live="assertive">
            <div className="approval-head">
              <Alert size={16} />
              <strong>{t('approvals.title')}</strong>
              <span className="approval-countdown">
                <Clock size={12} /> {t('approvals.expiresIn')} {secondsLeft}s
              </span>
            </div>
            <p className="approval-sub">{t('approvals.subtitle')}</p>
            <code className="approval-argv">{approval.argvDisplay}</code>
            <div className="approval-meta">
              <span className="approval-resource">
                {sourceLabel(approval.source)} · {approval.resource}
              </span>
              <span className="approval-hash" title={approval.argvHash}>
                {t('approvals.hash')} {approval.argvHash.slice(0, 16)}
              </span>
            </div>
            {envEntries.length > 0 ? (
              <details className="approval-env">
                <summary>GETWORT_* environment</summary>
                <dl>
                  {envEntries.map(([key, value]) => (
                    <div key={key}>
                      <dt>{key}</dt>
                      <dd>{value}</dd>
                    </div>
                  ))}
                </dl>
              </details>
            ) : null}
            <div className="approval-actions">
              <button type="button" className="approval-deny" onClick={() => void actions.denyApproval(approval.id)}>
                <X size={13} /> {t('approvals.deny')}
              </button>
              <button type="button" className="approval-approve" onClick={() => void actions.approveApproval(approval.id)}>
                <Check size={13} /> {t('approvals.approve')}
              </button>
            </div>
          </div>
        );
      })}
    </div>
  );
}

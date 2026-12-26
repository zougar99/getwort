// Small presentational atoms for the settings screen: a labelled row and a
// switch. They hold no state and call no API, so they are safe to reuse outside
// the modal (the diagnostics centre will want both).
import type { ReactNode } from 'react';

export function Row({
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

export function Switch({ checked, onChange, label }: { checked: boolean; onChange: (value: boolean) => void; label: string }) {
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

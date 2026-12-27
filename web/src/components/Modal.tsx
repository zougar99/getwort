import { useEffect, useRef, type ReactNode } from 'react';
import { X } from './Icons';

/**
 * Every dialog that is open, newest last.
 *
 * A dialog used to close on Escape by listening on `document`, which meant two
 * open dialogs both closed on one key press — the folder picker inside "add a
 * download" and the dialog that opened it. The last one pushed is the only one
 * allowed to answer, so Escape closes the dialog the user is looking at and
 * nothing else.
 */
const openDialogs: symbol[] = [];

/**
 * What Tab may reach inside a dialog, in document order.
 *
 * `offsetParent` is not used: jsdom (and any element inside a `position: fixed`
 * overlay) reports null for it, so filtering on it would empty the list in the
 * test and in some real layouts. Disabled controls and anything marked
 * `aria-hidden` are skipped, which is the set the browser skips too.
 */
function focusableIn(root: HTMLElement | null): HTMLElement[] {
  if (!root) return [];
  const selector =
    'a[href], button, input, select, textarea, [tabindex]:not([tabindex="-1"])';
  return [...root.querySelectorAll<HTMLElement>(selector)].filter(
    (element) =>
      !(element as HTMLButtonElement).disabled &&
      element.getAttribute('aria-hidden') !== 'true' &&
      element.tabIndex !== -1,
  );
}

interface ModalProps {
  title: string;
  subtitle?: string;
  icon?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  onClose: () => void;
  width?: number;
  label?: string;
  className?: string;
}

export function Modal({ title, subtitle, icon, children, footer, onClose, width, label, className }: ModalProps) {
  const ref = useRef<HTMLDivElement>(null);
  const idRef = useRef(Symbol('dialog'));
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    const id = idRef.current;
    openDialogs.push(id);
    // Where the focus was before the dialog existed, so closing it puts the user back
    // where they were rather than at the top of the document.
    const returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null;

    const onKey = (event: KeyboardEvent) => {
      if (openDialogs[openDialogs.length - 1] !== id) return; // not the dialog on top

      if (event.key === 'Escape') {
        event.stopPropagation();
        event.preventDefault();
        onCloseRef.current();
        return;
      }
      if (event.key !== 'Tab') return;

      const items = focusableIn(ref.current);
      if (!items.length) {
        event.preventDefault();
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      const active = document.activeElement as HTMLElement | null;
      const inside = Boolean(ref.current && active && ref.current.contains(active));
      if (event.shiftKey) {
        if (!inside || active === first) {
          event.preventDefault();
          last.focus();
        }
      } else if (!inside || active === last) {
        event.preventDefault();
        first.focus();
      }
    };

    document.addEventListener('keydown', onKey);
    const previous = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
    const items = focusableIn(ref.current);
    const target = items.find((element) => element.hasAttribute('data-autofocus')) ?? items[0];
    window.setTimeout(() => target?.focus(), 40);

    return () => {
      document.removeEventListener('keydown', onKey);
      const index = openDialogs.indexOf(id);
      if (index >= 0) openDialogs.splice(index, 1);
      // Only hand the focus back if the dialog still had it: a dialog that closed
      // because the user clicked elsewhere must not steal the focus back.
      const active = document.activeElement;
      const stillInside = !active || active === document.body || Boolean(ref.current?.contains(active));
      document.body.style.overflow = previous;
      if (returnTo && stillInside && document.contains(returnTo)) {
        returnTo.focus({ preventScroll: true });
      }
    };
  }, []);

  return (
    <div
      className="overlay"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        className={`modal${className ? ` ${className}` : ''}`}
        role="dialog"
        aria-modal="true"
        aria-label={label ?? title}
        ref={ref}
        style={width ? { width: `min(${width}px, 100%)` } : undefined}
      >
        <header className="modal-head">
          {icon ? <div className="modal-icon">{icon}</div> : null}
          <div style={{ minWidth: 0 }}>
            <h2>{title}</h2>
            {subtitle ? <p>{subtitle}</p> : null}
          </div>
          <button className="icon-btn" onClick={onClose} aria-label="Close" type="button">
            <X size={17} />
          </button>
        </header>
        <div className="modal-body">{children}</div>
        {footer ? <footer className="modal-foot">{footer}</footer> : null}
      </div>
    </div>
  );
}

import { useRef, type ReactNode } from 'react';
import { X } from './Icons';
import { useDialogFocus } from '../dialog';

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
  // Trapping, Escape and handing the focus back are the dialog contract in `../dialog`, shared with
  // the command palette. `onClose` is re-read on every render, so the hook can register once.
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  useDialogFocus({ ref, onClose: () => onCloseRef.current() });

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

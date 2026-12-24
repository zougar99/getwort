import { useApp, dismissToast } from '../store';
import { Alert, Check, X, Sparkle } from './Icons';

export function Toasts() {
  const { toasts } = useApp();
  if (toasts.length === 0) return null;
  return (
    <div className="toast-host" role="status" aria-live="polite">
      {toasts.map((toast) => (
        <div className="toast" key={toast.id} data-level={toast.level}>
          {toast.level === 'success' ? <Check size={16} /> : toast.level === 'error' ? <Alert size={16} /> : <Sparkle size={16} />}
          <span>{toast.message}</span>
          {(toast.actions ?? (toast.action ? [toast.action] : [])).map((action) => (
            <button
              className="toast-action"
              key={action.label}
              onClick={() => {
                action.run();
                dismissToast(toast.id);
              }}
              type="button"
            >
              {action.label}
            </button>
          ))}
          <button className="toast-close" onClick={() => dismissToast(toast.id)} aria-label="Dismiss" type="button">
            <X size={13} />
          </button>
        </div>
      ))}
    </div>
  );
}

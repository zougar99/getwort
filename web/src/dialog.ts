import { useEffect, type RefObject } from 'react';

/**
 * Every dialog that is open, newest last.
 *
 * A dialog used to close on Escape by listening on `document`, which meant two open dialogs both
 * closed on one key press — the folder picker inside "add a download" and the dialog that opened it.
 * The last one pushed is the only one allowed to answer, so Escape closes the dialog the user is
 * looking at and nothing else.
 */
const openDialogs: symbol[] = [];

/**
 * What Tab may reach inside a dialog, in document order.
 *
 * `offsetParent` is not used: jsdom (and any element inside a `position: fixed` overlay) reports null
 * for it, so filtering on it would empty the list in the test and in some real layouts. Disabled
 * controls and anything marked `aria-hidden` are skipped, which is the set the browser skips too.
 */
export function focusableIn(root: HTMLElement | null): HTMLElement[] {
  if (!root) return [];
  const selector = 'a[href], button, input, select, textarea, [tabindex]:not([tabindex="-1"])';
  return [...root.querySelectorAll<HTMLElement>(selector)].filter(
    (element) =>
      !(element as HTMLButtonElement).disabled &&
      element.getAttribute('aria-hidden') !== 'true' &&
      element.tabIndex !== -1,
  );
}

interface DialogFocusOptions {
  /** The element that is `role="dialog"`; everything Tab may reach lives inside it. */
  ref: RefObject<HTMLElement | null>;
  onClose: () => void;
  /** Stop the page behind from scrolling while the dialog is up. */
  lockScroll?: boolean;
}

/**
 * The keyboard contract every modal in this app shares: focus moves in, Tab cycles inside, only the
 * topmost dialog answers Escape, and the focus goes back where it came from.
 *
 * It lives here rather than inside `Modal` because the command palette is also a modal —
 * `role="dialog" aria-modal="true"` — and it used to be an imitation: it took the focus, but Tab left
 * it and nothing came back. Two implementations of one contract is how they drift.
 */
export function useDialogFocus({ ref, onClose, lockScroll = true }: DialogFocusOptions) {
  useEffect(() => {
    const id = Symbol('dialog');
    openDialogs.push(id);
    // Where the focus was before the dialog existed, so closing it puts the user back there rather
    // than at the top of the document.
    const returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null;

    const onKey = (event: KeyboardEvent) => {
      if (openDialogs[openDialogs.length - 1] !== id) return; // not the dialog on top

      if (event.key === 'Escape') {
        event.stopPropagation();
        event.preventDefault();
        onClose();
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
    if (lockScroll) document.body.style.overflow = 'hidden';

    // The first control marked `data-autofocus` wins: a dialog whose text is the point (the palette,
    // a rename field) says so, instead of relying on its being first in document order.
    const items = focusableIn(ref.current);
    const target = items.find((element) => element.hasAttribute('data-autofocus')) ?? items[0];
    const timer = window.setTimeout(() => target?.focus(), 40);

    return () => {
      window.clearTimeout(timer);
      document.removeEventListener('keydown', onKey);
      const index = openDialogs.indexOf(id);
      if (index >= 0) openDialogs.splice(index, 1);
      if (lockScroll) document.body.style.overflow = previous;
      // Only hand the focus back if the dialog still had it: a dialog that closed because the user
      // clicked elsewhere must not steal the focus back.
      const active = document.activeElement;
      const stillInside =
        !active || active === document.body || Boolean(ref.current?.contains(active));
      if (returnTo && stillInside && document.contains(returnTo)) {
        returnTo.focus({ preventScroll: true });
      }
    };
    // Registered once per mount: `onClose` is read through the ref the caller keeps current, and
    // `ref` is a stable object.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
}

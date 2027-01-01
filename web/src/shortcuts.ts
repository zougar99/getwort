/**
 * Every keyboard shortcut the app honours, in one table.
 *
 * Why a table and not two lists: the settings page used to print its own array
 * of shortcuts beside a key handler written separately, and the two had already
 * drifted — ⌘K opened the command palette and nothing said so. Here the settings
 * page renders `BINDINGS`, and `HANDLERS` in `App.tsx` is typed as a
 * `Record<ActionId, () => void>`, so a binding whose action has no handler does
 * not compile. `tsc` is run by the local build and by CI, which makes the drift a
 * type error rather than a documentation bug.
 */

export type ActionId = 'new' | 'palette' | 'search' | 'select-all' | 'escape';

export interface Binding {
  action: ActionId;
  /** Compared against `event.key`, lower-cased. */
  key: string;
  /** Whether Ctrl (⌘ on macOS) has to be held. */
  mod: boolean;
  /** i18n key of what the shortcut does. */
  label: string;
  /**
   * Answer it even while the focus is in a text field.
   *
   * The split is deliberate. Ctrl+N and Ctrl+K are global commands — they open a surface that then
   * takes the keyboard, so refusing them mid-typing would just look broken. Ctrl+A and the bare `/`
   * must not: inside a field they belong to the field (select the address you are typing, type a
   * slash in a URL), and taking them would make the field unusable. Escape is always answered.
   */
  whileTyping: boolean;
}

/** Shortcuts the window listens for, in the order they are shown. */
export const BINDINGS: Binding[] = [
  { action: 'new', key: 'n', mod: true, label: 'shortcut.new', whileTyping: true },
  { action: 'palette', key: 'k', mod: true, label: 'shortcut.palette', whileTyping: true },
  { action: 'search', key: 'f', mod: true, label: 'shortcut.search', whileTyping: true },
  { action: 'search', key: '/', mod: false, label: 'shortcut.search', whileTyping: false },
  { action: 'select-all', key: 'a', mod: true, label: 'shortcut.selectAll', whileTyping: false },
  { action: 'escape', key: 'escape', mod: false, label: 'shortcut.escape', whileTyping: true },
];

/**
 * Shortcuts that belong to a component rather than to the window: the add-download
 * dialog submits on ⌘⏎ and a finished row opens its file on `o`. They are listed
 * here so the settings page shows one complete list, but the window must not
 * answer them — the dialog and the row do.
 */
export const SCOPED_BINDINGS: { keys: string; label: string }[] = [
  { keys: 'Ctrl + Enter', label: 'shortcut.submit' },
  { keys: 'o', label: 'shortcut.open' },
  { keys: 'x', label: 'shortcut.tick' },
];

/** Ctrl, or ⌘ on a Mac. */
export function isMac(): boolean {
  return typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
}

/** `Ctrl + N`, or `⌘ + N` where that is what the keyboard says. */
export function keyLabel(binding: Binding): string {
  const key = binding.key === 'escape' ? 'Esc' : binding.key.toUpperCase();
  if (!binding.mod) return binding.key === '/' ? '/' : key;
  return `${isMac() ? '⌘' : 'Ctrl'} + ${key}`;
}

/**
 * Does this key event match the binding?
 *
 * Alt is refused outright: `Alt+F` belongs to the menu bar on Windows and Linux,
 * and pasting a URL with ⌥ held would otherwise open the add dialog.
 */
export function matches(event: KeyboardEvent, binding: Binding): boolean {
  if (event.altKey) return false;
  const mod = event.ctrlKey || event.metaKey;
  if (mod !== binding.mod) return false;
  return event.key.toLowerCase() === binding.key;
}

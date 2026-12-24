/**
 * "Watch the clipboard for links".
 *
 * A page can read the clipboard only while it is focused, and this window is
 * focused only when it is in front. So this is a foreground watcher — not the
 * background one a native app has, which is why the settings row says so instead
 * of promising more than the webview can do.
 */

/** One http(s) link and nothing else: a copied paragraph is not a download. */
const LINK_ONLY = /^https?:\/\/[^\s]+$/i;

/** How often to look. Slow enough to be cheap, fast enough to feel automatic. */
const POLL_MS = 1500;

export function startClipboardWatch(onLink: (url: string) => void): () => void {
  let last = '';
  let stopped = false;

  const read = async () => {
    if (stopped || !document.hasFocus()) return;
    const clipboard = navigator.clipboard;
    if (!clipboard || typeof clipboard.readText !== 'function') return;
    try {
      const text = (await clipboard.readText()).trim();
      // The same link copied twice is the same link, not two downloads.
      if (!text || text === last) return;
      last = text;
      if (LINK_ONLY.test(text)) onLink(text);
    } catch {
      // Permission refused, or focus moved between hasFocus() and readText().
      // Either way the next tick simply tries again.
    }
  };

  const timer = window.setInterval(() => void read(), POLL_MS);
  return () => {
    stopped = true;
    window.clearInterval(timer);
  };
}

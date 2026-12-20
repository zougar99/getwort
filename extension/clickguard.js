// Content script: stop a download click before the browser starts the download.
//
// This is the fastest and safest capture path — nothing is written, nothing has
// to be cancelled. The engine is asked first; if it declines or is not running,
// the click is replayed as a normal navigation so the browser saves the file
// (fail open, never lose a download to a closed app).
(() => {
  if (window.__getwortClickGuard) return;
  window.__getwortClickGuard = true;

  const FILE_PATTERN =
    /\.(zip|rar|7z|tar|gz|bz2|xz|zst|iso|img|exe|msi|msix|dmg|pkg|deb|rpm|apk|jar|bin|torrent|pdf|epub|mobi|docx?|xlsx?|pptx?|odt|ods|mp3|m4a|flac|wav|ogg|opus|mp4|mkv|avi|mov|webm|m4v|m3u8|ts|csv|json|xml|srt)([?#].*)?$/i;

  // Held modifier = "let the browser do it", the same escape hatch a native
  // bridge offers: Alt / Ctrl / Shift / Cmd clicks are never intercepted.
  const BYPASS_MS = 1500;
  let bypassUntil = 0;

  function anchorFrom(event) {
    for (const node of event.composedPath()) {
      if (node instanceof HTMLAnchorElement && node.href) return node;
    }
    return null;
  }

  function replay(url) {
    bypassUntil = Date.now() + BYPASS_MS;
    try {
      const anchor = document.createElement('a');
      anchor.href = url;
      anchor.rel = 'noreferrer';
      anchor.style.display = 'none';
      document.documentElement.append(anchor);
      anchor.click();
      anchor.remove();
    } catch {
      window.location.href = url;
    }
  }

  document.addEventListener(
    'click',
    (event) => {
      if (event.defaultPrevented || event.button !== 0) return;
      if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      if (Date.now() < bypassUntil) return;

      const anchor = anchorFrom(event);
      if (!anchor) return;
      const url = anchor.href;
      if (!/^https?:/i.test(url)) return;
      if (anchor.target && !['_self', '_top', '_parent', ''].includes(anchor.target)) return;
      if (anchor.hasAttribute('download') === false && !FILE_PATTERN.test(url)) return;

      const filename = (anchor.getAttribute('download') || '').trim() || undefined;
      event.preventDefault();
      event.stopPropagation();

      try {
        chrome.runtime.sendMessage({ type: 'takeover-click', url, filename }, (reply) => {
          if (reply && reply.accepted) return;
          replay(url);
        });
      } catch {
        replay(url);
      }
    },
    true,
  );
})();

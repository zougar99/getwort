// Floating "Download with GetWort" button, only on pages that actually show a
// video/audio element. Injected everywhere, but it stays out of the way unless
// the user enabled it and the page has something worth downloading.
(async () => {
  const settings = await chrome.storage.local.get({ mediaButton: true, blockedSites: '' });
  if (!settings.mediaButton) return;

  const host = location.hostname;
  const blocked = String(settings.blockedSites || '')
    .split(/[\s,]+/)
    .filter(Boolean)
    .some((entry) => host.includes(entry.toLowerCase()));
  if (blocked) return;

  const media = pickMedia();
  if (!media) return;
  if (document.getElementById('getwort-media-host')) return;

  const host_el = document.createElement('div');
  host_el.id = 'getwort-media-host';
  const shadow = host_el.attachShadow({ mode: 'open' });

  const style = document.createElement('style');
  style.textContent = `
    :host { all: initial; }
    .pill {
      position: fixed; inset-block-end: 20px; inset-inline-end: 20px; z-index: 2147483647;
      display: inline-flex; align-items: center; gap: 8px;
      padding: 9px 14px 9px 10px; border-radius: 99px; border: 1px solid rgba(139,92,246,.55);
      background: linear-gradient(180deg, #1c1730, #14101f); color: #f2f2f7;
      font: 600 12.5px/1 -apple-system, "Segoe UI", Roboto, sans-serif; cursor: pointer;
      box-shadow: 0 12px 32px rgba(0,0,0,.45); opacity: .85; transition: opacity .15s, transform .15s;
    }
    .pill:hover { opacity: 1; transform: translateY(-1px); }
    .pill.done { border-color: rgba(52,211,153,.6); }
    .dot { width: 18px; height: 18px; border-radius: 6px; display: grid; place-items: center;
      background: linear-gradient(180deg, #9a6bff, #7c3aed); color: #fff; font-size: 11px; }
  `;

  const button = document.createElement('button');
  button.className = 'pill';
  button.type = 'button';
  button.title = media.url;

  const mark = document.createElement('span');
  mark.className = 'dot';
  const text = document.createElement('span');
  // textContent, never innerHTML: the label comes from the page and the error
  // from the engine, and neither may be able to inject markup here.
  const setPill = (symbol, label) => {
    mark.textContent = symbol;
    text.textContent = label;
    button.replaceChildren(mark, text);
  };

  setPill('↓', `GetWort \u00b7 ${media.label}`);
  button.addEventListener('click', () => {
    setPill('\u2026', 'sending\u2026');
    chrome.runtime.sendMessage({ type: 'add', url: media.url }, (response) => {
      if (response && response.ok) {
        button.classList.add('done');
        setPill('\u2713', 'sent to GetWort');
        window.setTimeout(() => host_el.remove(), 4000);
      } else {
        setPill('!', (response && response.error) || 'engine offline');
      }
    });
  });

  shadow.append(style, button);
  document.documentElement.append(host_el);

  function pickMedia() {
    const element = [...document.querySelectorAll('video, audio')].find(
      (item) => item.currentSrc || item.src,
    );
    if (element) {
      return { url: element.currentSrc || element.src, label: element.tagName.toLowerCase() };
    }
    const source = document.querySelector('source[src]');
    if (source) return { url: source.src, label: 'media' };
    const link = [...document.querySelectorAll('a[href]')].find((anchor) =>
      /\.(mp4|webm|mkv|m4v|m3u8|mp3|flac|wav|zip|7z|pdf|iso)([?#]|$)/i.test(anchor.href),
    );
    if (link) return { url: link.href, label: 'file' };
    return null;
  }
})();

// Floating "Download with GetWort" pill, over the video you are pointing at.
//
// Prism puts a button over the player it found; this does the same, with the
// constraints that page authors actually care about: it never covers the
// controls, it never appears for a decorative loop, it follows scroll, resize and
// the player's own size changes, and it disappears in fullscreen (where the page
// is not the one drawing the UI any more).
//
// Injected everywhere, but it stays silent unless the user enabled it and the
// page really has something to download.
(async () => {
  const settings = await chrome.storage.local.get({
    mediaButton: true,
    blockedSites: '',
    smallButton: false,
    movableButton: false,
    qualitySites: 'youtube.com, youtu.be, youtube-nocookie.com',
    buttonPositions: {},
  });
  if (!settings.mediaButton) return;

  const host = location.hostname;
  const blocked = String(settings.blockedSites || '')
    .split(/[\s,]+/)
    .filter(Boolean)
    .some((entry) => host.includes(entry.toLowerCase()));
  if (blocked) return;

  const small = Boolean(settings.smallButton);
  const movable = Boolean(settings.movableButton);
  const qualityHosts = String(settings.qualitySites || '')
    .split(/[\s,]+/)
    .map((entry) => entry.trim().toLowerCase())
    .filter(Boolean);
  /** Sites where a click asks which stream, instead of guessing. */
  const asksQuality = qualityHosts.some((entry) => host === entry || host.endsWith(`.${entry}`));

  /** A spot the user dragged the pill to, per site. Prism keeps the same map. */
  const POSITIONS_KEY = 'buttonPositions';
  const MAX_SITES = 100;
  let spots = { ...(settings.buttonPositions || {}) };
  let draggedFrom = null;
  let dragEnded = 0;

  /** Below this a `<video>` is an icon, an ad pixel or a background loop. */
  const MIN_WIDTH = 200;
  const MIN_HEIGHT = 120;

  /** Elements the user hid for this page load. */
  const dismissed = new WeakSet();
  let hostElement = null;
  let pill = null;
  let text = null;
  let mark = null;
  let current = null;
  let hideTimer = 0;
  let chooser = null;
  let sniffedCount = 0;

  // The sniffer tells the tab when its stream count changes. Until it says
  // otherwise there is nothing but the element's own `src` — which for an HLS
  // player is a `blob:` URL that names nothing the engine could fetch.
  try {
    chrome.runtime.onMessage.addListener((message) => {
      if (message && message.type === 'getwort-media-count') {
        sniffedCount = Number(message.count) || 0;
      }
    });
  } catch {
    /* an older browser without runtime messaging in this world */
  }

  function isDismissed(element) {
    return dismissed.has(element);
  }

  /** A small, muted, looping, autoplaying video is page furniture, not content. */
  function isFurniture(element) {
    const box = element.getBoundingClientRect();
    if (box.width < MIN_WIDTH || box.height < MIN_HEIGHT) return true;
    if (element.muted && element.loop && element.autoplay) return true;
    return false;
  }

  function sourceOf(element) {
    if (!element) return '';
    const direct = element.currentSrc || element.src;
    if (direct && /^https?:/i.test(direct)) return direct;
    const child = element.querySelector && element.querySelector('source[src]');
    if (child && /^https?:/i.test(child.src)) return child.src;
    const childSource = child ? child.getAttribute('src') : '';
    return childSource && /^https?:/i.test(childSource) ? childSource : '';
  }

  function build() {
    const element = document.createElement('div');
    element.id = 'getwort-media-host';
    const shadow = element.attachShadow({ mode: 'open' });
    const style = document.createElement('style');
    style.textContent = `
      :host { all: initial; }
      .pill {
        position: fixed; z-index: 2147483647;
        display: inline-flex; align-items: center; gap: 8px;
        padding: 8px 10px 8px 8px; border-radius: 99px;
        border: 1px solid rgba(139,92,246,.55);
        background: linear-gradient(180deg, #1c1730, #14101f); color: #f2f2f7;
        font: 600 12.5px/1 -apple-system, "Segoe UI", Roboto, sans-serif; cursor: pointer;
        box-shadow: 0 12px 32px rgba(0,0,0,.45); opacity: .92;
        transition: opacity .15s, transform .15s;
      }
      .pill:hover { opacity: 1; transform: translateY(-1px); }
      .pill.done { border-color: rgba(52,211,153,.6); }
      .dot { width: 18px; height: 18px; border-radius: 6px; display: grid; place-items: center;
        background: linear-gradient(180deg, #9a6bff, #7c3aed); color: #fff; font-size: 11px; }
      .close { all: unset; cursor: pointer; color: #9a9ab0; font: 600 13px/1 sans-serif; padding: 0 3px; }
      .close:hover { color: #f2f2f7; }
      .pill.small { padding: 5px 6px; gap: 0; }
      .pill.small .close { display: none; }
      .pill.small .dot { width: 16px; height: 16px; font-size: 10px; }
      .pill.dragging { cursor: grabbing; }
      .panel {
        position: fixed; z-index: 2147483647; width: 300px; overflow: auto;
        border-radius: 14px; border: 1px solid rgba(139,92,246,.45);
        background: linear-gradient(180deg, #1c1730, #14101f); color: #f2f2f7;
        font: 500 12.5px/1.35 -apple-system, "Segoe UI", Roboto, sans-serif;
        box-shadow: 0 18px 48px rgba(0,0,0,.55); padding: 6px;
      }
      .panel-head { padding: 6px 8px 8px; color: #9a9ab0; font-weight: 600; }
      .row {
        all: unset; display: block; padding: 8px; border-radius: 9px; cursor: pointer;
        color: #f2f2f7; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
      }
      .row:hover { background: rgba(139,92,246,.22); }
      .row[disabled] { opacity: .6; cursor: default; }
      .row.subtle { color: #9a9ab0; }
    `;
    const button = document.createElement('button');
    button.className = small ? 'pill small' : 'pill';
    button.type = 'button';
    mark = document.createElement('span');
    mark.className = 'dot';
    text = document.createElement('span');
    const close = document.createElement('button');
    close.className = 'close';
    close.type = 'button';
    close.textContent = '\u00d7';
    close.title = 'Hide for this page';
    close.addEventListener('click', (event) => {
      event.stopPropagation();
      if (current) dismissed.add(current);
      hide();
    });

    // textContent, never innerHTML: the label comes from the page and the error
    // from the engine, and neither may be able to inject markup here.
    pill = button;
    setPill('\u2193', 'GetWort');
    button.append(mark, text, close);
    shadow.append(style, button);
    return element;
  }

  function setPill(symbol, label) {
    if (!mark || !text) return;
    mark.textContent = symbol;
    // The small variant is the icon alone: the point of it is to cover less.
    text.textContent = small ? '' : label;
    text.hidden = small;
  }

  function hide() {
    window.clearTimeout(hideTimer);
    if (hostElement && hostElement.parentNode) hostElement.remove();
    hostElement = null;
    pill = null;
    current = null;
    // The panel lives in the same host element; dropping the reference keeps a
    // later click from being swallowed by a chooser that no longer exists.
    chooser = null;
  }

  /** Put the pill just above the player's top-right corner, inside the viewport. */
  function place(video) {
    if (!hostElement || !pill || !video) return;
    const saved = movable ? spots[host] : null;
    if (saved) {
      // A spot the user chose outranks the corner we would pick: it is the
      // whole reason the option exists.
      pill.style.left = `${Math.round(Math.max(8, Math.min(saved.x, window.innerWidth - (pill.offsetWidth || 120) - 8)))}px`;
      pill.style.top = `${Math.round(Math.max(8, Math.min(saved.y, window.innerHeight - (pill.offsetHeight || 34) - 8)))}px`;
      return;
    }
    const box = video.getBoundingClientRect();
    if (box.width < MIN_WIDTH || box.height < MIN_HEIGHT) {
      hide();
      return;
    }
    const width = pill.offsetWidth || 120;
    const height = pill.offsetHeight || 34;
    const left = Math.min(Math.max(8, box.right - width - 8), window.innerWidth - width - 8);
    let top = box.top + 8;
    if (top < 8) top = Math.min(box.bottom - height - 8, window.innerHeight - height - 8);
    pill.style.left = `${Math.round(left)}px`;
    pill.style.top = `${Math.round(Math.max(8, top))}px`;
  }

  function saveSpot(x, y) {
    spots = { ...spots, [host]: { x, y } };
    // Bounded, like Prism's MAX_SITES: a per-site map that grows forever is a
    // storage leak with a friendly name.
    const entries = Object.entries(spots);
    if (entries.length > MAX_SITES) {
      spots = Object.fromEntries(entries.slice(entries.length - MAX_SITES));
    }
    try {
      chrome.storage.local.set({ [POSITIONS_KEY]: spots });
    } catch {
      /* storage full or unavailable: the drag still works for this page */
    }
  }

  function wireDrag() {
    if (!movable || !pill || !hostElement) return;
    pill.addEventListener('pointerdown', (event) => {
      if (event.button !== 0) return;
      draggedFrom = { x: event.clientX, y: event.clientY };
      pill.classList.add('dragging');
      pill.setPointerCapture(event.pointerId);
      event.stopPropagation();
    });
    pill.addEventListener('pointermove', (event) => {
      if (!draggedFrom) return;
      const left = event.clientX - 20;
      const top = event.clientY - 14;
      pill.style.left = `${Math.round(Math.max(4, left))}px`;
      pill.style.top = `${Math.round(Math.max(4, top))}px`;
    });
    pill.addEventListener('pointerup', (event) => {
      if (!draggedFrom) return;
      const moved =
        Math.abs(event.clientX - draggedFrom.x) + Math.abs(event.clientY - draggedFrom.y) > 4;
      draggedFrom = null;
      pill.classList.remove('dragging');
      if (!moved) return; // a click, not a drag
      saveSpot(
        Math.round(Math.max(4, event.clientX - 20)),
        Math.round(Math.max(4, event.clientY - 14)),
      );
      // A drag must not also queue a download.
      dragEnded = Date.now();
    });
  }

  function showFor(video) {
    if (!video || isDismissed(video) || isFurniture(video)) return;
    const url = sourceOf(video);
    if (!url) return;
    window.clearTimeout(hideTimer);
    if (!hostElement) {
      hostElement = build();
      document.documentElement.append(hostElement);
      wireDrag();
    }
    if (current !== video) {
      current = video;
      setPill('\u2193', `GetWort \u00b7 ${video.tagName.toLowerCase()}`);
    }
    pill.dataset.url = url;
    pill.title = url;
    place(video);
  }

  function onMove(event) {
    // Hovering the pill itself must not start the countdown that hides it.
    if (hostElement && event.composedPath && event.composedPath().includes(hostElement)) {
      window.clearTimeout(hideTimer);
      return;
    }
    const target = event.target;
    const video =
      target && target.closest
        ? target.closest('video')
        : null;
    if (video) {
      showFor(video);
      return;
    }
    // Not over a player: give the user a moment to reach the pill, then go.
    if (hostElement) {
      window.clearTimeout(hideTimer);
      hideTimer = window.setTimeout(hide, 900);
    }
  }

  document.addEventListener('pointermove', onMove, { passive: true, capture: true });
  document.addEventListener('pointerleave', () => {
    if (hostElement) hideTimer = window.setTimeout(hide, 600);
  });

  // A single-page app changes address without a load, so `tabs.onUpdated` never
  // fires and yesterday's stream list would sit under today's page. Polling the
  // address costs one string comparison every 1.5 s and needs no permission.
  let lastHref = location.href;
  window.setInterval(() => {
    if (location.href === lastHref) return;
    lastHref = location.href;
    sniffedCount = 0;
    hide();
    try {
      chrome.runtime.sendMessage({ type: 'location-changed' });
    } catch {
      /* the extension was reloaded under this page */
    }
  }, 1500);

  window.addEventListener('scroll', () => place(current), { passive: true, capture: true });
  window.addEventListener('resize', () => place(current), { passive: true });
  document.addEventListener('fullscreenchange', () => {
    if (document.fullscreenElement) hide();
  });

  // A player that changes size (theater mode, cinema mode, a sidebar) moves the
  // pill with it instead of leaving it over the wrong thing.
  if (typeof ResizeObserver === 'function') {
    const observer = new ResizeObserver(() => place(current));
    document.addEventListener(
      'loadeddata',
      (event) => {
        if (event.target && event.target.tagName === 'VIDEO') observer.observe(event.target);
      },
      true,
    );
  }

  /**
   * The streams the sniffer saw, as a list the user picks from.
   *
   * A page with a player usually has several: a 1080p and a 720p variant of the
   * same manifest, a separate audio track, a progressive fallback. The `<video>`
   * element names at most one of them — and often names a blob instead.
   */
  function hideChooser() {
    if (chooser && chooser.parentNode) chooser.remove();
    chooser = null;
  }

  function labelOf(entry) {
    const kind = entry.kind === 'dash' ? 'DASH' : entry.kind === 'hls' ? 'HLS' : 'file';
    const quality = entry.quality ? ` \u00b7 ${entry.quality}` : '';
    const size = entry.size ? ` \u00b7 ${formatSize(entry.size)}` : '';
    return `${kind}${quality}${size}`;
  }

  function formatSize(bytes) {
    const value = Number(bytes) || 0;
    if (value <= 0) return '';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    const index = Math.min(units.length - 1, Math.floor(Math.log(value) / Math.log(1024)));
    return `${(value / 1024 ** index).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
  }

  function showChooser(media) {
    hideChooser();
    window.clearTimeout(hideTimer);
    if (!hostElement) {
      hostElement = build();
      document.documentElement.append(hostElement);
    }
    const shadow = hostElement.shadowRoot;
    const panel = document.createElement('div');
    panel.className = 'panel';

    const head = document.createElement('div');
    head.className = 'panel-head';
    head.textContent = `Streams on this page \u00b7 ${media.length}`;
    panel.append(head);

    for (const entry of media.slice(0, 6)) {
      const row = document.createElement('button');
      row.type = 'button';
      row.className = 'row';
      // textContent throughout: a stream URL is page-controlled text.
      row.textContent = labelOf(entry);
      row.title = entry.url;
      row.addEventListener('click', (event) => {
        event.preventDefault();
        event.stopPropagation();
        sendStream(entry.url, row);
      });
      row.addEventListener('pointerenter', () => window.clearTimeout(hideTimer));
      panel.append(row);
    }

    const direct = current ? sourceOf(current) : '';
    if (direct && !/^blob:/i.test(direct)) {
      const fallback = document.createElement('button');
      fallback.type = 'button';
      fallback.className = 'row subtle';
      fallback.textContent = 'the video element\u2019s own source';
      fallback.title = direct;
      fallback.addEventListener('click', (event) => {
        event.preventDefault();
        event.stopPropagation();
        sendStream(direct, fallback);
      });
      panel.append(fallback);
    }

    panel.addEventListener('pointerenter', () => window.clearTimeout(hideTimer));
    panel.addEventListener('pointerleave', () => {
      hideTimer = window.setTimeout(hideChooser, 1200);
    });
    shadow.append(panel);

    // Anchor the panel under the pill, kept inside the viewport.
    const box = pill ? pill.getBoundingClientRect() : { right: 200, top: 100 };
    const width = 300;
    panel.style.left = `${Math.round(Math.min(Math.max(8, box.right - width), window.innerWidth - width - 8))}px`;
    const room = window.innerHeight - box.top - 16;
    panel.style.top = `${Math.round(box.top + 8)}px`;
    panel.style.maxHeight = `${Math.max(120, Math.min(320, room))}px`;
    chooser = panel;
  }

  function sendStream(url, row) {
    if (!url) return;
    row.disabled = true;
    row.textContent = 'sending\u2026';
    chrome.runtime.sendMessage({ type: 'download-media', url }, (response) => {
      if (response && response.ok) {
        row.textContent = '\u2713 sent to GetWort';
        hideChooser();
        setPill('\u2713', 'sent to GetWort');
        window.setTimeout(hide, 2000);
      } else {
        row.disabled = false;
        row.textContent = (response && response.error) || 'engine offline';
      }
    });
  }

  /** One click, one request; the engine either takes it or says why. */
  document.addEventListener(
    'click',
    (event) => {
      if (!pill || !hostElement) return;
      if (Date.now() - dragEnded < 300) return; // that click was the end of a drag
      const path = event.composedPath ? event.composedPath() : [];
      if (!path.includes(hostElement)) return;
      // The capture listener on `document` runs before the × button's own one, so
      // the dismissal has to be recognised here or it would queue a download.
      const onClose = path.some(
        (node) => node && node.nodeType === 1 && node.classList && node.classList.contains('close'),
      );
      if (onClose) return;
      event.preventDefault();
      event.stopPropagation();
      if (chooser) {
        hideChooser();
        return;
      }
      // With streams in hand, the click opens the list instead of guessing that
      // the element's `src` is the thing the user wants — but only on the sites
      // the user listed for it, as Prism's quality picker does.
      if (sniffedCount > 0 && asksQuality) {
        setPill('\u2026', 'looking\u2026');
        chrome.runtime.sendMessage({ type: 'tab-media' }, (answer) => {
          const media = (answer && answer.ok && answer.media) || [];
          if (media.length > 0) {
            setPill('\u2193', 'choose a stream');
            showChooser(media);
            return;
          }
          setPill('\u2193', `GetWort \u00b7 ${current ? current.tagName.toLowerCase() : 'media'}`);
          sendFromElement();
        });
        return;
      }
      sendFromElement();
    },
    true,
  );

  function sendFromElement() {
    const url = pill && pill.dataset.url;
    if (!url) return;
    if (/^blob:/i.test(url)) {
      // A MediaSource URL names nothing outside this page: say so instead of
      // sending a request that cannot work.
      setPill('!', 'stream not seen yet \u2014 use the popup');
      return;
    }
    setPill('\u2026', 'sending\u2026');
    chrome.runtime.sendMessage({ type: 'add', url }, (response) => {
        if (response && response.ok) {
          pill.classList.add('done');
          setPill('\u2713', 'sent to GetWort');
          window.setTimeout(hide, 2500);
        } else {
        setPill('!', (response && response.error) || 'engine offline');
      }
    });
  }
})();

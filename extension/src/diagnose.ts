// The first broken link in the chain, named.
//
// "It does not work" has five different causes and no user can tell them apart
// from the outside: the background script never started (the Chromium build was
// loaded into Firefox), site access was never granted, the app is closed, the
// app is closed to this extension (pairing), or capture is switched off. Each
// one looks identical — click a link, the browser saves the file, nothing else
// happens.
//
// So the order below is the order of the chain, and the answer is always the
// *first* thing that is broken, with the one action that fixes it. Pure: no
// browser API is touched here, which is why it can be tested in node.
//
// Loaded as a plain script by popup.html, welcome.html and the background page,
// so it defines a global instead of exporting.
(function (root) {
  'use strict';

  /**
   * @param {object} input
   * @param {boolean} input.background   did anything answer from the background at all?
   * @param {boolean|null} input.siteAccess  host permission granted (null: unknown browser)
   * @param {'ok'|'unpaired'|'missing'|'unknown'} input.engine
   * @param {boolean} input.takeover     is take-over switched on?
   * @param {boolean} input.holdToCapture  capture only while the bypass key is held?
   * @param {string} input.captureMode   'blocking' | 'onCreated' | 'none'
   */
  function diagnose(input) {
    const state = {
      background: true,
      siteAccess: true,
      engine: 'ok',
      takeover: true,
      holdToCapture: false,
      captureMode: 'blocking',
      ...(input || {}),
    };

    // 1. Nothing ran. Every other check is meaningless, and the usual reason is
    //    the one that cannot be seen: `background.service_worker` is Chromium's
    //    key, Firefox never runs it, and the add-on loads without an error.
    if (!state.background) {
      return {
        key: 'no-background',
        ok: false,
        title: 'this build’s background did not start',
        why: 'Firefox runs an event page, not a service worker. A manifest with background.service_worker loads but does nothing here.',
        fix: 'Load extension/dist/firefox instead (run ./build.sh once).',
        action: 'open-setup',
      };
    }

    // 2. The background is alive but cannot see the page: Firefox MV3 grants
    //    site access separately, and until then content scripts and webRequest
    //    are silent.
    if (state.siteAccess === false) {
      return {
        key: 'no-site-access',
        ok: false,
        title: 'site access not granted',
        why: 'Without it the extension sees no clicks and no responses, so there is nothing to intercept.',
        fix: 'Grant site access',
        action: 'grant',
      };
    }

    // 3. The app.
    if (state.engine === 'missing') {
      return {
        key: 'engine-missing',
        ok: false,
        title: 'the app is not answering',
        why: 'The extension asked the loopback engine and nothing replied.',
        fix: 'Open GetWort, then press Repair now in Settings → Browser integration.',
        action: 'open-app',
      };
    }
    if (state.engine === 'unpaired') {
      return {
        key: 'engine-unpaired',
        ok: false,
        title: 'the app does not know this extension',
        why: 'The engine answers 401 until the pairing code from Settings → Browser integration is entered.',
        fix: 'Pairing',
        action: 'open-options',
      };
    }

    // 4. Capture switched off, the key-only mode, or no hook at all.
    if (state.holdToCapture) {
      // The mode that looks exactly like a dead extension: every click without
      // the bypass key is handed to the browser on purpose, so nothing is ever
      // captured unless a person happens to hold Alt. It was on, and the only
      // place that said so was a line of small text in the popup.
      return {
        key: 'hold-to-capture',
        ok: false,
        title: 'capture only with the bypass key held',
        why: 'Clicks without that key go to the browser on purpose, so it looks like nothing is captured at all.',
        fix: 'Capture every download',
        action: 'unhold',
      };
    }
    if (!state.takeover) {
      return {
        key: 'takeover-off',
        ok: false,
        title: 'capture is off',
        why: 'Everything else is ready; the switch is down.',
        fix: 'Turn capture on',
        action: 'enable',
      };
    }
    if (state.captureMode === 'none') {
      return {
        key: 'no-hook',
        ok: false,
        title: 'this browser gave the extension no download hook',
        why: 'Neither downloads.onDeterminingFilename nor downloads.onCreated is available.',
        fix: 'Check the browser console for a permission error.',
        action: 'open-setup',
      };
    }

    return {
      key: 'ready',
      ok: true,
      title: 'ready — every download goes to the app',
      why: `Hooked through ${state.captureMode === 'blocking' ? 'the blocking webRequest listener' : 'downloads.onCreated'}.`,
      fix: '',
      action: '',
    };
  }

  /**
   * The engine's refusal, in a sentence that says whether it is a failure.
   *
   * "Could not add: Already in the list" is not an error at all — the row is
   * already there. Reading it as a failure sends people looking for a broken
   * integration that is in fact working, which is what happened.
   */
  function friendlyError(message) {
    const text = String(message == null ? '' : message).trim();
    if (!text) return 'the app did not answer — open it and try again';
    if (/already in the list/i.test(text)) {
      return 'already queued — the app has this link in its list already';
    }
    if (/only http/i.test(text)) {
      return 'that link is not http(s) — the engine downloads over HTTP and HTTPS only';
    }
    if (/\b401\b|unauthorized/i.test(text)) {
      return 'the app refused the token — pair again from Settings → Browser integration';
    }
    if (/engine offline|did not answer|failed to fetch|networkerror/i.test(text)) {
      return 'the app did not answer — open the checks page, line 3 says why';
    }
    return text;
  }

  root.GetwortDiagnose = diagnose;
  root.GetwortFriendlyError = friendlyError;
  if (typeof module !== 'undefined' && module.exports) module.exports = { diagnose, friendlyError };
})(typeof globalThis !== 'undefined' ? globalThis : this);

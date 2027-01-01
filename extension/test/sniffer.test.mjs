/**
 * Behaviour tests for the pure sniffer helpers in `extension/background.js`.
 *
 * `node --check` only proves the file parses. These assertions run the real
 * functions — extracted from the shipped file at run time, never copied — so a
 * change to `mediaIdentity` or `totalSizeOf` that breaks a case fails here.
 *
 * No browser, no engine. Run with: node extension/test/sniffer.test.mjs
 */
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
// The built service worker: one script, so the functions are all in one place no
// matter which module they came from. It is what a browser runs, and the build
// must have happened first (`npm test` does that).
const source = readFileSync(join(here, '..', 'dist', 'chrome', 'background.js'), 'utf8');

/** Slice a top-level `function name(...) { ... }` out of the file by brace count. */
function extractFunction(name) {
  const start = source.indexOf(`function ${name}(`);
  if (start < 0) throw new Error(`function ${name} not found`);
  let depth = 0;
  let seen = false;
  for (let i = source.indexOf('{', start); i < source.length; i += 1) {
    if (source[i] === '{') {
      depth += 1;
      seen = true;
    } else if (source[i] === '}') {
      depth -= 1;
      if (seen && depth === 0) return source.slice(start, i + 1);
    }
  }
  throw new Error(`function ${name} is not closed`);
}

/** Slice a top-level `const name = ...;` (single statement, next line starts with a non-space). */
function extractConst(name) {
  // esbuild emits `var` for a hoisted top-level `const`, and indents inside the
  // bundle's wrapper, so the anchor is the name rather than the keyword.
  const match = new RegExp(`^\\s*(?:const|var|let) ${name} = [^\\n]+;`, 'm').exec(source);
  if (!match) throw new Error(`const ${name} not found`);
  return match[0];
}

const names = ['mediaIdentity', 'totalSizeOf', 'qualityFromUrl', 'classifyDisconnect'];
const consts = ['MEDIA_EXTENSION', 'MEDIA_TYPE', 'MANIFEST_PATTERN'];

const body = [
  ...consts.map(extractConst),
  ...names.map(extractFunction),
  `return { ${[...names, ...consts].join(', ')} };`,
].join('\n');

const lib = new Function(body)();

let failed = 0;
let passed = 0;

function eq(actual, expected, label) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) {
    passed += 1;
    console.log(`PASS  ${label}`);
  } else {
    failed += 1;
    console.log(`FAIL  ${label}\n        expected ${JSON.stringify(expected)}\n        got      ${JSON.stringify(actual)}`);
  }
}

// --- mediaIdentity: one film fetched in ranges is one entry ---------------
eq(
  lib.mediaIdentity('https://cdn.example/film.mp4?range=0-1023#t=10'),
  'https://cdn.example/film.mp4',
  'identity drops the fragment and the byte-range parameter',
);
eq(
  lib.mediaIdentity('https://cdn.example/film.mp4?range=0-1023&rn=1&_=99'),
  'https://cdn.example/film.mp4',
  'identity drops rn and the cache-buster',
);
eq(
  lib.mediaIdentity('https://cdn.example/film.mp4?token=abc&range=0-1'),
  'https://cdn.example/film.mp4?token=abc',
  'identity keeps a parameter that identifies the film',
);
eq(
  lib.mediaIdentity('https://cdn.example/film.mp4?bytestart=0&byteend=1023'),
  'https://cdn.example/film.mp4',
  'identity drops bytestart/byteend',
);
eq(lib.mediaIdentity('not a url'), 'not a url', 'identity survives a malformed URL');

// --- totalSizeOf: the whole file, not the chunk ---------------------------
eq(lib.totalSizeOf('1024', 'bytes 0-1023/5242880'), 5242880, 'total comes from content-range, not content-length');
eq(lib.totalSizeOf('5242880', undefined), 5242880, 'plain content-length is the total when not ranged');
eq(lib.totalSizeOf(undefined, 'bytes 0-1023/*'), 0, 'an unknown total is 0, never NaN');
eq(lib.totalSizeOf(undefined, undefined), 0, 'nothing known is 0');
eq(lib.totalSizeOf('0', undefined), 0, 'a zero length is 0');

// --- qualityFromUrl -------------------------------------------------------
eq(lib.qualityFromUrl('https://cdn.example/1080p/index.m3u8'), '1080p', 'quality from a 1080p path');
eq(lib.qualityFromUrl('https://cdn.example/2160/clip.mp4'), '2160p', 'quality from a bare 2160 segment');
eq(lib.qualityFromUrl('https://cdn.example/4k/clip.mp4'), '4K', 'quality from a 4k directory');
eq(lib.qualityFromUrl('https://cdn.example/clip.mp4'), '', 'no quality when the URL says nothing');
eq(lib.qualityFromUrl('https://cdn.example/720p.mp4'), '720p', 'quality from the file name');

// --- classification patterns ---------------------------------------------
eq(lib.MEDIA_EXTENSION.test('https://cdn.example/film.mp4?token=1'), true, '.mp4 with a query is media');
eq(lib.MEDIA_EXTENSION.test('https://cdn.example/page.html'), false, '.html is not media');
eq(lib.MEDIA_EXTENSION.test('https://cdn.example/audio.m4a'), true, '.m4a is media');
eq(lib.MEDIA_TYPE.test('video/webm'), true, 'video/* is media');
eq(lib.MEDIA_TYPE.test('application/octet-stream'), false, 'octet-stream is not media by type');
eq(lib.MANIFEST_PATTERN.test('https://cdn.example/master.m3u8?x=1'), true, 'a manifest with a query is a manifest');

// --- classifyDisconnect: which fix does the popup offer -------------------
eq(
  lib.classifyDisconnect('Specified native messaging host not found.').state,
  'host_missing',
  'a missing native host is not "the app is off"',
);
eq(
  lib.classifyDisconnect('native host did not answer').state,
  'app_down',
  'a timeout is the app, not the host',
);
eq(
  lib.classifyDisconnect('401 unauthorized').state,
  'error',
  'an auth failure is the pairing',
);
eq(lib.classifyDisconnect('').state, 'unknown', 'nothing said yet is unknown');
eq(
  typeof lib.classifyDisconnect('anything at all').hint,
  'string',
  'every state comes with something to try',
);

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

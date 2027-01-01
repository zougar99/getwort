#!/usr/bin/env node
/**
 * Build the extension for both stores.
 *
 * Chrome/Edge take `background.service_worker` (MV3). Firefox does not implement
 * MV3 service workers — it runs an event page from `background.scripts` — and AMO
 * validation rejects the `service_worker` key outright. So each store gets its own
 * manifest, generated here from the one source of truth in `manifest.json`.
 *
 * Sources are TypeScript in `src/`, bundled with esbuild into `dist/<target>/`.
 * The service worker is bundled (it imports `src/lib/*`); the pages and content
 * scripts have no imports and are transpiled in place, which keeps their
 * top-level functions global as the HTML expects. Every output keeps the name the
 * HTML and the manifest already use, so nothing outside this script changes.
 *
 * Usage: node scripts/build.mjs [--no-zip]
 */
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync, copyFileSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import * as esbuild from 'esbuild';
import { zip } from './zip.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..');
const src = join(root, 'src');
const dist = join(root, 'dist');
const writeZips = !process.argv.includes('--no-zip');

const manifest = JSON.parse(readFileSync(join(root, 'manifest.json'), 'utf8'));
const version = manifest.version;

/** The scripts the manifests and the HTML load, by output name. */
const ENTRYPOINTS = [
  'background', // imports src/lib/* — bundled
  'popup',
  'options',
  'media',
  'clickguard',
  'ask',
  'welcome',
  'diagnose',
  'i18n',
];

const TARGETS = {
  chrome: { target: ['chrome116'], bundleBackground: true },
  firefox: { target: ['firefox128'], bundleBackground: true },
};

function chromeManifest() {
  const out = structuredClone(manifest);
  out.background = { service_worker: 'background.js' };
  // A stable Chromium extension id, the way Prism does it: the public half of a
  // key pair goes in the manifest, so reloading an unpacked build keeps its
  // identity and the native host's `allowed_origins` stays correct instead of
  // changing on every reload. Only the public half is here: no private key is in
  // this repository, and none is needed to load unpacked — Chrome derives the id
  // from this value alone.
  //
  //   chrome-extension://elejdlbdkkmokmoppaegakokkejkkgbb/
  out.key =
    'MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAt6Z1cvXtH6VFgTTj67YM7YkYnArcRhHYsDcmL7AV1MXqk8t50IvSUhIhFkqRNeAlDtexK+Hhbb9YqxEyOdYJdu9L0y53hjSTQz+EjVJbOyo73DeSI5B5HbjzFgWtMRRmLzVjk7gpc9DRPQNbUHkr3SPziczAp02zVDyZ9uVND6pOHc33PpiA7dQYyjIVCmO1IwvudjWmKdfRPQKEzURtuF9N5sWWS8shHv3yjKkLJHBvtlkjqOTnyZE/Iw3zNgltApGZlgbj4qcZdOwiqXxyQ/s59SOLaXGSlOQCywCmtS6y9QlbMyEQJ4paXWWaXNMlXAiuLgQgP48louU+3OBFGwIDAQAB';
  delete out.browser_specific_settings;
  return out;
}

function firefoxManifest() {
  const out = structuredClone(manifest);
  out.background = { scripts: ['background.js'] };
  // Firefox-only, exactly as Prism's build does it: the blocking form of
  // webRequest is what lets Firefox decide *before* a download starts instead of
  // cancelling one that already began.
  if (!out.permissions.includes('webRequestBlocking')) out.permissions = [...out.permissions, 'webRequestBlocking'];
  // Firefox MV3 does not grant host permissions at install: the user grants them,
  // and until they do, `webRequest` and the content scripts see nothing at all.
  // Declaring them optional is what lets the interface ask for them with a click.
  out.optional_host_permissions = ['<all_urls>'];
  // A stable gecko id: the native host's `allowed_extensions` names it, and a
  // temporary add-on has no identity of its own.
  out.browser_specific_settings = {
    gecko: {
      id: 'getwort@zougar99.github.io',
      strict_min_version: '128.0',
      // AMO now asks every add-on to declare this, and it is true: nothing leaves
      // the browser except the request to the app on this machine.
      data_collection_permissions: { required: ['none'] },
    },
  };
  return out;
}

/**
 * The failure this prevents is invisible: a Firefox build that still carries
 * `background.service_worker` loads happily and then does nothing at all — no
 * interception, no badge, no error. Fail the build instead of shipping it.
 */
function guardManifests(chrome, firefox) {
  const bad = [];
  if (!chrome.background?.service_worker) bad.push('chrome build has no background.service_worker');
  if (chrome.background?.scripts) bad.push('chrome build carries background.scripts');
  if (!Array.isArray(firefox.background?.scripts)) bad.push('firefox build has no background.scripts');
  if (firefox.background?.service_worker) {
    bad.push('firefox build carries background.service_worker — it would load and never run');
  }
  if (!firefox.permissions.includes('webRequestBlocking')) {
    bad.push('firefox build cannot block a request before it starts');
  }
  if (bad.length) {
    console.error(`manifest guard failed:\n  ${bad.join('\n  ')}`);
    process.exit(1);
  }
  console.log('manifests: chrome=service_worker, firefox=scripts+webRequestBlocking');
}

/** Every file in `dir`, recursively, as paths relative to `dir`. */
function walk(dir, base = dir) {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walk(full, base));
    else out.push(relative(base, full));
  }
  return out.sort();
}

function sha256(path) {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

rmSync(dist, { recursive: true, force: true });
mkdirSync(dist, { recursive: true });

const built = {};

for (const [name, options] of Object.entries(TARGETS)) {
  const outdir = join(dist, name);
  mkdirSync(join(outdir, 'icons'), { recursive: true });

  for (const entrypoint of ENTRYPOINTS) {
    const source = join(src, `${entrypoint}.ts`);
    const shared = {
      entryPoints: [source],
      outfile: join(outdir, `${entrypoint}.js`),
      target: options.target,
      charset: 'utf8',
      legalComments: 'none',
      logLevel: 'warning',
      // Firefox's background.scripts cannot be a module, and a content script
      // cannot either, so nothing here may rely on `import` surviving the build.
      format: 'iife',
    };
    if (entrypoint === 'background') {
      await esbuild.build({ ...shared, bundle: true });
    } else {
      // No imports: transpile in place and keep the top-level functions global,
      // which is how the HTML and the page-to-worker messages already use them.
      await esbuild.build({ ...shared, bundle: false, format: undefined });
    }
  }

  // Static assets: the pages and the icons.
  for (const file of readdirSync(src, { withFileTypes: true })) {
    if (file.isFile() && file.name.endsWith('.html')) {
      copyFileSync(join(src, file.name), join(outdir, file.name));
    }
  }
  for (const icon of readdirSync(join(src, 'icons'))) {
    copyFileSync(join(src, 'icons', icon), join(outdir, 'icons', icon));
  }

  const target = name === 'firefox' ? firefoxManifest() : chromeManifest();
  writeFileSync(join(outdir, 'manifest.json'), `${JSON.stringify(target, null, 2)}\n`);
  built[name] = target;
}

guardManifests(built.chrome, built.firefox);

if (!writeZips) {
  console.log('build output:', relative(process.cwd(), dist) || '.');
  process.exit(0);
}

// ---------------------------------------------------------------------------- zip
// Same bytes for the same tree: the archive writer in `zip.mjs` sorts entries and
// pins every timestamp, so a published SHA-256 proves what was shipped.
const sums = [];
for (const name of Object.keys(TARGETS)) {
  const folder = join(dist, name);
  const entries = walk(folder).map((file) => ({
    path: file.split('\\').join('/'),
    data: readFileSync(join(folder, file)),
  }));
  const archive = join(dist, `GetWort-${version}-${name}.zip`);
  writeFileSync(archive, zip(entries));
  sums.push(`${sha256(archive)}  ${relative(root, archive)}`);
  console.log(`${relative(root, archive)}  ${readFileSync(archive).length} bytes  ${entries.length} files`);
}
writeFileSync(join(dist, 'SHA256SUMS.txt'), `${sums.join('\n')}\n`);
console.log(sums.join('\n'));

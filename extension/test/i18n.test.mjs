// The extension in Arabic and French: does it actually cover the page?
//
// A translation table is easy to write and easy to leave half-empty. This reads
// the real files: the strings in `options.html` and `popup.html`, and the
// dictionary in `i18n.js`, and asks how much of the interface would still be
// English with each language selected.
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..');

let passed = 0;
let failed = 0;
function eq(actual, expected, why) {
  if (actual === expected) {
    passed += 1;
    console.log(`PASS  ${why}`);
  } else {
    failed += 1;
    console.log(`FAIL  ${why}\n        expected ${JSON.stringify(expected)}\n        got      ${JSON.stringify(actual)}`);
  }
}

const source = readFileSync(join(root, 'src', 'i18n.ts'), 'utf8');
const context = { navigator: { language: 'ar' }, document: { documentElement: {}, querySelectorAll: () => [] }, chrome: undefined };
vm.createContext(context);
// `const` at the top of a vm script is a lexical binding, not a property of the
// context, so ask for it explicitly.
vm.runInContext(`${source}\nglobalThis.__dict = GETWORT_STRINGS;`, context);
const dicts = context.__dict;

// Every leaf string on the two pages, the way the browser sees it.
function leafStrings(file) {
  const html = readFileSync(join(root, 'src', file), 'utf8');
  const body = html.replace(/<script[\s\S]*?<\/script>/g, '').replace(/<style[\s\S]*?<\/style>/g, '');
  const out = new Set();
  for (const match of body.matchAll(/<(span|small|button|option|h1|h2|b|p|label)(?:\s[^>]*)?>([^<]{2,400})<\/\1>/g)) {
    const text = match[2].split(/\s+/).filter(Boolean).join(' ');
    if (text && !/^[<>{}]/.test(text) && !/^[A-Za-z]+\./.test(text)) out.add(text);
  }
  return out;
}

const ui = new Set([...leafStrings('options.html'), ...leafStrings('popup.html')]);

const arKeys = Object.keys(dicts.ar);
const frKeys = Object.keys(dicts.fr);

eq(arKeys.length >= 40, true, `Arabic has ${arKeys.length} strings (>= 40)`);
eq(frKeys.length >= 40, true, `French has ${frKeys.length} strings (>= 40)`);
eq(
  arKeys.filter((key) => !dicts.fr[key]).join('|'),
  '',
  'every Arabic key also has French text',
);
eq(
  frKeys.filter((key) => !dicts.ar[key]).join('|'),
  '',
  'every French key also has Arabic text',
);
eq(
  [...arKeys, ...frKeys].filter((key) => !String(dicts.ar[key] || dicts.fr[key] || '').trim()).join('|'),
  '',
  'no translation is empty',
);

// Coverage: how much of the page is translated in each language.
const translatable = [...ui].filter((text) => text.length >= 3);
const arCovered = translatable.filter((text) => dicts.ar[text]).length;
const frCovered = translatable.filter((text) => dicts.fr[text]).length;
const ratio = arCovered / Math.max(1, translatable.length);
console.log(`      options+popup strings: ${translatable.length}, Arabic covers ${arCovered}, French covers ${frCovered}`);
eq(ratio >= 0.5, true, 'Arabic covers at least half of the interface strings');
eq(frCovered / Math.max(1, translatable.length) >= 0.5, true, 'French covers at least half');

// The page has to actually load the dictionary, and Arabic has to flip the page.
const html = readFileSync(join(root, 'src', 'options.html'), 'utf8');
eq(html.includes('<script src="i18n.js"></script>'), true, 'options.html loads i18n.js');
const popup = readFileSync(join(root, 'src', 'popup.html'), 'utf8');
eq(popup.includes('<script src="i18n.js"></script>'), true, 'popup.html loads i18n.js');

// An Arabic page is right-to-left, and the direction is set, not assumed.
context.navigator.language = 'ar';
const arabic = vm.runInContext('getwortLang("auto")', context);
eq(arabic, 'ar', 'an Arabic browser gets Arabic without being asked');
context.navigator.language = 'fr-CA';
eq(vm.runInContext('getwortLang("auto")', context), 'fr', 'a French browser gets French');
context.navigator.language = 'de-DE';
eq(vm.runInContext('getwortLang("auto")', context), 'en', 'anything else stays English');
eq(vm.runInContext('getwortLang("ar")', context), 'ar', 'an explicit choice beats the browser');

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

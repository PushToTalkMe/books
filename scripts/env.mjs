// Finds the tools on this computer and writes their locations into .env (next to package.json), which the build
// scripts (npm run tauri, android:*, release) and the app started from them read. Keys this script does not manage
// and comments in .env are kept; a key whose tool is not found keeps its old value.
//
// Usage:
//   npm run env            — write .env
//   npm run env -- --print — only show what would be written
//
// Variables:
//   JAVA_HOME               JDK for Android builds (Gradle)
//   ANDROID_HOME            Android SDK
//   NDK_HOME                Android NDK (Tauri compiles the Rust part with it)
//   FOLIO_CALIBRE_DIR       calibre's folder with ebook-convert and calibre-debug (KFX)
//   FOLIO_KINDLE_PREVIEWER  Kindle Previewer 3, which the KFX Output plugin drives
//   FOLIO_PDFIUM            pdfium.dll for the PDF tests (cargo test)
import fs from 'node:fs';
import { pathToFileURL } from 'node:url';
import path from 'node:path';
import { ENV_FILE, formatEnvLine, readEnv } from './dotenv.mjs';
import { findAndroidSdk, findCalibre, findJava, findKindlePreviewer, findNdk, findPdfium } from './tools.mjs';

const MANAGED = [
  ['JAVA_HOME', 'JDK for Android builds'],
  ['ANDROID_HOME', 'Android SDK'],
  ['NDK_HOME', 'Android NDK'],
  ['FOLIO_CALIBRE_DIR', 'calibre (KFX)'],
  ['FOLIO_KINDLE_PREVIEWER', 'Kindle Previewer 3 (KFX Output)'],
  ['FOLIO_PDFIUM', 'PDFium for the PDF tests'],
];

/** What the tools on this computer give, with the current .env (and environment) as hints. */
export function detect() {
  const hints = { ...process.env, ...readEnv() };
  const sdk = findAndroidSdk(hints);
  return {
    JAVA_HOME: findJava(hints),
    ANDROID_HOME: sdk,
    NDK_HOME: findNdk(sdk, hints),
    FOLIO_CALIBRE_DIR: findCalibre(hints),
    FOLIO_KINDLE_PREVIEWER: findKindlePreviewer(hints),
    FOLIO_PDFIUM: findPdfium(),
  };
}

/** Writes the found values into .env, keeping everything else in it. Returns the values written. */
export function writeEnv(found = detect(), file = ENV_FILE) {
  const lines = fs.existsSync(file) ? fs.readFileSync(file, 'utf8').split(/\r?\n/) : [];
  const done = new Set();
  const out = lines.map((line) => {
    const m = /^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=/.exec(line);
    if (!m || !found[m[1]]) return line;
    done.add(m[1]);
    return formatEnvLine(m[1], found[m[1]]);
  });
  const missing = MANAGED.filter(([k]) => found[k] && !done.has(k));
  if (missing.length) {
    if (out.length && out[out.length - 1].trim() !== '') out.push('');
    if (!lines.length) out.unshift('# Written by "npm run env" (scripts/env.mjs): where the tools Folio uses are on this computer.');
    for (const [k, what] of missing) out.push(`# ${what}`, formatEnvLine(k, found[k]));
  }
  while (out.length && out[out.length - 1].trim() === '') out.pop();
  fs.writeFileSync(file, `${out.join('\n')}\n`);
  return Object.fromEntries(MANAGED.filter(([k]) => found[k]).map(([k]) => [k, found[k]]));
}

function main() {
  const print = process.argv.includes('--print');
  const found = detect();
  console.log(print ? 'Found (nothing written):\n' : `Writing ${path.relative(process.cwd(), ENV_FILE) || '.env'}:\n`);
  for (const [k, what] of MANAGED) {
    console.log(found[k] ? `  ✔ ${k} = ${found[k]}` : `  • ${k} — not found (${what}); npm run install-tools installs it`);
  }
  if (!print) writeEnv(found);
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) main();

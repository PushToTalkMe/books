// Downloads Tesseract's language data for the built-in control OCR (tesseract.js runs in the app's window) into
// public/tessdata/: Vite serves it in development and copies it to dist/tessdata, so the app carries it and never
// downloads anything at run time.
//
// Models: "best_int" — Tesseract's best LSTM models with integer weights, as tesseract.js packages them
// (@tesseract.js-data/<lang>, 4.0.0_best_int, gzip). More accurate than "fast" and smaller as .gz (about 15 MB for
// the eight languages below). public/tessdata/langs.json lists what is there; the app reads it at start.
//
// Runs after `npm install` and from `npm run setup`; again with `npm run fetch-tessdata -- --force`.

import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

export const LANGS = ['eng', 'rus', 'ukr', 'deu', 'fra', 'spa', 'ita', 'pol'];
const PACKAGE_VERSION = '1.0.0';
const MODEL = '4.0.0_best_int';
const MIRRORS = [
  (lang) => `https://cdn.jsdelivr.net/npm/@tesseract.js-data/${lang}@${PACKAGE_VERSION}/${MODEL}/${lang}.traineddata.gz`,
  (lang) => `https://unpkg.com/@tesseract.js-data/${lang}@${PACKAGE_VERSION}/${MODEL}/${lang}.traineddata.gz`,
];

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
export const TESSDATA_DIR = join(root, 'public', 'tessdata');
const manifestPath = join(TESSDATA_DIR, 'langs.json');
const force = process.argv.includes('--force');

const fileOf = (lang) => join(TESSDATA_DIR, `${lang}.traineddata.gz`);
const mb = (bytes) => `${(bytes / 1048576).toFixed(1)} MB`;

function readManifest() {
  try {
    return JSON.parse(readFileSync(manifestPath, 'utf8'));
  } catch {
    return null;
  }
}

/** Everything listed is on disk with the recorded size, for the current model. */
export function tessdataReady() {
  const m = readManifest();
  return (
    !!m &&
    m.model === MODEL &&
    m.version === PACKAGE_VERSION &&
    LANGS.every((code) => {
      const entry = m.langs?.find((l) => l.code === code);
      return entry && existsSync(fileOf(code)) && statSync(fileOf(code)).size === entry.bytes;
    })
  );
}

async function download(lang) {
  let lastError = null;
  for (const mirror of MIRRORS) {
    const url = mirror(lang);
    for (let attempt = 1; attempt <= 3; attempt++) {
      try {
        const res = await fetch(url, { redirect: 'follow' });
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const bytes = Buffer.from(await res.arrayBuffer());
        // A real gzip file of a sensible size, not an error page.
        if (bytes.length < 100_000 || bytes[0] !== 0x1f || bytes[1] !== 0x8b) throw new Error(`unexpected content (${bytes.length} bytes)`);
        return bytes;
      } catch (e) {
        lastError = new Error(`${url}: ${e.message}`);
        await new Promise((r) => setTimeout(r, 1500 * attempt));
      }
    }
  }
  throw lastError;
}

async function main() {
  if (!force && tessdataReady()) {
    console.log(`Tesseract data (${MODEL}): already in place`);
    return;
  }
  mkdirSync(TESSDATA_DIR, { recursive: true });
  const old = readManifest();
  const sameModel = old?.model === MODEL && old?.version === PACKAGE_VERSION;
  const langs = [];
  let total = 0;
  for (const code of LANGS) {
    const file = fileOf(code);
    const known = sameModel ? old.langs?.find((l) => l.code === code) : null;
    if (!force && known && existsSync(file) && statSync(file).size === known.bytes) {
      langs.push(known);
      total += known.bytes;
      continue;
    }
    process.stdout.write(`Tesseract ${code} (${MODEL}) … `);
    const bytes = await download(code);
    writeFileSync(`${file}.part`, bytes);
    rmSync(file, { force: true });
    renameSync(`${file}.part`, file);
    langs.push({ code, bytes: bytes.length });
    total += bytes.length;
    console.log(mb(bytes.length));
  }
  writeFileSync(manifestPath, `${JSON.stringify({ model: MODEL, version: PACKAGE_VERSION, langs }, null, 2)}\n`);
  console.log(`Tesseract data: ${langs.length} languages, ${mb(total)} in public/tessdata`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    await main();
  } catch (e) {
    console.error(`Could not download Tesseract's language data: ${e.message}`);
    console.error('Check the connection and run: npm run fetch-tessdata');
    process.exit(1);
  }
}

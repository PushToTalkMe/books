// Downloads Google's PDFium (prebuilt by bblanchon/pdfium-binaries) for the platforms the app is built for:
//   Windows x64 → src-tauri/pdfium/windows-x64/pdfium.dll (bundled next to the program)
//   Android     → src-tauri/gen/android/app/src/main/jniLibs/<abi>/libpdfium.so
// The version must match the pdfium-render feature in Cargo.toml (pdfium_7881).
// Runs after `npm install`; again with `npm run fetch-pdfium -- --force`.

import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const VERSION = '7881';
const BASE = `https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/${VERSION}`;
const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const tauri = join(root, 'src-tauri');
const jniLibs = join(tauri, 'gen', 'android', 'app', 'src', 'main', 'jniLibs');

const targets = [
  { archive: 'pdfium-win-x64.tgz', from: 'bin/pdfium.dll', to: join(tauri, 'pdfium', 'windows-x64', 'pdfium.dll') },
  { archive: 'pdfium-android-arm64.tgz', from: 'lib/libpdfium.so', to: join(jniLibs, 'arm64-v8a', 'libpdfium.so') },
  { archive: 'pdfium-android-arm.tgz', from: 'lib/libpdfium.so', to: join(jniLibs, 'armeabi-v7a', 'libpdfium.so') },
  { archive: 'pdfium-android-x64.tgz', from: 'lib/libpdfium.so', to: join(jniLibs, 'x86_64', 'libpdfium.so') },
  { archive: 'pdfium-android-x86.tgz', from: 'lib/libpdfium.so', to: join(jniLibs, 'x86', 'libpdfium.so') },
];

const force = process.argv.includes('--force');
const stamp = join(tauri, 'pdfium', 'VERSION');
const current = existsSync(stamp) ? readFileSync(stamp, 'utf8').trim() : '';

async function download(url, file) {
  for (let attempt = 1; ; attempt++) {
    try {
      const res = await fetch(url);
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      writeFileSync(file, Buffer.from(await res.arrayBuffer()));
      return;
    } catch (e) {
      if (attempt >= 3) throw new Error(`${url}: ${e.message}`);
      await new Promise((r) => setTimeout(r, 2000 * attempt));
    }
  }
}

const missing = targets.filter((t) => force || current !== VERSION || !existsSync(t.to));
if (missing.length === 0) {
  console.log(`PDFium ${VERSION}: already in place`);
  process.exit(0);
}

const work = mkdtempSync(join(tmpdir(), 'pdfium-'));
try {
  for (const t of missing) {
    const archive = join(work, t.archive);
    const unpacked = join(work, t.archive.replace('.tgz', ''));
    process.stdout.write(`PDFium ${VERSION}: ${t.archive} … `);
    await download(`${BASE}/${t.archive}`, archive);
    mkdirSync(unpacked, { recursive: true });
    // tar ships with Windows 10+, macOS and Linux.
    execFileSync('tar', ['--force-local', '-xzf', archive, '-C', unpacked], { stdio: 'inherit' });
    mkdirSync(dirname(t.to), { recursive: true });
    copyFileSync(join(unpacked, t.from), t.to);
    if (t.archive === 'pdfium-win-x64.tgz' && existsSync(join(unpacked, 'LICENSE'))) {
      copyFileSync(join(unpacked, 'LICENSE'), join(dirname(t.to), 'LICENSE'));
    }
    console.log('ok');
  }
  mkdirSync(dirname(stamp), { recursive: true });
  writeFileSync(stamp, VERSION + '\n');
} finally {
  rmSync(work, { recursive: true, force: true });
}

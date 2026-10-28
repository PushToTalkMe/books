// Builds every platform and collects the installers into ./release.
// Usage:
//   npm run release              — android + windows
//   npm run release -- windows   — only the listed platforms
// Output (version from package.json):
//   release/folio-<v>-android.apk       signed APK (arm64 + armv7)
//   release/folio-<v>-android.aab       signed bundle for Google Play
//   release/folio-<v>-windows-setup.exe NSIS installer (per-user, no admin rights)
//   release/folio-<v>-windows.msi       MSI installer
//   release/SHA256SUMS.txt
// There is no web build: translation runs in the app's Rust core.
import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { loadEnv } from './dotenv.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
// JAVA_HOME, ANDROID_HOME, NDK_HOME… from .env (npm run env) unless the environment has them.
loadEnv();
const RELEASE = path.join(ROOT, 'release');
const { version } = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8'));
const NAME = `folio-${version}`;

const ALL = ['android', 'windows'];
const requested = process.argv.slice(2);
const unknown = requested.filter((p) => !ALL.includes(p));
if (unknown.length) fail(`unknown platform: ${unknown.join(', ')} (expected: ${ALL.join(', ')})`);
const platforms = requested.length ? requested : ALL;

function fail(message) {
  console.error(`\n✖ ${message}`);
  process.exit(1);
}

function run(script, ...args) {
  console.log(`\n▶ npm run ${script} ${args.join(' ')}`.trimEnd());
  const res = spawnSync('npm', ['run', script, ...(args.length ? ['--', ...args] : [])], { cwd: ROOT, stdio: 'inherit', shell: true });
  if (res.status !== 0) fail(`npm run ${script} failed (exit ${res.status})`);
}

function collect(from, to) {
  const src = path.join(ROOT, from);
  if (!fs.existsSync(src)) fail(`expected build output not found: ${from}`);
  fs.cpSync(src, path.join(RELEASE, to), { recursive: true });
  console.log(`  → release/${to}`);
}

/** The single file in `dir` matching `re` (installer names contain the product name and version). */
function findOne(dir, re) {
  const abs = path.join(ROOT, dir);
  const hits = fs.existsSync(abs) ? fs.readdirSync(abs).filter((f) => re.test(f)) : [];
  if (hits.length !== 1) fail(`expected one ${re} in ${dir}, found ${hits.length}`);
  return path.join(dir, hits[0]);
}

// Preconditions, checked before anything is built.
if (platforms.includes('android')) {
  if (!process.env.ANDROID_HOME || !process.env.NDK_HOME) fail('android: ANDROID_HOME and NDK_HOME must be set');
  if (!fs.existsSync(path.join(ROOT, 'keys/folio.properties'))) fail('android: keys/folio.properties not found — create the release signing key first (README → «Подпись Android»)');
}
if (platforms.includes('windows') && process.platform !== 'win32') fail('windows: installers can only be built on Windows');

fs.rmSync(RELEASE, { recursive: true, force: true });
fs.mkdirSync(RELEASE);
console.log(`Folio ${version}: ${platforms.join(', ')}`);
run('fetch-pdfium'); // PDF support: pdfium.dll in the installer, libpdfium.so in the APK

if (platforms.includes('android')) {
  run('android:icons'); // the generated Android project may carry Tauri's default icons after a re-init
  run('android:release');
  const out = 'src-tauri/gen/android/app/build/outputs';
  collect(`${out}/apk/universal/release/app-universal-release.apk`, `${NAME}-android.apk`);
  collect(`${out}/bundle/universalRelease/app-universal-release.aab`, `${NAME}-android.aab`);
}

if (platforms.includes('windows')) {
  run('windows:build');
  const bundle = 'src-tauri/target/release/bundle';
  const versioned = (ext) => new RegExp(`_${version.replace(/\./g, '\\.')}_x64.*\\.${ext}$`);
  collect(findOne(`${bundle}/nsis`, versioned('exe')), `${NAME}-windows-setup.exe`);
  collect(findOne(`${bundle}/msi`, versioned('msi')), `${NAME}-windows.msi`);
}

// Checksums for the distributed files (not the web folder).
const files = fs.readdirSync(RELEASE).filter((f) => fs.statSync(path.join(RELEASE, f)).isFile());
const sums = files.map((f) => `${crypto.createHash('sha256').update(fs.readFileSync(path.join(RELEASE, f))).digest('hex')}  ${f}`);
if (sums.length) fs.writeFileSync(path.join(RELEASE, 'SHA256SUMS.txt'), `${sums.join('\n')}\n`);

console.log(`\n✔ release/ ready:`);
for (const f of fs.readdirSync(RELEASE)) {
  const st = fs.statSync(path.join(RELEASE, f));
  console.log(`  ${f}${st.isFile() ? `  (${(st.size / 1024 / 1024).toFixed(1)} MB)` : '/'}`);
}

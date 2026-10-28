// Where the tools Folio and its build use live on this computer: the JDK, the Android SDK and NDK (Android builds),
// calibre with jhowell's KFX plugins and Amazon's Kindle Previewer 3 (books in Kindle's KFX format), PDFium (tests).
// Shared by scripts/install.mjs (what to install) and scripts/env.mjs (what to write into .env).
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { ROOT } from './dotenv.mjs';

export const WIN = process.platform === 'win32';
export const MAC = process.platform === 'darwin';
const HOME = os.homedir();
const LOCAL = process.env.LOCALAPPDATA || path.join(HOME, 'AppData', 'Local');
const PROGRAMS = [process.env.ProgramFiles, process.env['ProgramFiles(x86)'], process.env.ProgramW6432].filter(Boolean);

/** Portable tools the installer unpacks for this user (no admin rights): the JDK. */
export const TOOLS_DIR = WIN ? path.join(LOCAL, 'Folio', 'tools') : MAC ? path.join(HOME, 'Library', 'Application Support', 'Folio', 'tools') : path.join(HOME, '.local', 'share', 'folio', 'tools');

/** Where Android Studio keeps the SDK by default — the installer uses the same place. */
export const DEFAULT_ANDROID_SDK = WIN ? path.join(LOCAL, 'Android', 'Sdk') : MAC ? path.join(HOME, 'Library', 'Android', 'sdk') : path.join(HOME, 'Android', 'Sdk');

export const exe = (name) => (WIN ? `${name}.exe` : name);
const isDir = (p) => !!p && fs.existsSync(p) && fs.statSync(p).isDirectory();
const isFile = (p) => !!p && fs.existsSync(p) && fs.statSync(p).isFile();

export function run(cmd, args, opts = {}) {
  const res = spawnSync(cmd, args, { encoding: 'utf8', windowsHide: true, ...opts });
  return { ok: res.status === 0, out: `${res.stdout ?? ''}${res.stderr ?? ''}`.trim(), status: res.status, error: res.error };
}

/** A program on PATH (its full path), or null. */
export function which(name) {
  const r = WIN ? run('where', [name]) : run('sh', ['-c', `command -v "${name}"`]);
  const first = r.ok ? r.out.split(/\r?\n/)[0].trim() : '';
  return first && fs.existsSync(first) ? first : null;
}

/** "1.10.2" > "1.9.9"; non-numeric parts count as 0. */
export function compareVersions(a, b) {
  const x = String(a).split(/[.\-_+]/).map((n) => Number.parseInt(n, 10) || 0);
  const y = String(b).split(/[.\-_+]/).map((n) => Number.parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) - (y[i] ?? 0);
  }
  return 0;
}

/** The subfolder with the highest version number, e.g. ndk/29.0.14206865. */
function newestSubdir(dir, filter = () => true) {
  if (!isDir(dir)) return null;
  const names = fs.readdirSync(dir).filter((n) => isDir(path.join(dir, n)) && /\d/.test(n) && filter(n));
  names.sort(compareVersions);
  return names.length ? path.join(dir, names[names.length - 1]) : null;
}

// ---------------------------------------------------------------- JDK

const javaIn = (home) => isFile(path.join(home, 'bin', exe('java'))) && isFile(path.join(home, 'bin', exe('javac')));

/** The JDK's major version from its "release" file. */
export function javaMajor(home) {
  try {
    const m = /JAVA_VERSION="(\d+)/.exec(fs.readFileSync(path.join(home, 'release'), 'utf8'));
    return m ? Number(m[1]) : null;
  } catch {
    return null;
  }
}

export function findJava(env = process.env) {
  const candidates = [
    env.JAVA_HOME,
    // The one this installer unpacks.
    ...(isDir(TOOLS_DIR) ? fs.readdirSync(TOOLS_DIR).filter((n) => n.startsWith('jdk')).sort(compareVersions).reverse().map((n) => {
      const d = path.join(TOOLS_DIR, n);
      return MAC && isDir(path.join(d, 'Contents', 'Home')) ? path.join(d, 'Contents', 'Home') : d;
    }) : []),
    // Android Studio's own runtime.
    ...(WIN ? PROGRAMS.map((p) => path.join(p, 'Android', 'Android Studio', 'jbr')) : []),
    MAC ? '/Applications/Android Studio.app/Contents/jbr/Contents/Home' : null,
    !WIN && !MAC ? '/opt/android-studio/jbr' : null,
  ];
  return candidates.find((c) => c && javaIn(c)) ?? null;
}

// ---------------------------------------------------------------- Android SDK and NDK

const sdkIn = (dir) => isDir(path.join(dir, 'platform-tools')) || isDir(path.join(dir, 'cmdline-tools'));

export function findAndroidSdk(env = process.env) {
  return [env.ANDROID_HOME, env.ANDROID_SDK_ROOT, DEFAULT_ANDROID_SDK].find((c) => c && sdkIn(c)) ?? null;
}

/** The newest stable NDK inside the SDK (or NDK_HOME when it is set and real). */
export function findNdk(sdk, env = process.env) {
  if (env.NDK_HOME && isFile(path.join(env.NDK_HOME, 'source.properties'))) return env.NDK_HOME;
  return sdk ? newestSubdir(path.join(sdk, 'ndk')) : null;
}

/** sdkmanager inside the SDK (cmdline-tools/latest or the newest numbered one). */
export function findSdkManager(sdk) {
  if (!sdk) return null;
  const name = WIN ? 'sdkmanager.bat' : 'sdkmanager';
  const latest = path.join(sdk, 'cmdline-tools', 'latest', 'bin', name);
  if (isFile(latest)) return latest;
  const other = newestSubdir(path.join(sdk, 'cmdline-tools'));
  return other && isFile(path.join(other, 'bin', name)) ? path.join(other, 'bin', name) : null;
}

// ---------------------------------------------------------------- calibre, Kindle Previewer

/** The folder with calibre's command-line programs (ebook-convert, calibre-debug, calibre-customize). */
export function findCalibre(env = process.env) {
  const has = (d) => d && isFile(path.join(d, exe('ebook-convert'))) && isFile(path.join(d, exe('calibre-debug')));
  const onPath = which(exe('ebook-convert'));
  const candidates = [
    env.FOLIO_CALIBRE_DIR,
    onPath && path.dirname(fs.realpathSync(onPath)),
    ...(WIN ? PROGRAMS.flatMap((p) => [path.join(p, 'Calibre2'), path.join(p, 'calibre')]) : []),
    WIN ? path.join(LOCAL, 'Programs', 'Calibre2') : null,
    MAC ? '/Applications/calibre.app/Contents/MacOS' : null,
    !WIN && !MAC ? '/opt/calibre' : null,
  ];
  return candidates.find(has) ?? null;
}

/** calibre's version, e.g. "8.12.0". */
export function calibreVersion(dir) {
  const r = run(path.join(dir, exe('ebook-convert')), ['--version']);
  return /calibre\s+([\d.]+)/i.exec(r.out)?.[1] ?? null;
}

/**
 * Plugins installed into calibre: name → version ("KFX Output" → "2.22.0"). calibre prints a table whose first
 * column — the plugin's type — is in the user's language.
 */
export function calibrePlugins(dir) {
  const r = run(path.join(dir, exe('calibre-customize')), ['--list-plugins']);
  const out = {};
  for (const m of r.out.matchAll(/(?:^|\s{2,}|\t)(KFX (?:Output|Input))\s+\((\d+(?:,\s*\d+)*)\)/gm)) {
    out[m[1]] = m[2].split(',').map((s) => s.trim()).join('.');
  }
  return out;
}

/** Kindle Previewer 3: the program (Windows) or the app bundle (macOS). Not made for Linux. */
export function findKindlePreviewer(env = process.env) {
  const candidates = [
    env.FOLIO_KINDLE_PREVIEWER,
    ...(WIN
      ? [path.join(LOCAL, 'Amazon', 'Kindle Previewer 3', 'Kindle Previewer 3.exe'), ...PROGRAMS.map((p) => path.join(p, 'Amazon', 'Kindle Previewer 3', 'Kindle Previewer 3.exe'))]
      : []),
    MAC ? '/Applications/Kindle Previewer 3.app' : null,
    MAC ? path.join(HOME, 'Applications', 'Kindle Previewer 3.app') : null,
  ];
  return candidates.find((c) => c && fs.existsSync(c)) ?? null;
}

// ---------------------------------------------------------------- PDFium (tests of the PDF code)

export function findPdfium() {
  const p = path.join(ROOT, 'src-tauri', 'pdfium', 'windows-x64', 'pdfium.dll');
  return WIN && isFile(p) ? p : null;
}

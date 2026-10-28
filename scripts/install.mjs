// Installs the tools Folio and its build use, each in its latest version, then writes their locations into .env.
// Safe to run again: what is installed is left alone (with --upgrade, calibre and Kindle Previewer are reinstalled
// from their latest release; the KFX plugins are always brought up to date).
//
// Groups (all of them by default; name some to install only those):
//   build   — Rust, the C++ build tools (Windows), WebView2 (Windows), npm packages, PDFium, Tesseract data
//             (scripts/setup.mjs does this part)
//   android — JDK (Eclipse Temurin), Android SDK command-line tools, platform-tools, the newest Android platform,
//             build-tools and NDK, Rust's Android targets
//   kindle  — calibre, jhowell's KFX Output and KFX Input plugins, Amazon's Kindle Previewer 3 (KFX Output drives it;
//             there is none for Linux)
//
// Usage:
//   npm run install-tools                       everything
//   npm run install-tools -- kindle android     only these groups
//   npm run install-tools -- --check            only report what is there
//   npm run install-tools -- --yes              no questions (licences of the Android SDK are accepted too)
//   npm run install-tools -- --upgrade          reinstall calibre and Kindle Previewer from their latest release
//   install.cmd [the same]                      on Windows without Node.js: installs Node.js LTS first
//   ./install.sh [the same]                     on macOS and Linux
import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline/promises';
import { pathToFileURL } from 'node:url';
import { ROOT, loadEnv } from './dotenv.mjs';
import { writeEnv } from './env.mjs';
import {
  DEFAULT_ANDROID_SDK,
  MAC,
  TOOLS_DIR,
  WIN,
  calibrePlugins,
  calibreVersion,
  compareVersions,
  exe,
  findAndroidSdk,
  findCalibre,
  findJava,
  findKindlePreviewer,
  findNdk,
  findSdkManager,
  javaMajor,
  run,
} from './tools.mjs';

loadEnv();

const UA = 'Mozilla/5.0 (Folio installer; +https://github.com/) Node.js';
/** The JDK Android builds use: the Android Gradle plugin needs 17 or newer; 21 is the LTS Android Studio ships. */
const JDK_FEATURE = 21;
/** The Kindle Previewer 3 the KFX Output plugin's author recommends (October 2026); older ones convert worse. */
const PREVIEWER_RECOMMENDED = '3.107.0';
const ANDROID_TARGETS = ['aarch64-linux-android', 'armv7-linux-androideabi', 'i686-linux-android', 'x86_64-linux-android'];

const URLS = {
  calibreWin: 'https://calibre-ebook.com/dist/win64',
  calibreWinArm: 'https://calibre-ebook.com/dist/winarm64',
  calibreMac: 'https://calibre-ebook.com/dist/osx',
  calibreLinux: 'https://download.calibre-ebook.com/linux-installer.sh',
  // calibre's own server uses calibre's own certificate: only calibre (or plain HTTP) talks to it.
  calibreLatest: 'http://code.calibre-ebook.com/latest',
  pluginIndex: 'https://code.calibre-ebook.com/plugins/plugins.json.bz2',
  pluginFiles: 'https://code.calibre-ebook.com/plugins/',
  // Kindle Previewer 3 — the plugin's author recommends it over Previewer 4 (books with SVG fail in 4). Amazon's page
  // now offers 4, but these addresses still give the latest 3.x.
  previewerWin: 'https://d2bzeorukaqrvt.cloudfront.net/KindlePreviewerInstaller.exe',
  previewerMac: 'https://d2bzeorukaqrvt.cloudfront.net/KindlePreviewerInstaller.pkg',
  webview2: 'https://go.microsoft.com/fwlink/p/?LinkId=2124703',
  androidRepo: 'https://dl.google.com/android/repository/repository2-3.xml',
  androidDl: 'https://dl.google.com/android/repository/',
  adoptium: (feature, osName, arch) => `https://api.adoptium.net/v3/binary/latest/${feature}/ga/${osName}/${arch}/jdk/hotspot/normal/eclipse`,
};

const ok = (m) => console.log(`  ✔ ${m}`);
const info = (m) => console.log(`  • ${m}`);
const warn = (m) => console.log(`  ! ${m}`);
const bad = (m) => console.log(`  ✖ ${m}`);
const loud = (cmd, args, opts = {}) => spawnSync(cmd, args, { stdio: 'inherit', windowsHide: true, ...opts }).status === 0;

async function askYes(question, o) {
  if (o.yes) return true;
  if (!process.stdin.isTTY) return false;
  const rl = readline.createInterface({ input: process.stdin, output: process.stdout });
  const answer = await rl.question(`  ? ${question} [y/N] `);
  rl.close();
  return /^(y|yes|д|да)$/i.test(answer.trim());
}

/** Downloads to a file, following redirects; returns the final URL (it often names the version). */
async function download(url, to) {
  const res = await fetch(url, { headers: { 'User-Agent': UA }, redirect: 'follow' });
  if (!res.ok) throw new Error(`${url}: HTTP ${res.status}`);
  fs.mkdirSync(path.dirname(to), { recursive: true });
  fs.writeFileSync(to, Buffer.from(await res.arrayBuffer()));
  return res.url || url;
}

async function text(url) {
  const res = await fetch(url, { headers: { 'User-Agent': UA }, redirect: 'follow' });
  if (!res.ok) throw new Error(`${url}: HTTP ${res.status}`);
  return res.text();
}

const tmpDir = (name) => fs.mkdtempSync(path.join(os.tmpdir(), `folio-${name}-`));
const winget = () => WIN && run('winget', ['--version']).ok;

/** Unpacks a .zip or .tar.gz (bsdtar on Windows 10+ reads zip too). */
function unpack(archive, into) {
  fs.mkdirSync(into, { recursive: true });
  return loud('tar', ['-xf', archive, '-C', into]);
}

// ---------------------------------------------------------------- build

async function groupBuild(o) {
  console.log('\nСборка (Rust, инструменты C++, npm, PDFium, Tesseract)');
  const args = [path.join(ROOT, 'scripts', 'setup.mjs'), ...(o.check ? ['--check'] : []), ...(o.yes ? ['--yes'] : [])];
  const fine = loud(process.execPath, args, { cwd: ROOT });
  if (WIN) await ensureWebView2(o);
  return fine;
}

function webView2Version() {
  const key = 'Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
  for (const k of [`HKLM\\SOFTWARE\\WOW6432Node\\${key}`, `HKLM\\SOFTWARE\\${key}`, `HKCU\\SOFTWARE\\${key}`]) {
    const r = run('reg', ['query', k, '/v', 'pv']);
    const v = r.ok && /pv\s+REG_SZ\s+([\d.]+)/.exec(r.out)?.[1];
    if (v && v !== '0.0.0.0') return v;
  }
  return null;
}

async function ensureWebView2(o) {
  const v = webView2Version();
  if (v) return ok(`WebView2 ${v}`);
  if (o.check) return bad('WebView2 Runtime не установлен');
  info('устанавливаю WebView2 Runtime (Evergreen)…');
  const dir = tmpDir('webview2');
  try {
    const setup = path.join(dir, 'MicrosoftEdgeWebview2Setup.exe');
    await download(URLS.webview2, setup);
    if (loud(setup, ['/silent', '/install'])) ok(`WebView2 ${webView2Version() ?? 'установлен'}`);
    else bad('WebView2 не установился: https://developer.microsoft.com/microsoft-edge/webview2/');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

// ---------------------------------------------------------------- android

async function ensureJdk(o) {
  const found = findJava();
  const major = found && javaMajor(found);
  if (found && major >= 17) {
    ok(`JDK ${major} — ${found}`);
    return found;
  }
  if (o.check) {
    bad(found ? `JDK ${major} слишком старый: нужен 17 или новее` : 'JDK не найден (нужен 17 или новее)');
    return null;
  }
  const osName = WIN ? 'windows' : MAC ? 'mac' : 'linux';
  const arch = process.arch === 'arm64' ? 'aarch64' : 'x64';
  const url = URLS.adoptium(JDK_FEATURE, osName, arch);
  info(`скачиваю Eclipse Temurin JDK ${JDK_FEATURE} (последний выпуск)…`);
  const dir = tmpDir('jdk');
  try {
    const archive = path.join(dir, WIN ? 'jdk.zip' : 'jdk.tar.gz');
    const final = await download(url, archive);
    const out = path.join(dir, 'out');
    if (!unpack(archive, out)) throw new Error('не удалось распаковать JDK');
    const top = fs.readdirSync(out).find((n) => n.startsWith('jdk'));
    if (!top) throw new Error('в архиве нет папки jdk-…');
    fs.mkdirSync(TOOLS_DIR, { recursive: true });
    const target = path.join(TOOLS_DIR, top);
    fs.rmSync(target, { recursive: true, force: true });
    fs.cpSync(path.join(out, top), target, { recursive: true });
    const home = MAC && fs.existsSync(path.join(target, 'Contents', 'Home')) ? path.join(target, 'Contents', 'Home') : target;
    ok(`JDK ${javaMajor(home) ?? JDK_FEATURE} — ${home} (${path.basename(new URL(final).pathname)})`);
    return home;
  } catch (e) {
    bad(`JDK не установлен: ${e.message}. Скачайте его с https://adoptium.net`);
    return null;
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

/** The newest command-line tools archive for this system (and its SHA-1), from Google's repository list. */
async function latestCmdlineTools() {
  const xml = await text(URLS.androidRepo);
  const host = WIN ? 'windows' : MAC ? 'macosx' : 'linux';
  const arch = process.arch === 'arm64' ? 'aarch64' : 'x64';
  const block = /<remotePackage path="cmdline-tools;latest">([\s\S]*?)<\/remotePackage>/.exec(xml)?.[1];
  if (!block) throw new Error('в списке Google нет cmdline-tools;latest');
  for (const a of block.matchAll(/<archive>([\s\S]*?)<\/archive>/g)) {
    const os = /<host-os>([^<]+)<\/host-os>/.exec(a[1])?.[1];
    const hostArch = /<host-arch>([^<]+)<\/host-arch>/.exec(a[1])?.[1];
    const url = /<url>([^<]+)<\/url>/.exec(a[1])?.[1];
    const sha1 = /<checksum type="sha1">([0-9a-f]+)<\/checksum>/.exec(a[1])?.[1];
    if (url && (!os || os === host) && (!hostArch || hostArch === arch)) return { url: URLS.androidDl + url, sha1 };
  }
  throw new Error(`нет архива cmdline-tools для ${host} ${arch}`);
}

function sha1Of(file) {
  return crypto.createHash('sha1').update(fs.readFileSync(file)).digest('hex');
}

async function ensureSdkManager(o, sdk) {
  const found = findSdkManager(sdk);
  if (found) {
    ok(`Android SDK command-line tools — ${path.dirname(path.dirname(found))}`);
    return found;
  }
  if (o.check) {
    bad('Android SDK command-line tools не найдены');
    return null;
  }
  const dir = tmpDir('cmdline-tools');
  try {
    const { url, sha1 } = await latestCmdlineTools();
    info(`скачиваю ${path.basename(url)}…`);
    const archive = path.join(dir, 'tools.zip');
    await download(url, archive);
    // The checksum Google publishes beside it: a damaged download is not unpacked.
    if (sha1 && sha1Of(archive) !== sha1) throw new Error('контрольная сумма архива не совпала');
    const out = path.join(dir, 'out');
    if (!unpack(archive, out)) throw new Error('не удалось распаковать');
    const target = path.join(sdk, 'cmdline-tools', 'latest');
    fs.rmSync(target, { recursive: true, force: true });
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.cpSync(path.join(out, 'cmdline-tools'), target, { recursive: true });
    if (!WIN) for (const f of fs.readdirSync(path.join(target, 'bin'))) fs.chmodSync(path.join(target, 'bin', f), 0o755);
    ok(`Android SDK command-line tools — ${target}`);
    return findSdkManager(sdk);
  } catch (e) {
    bad(`command-line tools не установлены: ${e.message}`);
    return null;
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function sdkmanager(tool, sdk, javaHome, args, input) {
  const env = { ...process.env, JAVA_HOME: javaHome, ANDROID_HOME: sdk, PATH: `${path.join(javaHome, 'bin')}${path.delimiter}${process.env.PATH}` };
  return spawnSync(tool, [`--sdk_root=${sdk}`, ...args], { env, encoding: 'utf8', input, shell: WIN, windowsHide: true, maxBuffer: 64 * 1024 * 1024 });
}

/**
 * The newest stable versions sdkmanager offers: platform ("platforms;android-37.0" — newer platforms carry a minor
 * number), build-tools, NDK. Previews ("-rc1", "Baklava") and extension levels ("-ext19") are left out.
 */
export function newestPackages(listing) {
  const names = [...listing.matchAll(/^\s*((?:platforms;android-\d+(?:\.\d+)?)|(?:build-tools;[\d.]+)|(?:ndk;[\d.]+))\s*\|/gm)].map((m) => m[1]);
  const newest = (prefix) =>
    names
      .filter((n) => n.startsWith(prefix))
      .sort((a, b) => compareVersions(a.slice(prefix.length), b.slice(prefix.length)))
      .pop();
  return [newest('platforms;android-'), newest('build-tools;'), newest('ndk;')].filter(Boolean);
}

async function groupAndroid(o) {
  console.log('\nAndroid (JDK, SDK, NDK, цели Rust)');
  let fine = true;
  const javaHome = await ensureJdk(o);
  if (!javaHome) fine = false;
  const sdk = findAndroidSdk() ?? DEFAULT_ANDROID_SDK;
  const tool = await ensureSdkManager(o, sdk);
  if (!tool) fine = false;
  if (tool && javaHome) {
    const have = findNdk(sdk) && fs.existsSync(path.join(sdk, 'platform-tools'));
    if (o.check) {
      if (have) ok(`Android SDK — ${sdk}; NDK — ${findNdk(sdk)}`);
      else { bad('в Android SDK нет platform-tools или NDK'); fine = false; }
    } else if (have && !o.upgrade) {
      ok(`Android SDK — ${sdk}; NDK — ${findNdk(sdk)}`);
    } else {
      const agree = await askYes('Принять лицензии Android SDK (sdkmanager --licenses)?', o);
      if (!agree) {
        bad('без принятых лицензий sdkmanager ничего не установит');
        fine = false;
      } else {
        sdkmanager(tool, sdk, javaHome, ['--licenses'], 'y\n'.repeat(50));
        info('узнаю последние версии пакетов Android…');
        const list = sdkmanager(tool, sdk, javaHome, ['--list'], '');
        const packages = ['platform-tools', ...newestPackages(`${list.stdout ?? ''}`)];
        info(`устанавливаю ${packages.join(', ')}…`);
        const r = sdkmanager(tool, sdk, javaHome, ['--install', ...packages], 'y\n'.repeat(20));
        if (r.status === 0) ok(`Android SDK — ${sdk}; NDK — ${findNdk(sdk)}`);
        else { bad(`sdkmanager не справился: ${(r.stderr || r.stdout || '').trim().split(/\r?\n/).slice(-3).join(' ')}`); fine = false; }
      }
    }
  }
  // Rust's Android targets (Rust itself comes with the build group).
  const installed = run('rustup', ['target', 'list', '--installed']);
  if (!installed.ok) warn('rustup не найден — цели Rust для Android добавятся после группы build');
  else {
    const missing = ANDROID_TARGETS.filter((t) => !installed.out.split(/\r?\n/).includes(t));
    if (!missing.length) ok('цели Rust для Android');
    else if (o.check) { bad(`нет целей Rust: ${missing.join(', ')}`); fine = false; }
    else if (loud('rustup', ['target', 'add', ...missing])) ok(`цели Rust добавлены: ${missing.join(', ')}`);
    else { bad('rustup target add не справился'); fine = false; }
  }
  return fine;
}

// ---------------------------------------------------------------- kindle: calibre

async function installCalibre() {
  if (WIN) {
    if (winget()) {
      info('устанавливаю calibre через winget (попросит права администратора)…');
      if (loud('winget', ['install', '--id', 'calibre.calibre', '-e', '--accept-package-agreements', '--accept-source-agreements'])) return true;
      if (loud('winget', ['upgrade', '--id', 'calibre.calibre', '-e', '--accept-package-agreements', '--accept-source-agreements'])) return true;
      warn('winget не справился — скачиваю установщик calibre');
    }
    const dir = tmpDir('calibre');
    try {
      const msi = path.join(dir, 'calibre.msi');
      const final = await download(process.arch === 'arm64' ? URLS.calibreWinArm : URLS.calibreWin, msi);
      info(`устанавливаю ${path.basename(new URL(final).pathname)} (попросит права администратора)…`);
      return loud('msiexec', ['/i', msi, '/passive', '/norestart']);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }
  if (MAC) {
    const dir = tmpDir('calibre');
    const mount = path.join(dir, 'mnt');
    try {
      const dmg = path.join(dir, 'calibre.dmg');
      const final = await download(URLS.calibreMac, dmg);
      info(`устанавливаю ${path.basename(new URL(final).pathname)} в /Applications…`);
      fs.mkdirSync(mount);
      if (!loud('hdiutil', ['attach', '-nobrowse', '-quiet', '-mountpoint', mount, dmg])) return false;
      fs.rmSync('/Applications/calibre.app', { recursive: true, force: true });
      const copied = loud('cp', ['-R', path.join(mount, 'calibre.app'), '/Applications/']);
      loud('hdiutil', ['detach', '-quiet', mount]);
      return copied;
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }
  // Linux: calibre's own installer script (into /opt/calibre, asks for sudo).
  info('устанавливаю calibre официальным скриптом (попросит пароль sudo)…');
  return loud('sh', ['-c', `wget -nv -O- ${URLS.calibreLinux} | sudo sh /dev/stdin`]);
}

/** calibre's latest version: from where its download address leads ("…/9.17.0/calibre-64bit-9.17.0.msi"). */
async function latestCalibre() {
  try {
    const res = await fetch(URLS.calibreWin, { method: 'HEAD', redirect: 'manual', headers: { 'User-Agent': UA } });
    const v = /(\d+\.\d+\.\d+)/.exec(res.headers.get('location') ?? '')?.[1];
    if (v) return v;
  } catch {
    // try the other way
  }
  try {
    const v = (await text(URLS.calibreLatest)).trim();
    return /^\d+\.\d+(\.\d+)?$/.test(v) ? v : null;
  } catch {
    return null;
  }
}

async function ensureCalibre(o) {
  let dir = findCalibre();
  const version = dir && calibreVersion(dir);
  const latest = await latestCalibre();
  if (dir && !o.upgrade) {
    const old = latest && version && compareVersions(version, latest) < 0;
    ok(`calibre ${version ?? '?'} — ${dir}${old ? ` (есть ${latest}: npm run install-tools -- kindle --upgrade)` : ''}`);
    return dir;
  }
  if (o.check) {
    bad('calibre не найден');
    return dir;
  }
  if (dir && latest && version && compareVersions(version, latest) >= 0) {
    ok(`calibre ${version} — последняя версия`);
    return dir;
  }
  if (!(await askYes(`Установить calibre${latest ? ` ${latest}` : ''}?`, o))) {
    bad('calibre не установлен');
    return dir;
  }
  try {
    if (!(await installCalibre())) throw new Error('установщик завершился с ошибкой');
  } catch (e) {
    bad(`calibre не установлен: ${e.message}. Скачайте его с https://calibre-ebook.com/download`);
    return findCalibre();
  }
  dir = findCalibre();
  if (dir) ok(`calibre ${calibreVersion(dir) ?? ''} — ${dir}`);
  else bad('calibre установлен, но не найден — откройте новый терминал и запустите ещё раз');
  return dir;
}

// ---------------------------------------------------------------- kindle: jhowell's plugins

/**
 * KFX Output and KFX Input from calibre's plugin index — the list calibre's own "Get plugins" window uses, keyed by
 * plugin name, bz2-compressed, on a server with calibre's own certificate. So calibre's Python reads it (and, with
 * `into`, downloads the zips there): name → { version, file }.
 */
function pluginIndex(calibreDir, into = null) {
  const py = [
    'import bz2, json, os',
    'from calibre.utils.https import get_https_resource_securely',
    `index = json.loads(bz2.decompress(get_https_resource_securely(${JSON.stringify(URLS.pluginIndex)})))`,
    `into = ${into ? JSON.stringify(into) : 'None'}`,
    'out = {}',
    'for name in ("KFX Output", "KFX Input"):',
    '    p = index.get(name)',
    '    if not p:',
    '        continue',
    '    v = p.get("version")',
    '    entry = {"version": ".".join(map(str, v)) if isinstance(v, (list, tuple)) else str(v)}',
    '    if into:',
    '        path = os.path.join(into, name.replace(" ", "_") + ".zip")',
    `        data = get_https_resource_securely(${JSON.stringify(URLS.pluginFiles)} + p["file"])`,
    '        open(path, "wb").write(data)',
    '        entry["file"] = path',
    '    out[name] = entry',
    'print("FOLIO" + json.dumps(out))',
  ].join('\n');
  const r = run(path.join(calibreDir, exe('calibre-debug')), ['-c', py], { maxBuffer: 16 * 1024 * 1024 });
  const line = r.out.split(/\r?\n/).find((l) => l.startsWith('FOLIO'));
  if (!line) throw new Error(`calibre не прочитал список плагинов: ${r.out.split(/\r?\n/).filter(Boolean).slice(-2).join(' ')}`);
  return JSON.parse(line.slice(5));
}

async function ensurePlugins(o, calibreDir) {
  if (!calibreDir) {
    bad('плагины KFX: сначала нужен calibre');
    return false;
  }
  const have = calibrePlugins(calibreDir);
  let index = {};
  try {
    index = pluginIndex(calibreDir);
  } catch (e) {
    warn(`не удалось узнать последние версии плагинов: ${e.message}`);
  }
  const thread = (name) => `https://www.mobileread.com/forums/showthread.php?t=${name === 'KFX Output' ? '272407' : '291290'}`;
  const wanted = [];
  let fine = true;
  for (const name of ['KFX Output', 'KFX Input']) {
    const current = have[name];
    const latest = index[name];
    if (current && (!latest || compareVersions(current, latest.version) >= 0)) {
      ok(`${name} ${current}${latest ? ' — последняя версия' : ''}`);
    } else if (o.check) {
      if (current) warn(`${name} ${current} (есть ${latest.version})`);
      else { bad(`${name} не установлен`); fine = false; }
    } else if (!latest) {
      bad(`${name}: нет в списке плагинов calibre — установите его вручную: ${thread(name)}`);
      fine = fine && !!current;
    } else {
      wanted.push(name);
    }
  }
  if (!wanted.length) return fine;
  const dir = tmpDir('plugins');
  try {
    info(`скачиваю ${wanted.map((n) => `${n} ${index[n].version}`).join(', ')}…`);
    const got = pluginIndex(calibreDir, dir);
    for (const name of wanted) {
      const zip = got[name]?.file;
      if (zip && fs.existsSync(zip) && loud(path.join(calibreDir, exe('calibre-customize')), ['-a', zip])) ok(`${name} ${got[name].version} установлен`);
      else { bad(`${name} не установлен — скачайте его вручную: ${thread(name)}`); fine = false; }
    }
  } catch (e) {
    bad(`плагины KFX не установлены: ${e.message}`);
    fine = false;
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  return fine;
}

// ---------------------------------------------------------------- kindle: Kindle Previewer 3

/** The installed Kindle Previewer 3's version (Windows: its uninstall entry; macOS: the app's Info.plist). */
function previewerVersion(found) {
  if (WIN) {
    const r = run('reg', ['query', 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Kindle Previewer 3', '/v', 'DisplayVersion']);
    return /DisplayVersion\s+REG_SZ\s+([\d.]+)/.exec(r.out)?.[1] ?? null;
  }
  if (MAC && found) {
    const r = run('defaults', ['read', path.join(found, 'Contents', 'Info'), 'CFBundleShortVersionString']);
    return r.ok ? r.out.trim() : null;
  }
  return null;
}

async function ensurePreviewer(o) {
  const found = findKindlePreviewer();
  if (!WIN && !MAC) {
    warn('Kindle Previewer 3 выпускается только для Windows и macOS: на Linux KFX Output без него не работает (разве что под Wine), KFX Input — работает');
    return true;
  }
  const version = found && previewerVersion(found);
  const old = version && compareVersions(version, PREVIEWER_RECOMMENDED) < 0;
  if (found && !o.upgrade && !old) {
    ok(`Kindle Previewer 3${version ? ` ${version}` : ''} — ${found}`);
    return true;
  }
  if (found && old && o.check) {
    warn(`Kindle Previewer 3 ${version}: автор KFX Output советует ${PREVIEWER_RECOMMENDED} или новее (npm run install-tools -- kindle)`);
    return true;
  }
  if (o.check) {
    bad('Kindle Previewer 3 не найден (он нужен плагину KFX Output)');
    return false;
  }
  const what = found ? `Обновить Kindle Previewer 3${version ? ` ${version}` : ''} до последней версии 3.x` : 'Установить Kindle Previewer 3';
  if (!(await askYes(`${what} (около 400–550 МБ с сайта Amazon)?`, o))) {
    if (found) warn(`Kindle Previewer 3 ${version ?? ''} оставлен как есть`);
    else bad('Kindle Previewer 3 не установлен');
    return !!found;
  }
  const dir = tmpDir('previewer');
  try {
    if (WIN) {
      const setup = path.join(dir, 'KindlePreviewerInstaller.exe');
      info('скачиваю Kindle Previewer 3…');
      await download(URLS.previewerWin, setup);
      info('устанавливаю Kindle Previewer 3 (для этого пользователя, без прав администратора)…');
      // A per-user NSIS installer: /S installs without questions.
      if (!loud(setup, ['/S'])) throw new Error('установщик завершился с ошибкой');
    } else {
      const pkg = path.join(dir, 'KindlePreviewerInstaller.pkg');
      info('скачиваю Kindle Previewer 3…');
      await download(URLS.previewerMac, pkg);
      info('устанавливаю пакет (попросит пароль)…');
      if (!loud('sudo', ['installer', '-pkg', pkg, '-target', '/'])) throw new Error('installer не справился');
    }
    const now = findKindlePreviewer();
    if (now) ok(`Kindle Previewer 3 ${previewerVersion(now) ?? ''} — ${now}`);
    else warn('Kindle Previewer 3 установлен, но не найден в обычном месте — укажите путь в .env (FOLIO_KINDLE_PREVIEWER)');
    return true;
  } catch (e) {
    bad(`Kindle Previewer 3 не установлен: ${e.message}. Скачайте его: https://www.amazon.com/Kindle-Previewer/b?node=21381691011`);
    return !!found;
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

async function groupKindle(o) {
  console.log('\nKindle (calibre, KFX Output, KFX Input, Kindle Previewer 3)');
  const calibreDir = await ensureCalibre(o);
  const plugins = await ensurePlugins(o, calibreDir);
  const previewer = await ensurePreviewer(o);
  return !!calibreDir && plugins && previewer;
}

// ---------------------------------------------------------------- entry

const GROUPS = { build: groupBuild, android: groupAndroid, kindle: groupKindle };

async function main() {
  const argv = process.argv.slice(2);
  const o = { check: argv.includes('--check'), yes: argv.includes('--yes') || argv.includes('-y'), upgrade: argv.includes('--upgrade') };
  const named = argv.filter((a) => !a.startsWith('-'));
  const unknown = named.filter((g) => !GROUPS[g]);
  if (unknown.length) {
    console.error(`Неизвестная группа: ${unknown.join(', ')}. Есть: ${Object.keys(GROUPS).join(', ')}`);
    process.exit(2);
  }
  const groups = named.length ? named : Object.keys(GROUPS);
  console.log(`Folio — инструменты: ${groups.join(', ')}${o.check ? ' (только проверка)' : ''}`);
  let fine = true;
  for (const g of groups) fine = (await GROUPS[g](o)) && fine;
  if (!o.check) {
    const written = writeEnv();
    console.log(`\n.env: ${Object.keys(written).join(', ') || 'ничего не найдено'}`);
  }
  console.log(fine ? '\nГотово.' : '\nНе всё получилось — см. строки с ✖ выше.');
  process.exit(fine ? 0 : 1);
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) await main();

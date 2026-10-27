// Regenerates every icon from src-tauri/app-icon.json (app-icon.svg; the Android foreground and background):
// desktop and iOS sizes into src-tauri/icons, Android launcher icons into src-tauri/icons/android and the Android
// project. (`tauri icon` alone writes Android icons straight into the generated project and leaves
// src-tauri/icons/android stale — the next `npm run android:icons` would bring the old ones back.)
// Usage: npm run icons
import cli from '@tauri-apps/cli';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const ICONS = path.join(ROOT, 'src-tauri', 'icons');
const out = fs.mkdtempSync(path.join(os.tmpdir(), 'folio-icons-'));
try {
  await cli.run(['icon', path.join(ROOT, 'src-tauri', 'app-icon.json'), '-o', out], 'npm run icons');
  for (const entry of fs.readdirSync(out, { withFileTypes: true })) {
    const from = path.join(out, entry.name);
    const to = path.join(ICONS, entry.name);
    if (entry.isDirectory()) fs.rmSync(to, { recursive: true, force: true });
    fs.cpSync(from, to, { recursive: true });
  }
} finally {
  fs.rmSync(out, { recursive: true, force: true });
}
const res = spawnSync(process.execPath, [path.join(ROOT, 'scripts', 'android-icons.mjs')], { stdio: 'inherit' });
process.exit(res.status ?? 1);

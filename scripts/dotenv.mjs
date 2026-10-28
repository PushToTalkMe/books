// The project's .env file (written by scripts/env.mjs): KEY=value lines, '#' comments, values optionally in single
// or double quotes. Quotes are taken literally — no escapes — so Windows paths with backslashes stay intact.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export const ENV_FILE = path.join(ROOT, '.env');

/** Parses .env text into [key, value] pairs, in order. */
export function parseEnv(text) {
  const out = [];
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith('#')) continue;
    const m = /^(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*)$/.exec(line);
    if (!m) continue;
    let value = m[2].trim();
    const q = value[0];
    if ((q === '"' || q === "'") && value.length >= 2 && value.endsWith(q)) value = value.slice(1, -1);
    else value = value.replace(/\s+#.*$/, '');
    out.push([m[1], value]);
  }
  return out;
}

/** The .env values; {} when there is no file. */
export function readEnv(file = ENV_FILE) {
  try {
    return Object.fromEntries(parseEnv(fs.readFileSync(file, 'utf8')));
  } catch {
    return {};
  }
}

/**
 * Puts the .env values into process.env. A variable already set in the environment wins, so a value given on the
 * command line or by the system is never replaced by the file.
 */
export function loadEnv(file = ENV_FILE) {
  const values = readEnv(file);
  for (const [k, v] of Object.entries(values)) {
    if (process.env[k] === undefined || process.env[k] === '') process.env[k] = v;
  }
  return values;
}

/** A value as a .env line: single quotes when it has spaces, quotes or '#'. */
export function formatEnvLine(key, value) {
  const v = String(value);
  return /[\s#"'=]/.test(v) && !v.includes("'") ? `${key}='${v}'` : `${key}=${v}`;
}

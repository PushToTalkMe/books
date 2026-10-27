// Tesseract language data bundled with the interface (public/tessdata → dist/tessdata, see scripts/fetch-tessdata.mjs).
import { languageName } from '../lib/languages';

/** Tesseract's codes → the app's language codes, for names. */
const APP_LANG: Record<string, string> = { eng: 'en', rus: 'ru', ukr: 'uk', deu: 'de', fra: 'fr', spa: 'es', ita: 'it', pol: 'pl' };

export const ocrLangName = (code: string): string => languageName(APP_LANG[code] ?? code);

/** Where the language data is served: the app's own origin, never the internet. */
export const tessdataUrl = (): string => new URL(`${import.meta.env.BASE_URL}tessdata/`, location.href).href;

function codesOf(manifest: unknown): string[] {
  if (!manifest || typeof manifest !== 'object' || !('langs' in manifest) || !Array.isArray(manifest.langs)) return [];
  return manifest.langs.flatMap((l: unknown) =>
    l && typeof l === 'object' && 'code' in l && typeof l.code === 'string' && /^[a-z_]{3,8}$/.test(l.code) ? [l.code] : [],
  );
}

let manifest: Promise<string[]> | null = null;

/** The languages this window can read; [] when the data is missing (scripts/fetch-tessdata.mjs did not run). */
export function bundledOcrLangs(): Promise<string[]> {
  manifest ??= fetch(new URL('langs.json', tessdataUrl()))
    .then((r) => (r.ok ? r.json() : null))
    .then(codesOf)
    .catch(() => []);
  return manifest;
}

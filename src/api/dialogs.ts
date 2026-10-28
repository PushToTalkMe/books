import { open, save } from '@tauri-apps/plugin-dialog';
import { inTauri, isAndroid } from '../lib/platform';
import type { Format } from './types';

// On Android the dialog plugin turns extensions into MIME types, and .fb2 has none: a filter would hide FB2 files.
// There the picker shows every file and the core rejects unsupported ones with its own message.

const BOOK_FILTERS = [{ name: 'Книги', extensions: ['epub', 'fb2', 'zip', 'pdf', 'kfx', 'kpf', 'azw8', 'kfx-zip'] }];

const SAVE_FILTER: Record<Format, { name: string; extensions: string[] }> = {
  epub: { name: 'EPUB', extensions: ['epub'] },
  fb2: { name: 'FB2', extensions: ['fb2'] },
  fb2zip: { name: 'FB2 в ZIP', extensions: ['zip'] },
  pdf: { name: 'PDF', extensions: ['pdf'] },
  kfx: { name: 'Kindle KFX', extensions: ['kfx'] },
};

const MOCK_BOOKS = [
  'C:\\Users\\Читатель\\Книги\\The Weight of Small Rivers.epub',
  'C:\\Users\\Читатель\\Книги\\Atlas der leisen Städte.pdf',
  'C:\\Users\\Читатель\\Книги\\Northbound Letters.fb2',
];
let mockPick = 0;

/** A book file (on Android a content:// URI); null when cancelled. */
export async function pickBook(): Promise<string | null> {
  if (!inTauri) return MOCK_BOOKS[mockPick++ % MOCK_BOOKS.length];
  return open({ multiple: false, directory: false, filters: isAndroid ? undefined : BOOK_FILTERS });
}

/** Where to save the translation; null when cancelled. */
export async function pickSavePath(suggestedName: string, format: Format): Promise<string | null> {
  if (!inTauri) return `C:\\Users\\Читатель\\Документы\\${suggestedName}`;
  return save({ defaultPath: suggestedName, filters: isAndroid ? undefined : [SAVE_FILTER[format]] });
}

/** A folder (desktop only); null when cancelled. */
export async function pickFolder(): Promise<string | null> {
  if (!inTauri) return 'C:\\Users\\Читатель\\Шрифты';
  return open({ multiple: false, directory: true });
}

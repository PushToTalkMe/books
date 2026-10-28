import type { Format } from '../api/types';
import { FORMAT_EXT } from './labels';

/** «book.fb2.zip» → «book»; works with paths and content:// URIs too. */
export function baseName(fileName: string): string {
  let name = fileName.split(/[\\/]/).pop() ?? fileName;
  try {
    name = decodeURIComponent(name);
  } catch {
    // not URI-encoded
  }
  return name.replace(/\.(fb2\.zip|kfx-zip|epub|fb2|zip|pdf|kfx|kpf|azw8)$/i, '') || name;
}

/** «<original base>.<targetLang>.<ext>», e.g. «The Lighthouse.ru.epub». */
export function suggestedExportName(fileName: string, targetLang: string, format: Format): string {
  return `${baseName(fileName)}.${targetLang}.${FORMAT_EXT[format]}`;
}

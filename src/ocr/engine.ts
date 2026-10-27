// tesseract.js, loaded on the first control request. Everything comes from the app itself: the worker script and
// the WebAssembly core are bundled assets (Vite ?url), the language data is served from /tessdata.
import { createWorker, OEM, PSM, type Worker } from 'tesseract.js';
import coreLstmUrl from 'tesseract.js-core/tesseract-core-lstm.wasm.js?url';
import coreSimdUrl from 'tesseract.js-core/tesseract-core-simd-lstm.wasm.js?url';
import workerUrl from 'tesseract.js/dist/worker.min.js?url';
import type { OcrControlLine } from '../api/types';
import { tessdataUrl } from './langs';

export type Engine = Worker;

const absolute = (url: string) => new URL(url, location.href).href;

// The probe wasm-feature-detect uses: a module with one SIMD instruction.
const SIMD_PROBE = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11]);

function simdSupported(): boolean {
  try {
    return WebAssembly.validate(SIMD_PROBE);
  } catch {
    return false;
  }
}

/** A worker for a language set such as "rus+eng": LSTM engine, automatic page segmentation. */
export async function startEngine(langs: string): Promise<Engine> {
  const worker = await createWorker(langs.split('+'), OEM.LSTM_ONLY, {
    workerPath: absolute(workerUrl),
    corePath: absolute(simdSupported() ? coreSimdUrl : coreLstmUrl),
    langPath: tessdataUrl(),
    gzip: true,
    // The data is local already: no copies in IndexedDB.
    cacheMethod: 'none',
    workerBlobURL: false,
  });
  await worker.setParameters({ tessedit_pageseg_mode: PSM.AUTO });
  return worker;
}

/**
 * Lines of a page in Tesseract's own order (blocks → paragraphs → lines), each with the index of its paragraph
 * counted over the whole page: the core uses the grouping as the layout when the vision model gives no boxes.
 */
export async function readLines(worker: Engine, image: Blob): Promise<OcrControlLine[]> {
  const { data } = await worker.recognize(image, {}, { blocks: true, text: false });
  const lines: OcrControlLine[] = [];
  let paragraph = 0;
  for (const block of data.blocks ?? []) {
    for (const p of block.paragraphs) {
      for (const line of p.lines) {
        const text = line.text.replace(/\s+/g, ' ').trim();
        if (!text) continue;
        const { x0, y0, x1, y1 } = line.bbox;
        lines.push({ bbox: [x0, y0, x1, y1], text, confidence: Math.round(line.confidence * 10) / 10, paragraph });
      }
      paragraph++;
    }
  }
  return lines;
}

// The control OCR: the core sends page images ("ocr-control-request"), this window reads them with the built-in
// Tesseract and always answers (ocr_control_result) — with lines, or with an error, never silence.
// Up to 2 workers per language set on a desktop, 1 on a phone; idle workers are closed after two minutes.
import { api } from '../api/commands';
import { subscribe } from '../api/events';
import type { OcrControlLine, OcrControlRequest, OcrControlResult } from '../api/types';
import { errorMessage } from '../lib/errors';
import { isAndroid } from '../lib/platform';
import { bundledOcrLangs } from './langs';

type EngineModule = typeof import('./engine');
type Engine = Awaited<ReturnType<EngineModule['startEngine']>>;

const MAX_WORKERS = isAndroid ? 1 : 2;
const TIMEOUT_MS = 10 * 60_000;
const IDLE_MS = 2 * 60_000;

let engineModule: Promise<EngineModule> | null = null;
const loadEngine = (): Promise<EngineModule> => (engineModule ??= import('./engine'));

interface Slot {
  engine: Promise<Engine>;
  busy: boolean;
}

interface Job {
  image: Blob;
  resolve: (lines: OcrControlLine[]) => void;
  reject: (e: unknown) => void;
}

interface Pool {
  langs: string;
  slots: Slot[];
  queue: Job[];
  idle: ReturnType<typeof setTimeout> | null;
}

const pools = new Map<string, Pool>();

function read(langs: string, image: Blob): Promise<OcrControlLine[]> {
  let pool = pools.get(langs);
  if (!pool) {
    pool = { langs, slots: [], queue: [], idle: null };
    pools.set(langs, pool);
  }
  const target = pool;
  return new Promise((resolve, reject) => {
    target.queue.push({ image, resolve, reject });
    pump(target);
  });
}

function pump(pool: Pool): void {
  if (pool.idle) {
    clearTimeout(pool.idle);
    pool.idle = null;
  }
  while (pool.queue.length > 0) {
    let slot = pool.slots.find((s) => !s.busy);
    if (!slot) {
      if (pool.slots.length >= MAX_WORKERS) break;
      slot = { engine: loadEngine().then((m) => m.startEngine(pool.langs)), busy: false };
      pool.slots.push(slot);
    }
    const job = pool.queue.shift();
    if (!job) break;
    slot.busy = true;
    void run(pool, slot, job);
  }
  if (pool.queue.length === 0 && pool.slots.every((s) => !s.busy)) {
    pool.idle = setTimeout(() => close(pool), IDLE_MS);
  }
}

async function run(pool: Pool, slot: Slot, job: Job): Promise<void> {
  try {
    let engine: Engine;
    try {
      engine = await slot.engine;
    } catch (e) {
      drop(pool, slot); // could not start: the next request tries a fresh worker
      throw e;
    }
    const { readLines } = await loadEngine();
    const lines = await withTimeout(readLines(engine, job.image), TIMEOUT_MS, () => drop(pool, slot));
    job.resolve(lines);
  } catch (e) {
    job.reject(e);
  } finally {
    slot.busy = false;
    pump(pool);
  }
}

function drop(pool: Pool, slot: Slot): void {
  pool.slots = pool.slots.filter((s) => s !== slot);
  slot.engine.then((w) => w.terminate()).catch(() => undefined);
}

function close(pool: Pool): void {
  if (pool.queue.length > 0 || pool.slots.some((s) => s.busy)) return;
  for (const slot of pool.slots) slot.engine.then((w) => w.terminate()).catch(() => undefined);
  pools.delete(pool.langs);
}

function withTimeout<T>(work: Promise<T>, ms: number, onTimeout: () => void): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      onTimeout();
      reject(new Error(`Tesseract не ответил за ${Math.round(ms / 60_000)} мин`));
    }, ms);
  });
  return Promise.race([work, timeout]).finally(() => clearTimeout(timer));
}

// ---------------------------------------------------------------- requests

function decodeImage(base64: string, mime: string): Blob {
  const payload = base64.replace(/^data:[^,]*,/, '').replace(/\s+/g, '');
  const binary = atob(payload);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return new Blob([bytes], { type: mime || 'image/png' });
}

async function imageSize(blob: Blob): Promise<{ width: number; height: number }> {
  if (typeof createImageBitmap === 'function') {
    const bitmap = await createImageBitmap(blob);
    const size = { width: bitmap.width, height: bitmap.height };
    bitmap.close();
    return size;
  }
  const url = URL.createObjectURL(blob);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    return { width: img.naturalWidth, height: img.naturalHeight };
  } finally {
    URL.revokeObjectURL(url);
  }
}

async function recognize(req: OcrControlRequest): Promise<OcrControlResult> {
  const langs = req.langs
    .split('+')
    .map((l) => l.trim())
    .filter(Boolean);
  if (!langs.length) throw new Error('Не указан язык для контрольного распознавания');
  const available = await bundledOcrLangs();
  const missing = langs.filter((l) => !available.includes(l));
  if (missing.length) throw new Error(`Во встроенном Tesseract нет данных для языка: ${missing.join(', ')}`);
  if (!req.image) throw new Error('Пустая картинка страницы');
  const blob = decodeImage(req.image, req.mime);
  let size: { width: number; height: number };
  try {
    size = await imageSize(blob);
  } catch {
    throw new Error(`Не удалось открыть картинку страницы (${req.mime || 'неизвестный формат'})`);
  }
  const lines = await read(langs.join('+'), blob);
  return { ...size, lines };
}

async function answer(req: OcrControlRequest): Promise<void> {
  let result: OcrControlResult | null = null;
  let error: string | null = null;
  try {
    result = await recognize(req);
  } catch (e) {
    error = errorMessage(e) || 'Ошибка контрольного распознавания';
  }
  try {
    await api.ocrControlResult(req.requestId, result, error);
  } catch (e) {
    console.error('Folio: could not send the control OCR result', e);
  }
}

// ---------------------------------------------------------------- start

let active = 0;
let unlisten: Promise<(() => void) | null> | null = null;
let announced = false;

/** Listens for the core's requests, then tells it which languages are here. Safe to call twice (StrictMode). */
export function startOcrControl(): () => void {
  if (active++ === 0) {
    unlisten = subscribe('ocr-control-request', (req) => void answer(req)).catch((e: unknown) => {
      console.error('Folio: cannot listen for control OCR requests', e);
      return null;
    });
    void unlisten.then(async (un) => {
      if (!un || announced) return;
      announced = true;
      try {
        await api.ocrControlReady(await bundledOcrLangs());
      } catch (e) {
        announced = false;
        console.error('Folio: ocr_control_ready failed', e);
      }
    });
  }
  return () => {
    if (--active > 0) return;
    const u = unlisten;
    unlisten = null;
    void u?.then((un) => un?.());
  };
}

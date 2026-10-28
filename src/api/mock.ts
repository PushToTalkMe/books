// In-memory stand-in for the Rust core, used when the interface runs in a plain browser (`npm run dev`).
// A few sample books in different states; a running job translates units on a timer and emits the same events
// the core does. Open the page with ?mock=empty to start with no books and no model servers.

import { STAGE_LABEL, stagesOf } from '../lib/labels';
import { plainText } from '../lib/tagged';
import type { CommandHandlers } from './commands';
import type { EventMap, EventName } from './events';
import { birdsPool, GENERATED_GLOSSARY, SEEDS, type BookSeed, type ChapterSeed, type Pair } from './mockData';
import { applyControl, layoutPage, PAGE_H, PAGE_W, pagePicture, recognizedBlocks, SCAN_SEEDS, toBase64, type ScanBookSeed } from './mockScan';
import type {
  Bible,
  BlockKind,
  ChapterInfo,
  Endpoint,
  GlossaryEntry,
  Hardware,
  Issue,
  JobStatus,
  LogEntry,
  ModelPull,
  OcrControlResult,
  PageStatus,
  ProbeResult,
  Project,
  ProjectOptions,
  ProjectSummary,
  ScanBlock,
  ScanKind,
  ScanPage,
  ScanPageInfo,
  ServerInfo,
  ServerModel,
  Settings,
  StageInfo,
  StageKey,
  UnitKind,
  UnitStatus,
  UnitView,
} from './types';

// ---------------------------------------------------------------- event bus

type Listener<K extends EventName> = (payload: EventMap[K]) => void;
const listeners: { [K in EventName]: Set<Listener<K>> } = {
  'job-progress': new Set(),
  'job-log': new Set(),
  'project-changed': new Set(),
  'ocr-control-request': new Set(),
  'model-pull': new Set(),
};

export const bus = {
  on<K extends EventName>(name: K, cb: Listener<K>): () => void {
    const set: Set<Listener<K>> = listeners[name];
    // A wrapper per subscription: subscribing the same function twice must give two independent subscriptions.
    const entry: Listener<K> = (payload) => cb(payload);
    set.add(entry);
    return () => {
      set.delete(entry);
    };
  },
  emit<K extends EventName>(name: K, payload: EventMap[K]): void {
    const set: Set<Listener<K>> = listeners[name];
    for (const cb of [...set]) cb(payload);
  },
};

// ---------------------------------------------------------------- state

interface MockUnit extends UnitView {
  /** What the simulated translator will write. */
  future: string;
  futureIssues: Issue[];
}

interface MockProject {
  id: string;
  title: string;
  authors: string[];
  format: ProjectSummary['format'];
  fileName: string;
  createdAt: number;
  updatedAt: number;
  sourceLang: string;
  targetLang: string;
  status: JobStatus;
  stage: StageKey | null;
  error: string | null;
  options: ProjectOptions;
  stages: StageInfo[];
  warnings: string[];
  declaredLang: string | null;
  detectedLang: string | null;
  chapterTitles: string[];
  units: MockUnit[];
  words: number;
  bible: Bible;
  log: LogEntry[];
  timer: ReturnType<typeof setInterval> | null;
  /** What a waiting job asks the user to check. */
  waiting: StageKey | null;
  scan: MockScan | null;
  /** A page is being recognized right now. */
  ocrBusy: boolean;
  /** What the glossary stage "finds" (otherwise a generic sample). */
  autoGlossary: Omit<GlossaryEntry, 'id'>[] | null;
}

interface MockScanPage {
  index: number;
  status: PageStatus;
  engine: string;
  blocks: ScanBlock[];
  warnings: string[];
}

interface MockScan {
  kind: ScanKind;
  seed: ScanBookSeed;
  pages: MockScanPage[];
}

const empty = typeof location !== 'undefined' && new URLSearchParams(location.search).get('mock') === 'empty';
const now = Date.now();
const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;

let settings: Settings = empty
  ? { endpoints: [], translator: null, reviewer: null, editor: null, recognizer: null, controlOcr: true, targetLang: 'ru', fontDir: '', calibreDir: '' }
  : {
      endpoints: [
        {
          id: 'ep-desktop',
          name: 'ПК в комнате — Gemma 3 27B',
          kind: 'ollama',
          url: 'http://192.168.1.20:11434',
          model: 'gemma3:27b',
          apiKey: '',
          contextSize: 16384,
          temperature: 0.4,
          parallel: 2,
          thinking: false,
        },
        {
          id: 'ep-laptop',
          name: 'Ноутбук — Qwen3 14B',
          kind: 'openai',
          url: 'http://192.168.1.31:1234/v1',
          model: 'qwen/qwen3-14b',
          apiKey: '',
          contextSize: 32768,
          temperature: 0.3,
          parallel: 1,
          thinking: true,
        },
        {
          id: 'ep-vision',
          name: 'Мини-ПК — GLM-OCR',
          kind: 'ollama',
          url: 'http://192.168.1.42:11434',
          model: 'glm-ocr',
          apiKey: '',
          contextSize: 16384,
          temperature: 0.1,
          parallel: 1,
          thinking: false,
        },
      ],
      translator: 'ep-desktop',
      reviewer: 'ep-laptop',
      editor: null,
      recognizer: 'ep-vision',
      controlOcr: true,
      targetLang: 'ru',
      fontDir: '',
      calibreDir: '',
    };

/** Tesseract languages the window said it can read (ocr_control_ready). */
let controlLangs: string[] = [];
let nextRequestId = 1;
const controlAnswers = new Map<number, (r: { result: OcrControlResult | null; error: string | null }) => void>();

const projects: MockProject[] = [];

// Deterministic pseudo-random numbers so the sample data looks the same on every reload.
let seed = 20261027;
function rnd(): number {
  seed = (seed * 1664525 + 1013904223) % 4294967296;
  return seed / 4294967296;
}

const clone = <T>(v: T): T => structuredClone(v);
const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const wordCount = (s: string) => plainText(s).split(/\s+/).filter(Boolean).length;

function defaultOptions(sourceLang: string, targetLang: string, over: Partial<ProjectOptions> = {}): ProjectOptions {
  return {
    sourceLang,
    targetLang,
    quality: 'standard',
    analysis: true,
    review: true,
    polish: false,
    pauseForGlossary: false,
    pauseAfterOcr: false,
    chunkTokens: 1200,
    notes: '',
    translator: null,
    reviewer: null,
    editor: null,
    ...over,
  };
}

function enabled(o: ProjectOptions, key: StageKey): boolean {
  switch (key) {
    case 'analysis':
    case 'glossary':
      return o.analysis;
    case 'review':
      return o.review;
    case 'polish':
    case 'final':
      return o.polish;
    default:
      return true;
  }
}

function freshStages(o: ProjectOptions, scan = false): StageInfo[] {
  return stagesOf(scan).map((key) => ({ key, state: enabled(o, key) ? 'pending' : 'skipped', done: 0, total: 0 }));
}

function chapterUnits(ch: ChapterSeed, ci: number, pool: Pair[]) {
  const list = ch.units ? [...ch.units] : [{ kind: 'heading' as const, s: `${ci + 1}. ${ch.title}`, t: `${ci + 1}. ${ch.titleT}` }];
  for (let k = 0; k < (ch.generated ?? 0); k++) {
    const a = pool[(ci * 7 + k) % pool.length];
    let b = pool[(ci * 3 + k * 5 + 1) % pool.length];
    if (b === a) b = pool[(pool.indexOf(a) + 1) % pool.length];
    list.push(k % 3 === 2 ? { s: a.s, t: a.t } : { s: `${a.s} ${b.s}`, t: `${a.t} ${b.t}` });
  }
  return list;
}

function build(s: BookSeed, createdAt: number): MockProject {
  const options = defaultOptions(s.sourceLang, s.targetLang, s.options);
  const units: MockUnit[] = [];
  let id = 1;
  s.chapters.forEach((ch, ci) => {
    for (const u of chapterUnits(ch, ci, s.pool)) {
      units.push({
        id: id++,
        chapter: ci,
        kind: 'kind' in u && u.kind ? u.kind : 'paragraph',
        source: u.s,
        translation: null,
        status: 'pending',
        issues: [],
        locked: false,
        future: u.t,
        futureIssues: 'issues' in u && u.issues ? u.issues : [],
      });
    }
  });
  return {
    id: s.id,
    title: s.title,
    authors: s.authors,
    format: s.format,
    fileName: s.fileName,
    createdAt,
    updatedAt: createdAt,
    sourceLang: s.sourceLang,
    targetLang: s.targetLang,
    status: 'idle',
    stage: null,
    error: null,
    options,
    stages: freshStages(options),
    warnings: s.warnings,
    declaredLang: s.declaredLang,
    detectedLang: s.detectedLang,
    chapterTitles: s.chapters.map((c) => c.title),
    units,
    words: units.reduce((n, u) => n + wordCount(u.source), 0),
    bible: {
      synopsis: s.synopsis,
      style: s.style,
      chapterSummaries: s.synopsis ? s.chapters.map((c) => c.summary) : [],
      glossary: s.glossary.map((g, i) => ({ ...g, id: `${s.id}-g${i + 1}` })),
    },
    log: [],
    timer: null,
    waiting: null,
    scan: null,
    ocrBusy: false,
    autoGlossary: null,
  };
}

// ---------------------------------------------------------------- scans

function buildScan(s: ScanBookSeed, createdAt: number): MockProject {
  const options = defaultOptions(s.sourceLang, s.targetLang, s.options);
  const pages: MockScanPage[] = s.pages.map((printed, index) => {
    const status = s.recognized?.[index] ?? 'pending';
    return {
      index,
      status,
      engine: status === 'pending' ? '' : s.engine,
      blocks: status === 'pending' ? [] : recognizedBlocks(printed),
      warnings: index === 3 && status !== 'pending' ? ['Нижняя часть страницы бледная: сноска распознана с низкой уверенностью.'] : [],
    };
  });
  return {
    id: s.id,
    title: s.title,
    authors: s.authors,
    format: s.format,
    fileName: s.fileName,
    createdAt,
    updatedAt: createdAt,
    sourceLang: s.sourceLang,
    targetLang: s.targetLang,
    status: 'idle',
    stage: null,
    error: null,
    options,
    stages: freshStages(options, true),
    warnings: s.scan === 'epubImages' ? ['Все страницы книги — картинки: она будет распознана и сохранена как текстовый EPUB.'] : [],
    declaredLang: null,
    detectedLang: s.sourceLang,
    chapterTitles: [],
    units: [],
    words: 0,
    bible: { synopsis: '', style: '', chapterSummaries: [], glossary: [] },
    log: [],
    timer: null,
    waiting: null,
    scan: { kind: s.scan, seed: s, pages },
    ocrBusy: false,
    autoGlossary: s.glossary,
  };
}

const UNIT_OF: Partial<Record<BlockKind, UnitKind>> = {
  heading: 'heading',
  paragraph: 'paragraph',
  verse: 'verse',
  note: 'note',
  caption: 'caption',
  table: 'paragraph',
  other: 'meta',
};

/** After the pages are checked: their text becomes the book's units; a heading starts a chapter. */
function unitsFromPages(p: MockProject): void {
  if (!p.scan) return;
  const titles: string[] = [];
  const units: MockUnit[] = [];
  let id = 1;
  for (const page of p.scan.pages) {
    const printed = layoutPage(p.scan.seed.pages[page.index]);
    page.blocks.forEach((b, i) => {
      const kind = UNIT_OF[b.kind];
      if (!kind || !b.text.trim()) return;
      if (b.kind === 'heading' || titles.length === 0) titles.push(plainText(b.text));
      units.push({
        id: id++,
        chapter: titles.length - 1,
        kind,
        source: b.text,
        translation: null,
        status: 'pending',
        issues: [],
        locked: false,
        future: printed[i]?.block.t ?? b.text,
        futureIssues: [],
      });
    });
  }
  p.chapterTitles = titles;
  p.units = units;
  p.words = units.reduce((n, u) => n + wordCount(u.source), 0);
}

const scanInfo = (page: MockScanPage): ScanPageInfo => ({
  index: page.index,
  status: page.status,
  blocks: page.blocks.length,
  flagged: page.blocks.filter((b) => b.flags.length > 0 && !b.edited).length,
});

function scanPageOf(id: string, index: number): { p: MockProject; page: MockScanPage } {
  const p = find(id);
  const page = p.scan?.pages[index];
  if (!page) throw new Error(p.scan ? `Страницы ${index + 1} нет в книге.` : 'Эта книга — не скан.');
  return { p, page };
}

const pageView = (page: MockScanPage): ScanPage => ({
  index: page.index,
  width: PAGE_W,
  height: PAGE_H,
  status: page.status,
  engine: page.engine,
  blocks: clone(page.blocks),
  warnings: [...page.warnings],
});

const TESSERACT_LANG: Record<string, string> = { en: 'eng', ru: 'rus', uk: 'ukr', de: 'deu', fr: 'fra', es: 'spa', it: 'ita', pl: 'pol' };

/** Asks the window to read the page with the built-in Tesseract, like the core does; null when it can't or won't. */
async function controlRead(p: MockProject, page: MockScanPage): Promise<{ result: OcrControlResult | null; error: string | null } | null> {
  const lang = TESSERACT_LANG[p.options.sourceLang];
  if (!settings.controlOcr || !lang || !controlLangs.includes(lang) || !p.scan) return null;
  const png = await pagePicture(`${p.id}:${page.index}`, p.scan.seed.pages[page.index], p.scan.kind !== 'epubImages');
  const requestId = nextRequestId++;
  const answer = new Promise<{ result: OcrControlResult | null; error: string | null }>((resolve) => {
    controlAnswers.set(requestId, resolve);
    setTimeout(() => {
      if (controlAnswers.delete(requestId)) resolve({ result: null, error: 'нет ответа за 3 минуты' });
    }, 180_000);
  });
  bus.emit('ocr-control-request', { requestId, image: toBase64(png), mime: 'image/png', langs: lang });
  return answer;
}

/** One page through the sample recognizer (and the window's Tesseract). */
async function recognizePage(p: MockProject, page: MockScanPage): Promise<void> {
  if (!p.scan) return;
  await sleep(1200);
  const printed = p.scan.seed.pages[page.index];
  page.blocks = recognizedBlocks(printed);
  page.engine = p.scan.seed.engine;
  page.warnings = [];
  page.status = 'recognized';
  const control = await controlRead(p, page);
  const n = page.index + 1;
  if (!control) log(p, 'info', `Страница ${n}: блоков ${page.blocks.length}`);
  else if (control.result) {
    const lines = control.result.lines;
    const avg = lines.length ? Math.round(lines.reduce((s, l) => s + l.confidence, 0) / lines.length) : 0;
    const differing = applyControl(page.blocks, control.result);
    log(
      p,
      differing ? 'warn' : 'info',
      `Страница ${n}: блоков ${page.blocks.length}; Tesseract — строк ${lines.length}, уверенность ${avg} %${differing ? `, расходится в ${differing}` : ''}`,
    );
  } else {
    log(p, 'warn', `Страница ${n}: контрольное распознавание не удалось — ${control.error ?? 'без ответа'}`);
  }
}

/** Recognition is over: wait for the user's check, or go straight on. */
function afterOcr(p: MockProject): void {
  if (p.options.pauseAfterOcr) {
    stopTimer(p);
    p.status = 'waiting';
    p.waiting = 'ocr';
    log(p, 'info', 'Распознавание закончено. Пауза — проверьте страницы на вкладке «Страницы»');
  } else {
    unitsFromPages(p);
  }
  changed(p);
}

function translateUnit(u: MockUnit, status: UnitStatus = 'draft') {
  u.translation = u.future;
  u.status = status;
  u.issues = clone(u.futureIssues);
}

function setStage(p: MockProject, key: StageKey, state: StageInfo['state'], done?: number) {
  const st = p.stages.find((s) => s.key === key);
  if (!st) return;
  st.state = state;
  st.total = stageTotal(p, key);
  st.done = done ?? (state === 'done' ? st.total : 0);
}

function stageTotal(p: MockProject, key: StageKey): number {
  if (key === 'ocr') return p.scan?.pages.length ?? 0;
  if (key === 'structure') return 2;
  if (key === 'analysis' || key === 'final') return p.chapterTitles.length;
  if (key === 'glossary') return 3;
  return p.units.length;
}

const addLog = (p: MockProject, ago: number, level: LogEntry['level'], text: string) =>
  p.log.push({ time: now - ago, level, text });

function seedState() {
  if (empty) return;
  const [almanacSeed, saltSeed, lindenauSeed, birdsSeed] = SEEDS;

  // Running: translating chapter 3.
  const almanac = build(almanacSeed, now - 50 * MIN);
  for (const u of almanac.units) if (u.chapter < 2 || (u.chapter === 2 && u.id <= 41)) translateUnit(u);
  almanac.status = 'running';
  almanac.stage = 'translate';
  setStage(almanac, 'analysis', 'done');
  setStage(almanac, 'glossary', 'done');
  setStage(almanac, 'translate', 'running', almanac.units.filter((u) => u.translation !== null).length);
  addLog(almanac, 50 * MIN, 'info', `Книга открыта: 12 глав, ${almanac.units.length.toLocaleString('ru-RU')} фрагментов`);
  addLog(almanac, 49 * MIN, 'info', 'Запуск: качество «Стандарт»; переводчик — ПК в комнате — Gemma 3 27B, рецензент — Ноутбук — Qwen3 14B');
  addLog(almanac, 48 * MIN, 'info', 'Этап «Анализ книги»: читаю 12 глав');
  addLog(almanac, 31 * MIN, 'info', 'Анализ книги завершён: краткое содержание 12 глав, 11 имён и терминов');
  addLog(almanac, 29 * MIN, 'info', 'Этап «Глоссарий и стиль» завершён: 11 записей, памятка по стилю');
  addLog(almanac, 28 * MIN, 'info', 'Этап «Перевод»: фрагменты по ~1 200 токенов');
  addLog(almanac, 22 * MIN, 'warn', 'Фрагмент 9: название «Терпеливая» расходится с глоссарием («Терпение») — отмечено для проверки');
  addLog(almanac, 14 * MIN, 'warn', 'Сервер ответил 503 (модель загружается) — повтор через 10 с');
  addLog(almanac, 14 * MIN - 12_000, 'info', 'Связь с сервером восстановлена');
  addLog(almanac, 4 * MIN, 'info', 'Глава 2 «The Harbourmaster»: переведено 13 фрагментов');

  // Waiting for the user to check the glossary.
  const salt = build(saltSeed, now - DAY - 3 * HOUR);
  salt.status = 'waiting';
  salt.waiting = 'glossary';
  salt.stage = 'glossary';
  setStage(salt, 'analysis', 'done');
  setStage(salt, 'glossary', 'done');
  salt.updatedAt = now - DAY - HOUR;
  addLog(salt, DAY + 3 * HOUR, 'info', 'Книга открыта: 8 глав');
  addLog(salt, DAY + 3 * HOUR - MIN, 'warn', 'В файле две аннотации; использована первая');
  addLog(salt, DAY + 2 * HOUR, 'info', 'Анализ книги завершён: краткое содержание 8 глав');
  addLog(salt, DAY + HOUR, 'info', 'Глоссарий готов: 8 записей. Пауза — проверьте имена и термины на вкладке «Глоссарий»');

  // Finished, with review and editing.
  const lindenau = build(lindenauSeed, now - 4 * DAY);
  lindenau.units.forEach((u, k) => {
    translateUnit(u, k % 4 === 0 ? 'reviewed' : 'polished');
    if (k % 11 === 5) {
      u.issues.push({ kind: 'mistranslation', severity: 'major', text: 'В черновике было «тридцать» вместо «тринадцать» — исправлено.', stage: 'review', fixed: true });
    }
    if (k % 23 === 7) {
      u.issues.push({ kind: 'style', severity: 'minor', text: 'Повтор слова «часы» в соседних предложениях.', stage: 'final', fixed: false });
    }
    if (k === 3 || k === 40) {
      u.translation = `${u.future.replace(/\.$/, '')} — так она говорила.`;
      u.status = 'edited';
      u.locked = true;
    }
  });
  lindenau.status = 'done';
  for (const key of stagesOf(false)) setStage(lindenau, key, 'done');
  lindenau.updatedAt = now - 2 * DAY;
  addLog(lindenau, 4 * DAY, 'info', 'Книга открыта: 6 глав, PDF 214 страниц');
  addLog(lindenau, 4 * DAY - MIN, 'warn', 'Страницы 3 и 47 — сканы без текстового слоя');
  addLog(lindenau, 3 * DAY, 'info', 'Перевод завершён, начинаю проверку');
  addLog(lindenau, 2 * DAY + 5 * HOUR, 'info', 'Проверка завершена: исправлено 14 замечаний');
  addLog(lindenau, 2 * DAY, 'info', 'Перевод готов: можно сохранять книгу');

  // Just imported.
  const birds = build(birdsSeed, now - 2 * HOUR);
  addLog(birds, 2 * HOUR, 'info', `Книга открыта: 5 глав, ${birds.units.length} фрагментов`);

  // A scan, recognized and waiting for the user to check the pages.
  const [weatherSeed, lettersSeed] = SCAN_SEEDS;
  const weather = buildScan(weatherSeed, now - 5 * HOUR);
  weather.status = 'waiting';
  weather.waiting = 'ocr';
  weather.stage = 'structure';
  setStage(weather, 'ocr', 'done');
  setStage(weather, 'structure', 'done');
  weather.updatedAt = now - 3 * HOUR;
  addLog(weather, 5 * HOUR, 'info', 'Книга открыта: PDF из 8 страниц-картинок, текстового слоя нет');
  addLog(weather, 5 * HOUR - MIN, 'info', 'Этап «Распознавание»: модель glm-ocr, исправления — gemma3:27b, контроль — Tesseract (eng)');
  addLog(weather, 4 * HOUR, 'warn', 'Страница 4: нижняя часть бледная, сноска распознана с низкой уверенностью');
  addLog(weather, 3 * HOUR, 'info', 'Распознавание закончено: 8 страниц, 26 блоков, замечаний — 6. Пауза — проверьте страницы');

  // A scanned EPUB nobody has started yet.
  const letters = buildScan(lettersSeed, now - 40 * MIN);
  addLog(letters, 40 * MIN, 'info', 'Книга открыта: EPUB из 5 страниц-картинок — после распознавания станет текстовым EPUB');

  projects.push(almanac, weather, salt, lindenau, letters, birds);
  startTimer(almanac);
}

// ---------------------------------------------------------------- views

function chaptersOf(p: MockProject): ChapterInfo[] {
  const list = p.chapterTitles.map((title, index) => ({ index, title, units: 0, translated: 0, issues: 0 }));
  for (const u of p.units) {
    const c = list[u.chapter];
    c.units++;
    if (u.translation !== null) c.translated++;
    c.issues += u.issues.filter((i) => !i.fixed).length;
  }
  return list;
}

const WEIGHT: Record<StageKey, number> = { ocr: 0.15, structure: 0.02, analysis: 0.08, glossary: 0.04, translate: 0.58, review: 0.2, polish: 0.07, final: 0.03 };
// Seconds one step of a stage takes on a real server: used for a plausible ETA.
const STEP_SEC: Record<StageKey, number> = { ocr: 25, structure: 20, analysis: 45, glossary: 40, translate: 7, review: 3, polish: 3, final: 25 };

function progressOf(p: MockProject): number {
  if (p.status === 'done') return 1;
  let total = 0;
  let done = 0;
  for (const s of p.stages) {
    if (s.state === 'skipped') continue;
    total += WEIGHT[s.key];
    if (s.state === 'done') done += WEIGHT[s.key];
    else if (s.state === 'running' && s.total > 0) done += (WEIGHT[s.key] * s.done) / s.total;
  }
  return total ? done / total : 0;
}

function etaOf(p: MockProject): number {
  let sec = 0;
  for (const s of p.stages) {
    if (s.state === 'running') sec += (s.total - s.done) * STEP_SEC[s.key];
    else if (s.state === 'pending') sec += stageTotal(p, s.key) * STEP_SEC[s.key];
  }
  return sec;
}

function summaryOf(p: MockProject): ProjectSummary {
  return {
    id: p.id,
    title: p.title,
    authors: [...p.authors],
    format: p.format,
    fileName: p.fileName,
    createdAt: p.createdAt,
    updatedAt: p.updatedAt,
    sourceLang: p.options.sourceLang,
    targetLang: p.options.targetLang,
    status: p.status,
    stage: p.stage,
    progress: progressOf(p),
    units: p.units.length,
    translated: p.units.filter((u) => u.translation !== null).length,
    words: p.words,
    error: p.error,
    scan: p.scan?.kind ?? null,
    pages: p.scan?.pages.length ?? 0,
    waiting: p.status === 'waiting' ? p.waiting : null,
  };
}

function projectOf(p: MockProject): Project {
  return {
    ...summaryOf(p),
    options: clone(p.options),
    stages: clone(p.stages),
    chapters: chaptersOf(p),
    warnings: [...p.warnings],
    declaredLang: p.declaredLang,
    detectedLang: p.detectedLang,
  };
}

const unitView = (u: MockUnit): UnitView => ({
  id: u.id,
  chapter: u.chapter,
  kind: u.kind,
  source: u.source,
  translation: u.translation,
  status: u.status,
  issues: clone(u.issues),
  locked: u.locked,
});

function find(id: string): MockProject {
  const p = projects.find((x) => x.id === id);
  if (!p) throw new Error('Книга не найдена — возможно, её удалили.');
  return p;
}

// ---------------------------------------------------------------- the simulated job

const TICK_MS = 900;

function log(p: MockProject, level: LogEntry['level'], text: string) {
  const entry: LogEntry = { time: Date.now(), level, text };
  p.log.push(entry);
  bus.emit('job-log', { projectId: p.id, entry });
}

const changed = (p: MockProject) => bus.emit('project-changed', { projectId: p.id });

function emitProgress(p: MockProject) {
  const st = p.stages.find((s) => s.state === 'running');
  const running = p.status === 'running';
  bus.emit('job-progress', {
    projectId: p.id,
    status: p.status,
    stage: p.stage,
    done: st?.done ?? 0,
    total: st?.total ?? 0,
    progress: progressOf(p),
    message: messageOf(p, st),
    tokensPerSec: running && (st?.key === 'translate' || st?.key === 'review' || st?.key === 'polish') ? 16 + rnd() * 10 : null,
    etaSec: running ? etaOf(p) : null,
  });
}

function messageOf(p: MockProject, st: StageInfo | undefined): string {
  if (p.status === 'paused') return 'На паузе';
  if (p.status === 'waiting') return p.waiting === 'ocr' ? 'Проверьте страницы и продолжите' : 'Проверьте глоссарий и продолжите';
  if (p.status === 'done') return 'Перевод готов';
  if (p.status === 'error') return p.error ?? 'Ошибка';
  if (!st) return '';
  const chapters = p.chapterTitles.length;
  switch (st.key) {
    case 'ocr':
      return `Страница ${Math.min(st.done + 1, st.total)} из ${st.total} · распознавание`;
    case 'structure':
      return st.done === 0 ? 'Структура книги: ищу оглавление' : 'Структура книги: заголовки частей и глав';
    case 'analysis':
      return `Читаю главу ${Math.min(st.done + 1, chapters)} из ${chapters}`;
    case 'glossary':
      return ['Собираю персонажей и имена', 'Составляю глоссарий терминов', 'Описываю стиль книги'][Math.min(st.done, 2)];
    case 'final':
      return `Сверка главы ${Math.min(st.done + 1, chapters)} из ${chapters}`;
    default: {
      const next = p.units.find((u) => (st.key === 'translate' ? u.translation === null : !u.locked && u.status === (st.key === 'review' ? 'draft' : 'reviewed')));
      const ch = (next?.chapter ?? chapters - 1) + 1;
      const what = st.key === 'translate' ? 'перевод' : st.key === 'review' ? 'проверка' : 'редактура';
      return `Глава ${ch} из ${chapters} · ${what}`;
    }
  }
}

function startTimer(p: MockProject) {
  if (!p.timer) p.timer = setInterval(() => tick(p), TICK_MS);
}

function stopTimer(p: MockProject) {
  if (p.timer) clearInterval(p.timer);
  p.timer = null;
}

/** Starts the next pending stage; false when nothing is left. */
function beginNext(p: MockProject): boolean {
  const next = p.stages.find((s) => s.state === 'pending');
  if (!next) return false;
  setStage(p, next.key, 'running', next.key === 'translate' ? p.units.filter((u) => u.translation !== null).length : 0);
  p.stage = next.key;
  log(p, 'info', `Этап «${STAGE_LABEL[next.key]}»`);
  return true;
}

function finish(p: MockProject) {
  stopTimer(p);
  p.status = 'done';
  p.stage = null;
  log(p, 'info', 'Перевод готов: можно сохранять книгу');
  changed(p);
}

function completeStage(p: MockProject, st: StageInfo) {
  st.state = 'done';
  st.done = st.total;
  log(p, 'info', `Этап «${STAGE_LABEL[st.key]}» завершён`);
  changed(p);
}

const RANK: Record<UnitStatus, number> = { pending: 0, draft: 1, reviewed: 2, polished: 3, edited: 4 };

function tick(p: MockProject) {
  let st = p.stages.find((s) => s.state === 'running');
  if (!st) {
    if (!beginNext(p)) return finish(p);
    st = p.stages.find((s) => s.state === 'running');
    if (!st) return;
  }
  p.updatedAt = Date.now();

  switch (st.key) {
    case 'ocr': {
      if (p.ocrBusy || !p.scan) break; // a page is being read
      const page = p.scan.pages.find((pg) => pg.status === 'pending');
      if (!page) {
        completeStage(p, st);
        break;
      }
      p.ocrBusy = true;
      const stage = st;
      const scan = p.scan;
      void recognizePage(p, page).finally(() => {
        p.ocrBusy = false;
        stage.done = scan.pages.filter((pg) => pg.status !== 'pending').length;
        p.updatedAt = Date.now();
        changed(p);
        emitProgress(p);
      });
      break;
    }
    case 'structure': {
      // The model marks the printed contents and the chapter titles; then the pages wait for the user's check.
      st.done++;
      if (st.done >= st.total) {
        log(p, 'info', 'Структура книги: печатного оглавления не найдено; заголовков частей и глав — 2');
        completeStage(p, st);
        afterOcr(p);
      }
      break;
    }
    case 'analysis': {
      st.done++;
      log(p, 'info', `Глава ${st.done} «${p.chapterTitles[st.done - 1]}»: краткое содержание готово`);
      if (st.done >= st.total) {
        if (!p.bible.chapterSummaries.length) p.bible.chapterSummaries = p.chapterTitles.map((t) => `Краткое содержание главы «${t}».`);
        completeStage(p, st);
      }
      break;
    }
    case 'glossary': {
      st.done++;
      if (st.done >= st.total) {
        if (!p.bible.glossary.length) {
          p.bible.glossary = (p.autoGlossary ?? GENERATED_GLOSSARY).map((g, i) => ({ ...g, id: `${p.id}-auto${i + 1}` }));
          p.bible.synopsis ||=
            p.scan?.seed.synopsis ?? 'Шутливый справочник о вымышленных птицах: где они гнездятся, как звучат и почему их никто не видел.';
          p.bible.style ||= p.scan?.seed.style ?? 'Ироничный научно-популярный тон, короткие главы, серьёзная интонация при несерьёзном предмете.';
        }
        completeStage(p, st);
        if (p.options.pauseForGlossary) {
          stopTimer(p);
          p.status = 'waiting';
          p.waiting = 'glossary';
          log(p, 'info', `Глоссарий готов: ${p.bible.glossary.length} записей. Пауза — проверьте имена и термины`);
        }
      }
      break;
    }
    case 'translate': {
      const u = p.units.find((x) => x.translation === null);
      if (!u) {
        completeStage(p, st);
        break;
      }
      translateUnit(u);
      if (u.id % 29 === 0) u.issues.push({ kind: 'style', severity: 'minor', text: 'Слишком длинное предложение: возможно, стоит разбить.', stage: 'check', fixed: false });
      st.done = p.units.filter((x) => x.translation !== null).length;
      if (u.id % 5 === 0) changed(p);
      if (u.id % 40 === 0) log(p, 'info', `Переведено ${st.done.toLocaleString('ru-RU')} из ${st.total.toLocaleString('ru-RU')}`);
      if (u.id % 57 === 0) log(p, 'warn', `Фрагмент ${u.id}: модель потеряла тег — исправлено повторным запросом`);
      const nextUnit = p.units.find((x) => x.translation === null);
      if (nextUnit && nextUnit.chapter !== u.chapter) log(p, 'info', `Глава ${u.chapter + 1} «${p.chapterTitles[u.chapter]}» переведена`);
      break;
    }
    case 'review':
    case 'polish': {
      const target: UnitStatus = st.key === 'review' ? 'reviewed' : 'polished';
      const batch = p.units.filter((x) => !x.locked && x.translation !== null && RANK[x.status] < RANK[target]).slice(0, 3);
      for (const u of batch) {
        u.status = target;
        for (const i of u.issues) if (i.kind !== 'names') i.fixed = true;
        if (st.key === 'review' && u.id % 13 === 0) {
          u.issues.push({ kind: 'mistranslation', severity: 'major', text: 'Смысл фразы передан неточно — исправлено.', stage: 'review', fixed: true });
        }
      }
      st.done = p.units.filter((x) => x.locked || RANK[x.status] >= RANK[target]).length;
      if (batch.length && batch[0].id % 4 === 0) changed(p);
      if (!batch.length) completeStage(p, st);
      break;
    }
    case 'final': {
      st.done++;
      if (st.done >= st.total) completeStage(p, st);
      break;
    }
  }
  if (p.status === 'running' && !p.stages.some((s) => s.state === 'running' || s.state === 'pending')) finish(p);
  emitProgress(p);
}

// ---------------------------------------------------------------- probe / hardware

const MODELS: Record<Endpoint['kind'], { name: string; ctx: number }[]> = {
  ollama: [
    { name: 'gemma3:27b', ctx: 131072 },
    { name: 'gemma3:12b', ctx: 131072 },
    { name: 'qwen3:14b', ctx: 40960 },
    { name: 'mistral-small3.2:24b', ctx: 131072 },
    { name: 'aya-expanse:32b', ctx: 8192 },
    { name: 'glm-ocr', ctx: 16384 },
    { name: 'qwen3-vl:8b', ctx: 131072 },
  ],
  openai: [
    { name: 'google/gemma-3-27b', ctx: 32768 },
    { name: 'qwen/qwen3-14b', ctx: 32768 },
    { name: 'mistralai/mistral-small-3.2', ctx: 32768 },
  ],
};

async function probe(e: Endpoint): Promise<ProbeResult> {
  const ms = Math.round(300 + rnd() * 1200);
  await sleep(Math.min(ms, 900));
  const fail = (error: string): ProbeResult => ({ ok: false, models: [], contextSize: null, reply: null, ms, error });
  if (!/^https?:\/\//i.test(e.url.trim())) return fail('Адрес должен начинаться с http:// или https://');
  if (/localhost|127\.0\.0\.1/.test(e.url)) {
    return fail('Не удалось подключиться: соединение отклонено. «localhost» — это само устройство с Folio; укажите IP-адрес компьютера, где запущен сервер.');
  }
  if (e.kind === 'openai' && !/\/v1\/?$/.test(e.url)) return fail('Сервер ответил 404 на /models. Для OpenAI-совместимых серверов адрес обычно заканчивается на /v1.');
  const list = MODELS[e.kind];
  const models = list.map((m) => m.name);
  if (!e.model) return { ok: true, models, contextSize: null, reply: null, ms, error: null };
  const model = list.find((m) => m.name === e.model);
  if (!model) return { ...fail(`Модель «${e.model}» не найдена на сервере.`), models };
  return { ok: true, models, contextSize: model.ctx, reply: 'Связь есть. Готов переводить.', ms, error: null };
}

// ---------------------------------------------------------------- models on the server, downloads

const GB = 1024 ** 3;
/** Approximate download sizes of the models the mock "library" has; anything else is unknown there. */
const LIBRARY: Record<string, { size: number; vision: boolean }> = {
  'glm-ocr': { size: 2.7 * GB, vision: true },
  'deepseek-ocr': { size: 6.7 * GB, vision: true },
  'qwen3-vl:4b-instruct': { size: 3.3 * GB, vision: true },
  'qwen3-vl:8b-instruct': { size: 6.2 * GB, vision: true },
  'qwen3-vl:32b-instruct': { size: 21 * GB, vision: true },
  'qwen3.5:9b': { size: 6.6 * GB, vision: true },
  'gemma4:12b': { size: 8 * GB, vision: true },
  'qwen2.5vl:7b': { size: 6 * GB, vision: true },
  'gemma3:12b': { size: 8.2 * GB, vision: true },
  'gemma3:27b': { size: 17 * GB, vision: true },
  'mistral-small3.2:24b': { size: 15 * GB, vision: true },
};

const withTag = (name: string) => (name.slice(name.lastIndexOf('/') + 1).includes(':') ? name : `${name}:latest`);

/** What each mock server has installed, by address. */
const installed = new Map<string, ServerModel[]>();

function installedOn(url: string): ServerModel[] {
  const key = url.trim().replace(/\/+$/, '');
  let list = installed.get(key);
  if (!list) {
    const names = key.includes('192.168.1.42') ? ['glm-ocr', 'qwen3:14b'] : MODELS.ollama.map((m) => m.name).filter((n) => n !== 'glm-ocr');
    list = names.map((n) => {
      const lib = LIBRARY[n];
      return { name: withTag(n), size: lib?.size ?? 9 * GB, vision: lib?.vision ?? false, parameters: null, quantization: 'Q4_K_M' };
    });
    installed.set(key, list);
  }
  return list;
}

interface MockPull {
  view: ModelPull;
  timer: ReturnType<typeof setInterval> | null;
}
const pulls = new Map<string, MockPull>();

async function serverModels(e: Endpoint): Promise<ServerInfo> {
  await sleep(500);
  if (!/^https?:\/\//i.test(e.url.trim()) || /localhost|127\.0\.0\.1/.test(e.url)) {
    throw new Error('нет связи с сервером модели (соединение отклонено)');
  }
  if (e.kind === 'openai') {
    return {
      kind: 'openai',
      server: 'other',
      version: null,
      canPull: false,
      models: MODELS.openai.map((m) => ({ name: m.name, size: null, vision: m.name.includes('gemma') || m.name.includes('mistral'), parameters: null, quantization: null })),
    };
  }
  return { kind: 'ollama', server: 'ollama', version: '0.40.12', canPull: true, models: clone(installedOn(e.url)) };
}

function startPull(e: Endpoint, raw: string): ModelPull {
  const model = raw.trim();
  if (!/^[A-Za-z0-9][A-Za-z0-9._:/-]*$/.test(model)) throw new Error('Название модели — как в библиотеке Ollama: например, glm-ocr или qwen3-vl:8b.');
  if (e.kind !== 'ollama') throw new Error('Скачивать модели по команде умеет Ollama.');
  const server = e.url.trim().replace(/\/+$/, '');
  const key = `${server}|${model}`;
  const running = pulls.get(key);
  if (running?.view.state === 'running') return clone(running.view);
  const lib = LIBRARY[model] ?? LIBRARY[model.replace(/:latest$/, '')];
  const now = Date.now();
  const p: MockPull = {
    view: { key, server, model, state: 'running', phase: 'start', cancellable: true, completed: 0, total: 0, speed: null, error: null, started: now, updated: now },
    timer: null,
  };
  pulls.set(key, p);
  const emit = () => bus.emit('model-pull', clone(p.view));
  emit();
  let ticks = 0;
  p.timer = setInterval(() => {
    ticks++;
    const v = p.view;
    v.updated = Date.now();
    if (ticks === 2 && !lib) {
      v.state = 'failed';
      v.error = 'Такой модели нет в библиотеке Ollama — проверьте название.';
    } else if (v.phase === 'start' && lib) {
      v.phase = 'download';
      v.total = lib.size;
    } else if (v.phase === 'download') {
      const speed = (90 + rnd() * 60) * 1024 ** 2;
      v.completed = Math.min(v.total, v.completed + speed / 2);
      v.speed = speed;
      if (v.completed >= v.total) {
        v.phase = 'verify';
        v.speed = null;
      }
    } else if (v.phase === 'verify') {
      v.phase = 'finish';
    } else if (v.phase === 'finish') {
      v.state = 'done';
      const list = installedOn(server);
      if (!list.some((m) => m.name === withTag(model))) list.push({ name: withTag(model), size: v.total, vision: lib?.vision ?? null, parameters: null, quantization: null });
    }
    if (v.state !== 'running' && p.timer) {
      clearInterval(p.timer);
      p.timer = null;
    }
    emit();
  }, 500);
  return clone(p.view);
}

function cancelPull(key: string): boolean {
  const p = pulls.get(key);
  if (!p || p.view.state !== 'running') return false;
  if (p.timer) clearInterval(p.timer);
  p.timer = null;
  p.view.state = 'cancelled';
  p.view.speed = null;
  p.view.updated = Date.now();
  bus.emit('model-pull', clone(p.view));
  return true;
}

const hardware: Hardware = {
  cpu: 'AMD Ryzen 7 5800X 8-Core Processor',
  cores: 16,
  ram: 32 * 1024 ** 3,
  gpus: [{ name: 'NVIDIA GeForce RTX 3060', vram: 12 * 1024 ** 3, shared: 16 * 1024 ** 3 }],
  os: 'Windows 11 Pro 24H2',
};

// ---------------------------------------------------------------- import

const FORMATS: [RegExp, ProjectSummary['format']][] = [
  [/\.fb2\.zip$/i, 'fb2zip'],
  [/\.zip$/i, 'fb2zip'],
  [/\.epub$/i, 'epub'],
  [/\.fb2$/i, 'fb2'],
  [/\.pdf$/i, 'pdf'],
];

let imported = 0;
async function importBook(path: string): Promise<ProjectSummary> {
  await sleep(1800);
  const fileName = path.split(/[\\/]/).pop() ?? path;
  const format = FORMATS.find(([re]) => re.test(fileName))?.[1];
  if (!format) throw new Error('Формат не поддерживается: нужен EPUB, FB2, FB2.ZIP или PDF.');
  const title = fileName.replace(/\.(fb2\.zip|zip|epub|fb2|pdf)$/i, '');
  const german = format === 'pdf';
  const lindenau = SEEDS[2];
  const seedBook: BookSeed = {
    id: `imported-${++imported}`,
    title,
    authors: [german ? 'Johanna Weiss' : 'Oliver Penrose'],
    format,
    fileName,
    sourceLang: german ? 'de' : 'en',
    targetLang: settings.targetLang,
    declaredLang: german ? null : 'en',
    detectedLang: german ? 'de' : 'en',
    warnings: german ? ['3 страницы без текстового слоя (сканы) — они останутся без перевода.'] : [],
    options: {},
    pool: german ? lindenau.pool : birdsPool,
    chapters: ['I', 'II', 'III', 'IV'].map((n, i) => ({ title: `Kapitel ${n}`, titleT: `Глава ${n}`, summary: '', generated: 18 + i * 4 })),
    synopsis: '',
    style: '',
    glossary: [],
  };
  if (!german) seedBook.chapters.forEach((c, i) => (c.title = `Chapter ${i + 1}`));
  const p = build(seedBook, Date.now());
  log(p, 'info', `Книга открыта: ${p.chapterTitles.length} главы, ${p.units.length} фрагментов, ${p.words.toLocaleString('ru-RU')} слов`);
  projects.unshift(p);
  return summaryOf(p);
}

// ---------------------------------------------------------------- commands

function wait() {
  return sleep(60 + rnd() * 160);
}

export const handlers: CommandHandlers = {
  async settings_get() {
    await wait();
    return clone(settings);
  },
  async settings_save({ settings: next }) {
    await wait();
    for (const e of next.endpoints) {
      if (!/^https?:\/\//i.test(e.url.trim())) throw new Error(`Сервер «${e.name || 'без названия'}»: адрес должен начинаться с http:// или https://`);
    }
    const ids = new Set(next.endpoints.map((e) => e.id));
    const role = (id: string | null) => (id && ids.has(id) ? id : null);
    settings = { ...clone(next), translator: role(next.translator), reviewer: role(next.reviewer), editor: role(next.editor) };
    return clone(settings);
  },
  async hardware_info() {
    await sleep(400);
    return clone(hardware);
  },
  async llm_probe({ endpoint }) {
    return probe(endpoint);
  },
  async server_models({ endpoint }) {
    return serverModels(endpoint);
  },
  async model_pull({ endpoint, model }) {
    await wait();
    return startPull(endpoint, model);
  },
  async model_pull_cancel({ key }) {
    await wait();
    return cancelPull(key);
  },
  async model_pulls() {
    await wait();
    return [...pulls.values()].map((p) => clone(p.view)).sort((a, b) => b.started - a.started);
  },
  async project_import({ path }) {
    return importBook(path);
  },
  async project_list() {
    await wait();
    return projects.map(summaryOf);
  },
  async project_get({ id }) {
    await wait();
    return projectOf(find(id));
  },
  async project_set_options({ id, options }) {
    await wait();
    const p = find(id);
    const running = p.status === 'running';
    if (running && (options.sourceLang !== p.options.sourceLang || options.targetLang !== p.options.targetLang || options.chunkTokens !== p.options.chunkTokens)) {
      throw new Error('Языки и размер фрагмента нельзя менять во время перевода — сначала поставьте его на паузу.');
    }
    p.options = clone(options);
    for (const s of p.stages) {
      if (s.state === 'pending' || s.state === 'skipped') s.state = enabled(options, s.key) ? 'pending' : 'skipped';
    }
    p.updatedAt = Date.now();
    log(p, 'info', 'Настройки книги сохранены');
    return projectOf(p);
  },
  async project_delete({ id }) {
    await wait();
    const p = find(id);
    if (p.status === 'running') throw new Error('Сначала поставьте перевод на паузу.');
    stopTimer(p);
    projects.splice(projects.indexOf(p), 1);
  },
  async project_units({ id, chapter }) {
    await wait();
    return find(id)
      .units.filter((u) => u.chapter === chapter)
      .map(unitView);
  },
  async unit_save({ id, unitId, translation, locked }) {
    await wait();
    const p = find(id);
    const u = p.units.find((x) => x.id === unitId);
    if (!u) throw new Error('Фрагмент не найден.');
    u.translation = translation;
    u.locked = locked;
    u.status = locked ? 'edited' : translation === null ? 'pending' : 'draft';
    if (locked) for (const i of u.issues) i.fixed = true;
    p.updatedAt = Date.now();
    changed(p);
    return unitView(u);
  },
  async units_redo({ id, unitIds }) {
    await wait();
    const p = find(id);
    const set = new Set(unitIds);
    for (const u of p.units) {
      if (!set.has(u.id)) continue;
      u.translation = null;
      u.status = 'pending';
      u.issues = [];
      u.locked = false;
    }
    if (p.status === 'done') {
      p.status = 'paused';
      for (const s of p.stages) if (s.state === 'done' && s.key !== 'analysis' && s.key !== 'glossary') s.state = 'pending';
      setStage(p, 'translate', 'running', p.units.filter((u) => u.translation !== null).length);
      p.stage = 'translate';
    }
    log(p, 'info', `${unitIds.length} фрагм. будут переведены заново`);
    p.updatedAt = Date.now();
    changed(p);
    emitProgress(p);
  },
  async bible_get({ id }) {
    await wait();
    return clone(find(id).bible);
  },
  async bible_save({ id, bible }) {
    await wait();
    const p = find(id);
    p.bible = clone(bible);
    p.updatedAt = Date.now();
    log(p, 'info', `Глоссарий сохранён: ${bible.glossary.length} записей`);
    return clone(p.bible);
  },
  async job_start({ id }) {
    await wait();
    const p = find(id);
    if (p.status === 'running') throw new Error('Перевод этой книги уже идёт.');
    if (!settings.endpoints.length) throw new Error('Не настроен сервер моделей. Добавьте его в «Настройках».');
    if (p.status === 'done') throw new Error('Книга уже переведена. Чтобы перевести фрагменты заново, отметьте их на вкладке «Текст».');
    if (p.scan && !settings.recognizer && p.scan.pages.some((pg) => pg.status === 'pending')) {
      throw new Error('Не выбран распознаватель: для сканов нужна модель с компьютерным зрением (роль «Распознаватель» в настройках).');
    }
    const waitedFor = p.status === 'waiting' ? p.waiting : null;
    const wasIdle = p.status === 'idle';
    p.status = 'running';
    p.error = null;
    p.waiting = null;
    if (p.scan) {
      // Pages sent back for recognition are read first; checked pages become the book's text.
      const ocr = p.stages.find((s) => s.key === 'ocr');
      const pending = p.scan.pages.some((pg) => pg.status === 'pending');
      if (ocr && pending && ocr.state === 'done') ocr.state = 'pending';
      if (!pending && p.units.length === 0) unitsFromPages(p);
    }
    if (!p.stages.some((s) => s.state === 'running')) beginNext(p);
    log(
      p,
      'info',
      waitedFor === 'ocr'
        ? 'Страницы проверены — продолжаю'
        : waitedFor === 'glossary'
          ? 'Глоссарий проверен — продолжаю перевод'
          : wasIdle
            ? 'Работа запущена'
            : 'Продолжаю с места остановки',
    );
    startTimer(p);
    emitProgress(p);
  },
  async job_pause({ id }) {
    await wait();
    const p = find(id);
    if (p.status !== 'running') throw new Error('Перевод не запущен.');
    stopTimer(p);
    p.status = 'paused';
    log(p, 'info', 'Пауза: всё сделанное сохранено, продолжить можно в любой момент');
    emitProgress(p);
  },
  async project_log({ id }) {
    await wait();
    return clone(find(id).log);
  },
  async project_export({ id, path, format }) {
    const p = find(id);
    const kfx = format === 'kfx' || (format === undefined && p.format === 'kfx');
    await sleep(kfx ? 4000 : 1200);
    const translated = p.units.filter((u) => u.translation !== null).length;
    if (!translated) throw new Error('Пока нечего сохранять: ни один фрагмент не переведён.');
    if (kfx && p.format === 'pdf') throw new Error('PDF в KFX не сохраняется: KFX делается из EPUB и FB2.');
    const warnings =
      p.format === 'pdf'
        ? ['Страница 14: перевод длиннее оригинала — шрифт уменьшен до 8,5 pt.', 'Страницы 3 и 47 сохранены как в оригинале (сканы).']
        : p.units.length > translated
          ? ['Непереведённые фрагменты записаны на языке оригинала.']
          : [];
    if (kfx) warnings.push('KFX: Kindle Previewer 3 version 3.99.0 is installed. Updating to a more recent version is recommended for better conversion results');
    log(p, 'info', `Перевод сохранён: ${path}`);
    return { path, warnings, untranslated: p.units.length - translated };
  },
  async reveal_path() {
    await wait();
  },
  async kindle_status() {
    await sleep(600);
    return {
      supported: true,
      calibre: settings.calibreDir || 'C:\\Program Files\\Calibre2',
      calibreVersion: '9.17.0',
      kfxOutput: '2.22.0',
      kfxInput: '2.34.2',
      previewer: 'C:\\Users\\Читатель\\AppData\\Local\\Amazon\\Kindle Previewer 3\\Kindle Previewer 3.exe',
      canExport: true,
      canImport: true,
    };
  },
  async scan_pages({ id }) {
    await wait();
    const p = find(id);
    if (!p.scan) throw new Error('Эта книга — не скан.');
    return p.scan.pages.map(scanInfo);
  },
  async scan_page({ id, page }) {
    await wait();
    return pageView(scanPageOf(id, page).page);
  },
  async scan_page_image({ id, page }) {
    const { p, page: pg } = scanPageOf(id, page);
    if (!p.scan) throw new Error('Эта книга — не скан.');
    return pagePicture(`${p.id}:${pg.index}`, p.scan.seed.pages[pg.index], p.scan.kind !== 'epubImages');
  },
  async scan_block_save({ id, page, block, text, kind }) {
    await wait();
    const { p, page: pg } = scanPageOf(id, page);
    const b = pg.blocks.find((x) => x.id === block);
    if (!b) throw new Error('Блок не найден — возможно, страницу распознали заново.');
    b.text = text;
    b.kind = kind;
    b.edited = true;
    if (pg.status !== 'checked') pg.status = 'corrected';
    p.updatedAt = Date.now();
    return pageView(pg);
  },
  async scan_page_check({ id, page, checked }) {
    await wait();
    const { p, page: pg } = scanPageOf(id, page);
    if (pg.status === 'pending') throw new Error('Страница ещё не распознана.');
    pg.status = checked ? 'checked' : pg.blocks.some((b) => b.edited) ? 'corrected' : 'recognized';
    p.updatedAt = Date.now();
    return pageView(pg);
  },
  async scan_page_redo({ id, page }) {
    await wait();
    const { p, page: pg } = scanPageOf(id, page);
    pg.status = 'pending';
    pg.blocks = [];
    pg.engine = '';
    pg.warnings = [];
    p.updatedAt = Date.now();
    log(p, 'info', `Страница ${page + 1} будет распознана заново`);
    changed(p);
  },
  async ocr_control_ready({ langs }) {
    controlLangs = [...langs];
  },
  async ocr_control_result({ requestId, result, error }) {
    const resolve = controlAnswers.get(requestId);
    if (!resolve) throw new Error(`Запрос контрольного распознавания ${requestId} не ждут.`);
    controlAnswers.delete(requestId);
    resolve({ result, error });
  },
};

seedState();

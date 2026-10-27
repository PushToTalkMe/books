// In-memory stand-in for the Rust core, used when the interface runs in a plain browser (`npm run dev`).
// A few sample books in different states; a running job translates units on a timer and emits the same events
// the core does. Open the page with ?mock=empty to start with no books and no model servers.

import { STAGE_LABEL, STAGES } from '../lib/labels';
import { plainText } from '../lib/tagged';
import type { CommandHandlers } from './commands';
import type { EventMap, EventName } from './events';
import { birdsPool, GENERATED_GLOSSARY, SEEDS, type BookSeed, type ChapterSeed, type Pair } from './mockData';
import type {
  Bible,
  ChapterInfo,
  Endpoint,
  Hardware,
  Issue,
  JobStatus,
  LogEntry,
  ProbeResult,
  Project,
  ProjectOptions,
  ProjectSummary,
  Settings,
  StageInfo,
  StageKey,
  UnitStatus,
  UnitView,
} from './types';

// ---------------------------------------------------------------- event bus

type Listener<K extends EventName> = (payload: EventMap[K]) => void;
const listeners: { [K in EventName]: Set<Listener<K>> } = {
  'job-progress': new Set(),
  'job-log': new Set(),
  'project-changed': new Set(),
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
}

const empty = typeof location !== 'undefined' && new URLSearchParams(location.search).get('mock') === 'empty';
const now = Date.now();
const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;

let settings: Settings = empty
  ? { endpoints: [], translator: null, reviewer: null, editor: null, targetLang: 'ru', fontDir: '' }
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
      ],
      translator: 'ep-desktop',
      reviewer: 'ep-laptop',
      editor: null,
      targetLang: 'ru',
      fontDir: '',
    };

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

function freshStages(o: ProjectOptions): StageInfo[] {
  return STAGES.map((key) => ({ key, state: enabled(o, key) ? 'pending' : 'skipped', done: 0, total: 0 }));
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
  };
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
  for (const key of STAGES) setStage(lindenau, key, 'done');
  lindenau.updatedAt = now - 2 * DAY;
  addLog(lindenau, 4 * DAY, 'info', 'Книга открыта: 6 глав, PDF 214 страниц');
  addLog(lindenau, 4 * DAY - MIN, 'warn', 'Страницы 3 и 47 — сканы без текстового слоя');
  addLog(lindenau, 3 * DAY, 'info', 'Перевод завершён, начинаю проверку');
  addLog(lindenau, 2 * DAY + 5 * HOUR, 'info', 'Проверка завершена: исправлено 14 замечаний');
  addLog(lindenau, 2 * DAY, 'info', 'Перевод готов: можно сохранять книгу');

  // Just imported.
  const birds = build(birdsSeed, now - 2 * HOUR);
  addLog(birds, 2 * HOUR, 'info', `Книга открыта: 5 глав, ${birds.units.length} фрагментов`);

  projects.push(almanac, salt, lindenau, birds);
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

const WEIGHT: Record<StageKey, number> = { analysis: 0.08, glossary: 0.04, translate: 0.58, review: 0.2, polish: 0.07, final: 0.03 };
// Seconds one step of a stage takes on a real server: used for a plausible ETA.
const STEP_SEC: Record<StageKey, number> = { analysis: 45, glossary: 40, translate: 7, review: 3, polish: 3, final: 25 };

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
  if (p.status === 'waiting') return 'Проверьте глоссарий и продолжите';
  if (p.status === 'done') return 'Перевод готов';
  if (p.status === 'error') return p.error ?? 'Ошибка';
  if (!st) return '';
  const chapters = p.chapterTitles.length;
  switch (st.key) {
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
          p.bible.glossary = GENERATED_GLOSSARY.map((g, i) => ({ ...g, id: `${p.id}-auto${i + 1}` }));
          p.bible.synopsis ||= 'Шутливый справочник о вымышленных птицах: где они гнездятся, как звучат и почему их никто не видел.';
          p.bible.style ||= 'Ироничный научно-популярный тон, короткие главы, серьёзная интонация при несерьёзном предмете.';
        }
        completeStage(p, st);
        if (p.options.pauseForGlossary) {
          stopTimer(p);
          p.status = 'waiting';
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
    const wasWaiting = p.status === 'waiting';
    const wasIdle = p.status === 'idle';
    p.status = 'running';
    p.error = null;
    if (!p.stages.some((s) => s.state === 'running')) beginNext(p);
    log(p, 'info', wasWaiting ? 'Глоссарий проверен — продолжаю перевод' : wasIdle ? 'Перевод запущен' : 'Продолжаю с места остановки');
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
  async project_export({ id, path }) {
    await sleep(1200);
    const p = find(id);
    const translated = p.units.filter((u) => u.translation !== null).length;
    if (!translated) throw new Error('Пока нечего сохранять: ни один фрагмент не переведён.');
    const warnings =
      p.format === 'pdf'
        ? ['Страница 14: перевод длиннее оригинала — шрифт уменьшен до 8,5 pt.', 'Страницы 3 и 47 сохранены как в оригинале (сканы).']
        : p.units.length > translated
          ? ['Непереведённые фрагменты записаны на языке оригинала.']
          : [];
    log(p, 'info', `Перевод сохранён: ${path}`);
    return { path, warnings, untranslated: p.units.length - translated };
  },
  async reveal_path() {
    await wait();
  },
};

seedState();

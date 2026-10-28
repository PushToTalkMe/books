// The contract between the interface and the Rust core (src-tauri/src/commands.rs).
// Field names match the Rust structs (serde camelCase). Change both sides together.

/** kfx — Kindle's KFX: read through calibre's KFX Input (as an EPUB) and saved back with KFX Output. */
export type Format = 'epub' | 'fb2' | 'fb2zip' | 'pdf' | 'kfx';

/** How to save a translation: the book's own format, or a Kindle KFX made from it. */
export type ExportFormat = 'native' | 'kfx';

/** calibre with jhowell's KFX plugins and Kindle Previewer 3 on this computer (kindle_status). */
export interface KindleStatus {
  /** KFX can work here at all (not on Android). */
  supported: boolean;
  /** calibre's folder. */
  calibre: string | null;
  calibreVersion: string | null;
  /** Plugin versions, when installed. */
  kfxOutput: string | null;
  kfxInput: string | null;
  /** Kindle Previewer 3, which KFX Output drives. */
  previewer: string | null;
  canExport: boolean;
  canImport: boolean;
}
export type UnitKind = 'heading' | 'paragraph' | 'verse' | 'note' | 'caption' | 'header' | 'toc' | 'meta';

// ---------------------------------------------------------------- model servers and settings

/** "ollama" — Ollama's own API (context size is set per request); "openai" — any OpenAI-compatible server:
 *  LM Studio, llama.cpp server, vLLM, KoboldCpp, Jan, text-generation-webui… */
export type EndpointKind = 'ollama' | 'openai';

export interface Endpoint {
  id: string;
  /** "ПК в комнате — Gemma 3 27B" */
  name: string;
  kind: EndpointKind;
  /** "http://192.168.1.20:11434" (Ollama) or "http://192.168.1.20:1234/v1" (LM Studio). */
  url: string;
  model: string;
  /** Empty when the server needs none. */
  apiKey: string;
  /** Tokens the model can see at once. Ollama is told this (num_ctx); other servers use what they were started with. */
  contextSize: number;
  /** Base temperature for translation; review and analysis use lower ones derived from it. */
  temperature: number;
  /** Requests sent at once (the server's parallel slots). */
  parallel: number;
  /** Let reasoning models think before answering (slower, sometimes better). */
  thinking: boolean;
}

export interface Settings {
  endpoints: Endpoint[];
  /** Endpoint ids for the three roles; null — the first endpoint. */
  translator: string | null;
  reviewer: string | null;
  editor: string | null;
  /** Endpoint with a vision model that reads scanned pages (glm-ocr, deepseek-ocr, qwen3-vl…); null — none. */
  recognizer: string | null;
  /** Check the recognizer with the built-in Tesseract (tesseract.js in this window). */
  controlOcr: boolean;
  /** Target language for new books, e.g. "ru". */
  targetLang: string;
  /** Extra folder with .ttf/.otf fonts for typesetting PDF translations ('' — system fonts only). */
  fontDir: string;
  /** calibre's folder for KFX ('' — found on its own). */
  calibreDir: string;
}

export interface ProbeResult {
  ok: boolean;
  /** Models the server offers. */
  models: string[];
  /** The context size the server reports for the chosen model, when it says. */
  contextSize: number | null;
  /** The model's short answer to a test request (when a model is chosen). */
  reply: string | null;
  /** Round trip of the test request, ms. */
  ms: number;
  error: string | null;
}

export interface Gpu {
  name: string;
  /** Bytes. */
  vram: number;
  shared: number;
}
export interface Hardware {
  cpu: string | null;
  cores: number;
  /** Bytes. */
  ram: number | null;
  gpus: Gpu[];
  os: string;
}

// ---------------------------------------------------------------- models on the server

export interface ServerModel {
  /** As the server names it: "glm-ocr:latest", "qwen/qwen3-vl-8b". */
  name: string;
  /** Bytes on the server's disk. */
  size: number | null;
  /** Reads pictures; null — the server did not say. */
  vision: boolean | null;
  /** "8.8B". */
  parameters: string | null;
  /** "Q4_K_M". */
  quantization: string | null;
}

export interface ServerInfo {
  kind: EndpointKind;
  /** Which server it is: Ollama, LM Studio 0.4+ (downloads by its own API) or another. */
  server: 'ollama' | 'lmstudio' | 'other';
  /** Ollama's version, e.g. "0.13.5". */
  version: string | null;
  /** The server takes a command to download a model (Ollama, LM Studio 0.4+). */
  canPull: boolean;
  models: ServerModel[];
}

export type PullState = 'running' | 'done' | 'failed' | 'cancelled';
/** start — the server looks the model up; download — files are coming; verify — checking them; finish — registering. */
export type PullPhase = 'start' | 'download' | 'verify' | 'finish';

/** A model the server downloads at the user's request (event "model-pull"). */
export interface ModelPull {
  /** "<server>|<model>". */
  key: string;
  /** The server's address. */
  server: string;
  model: string;
  state: PullState;
  phase: PullPhase;
  /** Folio can stop it (Ollama); LM Studio's downloads are stopped in its own window. */
  cancellable: boolean;
  /** Bytes downloaded and to download, over the files the server has named so far. */
  completed: number;
  total: number;
  /** Bytes a second. */
  speed: number | null;
  error: string | null;
  /** ms since 1970. */
  started: number;
  updated: number;
}

// ---------------------------------------------------------------- projects (one book each)

/** fast — translation with automatic checks; standard — + review by a second pass and fixes;
 *  best — + literary editing and a final consistency pass over the whole book. */
export type Quality = 'fast' | 'standard' | 'best';

export interface ProjectOptions {
  sourceLang: string;
  targetLang: string;
  quality: Quality;
  /** Read the whole book first: chapter summaries, characters, glossary, style guide. */
  analysis: boolean;
  review: boolean;
  polish: boolean;
  /** Stop after the glossary is made so the user can check names and terms. */
  pauseForGlossary: boolean;
  /** Scans: stop after recognition so the user can check the pages. */
  pauseAfterOcr: boolean;
  /** Source tokens per translation request (300–4000). */
  chunkTokens: number;
  /** The user's instructions to the translator. */
  notes: string;
  /** Per-book endpoint ids; null — from the settings. */
  translator: string | null;
  reviewer: string | null;
  editor: string | null;
}

export type JobStatus = 'idle' | 'running' | 'paused' | 'waiting' | 'done' | 'error';
/** 'ocr' and 'structure' exist only for scans (`ProjectSummary.scan`). */
export type StageKey = 'ocr' | 'structure' | 'analysis' | 'glossary' | 'translate' | 'review' | 'polish' | 'final';

/** A book whose pages are pictures: a PDF of scans, a PDF of scans under an invisible OCR layer, an EPUB of
 *  page images (it becomes a text EPUB when saved). */
export type ScanKind = 'pdfImages' | 'pdfOcrLayer' | 'epubImages';
export type StageState = 'pending' | 'running' | 'done' | 'skipped';

export interface StageInfo {
  key: StageKey;
  state: StageState;
  done: number;
  total: number;
}

export interface ProjectSummary {
  id: string;
  title: string;
  authors: string[];
  format: Format;
  /** The original file's name ("book.epub"); used for the suggested export name. */
  fileName: string;
  /** Unix ms. */
  createdAt: number;
  updatedAt: number;
  sourceLang: string;
  targetLang: string;
  status: JobStatus;
  stage: StageKey | null;
  /** Overall, 0..1. */
  progress: number;
  units: number;
  translated: number;
  words: number;
  error: string | null;
  /** Set for scans; units and words stay 0 until the pages are recognized. */
  scan: ScanKind | null;
  pages: number;
  /** With status 'waiting': what the user is asked to check — 'ocr' (the pages) or 'glossary'. */
  waiting: StageKey | null;
}

export interface ChapterInfo {
  index: number;
  title: string;
  units: number;
  translated: number;
  issues: number;
}

export interface Project extends ProjectSummary {
  options: ProjectOptions;
  stages: StageInfo[];
  chapters: ChapterInfo[];
  warnings: string[];
  /** Language the file declares / the app recognised from the text. */
  declaredLang: string | null;
  detectedLang: string | null;
}

export type UnitStatus = 'pending' | 'draft' | 'reviewed' | 'polished' | 'edited';
export type Severity = 'critical' | 'major' | 'minor';

export interface Issue {
  /** "omission", "mistranslation", "glossary", "tags", "untranslated", "style"… */
  kind: string;
  severity: Severity;
  /** In Russian. */
  text: string;
  stage: StageKey | 'check';
  fixed: boolean;
}

export interface UnitView {
  id: number;
  chapter: number;
  kind: UnitKind;
  /** Tagged text: <i1>…</i1>, <b2>…</b2>, <a3>…</a3>, <sup4>…</sup4>, <f5>…</f5>, <br6/>, <x7/>; "&lt;" "&gt;" for < >. */
  source: string;
  translation: string | null;
  status: UnitStatus;
  issues: Issue[];
  /** Edited by hand: no stage changes it any more. */
  locked: boolean;
}

export type EntryKind = 'character' | 'place' | 'organization' | 'term' | 'other';
export type Gender = 'm' | 'f' | 'n' | 'pl';

export interface GlossaryEntry {
  id: string;
  source: string;
  target: string;
  kind: EntryKind;
  gender: Gender | null;
  /** Who or what it is, in the target language. */
  note: string;
  aliases: string[];
  /** Occurrences in the book. */
  count: number;
  /** Confirmed by the user: always used as is. */
  locked: boolean;
}

/** What the app learned reading the book; it goes into every translation request. */
export interface Bible {
  synopsis: string;
  /** Style guide for the translation: genre, tone, narrator, forms of address… */
  style: string;
  chapterSummaries: string[];
  glossary: GlossaryEntry[];
}

export interface LogEntry {
  /** Unix ms. */
  time: number;
  level: 'info' | 'warn' | 'error';
  text: string;
}

export interface ExportResult {
  path: string;
  warnings: string[];
  /** Units written in the original language because they have no translation yet. */
  untranslated: number;
}

// ---------------------------------------------------------------- scans

/** contents — the printed table of contents (its heading and entries): replaced by a linked one in a text EPUB. */
export type BlockKind = 'heading' | 'paragraph' | 'verse' | 'note' | 'caption' | 'header' | 'pageNumber' | 'picture' | 'table' | 'contents' | 'other';
export type PageStatus = 'pending' | 'recognized' | 'corrected' | 'checked';

/** x0, y0, x1, y1 in pixels of the page image (`ScanPage.width` × `height`), origin top left. */
export type Rect = [number, number, number, number];

export interface ScanBlock {
  /** Unique within the page. */
  id: number;
  kind: BlockKind;
  bbox: Rect;
  /** Tagged text after correction (what is translated). */
  text: string;
  /** What the recognizer read. */
  raw: string;
  /** The control OCR's reading, when it differs. */
  control: string | null;
  /** 0..1 */
  confidence: number;
  /** In Russian: "Расходится с контрольным распознаванием"… */
  flags: string[];
  edited: boolean;
  lineHeight: number | null;
  align: string | null;
}

export interface ScanPage {
  index: number;
  width: number;
  height: number;
  status: PageStatus;
  /** The model the text came from, or "OCR-слой PDF". */
  engine: string;
  blocks: ScanBlock[];
  warnings: string[];
}

export interface ScanPageInfo {
  index: number;
  status: PageStatus;
  blocks: number;
  /** Blocks with flags not yet edited by the user. */
  flagged: number;
}

/** Event "ocr-control-request": the core asks this window to read a page with tesseract.js. */
export interface OcrControlRequest {
  requestId: number;
  /** The page image, base64. */
  image: string;
  mime: string;
  /** Tesseract languages, e.g. "eng" or "rus+eng". */
  langs: string;
}

export interface OcrControlLine {
  /** Pixels of the image sent. */
  bbox: Rect;
  text: string;
  /** 0..100, as Tesseract reports it. */
  confidence: number;
  /** Index of the Tesseract paragraph the line belongs to (counted over the whole page, in Tesseract's order). */
  paragraph: number;
}

export interface OcrControlResult {
  width: number;
  height: number;
  lines: OcrControlLine[];
}

// ---------------------------------------------------------------- events

/** Event "job-progress". */
export interface JobProgress {
  projectId: string;
  status: JobStatus;
  stage: StageKey | null;
  /** Within the current stage. */
  done: number;
  total: number;
  /** Overall, 0..1. */
  progress: number;
  /** "Глава 3 из 24 · проверка" */
  message: string;
  tokensPerSec: number | null;
  etaSec: number | null;
}

/** Event "job-log". */
export interface JobLog {
  projectId: string;
  entry: LogEntry;
}

/** Event "project-changed": units or the glossary changed; views showing them should reload. */
export interface ProjectChanged {
  projectId: string;
}

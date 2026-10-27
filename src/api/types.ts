// The contract between the interface and the Rust core (src-tauri/src/commands.rs).
// Field names match the Rust structs (serde camelCase). Change both sides together.

export type Format = 'epub' | 'fb2' | 'fb2zip' | 'pdf';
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
  /** Target language for new books, e.g. "ru". */
  targetLang: string;
  /** Extra folder with .ttf/.otf fonts for typesetting PDF translations ('' — system fonts only). */
  fontDir: string;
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
export type StageKey = 'analysis' | 'glossary' | 'translate' | 'review' | 'polish' | 'final';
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

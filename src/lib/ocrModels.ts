// Vision models for reading scanned pages that Ollama can download from its library (checked against ollama.com
// in October 2026). The core picks how to talk to each by its name (src-tauri/src/pipeline/ocr.rs, style_of and
// markdown_user): OCR specialists get their own prompt and answer with Markdown, general vision models answer with
// blocks in JSON. Use the instruct tags of Qwen3-VL: its bare tags are the slow "thinking" variant.

import type { EndpointKind } from '../api/types';

export interface OcrModel {
  /** The name in the Ollama library: what is downloaded and what the recognizer endpoint uses. */
  name: string;
  title: string;
  /** What it is good at, in a sentence or two. */
  about: string;
  /** Download size, bytes (as the library shows it; on a Mac it may differ). */
  size: number;
  /** Memory the server needs to run it with a page in the context, GB (roughly). */
  memory: number;
  /** The lowest Ollama version that runs it well. */
  minOllama: string;
  /** Context for the recognizer endpoint: a page picture plus the text read from it. */
  context: number;
  recommended?: boolean;
}

const GB = 1024 ** 3;

export const OCR_MODELS: readonly OcrModel[] = [
  {
    name: 'glm-ocr',
    title: 'GLM-OCR',
    about:
      'Специалист по распознаванию документов, всего 0,9 млрд параметров: быстрый, лучший результат в тесте OmniDocBench, держит абзацы, таблицы и формулы. Хорошее начало, если страниц много.',
    size: 2.7 * GB,
    memory: 4,
    minOllama: '0.17.6',
    context: 16384,
    recommended: true,
  },
  {
    name: 'qwen3-vl:8b-instruct',
    title: 'Qwen3-VL 8B',
    about: 'Универсальная vision-модель: распознаёт текст на 32 языках, хорошо понимает вёрстку — колонки, сноски, подписи. Медленнее специалистов, зато надёжна на сложных страницах.',
    size: 6.2 * GB,
    memory: 10,
    minOllama: '0.12.7',
    context: 16384,
    recommended: true,
  },
  {
    name: 'qwen3-vl:4b-instruct',
    title: 'Qwen3-VL 4B',
    about: 'Младшая Qwen3-VL для сервера со скромной видеокартой: заметно быстрее 8B, ошибается чаще.',
    size: 3.3 * GB,
    memory: 6,
    minOllama: '0.12.7',
    context: 16384,
  },
  {
    name: 'qwen3.5:9b',
    title: 'Qwen3.5 9B',
    about: 'Новое поколение Qwen: одна модель для текста и картинок, знает около 200 языков. Хороший второй вариант, если Qwen3-VL ошибается на ваших страницах.',
    size: 6.6 * GB,
    memory: 11,
    minOllama: '0.17.5',
    context: 16384,
  },
  {
    name: 'gemma4:12b',
    title: 'Gemma 4 12B',
    about: 'Vision-модель Google с широким знанием языков; мелкий шрифт читает лучше прежней Gemma 3.',
    size: 8 * GB,
    memory: 12,
    minOllama: '0.30.5',
    context: 16384,
  },
  {
    name: 'deepseek-ocr',
    title: 'DeepSeek-OCR',
    about: 'Специалист по документам (3 млрд параметров): переводит страницу в Markdown и отмечает, где на ней каждый блок. Чувствителен к качеству скана.',
    size: 6.7 * GB,
    memory: 10,
    minOllama: '0.13.0',
    context: 8192,
  },
  {
    name: 'qwen3-vl:32b-instruct',
    title: 'Qwen3-VL 32B',
    about: 'Самая точная из этого списка на трудных страницах — старая печать, мелкий шрифт, сноски. Нужна видеокарта на 24 ГБ и больше.',
    size: 21 * GB,
    memory: 26,
    minOllama: '0.12.7',
    context: 16384,
  },
];

/**
 * The server's address as the core keys its downloads: without "/" at the end, and without "/api" (Ollama) or
 * "/v1" (OpenAI-compatible servers).
 */
export function serverBase(url: string, kind: EndpointKind): string {
  const u = url.trim().replace(/\/+$/, '');
  return kind === 'ollama' ? u.replace(/\/api$/, '') : u.replace(/\/v1$/, '');
}

/** "glm-ocr" and "glm-ocr:latest" are one model (LM Studio's ids have no tags and compare as they are). */
export function sameModel(a: string, b: string): boolean {
  const norm = (s: string) => {
    const n = s.trim().toLowerCase();
    if (/^https?:\/\//.test(n)) return n;
    return n.slice(n.lastIndexOf('/') + 1).includes(':') ? n : `${n}:latest`;
  };
  return norm(a) === norm(b);
}

/** Version a ("0.12.6", "0.13.0-rc1") is older than b ("0.13.0"). */
export function olderThan(a: string, b: string): boolean {
  const parts = (v: string) =>
    v
      .replace(/^v/i, '')
      .split(/[.-]/)
      .slice(0, 3)
      .map((x) => Number.parseInt(x, 10) || 0);
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < 3; i++) {
    if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) < (y[i] ?? 0);
  }
  return false;
}

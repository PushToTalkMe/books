import type {
  BlockKind,
  EntryKind,
  Format,
  Gender,
  JobStatus,
  PageStatus,
  Quality,
  ScanKind,
  Severity,
  StageKey,
  StageState,
  UnitKind,
  UnitStatus,
} from '../api/types';

export const FORMAT_LABEL: Record<Format, string> = { epub: 'EPUB', fb2: 'FB2', fb2zip: 'FB2.ZIP', pdf: 'PDF', kfx: 'KFX' };
/** File extension of the exported translation. */
export const FORMAT_EXT: Record<Format, string> = { epub: 'epub', fb2: 'fb2', fb2zip: 'fb2.zip', pdf: 'pdf', kfx: 'kfx' };

export const STATUS_LABEL: Record<JobStatus, string> = {
  idle: 'Не начат',
  running: 'В работе',
  paused: 'На паузе',
  waiting: 'Ждёт проверки',
  done: 'Готово',
  error: 'Ошибка',
};

/** In order; 'ocr' and 'structure' exist only for scans. */
export const STAGES: readonly StageKey[] = ['ocr', 'structure', 'analysis', 'glossary', 'translate', 'review', 'polish', 'final'];
export const stagesOf = (scan: boolean): readonly StageKey[] => (scan ? STAGES : STAGES.filter((s) => s !== 'ocr' && s !== 'structure'));

export const STAGE_LABEL: Record<StageKey, string> = {
  ocr: 'Распознавание',
  structure: 'Структура книги',
  analysis: 'Анализ книги',
  glossary: 'Глоссарий и стиль',
  translate: 'Перевод',
  review: 'Проверка',
  polish: 'Редактура',
  final: 'Финальная сверка',
};

export const STAGE_HINT: Record<StageKey, string> = {
  ocr: 'Модель с компьютерным зрением читает картинки страниц, встроенный Tesseract перепроверяет, текстовая модель исправляет ошибки',
  structure: 'Текстовая модель находит напечатанное оглавление и заголовки частей и глав: по ним книга делится на главы и получает оглавление со ссылками',
  analysis: 'Чтение всей книги: краткое содержание глав, персонажи, имена и термины',
  glossary: 'Единый перевод имён и терминов, стиль и манера повествования',
  translate: 'Перевод фрагмент за фрагментом с учётом контекста книги',
  review: 'Второй проход сверяет перевод с оригиналом и исправляет ошибки',
  polish: 'Литературная правка текста перевода',
  final: 'Сверка всей книги: имена и термины по глоссарию, непереведённые места',
};

export const STAGE_STATE_LABEL: Record<StageState, string> = {
  pending: 'впереди',
  running: 'идёт',
  done: 'готово',
  skipped: 'пропущен',
};

export const UNIT_STATUS_LABEL: Record<UnitStatus, string> = {
  pending: 'ожидает',
  draft: 'черновик',
  reviewed: 'проверен',
  polished: 'отредактирован',
  edited: 'правка вручную',
};

export const UNIT_KIND_LABEL: Record<UnitKind, string> = {
  heading: 'заголовок',
  paragraph: 'абзац',
  verse: 'стихи',
  note: 'примечание',
  caption: 'подпись',
  header: 'колонтитул',
  toc: 'оглавление',
  meta: 'сведения',
};

export const SEVERITY_LABEL: Record<Severity, string> = {
  critical: 'критично',
  major: 'существенно',
  minor: 'мелочь',
};

const ISSUE_KIND_LABEL: Record<string, string> = {
  omission: 'пропуск',
  addition: 'добавлено лишнее',
  mistranslation: 'ошибка смысла',
  glossary: 'глоссарий',
  tags: 'теги',
  untranslated: 'не переведено',
  style: 'стиль',
  grammar: 'грамматика',
  consistency: 'согласованность',
  numbers: 'числа',
  names: 'имена',
};
export const issueKindLabel = (kind: string): string => ISSUE_KIND_LABEL[kind] ?? kind;

export const ENTRY_KINDS: readonly EntryKind[] = ['character', 'place', 'organization', 'term', 'other'];
export const ENTRY_KIND_LABEL: Record<EntryKind, string> = {
  character: 'Персонаж',
  place: 'Место',
  organization: 'Организация',
  term: 'Термин',
  other: 'Другое',
};

export const GENDERS: readonly Gender[] = ['m', 'f', 'n', 'pl'];
export const GENDER_LABEL: Record<Gender, string> = { m: 'м', f: 'ж', n: 'ср', pl: 'мн' };
export const GENDER_TITLE: Record<Gender, string> = {
  m: 'мужской род',
  f: 'женский род',
  n: 'средний род',
  pl: 'только множественное число',
};

// ---------------------------------------------------------------- scans

export const SCAN_LABEL = 'Скан';
export const SCAN_KIND_LABEL: Record<ScanKind, string> = {
  pdfImages: 'PDF из картинок страниц',
  pdfOcrLayer: 'PDF из картинок с текстовым слоем',
  epubImages: 'EPUB из картинок страниц',
};
/** What becomes of the book: shown next to the «Скан» badge. */
export const SCAN_RESULT: Record<ScanKind, string> = {
  pdfImages: 'перевод ляжет поверх картинок страниц',
  pdfOcrLayer: 'перевод ляжет поверх картинок страниц',
  epubImages: 'станет текстовым EPUB',
};

export const PAGE_STATUS_LABEL: Record<PageStatus, string> = {
  pending: 'ожидает',
  recognized: 'распознана',
  corrected: 'исправлена',
  checked: 'проверена',
};

export const BLOCK_KINDS: readonly BlockKind[] = ['heading', 'paragraph', 'verse', 'note', 'caption', 'header', 'pageNumber', 'picture', 'table', 'contents', 'other'];
export const BLOCK_KIND_LABEL: Record<BlockKind, string> = {
  contents: 'Оглавление',
  heading: 'Заголовок',
  paragraph: 'Абзац',
  verse: 'Стихи',
  note: 'Сноска',
  caption: 'Подпись',
  header: 'Колонтитул',
  pageNumber: 'Номер страницы',
  picture: 'Иллюстрация',
  table: 'Таблица',
  other: 'Другое',
};

export const QUALITY_LABEL: Record<Quality, string> = { fast: 'Быстро', standard: 'Стандарт', best: 'Максимум' };
export const QUALITY_HINT: Record<Quality, string> = {
  fast: 'Перевод с автоматическими проверками, без второго прохода.',
  standard: 'Плюс проверка: второй проход сверяет перевод с оригиналом и исправляет ошибки, в конце — сверка имён по всей книге.',
  best: 'Плюс литературная редактура — дольше всего.',
};

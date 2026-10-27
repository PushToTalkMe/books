export interface Language {
  code: string;
  name: string;
}

export const LANGUAGES: readonly Language[] = [
  { code: 'en', name: 'Английский' },
  { code: 'ru', name: 'Русский' },
  { code: 'uk', name: 'Украинский' },
  { code: 'be', name: 'Белорусский' },
  { code: 'de', name: 'Немецкий' },
  { code: 'fr', name: 'Французский' },
  { code: 'es', name: 'Испанский' },
  { code: 'it', name: 'Итальянский' },
  { code: 'pt', name: 'Португальский' },
  { code: 'pl', name: 'Польский' },
  { code: 'cs', name: 'Чешский' },
  { code: 'sk', name: 'Словацкий' },
  { code: 'bg', name: 'Болгарский' },
  { code: 'sr', name: 'Сербский' },
  { code: 'hr', name: 'Хорватский' },
  { code: 'sl', name: 'Словенский' },
  { code: 'nl', name: 'Нидерландский' },
  { code: 'sv', name: 'Шведский' },
  { code: 'nb', name: 'Норвежский (букмол)' },
  { code: 'da', name: 'Датский' },
  { code: 'fi', name: 'Финский' },
  { code: 'et', name: 'Эстонский' },
  { code: 'lv', name: 'Латышский' },
  { code: 'lt', name: 'Литовский' },
  { code: 'hu', name: 'Венгерский' },
  { code: 'ro', name: 'Румынский' },
  { code: 'el', name: 'Греческий' },
  { code: 'tr', name: 'Турецкий' },
  { code: 'ar', name: 'Арабский' },
  { code: 'he', name: 'Иврит' },
  { code: 'fa', name: 'Персидский' },
  { code: 'hi', name: 'Хинди' },
  { code: 'zh', name: 'Китайский' },
  { code: 'ja', name: 'Японский' },
  { code: 'ko', name: 'Корейский' },
  { code: 'vi', name: 'Вьетнамский' },
  { code: 'id', name: 'Индонезийский' },
  { code: 'kk', name: 'Казахский' },
  { code: 'uz', name: 'Узбекский' },
  { code: 'hy', name: 'Армянский' },
  { code: 'ka', name: 'Грузинский' },
];

const byCode = new Map(LANGUAGES.map((l) => [l.code, l.name]));

/** «Английский»; unknown codes are shown as they are. */
export function languageName(code: string | null | undefined): string {
  if (!code) return '—';
  return byCode.get(code) ?? byCode.get(code.split(/[-_]/)[0].toLowerCase()) ?? code;
}

/** The list for a select, with `current` added when it isn't a known code. */
export function languageOptions(current: string): readonly Language[] {
  if (!current || byCode.has(current)) return LANGUAGES;
  return [{ code: current, name: current }, ...LANGUAGES];
}

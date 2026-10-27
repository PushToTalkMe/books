const rules = new Intl.PluralRules('ru-RU');
const numbers = new Intl.NumberFormat('ru-RU');

/** Russian word forms: [one, few, many] — «фрагмент», «фрагмента», «фрагментов». */
export type Forms = readonly [string, string, string];

export function plural(n: number, forms: Forms): string {
  switch (rules.select(n)) {
    case 'one':
      return forms[0];
    case 'few':
      return forms[1];
    case 'many':
      return forms[2];
    default:
      // Fractions: «1,5 фрагмента».
      return forms[1];
  }
}

/** «1 фрагмент», «2 фрагмента», «1 380 фрагментов». */
export function count(n: number, forms: Forms): string {
  return `${numbers.format(n)} ${plural(n, forms)}`;
}

export const W = {
  unit: ['фрагмент', 'фрагмента', 'фрагментов'],
  chapter: ['глава', 'главы', 'глав'],
  issue: ['замечание', 'замечания', 'замечаний'],
  word: ['слово', 'слова', 'слов'],
  entry: ['запись', 'записи', 'записей'],
  book: ['книга', 'книги', 'книг'],
  occurrence: ['раз', 'раза', 'раз'],
  token: ['токен', 'токена', 'токенов'],
  core: ['ядро', 'ядра', 'ядер'],
  hour: ['час', 'часа', 'часов'],
  minute: ['минута', 'минуты', 'минут'],
  server: ['сервер', 'сервера', 'серверов'],
  page: ['страница', 'страницы', 'страниц'],
  block: ['блок', 'блока', 'блоков'],
  line: ['строка', 'строки', 'строк'],
} as const satisfies Record<string, Forms>;

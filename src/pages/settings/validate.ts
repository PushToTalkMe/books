import type { Endpoint, Settings } from '../../api/types';

export interface EndpointIssues {
  /** Block saving. */
  errors: Partial<Record<'url' | 'contextSize', string>>;
  /** Shown, but saving is allowed. */
  warnings: Partial<Record<'model' | 'contextSize' | 'url', string>>;
}

export const CONTEXT_MIN = 2048;
export const CONTEXT_RECOMMENDED = 8192;

export function checkEndpoint(e: Endpoint): EndpointIssues {
  const errors: EndpointIssues['errors'] = {};
  const warnings: EndpointIssues['warnings'] = {};
  const url = e.url.trim();
  if (!url) errors.url = 'Укажите адрес сервера.';
  else if (!/^https?:\/\//i.test(url)) errors.url = 'Адрес должен начинаться с http:// или https://';
  else if (/\/\/(localhost|127\.0\.0\.1)\b/i.test(url)) {
    warnings.url = '«localhost» — это само устройство с Folio. Если сервер на другом компьютере, укажите его IP-адрес.';
  }
  if (!e.model.trim()) warnings.model = 'Модель не выбрана: нажмите «Проверить связь» и выберите её из списка.';
  if (!Number.isFinite(e.contextSize) || e.contextSize < CONTEXT_MIN) errors.contextSize = `Не меньше ${CONTEXT_MIN.toLocaleString('ru-RU')} токенов.`;
  else if (e.contextSize < CONTEXT_RECOMMENDED) warnings.contextSize = 'Меньше 8 192 токенов — модели не хватит места для контекста книги.';
  return { errors, warnings };
}

export const hasErrors = (s: Settings): boolean => s.endpoints.some((e) => Object.keys(checkEndpoint(e).errors).length > 0);

/** Before saving: trimmed fields, numbers in range, a name for nameless servers. */
export function normalise(s: Settings): Settings {
  return { ...s, fontDir: s.fontDir.trim(), endpoints: s.endpoints.map(normaliseEndpoint) };
}

export function normaliseEndpoint(e: Endpoint): Endpoint {
  const url = e.url.trim().replace(/\/+$/, '');
  let name = e.name.trim();
  if (!name) {
    try {
      name = new URL(url).host;
    } catch {
      name = 'Сервер';
    }
  }
  return {
    ...e,
    name,
    url,
    model: e.model.trim(),
    apiKey: e.apiKey.trim(),
    contextSize: Math.round(e.contextSize),
    temperature: Math.min(1.5, Math.max(0, e.temperature)),
    parallel: Math.min(8, Math.max(1, Math.round(e.parallel))),
  };
}

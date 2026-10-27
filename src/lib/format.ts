const integer = new Intl.NumberFormat('ru-RU');
const oneDecimal = new Intl.NumberFormat('ru-RU', { maximumFractionDigits: 1 });
const percent = new Intl.NumberFormat('ru-RU', { style: 'percent', maximumFractionDigits: 0 });
const relative = new Intl.RelativeTimeFormat('ru-RU', { numeric: 'auto' });
const dateFmt = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'short', year: 'numeric' });
const dateTimeFmt = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
const timeFmt = new Intl.DateTimeFormat('ru-RU', { hour: '2-digit', minute: '2-digit', second: '2-digit' });

export const formatInt = (n: number): string => integer.format(Math.round(n));
export const formatDecimal = (n: number): string => oneDecimal.format(n);
export const formatPercent = (fraction: number): string => percent.format(Math.max(0, Math.min(1, fraction)));

/** «≈ 2 ч 15 мин», «≈ 40 мин», «меньше минуты». */
export function formatEta(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return '';
  if (sec < 60) return 'меньше минуты';
  const totalMin = Math.round(sec / 60);
  const h = Math.floor(totalMin / 60);
  const m = totalMin % 60;
  if (h === 0) return `≈ ${m} мин`;
  if (m === 0 || h >= 10) return `≈ ${h} ч`;
  return `≈ ${h} ч ${m} мин`;
}

/** «23,4 ток/с». */
export const formatSpeed = (tokensPerSec: number): string => `${oneDecimal.format(tokensPerSec)} ток/с`;

/** «5 минут назад», «вчера», «12 окт. 2026 г.». */
export function formatRelative(ms: number, now = Date.now()): string {
  const diffSec = (ms - now) / 1000;
  const abs = Math.abs(diffSec);
  if (abs < 45) return 'только что';
  if (abs < 3600) return relative.format(Math.round(diffSec / 60), 'minute');
  if (abs < 86_400) return relative.format(Math.round(diffSec / 3600), 'hour');
  if (abs < 7 * 86_400) return relative.format(Math.round(diffSec / 86_400), 'day');
  return dateFmt.format(ms);
}

export const formatDate = (ms: number): string => dateFmt.format(ms);
export const formatDateTime = (ms: number): string => dateTimeFmt.format(ms);

const dayMonthFmt = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'short' });

/** Log times: «14:05:09»; «23 окт., 14:05:09» on other days (with the year when it isn't this one). */
export function formatLogTime(ms: number): string {
  const d = new Date(ms);
  const today = new Date();
  if (d.toDateString() === today.toDateString()) return timeFmt.format(d);
  const day = d.getFullYear() === today.getFullYear() ? dayMonthFmt.format(d) : dateFmt.format(d);
  return `${day}, ${timeFmt.format(d)}`;
}

/** «12 ГБ», «7,5 ГБ», «512 МБ». */
export function formatBytes(bytes: number): string {
  const gb = bytes / 1024 ** 3;
  if (gb >= 10) return `${formatInt(gb)} ГБ`;
  if (gb >= 1) return `${oneDecimal.format(gb)} ГБ`;
  return `${formatInt(bytes / 1024 ** 2)} МБ`;
}

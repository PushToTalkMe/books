import type { ProjectSummary } from '../../api/types';
import { Badge, JOB_TONE, StatusBadge } from '../../components/Badge';
import { IconButton } from '../../components/Button';
import { ProgressBar } from '../../components/ProgressBar';
import { href } from '../../hooks/useRoute';
import { formatDateTime, formatInt, formatPercent, formatRelative } from '../../lib/format';
import { FORMAT_LABEL, SCAN_KIND_LABEL, SCAN_LABEL, SCAN_RESULT, STAGE_LABEL } from '../../lib/labels';
import { languageName } from '../../lib/languages';
import { count, plural, W } from '../../lib/plural';

function stageLine(b: ProjectSummary): string {
  switch (b.status) {
    case 'idle':
      return b.translated > 0 ? 'Остановлен' : 'Перевод не начат';
    case 'waiting':
      return b.waiting === 'ocr' ? 'Проверьте страницы' : 'Проверьте глоссарий';
    case 'done':
      return 'Перевод готов';
    case 'error':
      return b.error ?? 'Ошибка';
    default:
      return b.stage ? `${STAGE_LABEL[b.stage]} · ${formatPercent(b.progress)}` : formatPercent(b.progress);
  }
}

export function BookCard({ book: b, onDelete }: { book: ProjectSummary; onDelete: () => void }) {
  const running = b.status === 'running';
  const beforeText = b.scan !== null && b.units === 0;
  return (
    <article className={`book-card status-${b.status}`}>
      <div className="book-card-top">
        <span className="format-badge">{FORMAT_LABEL[b.format]}</span>
        {b.scan && (
          <Badge tone="info" title={`${SCAN_KIND_LABEL[b.scan]}: ${SCAN_RESULT[b.scan]}`}>
            {SCAN_LABEL}
          </Badge>
        )}
        <span className="book-langs" title={`${languageName(b.sourceLang)} → ${languageName(b.targetLang)}`}>
          {b.sourceLang} → {b.targetLang}
        </span>
        <StatusBadge status={b.status} waiting={b.waiting} />
      </div>

      <h2 className="book-card-title">
        <a className="stretched-link" href={href({ page: 'book', id: b.id, tab: 'progress' })}>
          {b.title}
        </a>
      </h2>
      <p className="book-card-authors">{b.authors.length ? b.authors.join(', ') : 'Автор не указан'}</p>

      <div className="book-card-progress">
        <ProgressBar value={b.progress} tone={JOB_TONE[b.status]} active={running} size="sm" label="Ход перевода" />
        <div className="book-card-meta">
          <span className={b.status === 'error' ? 'text-danger clamp-1' : 'clamp-1'}>{stageLine(b)}</span>
          <span className="nowrap">
            {beforeText ? `${count(b.pages, W.page)} · текст после распознавания` : `${formatInt(b.translated)} / ${formatInt(b.units)} ${plural(b.units, W.unit)}`}
          </span>
        </div>
      </div>

      <div className="book-card-foot">
        <span className="muted small" title={formatDateTime(b.updatedAt)}>
          Обновлено {formatRelative(b.updatedAt)}
        </span>
        <IconButton
          icon="trash"
          label={running ? 'Сначала поставьте перевод на паузу' : `Удалить «${b.title}»`}
          className="book-card-delete"
          disabled={running}
          onClick={onDelete}
        />
      </div>
    </article>
  );
}

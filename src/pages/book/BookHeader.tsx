import type { JobProgress, JobStatus, Project } from '../../api/types';
import { JOB_TONE, StatusBadge } from '../../components/Badge';
import { Button } from '../../components/Button';
import { Notice } from '../../components/Notice';
import { ProgressBar } from '../../components/ProgressBar';
import { useSettings } from '../../hooks/settings';
import { href } from '../../hooks/useRoute';
import { formatEta, formatInt, formatPercent, formatSpeed } from '../../lib/format';
import { FORMAT_LABEL, STAGE_LABEL } from '../../lib/labels';
import { languageName } from '../../lib/languages';
import { count, plural, W } from '../../lib/plural';

export type BookAction = 'start' | 'pause' | 'export';

interface Props {
  project: Project;
  live: JobProgress | undefined;
  status: JobStatus;
  busy: BookAction | null;
  onStart: () => void;
  onPause: () => void;
  onExport: () => void;
  onOpenGlossary: () => void;
  /** The glossary tab shows its own banner about the pause. */
  glossaryOpen: boolean;
}

function stageText(status: JobStatus, stage: Project['stage']): string {
  const name = stage ? STAGE_LABEL[stage] : '';
  switch (status) {
    case 'idle':
      return 'Перевод не начат';
    case 'running':
      return name || 'В работе';
    case 'paused':
      return name ? `На паузе · ${name}` : 'На паузе';
    case 'waiting':
      return 'Ждёт проверки глоссария';
    case 'done':
      return 'Перевод готов';
    case 'error':
      return name ? `Ошибка · ${name}` : 'Ошибка';
  }
}

export function BookHeader({ project: p, live, status, busy, onStart, onPause, onExport, onOpenGlossary, glossaryOpen }: Props) {
  const { saved: settings } = useSettings();
  const noServers = settings !== null && settings.endpoints.length === 0;
  const stage = live?.stage ?? p.stage;
  const progress = live?.progress ?? p.progress;
  const running = status === 'running';
  const showLive = live && (status === 'running' || status === 'paused');

  const main = (() => {
    switch (status) {
      case 'idle':
        return { label: 'Начать перевод', icon: 'play' as const, action: onStart, kind: 'start' as const };
      case 'running':
        return { label: 'Пауза', icon: 'pause' as const, action: onPause, kind: 'pause' as const };
      case 'paused':
      case 'error':
        return { label: 'Продолжить', icon: 'play' as const, action: onStart, kind: 'start' as const };
      case 'waiting':
        return { label: 'Глоссарий проверен — продолжить', icon: 'check' as const, action: onStart, kind: 'start' as const };
      case 'done':
        return { label: 'Сохранить перевод', icon: 'save' as const, action: onExport, kind: 'export' as const };
    }
  })();
  const needsServer = main.kind === 'start' && noServers;
  const canExport = status !== 'done' && p.translated > 0;

  return (
    <>
      <header className="book-head">
        <div className="book-head-main">
          <div className="book-head-badges">
            <span className="format-badge">{FORMAT_LABEL[p.format]}</span>
            <StatusBadge status={status} />
          </div>
          <h1 className="book-title">{p.title}</h1>
          <p className="book-sub">
            {p.authors.length > 0 && <span>{p.authors.join(', ')}</span>}
            <span>
              {languageName(p.options.sourceLang)} → {languageName(p.options.targetLang)}
            </span>
            {p.words > 0 && <span>{count(p.words, W.word)}</span>}
            <span>{count(p.chapters.length, W.chapter)}</span>
          </p>
        </div>
        <div className="book-head-actions">
          <Button
            variant={main.kind === 'pause' ? 'secondary' : 'primary'}
            size="lg"
            icon={main.icon}
            busy={busy === main.kind}
            disabled={(busy !== null && busy !== main.kind) || needsServer}
            onClick={main.action}
          >
            {main.label}
          </Button>
          {canExport && (
            <Button icon="save" busy={busy === 'export'} disabled={busy !== null && busy !== 'export'} onClick={onExport}>
              Сохранить перевод
            </Button>
          )}
        </div>
      </header>

      <section className="book-progress card" aria-label="Ход перевода">
        <div className="book-progress-top">
          <span className="book-stage">{stageText(status, stage)}</span>
          <span className="book-percent">{formatPercent(progress)}</span>
        </div>
        <ProgressBar value={progress} tone={JOB_TONE[status]} active={running} label="Общий ход перевода" />
        <div className="book-progress-meta">
          {showLive && live.message && <span className="book-message">{live.message}</span>}
          {running && live?.tokensPerSec != null && <span className="nowrap">{formatSpeed(live.tokensPerSec)}</span>}
          {running && live?.etaSec != null && live.etaSec > 0 && <span className="nowrap">осталось {formatEta(live.etaSec)}</span>}
          <span className="nowrap book-count">
            переведено {formatInt(p.translated)} из {formatInt(p.units)} {plural(p.units, W.unit)}
          </span>
        </div>
      </section>

      {needsServer && (
        <Notice
          tone="warn"
          title="Не подключён сервер моделей"
          actions={
            <a className="btn btn-secondary btn-sm" href={href({ page: 'settings' })}>
              Открыть настройки
            </a>
          }
        >
          Перевод выполняет языковая модель на компьютере в вашей сети. Добавьте его адрес в настройках.
        </Notice>
      )}
      {status === 'error' && (
        <Notice tone="danger" title="Работа остановилась из-за ошибки">
          <p>{p.error ?? 'Причина неизвестна — подробности в журнале.'}</p>
          <p className="muted">Всё сделанное сохранено. Устраните причину и нажмите «Продолжить».</p>
        </Notice>
      )}
      {status === 'waiting' && !glossaryOpen && (
        <Notice
          tone="warn"
          title="Глоссарий готов — проверьте его"
          actions={
            <Button size="sm" onClick={onOpenGlossary}>
              Открыть глоссарий
            </Button>
          }
        >
          Перевод остановлен, чтобы вы проверили имена и термины. Когда всё будет в порядке, нажмите «Глоссарий проверен — продолжить».
        </Notice>
      )}
    </>
  );
}

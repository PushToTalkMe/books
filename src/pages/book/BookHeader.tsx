import type { JobProgress, JobStatus, Project, StageKey } from '../../api/types';
import { Badge, JOB_TONE, StatusBadge } from '../../components/Badge';
import { Button } from '../../components/Button';
import { Notice } from '../../components/Notice';
import { ProgressBar } from '../../components/ProgressBar';
import { useSettings } from '../../hooks/settings';
import { href } from '../../hooks/useRoute';
import { formatEta, formatInt, formatPercent, formatSpeed } from '../../lib/format';
import { FORMAT_LABEL, SCAN_KIND_LABEL, SCAN_LABEL, SCAN_RESULT, STAGE_LABEL } from '../../lib/labels';
import { languageName } from '../../lib/languages';
import { count, plural, W } from '../../lib/plural';

export type BookAction = 'start' | 'pause' | 'export' | 'export-alt';

interface Props {
  project: Project;
  live: JobProgress | undefined;
  status: JobStatus;
  /** With status 'waiting': what the user is asked to check. */
  waitingFor: StageKey | null;
  busy: BookAction | null;
  onStart: () => void;
  onPause: () => void;
  onExport: () => void;
  /** A second way to save (KFX for an EPUB or FB2 book, EPUB for a KFX book), when calibre allows it. */
  altExport: { label: string; run: () => void } | null;
  onOpenTab: (tab: 'pages' | 'glossary') => void;
  /** The open tab: its own banner replaces the header's one. */
  tab: string;
}

function stageText(status: JobStatus, stage: Project['stage'], waitingFor: StageKey | null): string {
  const name = stage ? STAGE_LABEL[stage] : '';
  switch (status) {
    case 'idle':
      return 'Перевод не начат';
    case 'running':
      return name || 'В работе';
    case 'paused':
      return name ? `На паузе · ${name}` : 'На паузе';
    case 'waiting':
      return waitingFor === 'ocr' ? 'Ждёт проверки страниц' : 'Ждёт проверки глоссария';
    case 'done':
      return 'Перевод готов';
    case 'error':
      return name ? `Ошибка · ${name}` : 'Ошибка';
  }
}

export function BookHeader({ project: p, live, status, waitingFor, busy, onStart, onPause, onExport, altExport, onOpenTab, tab }: Props) {
  const { saved: settings } = useSettings();
  const noServers = settings !== null && settings.endpoints.length === 0;
  const stage = live?.stage ?? p.stage;
  const progress = live?.progress ?? p.progress;
  const running = status === 'running';
  const showLive = live && (status === 'running' || status === 'paused');
  const beforeText = p.scan !== null && p.units === 0;
  const ocrPending = p.scan !== null && p.stages.find((s) => s.key === 'ocr')?.state !== 'done';
  const noRecognizer = ocrPending && settings !== null && settings.endpoints.length > 0 && !settings.recognizer && status !== 'running';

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
        return {
          label: waitingFor === 'ocr' ? 'Страницы проверены — продолжить' : 'Глоссарий проверен — продолжить',
          icon: 'check' as const,
          action: onStart,
          kind: 'start' as const,
        };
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
            {p.scan && (
              <Badge tone="info" title={SCAN_KIND_LABEL[p.scan]}>
                {SCAN_LABEL}
              </Badge>
            )}
            <StatusBadge status={status} waiting={waitingFor} />
          </div>
          <h1 className="book-title">{p.title}</h1>
          <p className="book-sub">
            {p.authors.length > 0 && <span>{p.authors.join(', ')}</span>}
            <span>
              {languageName(p.options.sourceLang)} → {languageName(p.options.targetLang)}
            </span>
            {p.scan && <span>{count(p.pages, W.page)}</span>}
            {p.words > 0 ? <span>{count(p.words, W.word)}</span> : beforeText && <span>слова — после распознавания</span>}
            {p.chapters.length > 0 && <span>{count(p.chapters.length, W.chapter)}</span>}
          </p>
          {p.scan && (
            <p className="book-scan-note">
              {SCAN_KIND_LABEL[p.scan]}: {SCAN_RESULT[p.scan]}
            </p>
          )}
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
          {altExport && p.translated > 0 && (
            <Button icon="save" busy={busy === 'export-alt'} disabled={busy !== null && busy !== 'export-alt'} onClick={altExport.run}>
              {altExport.label}
            </Button>
          )}
        </div>
      </header>

      <section className="book-progress card" aria-label="Ход перевода">
        <div className="book-progress-top">
          <span className="book-stage">{stageText(status, stage, waitingFor)}</span>
          <span className="book-percent">{formatPercent(progress)}</span>
        </div>
        <ProgressBar value={progress} tone={JOB_TONE[status]} active={running} label="Общий ход перевода" />
        <div className="book-progress-meta">
          {showLive && live.message && <span className="book-message">{live.message}</span>}
          {running && live?.tokensPerSec != null && <span className="nowrap">{formatSpeed(live.tokensPerSec)}</span>}
          {running && live?.etaSec != null && live.etaSec > 0 && <span className="nowrap">осталось {formatEta(live.etaSec)}</span>}
          <span className="nowrap book-count">
            {beforeText
              ? 'фрагменты — после распознавания'
              : `переведено ${formatInt(p.translated)} из ${formatInt(p.units)} ${plural(p.units, W.unit)}`}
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
      {noRecognizer && (
        <Notice
          tone="warn"
          title="Не выбран распознаватель"
          actions={
            <a className="btn btn-secondary btn-sm" href={href({ page: 'settings' })}>
              Открыть настройки
            </a>
          }
        >
          {settings?.controlOcr
            ? 'Страницы этой книги — картинки. Без модели-распознавателя их прочитает только встроенный Tesseract — заметно хуже. Лучше выбрать vision-модель в настройках: в разделе «Модель для распознавания» её можно и скачать на сервер.'
            : 'Страницы этой книги — картинки, а читать их нечем: выберите vision-модель в настройках (раздел «Модель для распознавания» поможет скачать её на сервер) или включите встроенный Tesseract.'}
        </Notice>
      )}
      {status === 'error' && (
        <Notice tone="danger" title="Работа остановилась из-за ошибки">
          <p>{p.error ?? 'Причина неизвестна — подробности в журнале.'}</p>
          <p className="muted">Всё сделанное сохранено. Устраните причину и нажмите «Продолжить».</p>
        </Notice>
      )}
      {waitingFor === 'ocr' && tab !== 'pages' && (
        <Notice
          tone="warn"
          title="Страницы распознаны — проверьте их"
          actions={
            <Button size="sm" onClick={() => onOpenTab('pages')}>
              Открыть страницы
            </Button>
          }
        >
          Работа остановлена, чтобы вы проверили распознанный текст. Начните со страниц с замечаниями, затем нажмите «Страницы проверены — продолжить».
        </Notice>
      )}
      {waitingFor === 'glossary' && tab !== 'glossary' && (
        <Notice
          tone="warn"
          title="Глоссарий готов — проверьте его"
          actions={
            <Button size="sm" onClick={() => onOpenTab('glossary')}>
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

import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from '../../api/commands';
import { pickSavePath } from '../../api/dialogs';
import type { ExportResult, JobStatus, Project } from '../../api/types';
import { Icon } from '../../components/Icon';
import { ErrorState } from '../../components/Notice';
import { Loading } from '../../components/Spinner';
import { Tabs, type TabItem } from '../../components/Tabs';
import { clearProgress, useJobProgress, useProjectChanged } from '../../hooks/jobEvents';
import { useToast } from '../../hooks/toast';
import { useAsync } from '../../hooks/useAsync';
import { href, navigate, type BookTab } from '../../hooks/useRoute';
import { suggestedExportName } from '../../lib/files';
import { BookHeader, type BookAction } from './BookHeader';
import { ExportResultDialog } from './ExportResultDialog';
import { GlossaryTab } from './GlossaryTab';
import { PagesTab } from './PagesTab';
import { ProgressTab } from './ProgressTab';
import { TextTab } from './TextTab';
import './book.css';

/** A tab with unsaved edits registers a save function; it runs before the job starts or continues. */
export type RegisterPendingSave = (key: string, save: (() => Promise<boolean>) | null) => void;

export function BookPage({ id, tab }: { id: string; tab: BookTab }) {
  const project = useAsync(() => api.projectGet(id), [id]);
  const live = useJobProgress(id);
  const toast = useToast();
  const [busy, setBusy] = useState<BookAction | null>(null);
  const [exported, setExported] = useState<ExportResult | null>(null);
  const [visited, setVisited] = useState<ReadonlySet<BookTab>>(() => new Set([tab]));
  const pendingSaves = useRef(new Map<string, () => Promise<boolean>>());

  // Tabs mount on first visit and then stay mounted (hidden), so their drafts survive switching.
  if (!visited.has(tab)) setVisited(new Set(visited).add(tab));

  const { reload, setData } = project;
  const p = project.data;

  // A new status or stage means new stage states and counts: fetch the project again.
  useEffect(() => {
    if (live) void reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [live?.status, live?.stage, reload]);
  useProjectChanged(id, () => void reload());

  useEffect(() => {
    if (p) document.title = `${p.title} — Folio`;
  }, [p?.title]); // eslint-disable-line react-hooks/exhaustive-deps

  const registerPendingSave = useCallback<RegisterPendingSave>((key, save) => {
    if (save) pendingSaves.current.set(key, save);
    else pendingSaves.current.delete(key);
  }, []);

  const onProjectUpdate = useCallback((next: Project) => setData(() => next), [setData]);
  const reloadProject = useCallback(() => void reload(), [reload]);

  const start = useCallback(async () => {
    setBusy('start');
    try {
      for (const save of pendingSaves.current.values()) {
        if (!(await save())) return;
      }
      await api.jobStart(id);
      clearProgress(id);
      await reload();
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(null);
    }
  }, [id, reload, toast]);

  const pause = useCallback(async () => {
    setBusy('pause');
    try {
      await api.jobPause(id);
      clearProgress(id);
      await reload();
      toast.info('Пауза. Всё сделанное сохранено — продолжить можно в любой момент.');
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(null);
    }
  }, [id, reload, toast]);

  const exportBook = useCallback(async () => {
    if (!p) return;
    let path: string | null;
    try {
      path = await pickSavePath(suggestedExportName(p.fileName, p.targetLang, p.format), p.format);
    } catch (e) {
      toast.error(e);
      return;
    }
    if (!path) return;
    setBusy('export');
    try {
      setExported(await api.projectExport(id, path));
    } catch (e) {
      toast.error(e);
    } finally {
      setBusy(null);
    }
  }, [id, p, toast]);

  if (!p) {
    return (
      <div className="page page-wide">
        <a className="back-link" href={href({ page: 'library' })}>
          <Icon name="back" size={16} /> Библиотека
        </a>
        {project.error ? <ErrorState error={project.error} onRetry={reloadProject} /> : <Loading text="Открываю книгу…" />}
      </div>
    );
  }

  const status: JobStatus = live?.status ?? p.status;
  const scan = p.scan !== null;
  // What a waiting job asks for; until the project is reloaded, the stage the job stopped after tells it.
  const waitingFor = status === 'waiting' ? (p.waiting ?? (live?.stage === 'ocr' ? 'ocr' : 'glossary')) : null;
  const view: BookTab = tab === 'pages' && !scan ? 'progress' : tab;
  const issues = p.chapters.reduce((n, c) => n + c.issues, 0);
  const tabs: TabItem<BookTab>[] = [
    { value: 'progress', label: 'Ход работы' },
    ...(scan ? [{ value: 'pages' as const, label: 'Страницы', badge: waitingFor === 'ocr' ? '!' : undefined }] : []),
    { value: 'glossary', label: 'Глоссарий', badge: waitingFor === 'glossary' ? '!' : undefined },
    { value: 'text', label: 'Текст', badge: issues > 0 ? issues.toLocaleString('ru-RU') : undefined },
  ];
  const panel = (t: BookTab) => ({
    role: 'tabpanel',
    id: `book-panel-${t}`,
    'aria-labelledby': `book-tab-${t}`,
    hidden: view !== t,
    className: 'tab-panel',
  });
  const openTab = (t: BookTab) => navigate({ page: 'book', id, tab: t }, true);

  return (
    <div className="page page-wide">
      <a className="back-link" href={href({ page: 'library' })}>
        <Icon name="back" size={16} /> Библиотека
      </a>

      <BookHeader
        project={p}
        live={live}
        status={status}
        waitingFor={waitingFor}
        busy={busy}
        onStart={start}
        onPause={pause}
        onExport={exportBook}
        onOpenTab={openTab}
        tab={view}
      />

      <Tabs items={tabs} value={view} onChange={openTab} label="Разделы книги" idPrefix="book" />

      {(visited.has('progress') || view === 'progress') && (
        <div {...panel('progress')}>
          <ProgressTab project={p} status={status} live={live} onProjectUpdate={onProjectUpdate} registerPendingSave={registerPendingSave} />
        </div>
      )}
      {scan && visited.has('pages') && (
        <div {...panel('pages')}>
          <PagesTab
            project={p}
            active={view === 'pages'}
            waiting={waitingFor === 'ocr'}
            busy={busy === 'start'}
            onContinue={start}
            onProjectReload={reloadProject}
            registerPendingSave={registerPendingSave}
          />
        </div>
      )}
      {visited.has('glossary') && (
        <div {...panel('glossary')}>
          <GlossaryTab
            projectId={id}
            chapters={p.chapters}
            status={status}
            waiting={waitingFor === 'glossary'}
            busy={busy === 'start'}
            onContinue={start}
            registerPendingSave={registerPendingSave}
          />
        </div>
      )}
      {visited.has('text') && (
        <div {...panel('text')}>
          <TextTab project={p} onProjectReload={reloadProject} />
        </div>
      )}

      {exported && <ExportResultDialog result={exported} onClose={() => setExported(null)} />}
    </div>
  );
}

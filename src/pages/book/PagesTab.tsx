import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api } from '../../api/commands';
import type { Project, ScanPage, ScanPageInfo } from '../../api/types';
import { Button } from '../../components/Button';
import { Segmented } from '../../components/Field';
import { ErrorState, Notice } from '../../components/Notice';
import { Loading } from '../../components/Spinner';
import { useConfirm } from '../../hooks/confirm';
import { useProjectChanged } from '../../hooks/jobEvents';
import { useAsync } from '../../hooks/useAsync';
import { useIsPhone } from '../../hooks/useMediaQuery';
import { formatInt } from '../../lib/format';
import { count, W } from '../../lib/plural';
import type { RegisterPendingSave } from './BookPage';
import { ScanPageList, type PageFilter } from './ScanPageList';
import { ScanPageView } from './ScanPageView';
import './pages.css';

interface Props {
  project: Project;
  /** The tab is on screen: ← → work only then. */
  active: boolean;
  /** The job waits for the user to check the pages. */
  waiting: boolean;
  busy: boolean;
  onContinue: () => void;
  onProjectReload: () => void;
  registerPendingSave: RegisterPendingSave;
}

const MATCH: Record<PageFilter, (p: ScanPageInfo) => boolean> = {
  all: () => true,
  flagged: (p) => p.flagged > 0,
  unchecked: (p) => p.status !== 'checked',
};

/** Where to start: the first page with remarks, then the first not checked. */
function firstToCheck(list: ScanPageInfo[]): number {
  return (list.find((p) => p.flagged > 0 && p.status !== 'checked') ?? list.find((p) => p.status !== 'checked') ?? list[0])?.index ?? 0;
}

export function infoOf(page: ScanPage): ScanPageInfo {
  return {
    index: page.index,
    status: page.status,
    blocks: page.blocks.length,
    flagged: page.blocks.filter((b) => b.flags.length > 0 && !b.edited).length,
  };
}

export const PagesTab = memo(function PagesTab({ project, active, waiting, busy, onContinue, onProjectReload, registerPendingSave }: Props) {
  const isPhone = useIsPhone();
  const confirm = useConfirm();
  const pages = useAsync(() => api.scanPages(project.id), [project.id]);
  const { reload, setData } = pages;
  useProjectChanged(project.id, () => void reload(), 3000);

  const [filter, setFilter] = useState<PageFilter>('all');
  const [current, setCurrent] = useState<number | null>(null);
  // Set by the page view: it has block edits that are not saved yet.
  const dirty = useRef(false);

  const list = useMemo(() => pages.data ?? [], [pages.data]);
  const filtered = useMemo(() => list.filter(MATCH[filter]), [list, filter]);
  // The page to start with is chosen once; after that it changes only when the user turns the page.
  if (current === null && list.length > 0) setCurrent(firstToCheck(list));
  const index = current ?? firstToCheck(list);
  const prev = useMemo(() => [...filtered].reverse().find((p) => p.index < index)?.index ?? null, [filtered, index]);
  const next = useMemo(() => filtered.find((p) => p.index > index)?.index ?? null, [filtered, index]);

  const go = useCallback(
    async (target: number) => {
      if (target === index) return;
      if (dirty.current) {
        const ok = await confirm({
          title: 'Правки не сохранены',
          text: 'На этой странице есть несохранённые правки блоков. Перейти на другую страницу без сохранения?',
          confirmLabel: 'Перейти',
        });
        if (!ok) return;
        dirty.current = false;
      }
      setCurrent(target);
    },
    [index, confirm],
  );

  // ← → turn the pages unless the user is typing.
  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      if (e.target instanceof Element && e.target.closest('input, textarea, select, [contenteditable="true"]')) return;
      if (document.querySelector('dialog[open]')) return;
      const target = e.key === 'ArrowLeft' ? prev : e.key === 'ArrowRight' ? next : null;
      if (target === null) return;
      e.preventDefault();
      void go(target);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [active, prev, next, go]);

  const onPageChanged = useCallback(
    (page: ScanPage) => {
      setData((l) => l?.map((p) => (p.index === page.index ? infoOf(page) : p)));
      onProjectReload();
    },
    [setData, onProjectReload],
  );

  const onPageRedone = useCallback(() => {
    void reload();
    onProjectReload();
  }, [reload, onProjectReload]);

  if (!pages.data) {
    return pages.error ? <ErrorState error={pages.error} onRetry={() => void reload()} /> : <Loading text="Загружаю страницы…" />;
  }
  if (list.length === 0) {
    return <Notice title="Страниц нет">В этой книге не найдено ни одной страницы-картинки.</Notice>;
  }

  const checked = list.filter((p) => p.status === 'checked').length;
  const flaggedPages = list.filter((p) => p.flagged > 0).length;
  const pending = list.filter((p) => p.status === 'pending').length;
  const filters = [
    { value: 'all' as const, label: 'Все', count: list.length },
    { value: 'flagged' as const, label: 'С замечаниями', count: flaggedPages },
    { value: 'unchecked' as const, label: 'Не проверенные', count: list.length - checked },
  ];

  return (
    <div className="pages-tab">
      {waiting && (
        <Notice
          tone="warn"
          title="Страницы распознаны — проверьте их"
          actions={
            <Button variant="primary" icon="check" busy={busy} onClick={onContinue}>
              Страницы проверены — продолжить
            </Button>
          }
        >
          Начните со страниц с замечаниями: исправьте текст и тип блоков там, где распознавание ошиблось, и отметьте страницу проверенной. Несохранённые
          правки сохранятся сами при продолжении.
        </Notice>
      )}

      <div className="pages-summary">
        <p className="muted small">
          {count(list.length, W.page)} · проверено {formatInt(checked)}
          {flaggedPages > 0 && ` · с замечаниями ${formatInt(flaggedPages)}`}
          {pending > 0 && ` · ещё не распознано ${formatInt(pending)}`}
        </p>
        <Segmented label="Какие страницы показать" value={filter} options={filters} onChange={setFilter} />
      </div>

      <div className="pages-layout">
        <ScanPageList pages={filtered} current={index} compact={isPhone} onSelect={(i) => void go(i)} />
        <ScanPageView
          key={index}
          projectId={project.id}
          index={index}
          total={list.length}
          prev={prev}
          next={next}
          onGo={(i) => void go(i)}
          onPageChanged={onPageChanged}
          onPageRedone={onPageRedone}
          dirtyRef={dirty}
          registerPendingSave={registerPendingSave}
        />
      </div>
    </div>
  );
});

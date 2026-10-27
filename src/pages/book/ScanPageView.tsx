import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from '../../api/commands';
import type { ScanPage } from '../../api/types';
import { PageStatusBadge } from '../../components/Badge';
import { Button, IconButton } from '../../components/Button';
import { ErrorState, Notice } from '../../components/Notice';
import { Loading } from '../../components/Spinner';
import { useConfirm } from '../../hooks/confirm';
import { useProjectChanged } from '../../hooks/jobEvents';
import { useToast } from '../../hooks/toast';
import { useAsync } from '../../hooks/useAsync';
import { useScanImage } from '../../hooks/useScanImage';
import { formatInt } from '../../lib/format';
import type { RegisterPendingSave } from './BookPage';
import { ScanBlockEditor, type BlockDraft } from './ScanBlockEditor';
import { ScanFigure, ScanLegend } from './ScanFigure';

interface Props {
  projectId: string;
  index: number;
  total: number;
  prev: number | null;
  next: number | null;
  onGo: (index: number) => void;
  onPageChanged: (page: ScanPage) => void;
  onPageRedone: () => void;
  /** Tells the tab whether there are unsaved block edits (it asks before leaving the page). */
  dirtyRef: { current: boolean };
  registerPendingSave: RegisterPendingSave;
}

export function ScanPageView({ projectId, index, total, prev, next, onGo, onPageChanged, onPageRedone, dirtyRef, registerPendingSave }: Props) {
  const toast = useToast();
  const confirm = useConfirm();
  const page = useAsync(() => api.scanPage(projectId, index), [projectId, index]);
  const { reload, setData } = page;
  const image = useScanImage(projectId, index);
  const [drafts, setDrafts] = useState<Readonly<Record<number, BlockDraft>>>({});
  const [selected, setSelected] = useState<number | null>(null);
  const [saving, setSaving] = useState<number | null>(null);
  const [acting, setActing] = useState<'check' | 'redo' | null>(null);
  const draftsRef = useRef(drafts);
  draftsRef.current = drafts;
  const blockEls = useRef(new Map<number, HTMLLIElement>());
  const refSetters = useRef(new Map<number, (el: HTMLLIElement | null) => void>());
  const dirty = Object.keys(drafts).length > 0;

  useEffect(() => {
    dirtyRef.current = dirty;
  }, [dirty, dirtyRef]);
  useEffect(() => () => void (dirtyRef.current = false), [dirtyRef]);

  // While recognition runs the page may change; reload unless the user is editing it.
  useProjectChanged(projectId, () => {
    if (!dirtyRef.current) void reload();
  }, 3000);

  const onDraft = useCallback((id: number, draft: BlockDraft | null) => {
    setDrafts((ds) => {
      const nextDrafts = { ...ds };
      if (draft) nextDrafts[id] = draft;
      else delete nextDrafts[id];
      return nextDrafts;
    });
  }, []);

  const saveBlock = useCallback(
    async (id: number): Promise<boolean> => {
      const draft = draftsRef.current[id];
      if (!draft) return true;
      setSaving(id);
      try {
        const updated = await api.scanBlockSave(projectId, index, id, draft.text, draft.kind);
        setData(() => updated);
        onDraft(id, null);
        onPageChanged(updated);
        return true;
      } catch (e) {
        toast.error(e);
        return false;
      } finally {
        setSaving(null);
      }
    },
    [projectId, index, setData, onDraft, onPageChanged, toast],
  );

  const saveAll = useCallback(async (): Promise<boolean> => {
    for (const id of Object.keys(draftsRef.current).map(Number)) {
      if (!(await saveBlock(id))) return false;
    }
    dirtyRef.current = false;
    return true;
  }, [saveBlock, dirtyRef]);

  useEffect(() => {
    registerPendingSave('pages', dirty ? saveAll : null);
  }, [dirty, saveAll, registerPendingSave]);
  useEffect(() => () => registerPendingSave('pages', null), [registerPendingSave]);

  const onSave = useCallback((id: number) => void saveBlock(id), [saveBlock]);

  const select = useCallback((id: number) => setSelected(id), []);
  const selectFromFigure = useCallback((id: number) => {
    setSelected(id);
    blockEls.current.get(id)?.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  }, []);

  const refFor = (id: number) => {
    let setter = refSetters.current.get(id);
    if (!setter) {
      setter = (el: HTMLLIElement | null) => {
        if (el) blockEls.current.set(id, el);
        else blockEls.current.delete(id);
      };
      refSetters.current.set(id, setter);
    }
    return setter;
  };

  const p = page.data;
  const checked = p?.status === 'checked';

  const toggleCheck = async () => {
    if (!p) return;
    setActing('check');
    try {
      if (!checked && !(await saveAll())) return;
      const updated = await api.scanPageCheck(projectId, index, !checked);
      setData(() => updated);
      onPageChanged(updated);
      // Checked: on to the next page of the list.
      if (!checked && next !== null) onGo(next);
    } catch (e) {
      toast.error(e);
    } finally {
      setActing(null);
    }
  };

  const redo = async () => {
    const ok = await confirm({
      title: `Распознать страницу ${index + 1} заново?`,
      text: 'Страница будет прочитана заново, когда работа продолжится. Ваши правки на этой странице пропадут.',
      confirmLabel: 'Распознать заново',
      danger: true,
    });
    if (!ok) return;
    setActing('redo');
    try {
      await api.scanPageRedo(projectId, index);
      setDrafts({});
      toast.ok(`Страница ${index + 1} будет распознана заново, когда работа продолжится.`);
      await reload();
      onPageRedone();
    } catch (e) {
      toast.error(e);
    } finally {
      setActing(null);
    }
  };

  return (
    <section className="scan-view" aria-labelledby={`scan-title-${index}`}>
      <div className="scan-head">
        <div className="scan-nav">
          <IconButton icon="back" label="Предыдущая страница (←)" disabled={prev === null} onClick={() => prev !== null && onGo(prev)} />
          <h2 className="scan-title" id={`scan-title-${index}`}>
            Страница {index + 1} <span className="muted">из {formatInt(total)}</span>
          </h2>
          <IconButton icon="chevron" label="Следующая страница (→)" disabled={next === null} onClick={() => next !== null && onGo(next)} />
        </div>
        {p && (
          <div className="scan-meta">
            <PageStatusBadge status={p.status} />
            {p.engine && <span className="muted small">{p.engine}</span>}
          </div>
        )}
        {p && p.status !== 'pending' && (
          <div className="scan-actions">
            <Button variant={checked ? 'secondary' : 'primary'} icon={checked ? 'close' : 'check'} busy={acting === 'check'} disabled={acting !== null} onClick={() => void toggleCheck()}>
              {checked ? 'Снять отметку' : 'Страница проверена'}
            </Button>
            <Button variant="ghost" icon="refresh" busy={acting === 'redo'} disabled={acting !== null} onClick={() => void redo()}>
              Распознать заново
            </Button>
          </div>
        )}
      </div>

      {!p ? (
        page.error ? (
          <ErrorState error={page.error} onRetry={() => void reload()} />
        ) : (
          <Loading text="Загружаю страницу…" />
        )
      ) : (
        <>
          {p.warnings.length > 0 && (
            <Notice tone="warn" title="Замечания к странице">
              <ul className="plain-list">
                {p.warnings.map((w, i) => (
                  <li key={i}>{w}</li>
                ))}
              </ul>
            </Notice>
          )}
          <div className="scan-body">
            <div className="scan-figure-col">
              <ScanFigure page={p} url={image.url} error={image.error} selected={selected} onSelect={selectFromFigure} />
              {p.blocks.length > 0 && <ScanLegend />}
            </div>
            <div className="scan-blocks-col">
              {p.status === 'pending' ? (
                <Notice title="Страница ещё не распознана">Её прочитает этап «Распознавание», когда работа продолжится.</Notice>
              ) : p.blocks.length === 0 ? (
                <p className="muted">На странице не найдено текста.</p>
              ) : (
                <ol className="scan-blocks">
                  {p.blocks.map((b, i) => (
                    <ScanBlockEditor
                      key={b.id}
                      ref={refFor(b.id)}
                      block={b}
                      n={i + 1}
                      draft={drafts[b.id]}
                      selected={b.id === selected}
                      saving={saving === b.id}
                      onSelect={select}
                      onDraft={onDraft}
                      onSave={onSave}
                    />
                  ))}
                </ol>
              )}
            </div>
          </div>
        </>
      )}
    </section>
  );
}

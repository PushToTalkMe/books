import { memo, useCallback, useEffect, useMemo, useState } from 'react';
import { api } from '../../api/commands';
import type { Bible, ChapterInfo, GlossaryEntry, JobStatus } from '../../api/types';
import { Button } from '../../components/Button';
import { Field } from '../../components/Field';
import { ErrorState, Notice } from '../../components/Notice';
import { Loading } from '../../components/Spinner';
import { useProjectChanged } from '../../hooks/jobEvents';
import { useToast } from '../../hooks/toast';
import { useAsync } from '../../hooks/useAsync';
import { newId } from '../../lib/id';
import { count, W } from '../../lib/plural';
import type { RegisterPendingSave } from './BookPage';
import { GlossaryTable } from './GlossaryTable';

interface Props {
  projectId: string;
  chapters: ChapterInfo[];
  status: JobStatus;
  /** The job waits for the user to check the glossary. */
  waiting: boolean;
  /** The job is being started (the continue button in the banner). */
  busy: boolean;
  onContinue: () => void;
  registerPendingSave: RegisterPendingSave;
}

export const GlossaryTab = memo(function GlossaryTab(props: Props) {
  const bible = useAsync(() => api.bibleGet(props.projectId), [props.projectId]);
  const { reload, setData } = bible;
  useProjectChanged(props.projectId, () => void reload(), 5000);
  const onSaved = useCallback((b: Bible) => setData(() => b), [setData]);

  if (!bible.data) {
    return bible.error ? <ErrorState error={bible.error} onRetry={() => void reload()} /> : <Loading text="Загружаю глоссарий…" />;
  }
  return <BibleEditor {...props} bible={bible.data} onSaved={onSaved} />;
});

interface EditorProps extends Props {
  bible: Bible;
  onSaved: (b: Bible) => void;
}

function BibleEditor({ projectId, chapters, waiting, busy, onContinue, registerPendingSave, bible, onSaved }: EditorProps) {
  const toast = useToast();
  const serverKey = useMemo(() => JSON.stringify(bible), [bible]);
  const [baseKey, setBaseKey] = useState(serverKey);
  const [draft, setDraft] = useState<Bible>(bible);
  const draftKey = useMemo(() => JSON.stringify(draft), [draft]);
  const dirty = draftKey !== baseKey;
  const [remoteChanged, setRemoteChanged] = useState(false);
  const [newIds, setNewIds] = useState<ReadonlySet<string>>(() => new Set());
  const [saving, setSaving] = useState(false);

  // A newer version from the core: take it when nothing is edited, otherwise offer to load it.
  if (serverKey !== baseKey) {
    if (!dirty) {
      setBaseKey(serverKey);
      setDraft(bible);
      if (remoteChanged) setRemoteChanged(false);
    } else if (!remoteChanged) {
      setRemoteChanged(true);
    }
  }

  const save = useCallback(async (): Promise<boolean> => {
    const glossary = draft.glossary
      .map((e) => ({ ...e, source: e.source.trim(), target: e.target.trim(), note: e.note.trim() }))
      .filter((e) => e.source || e.target);
    if (glossary.some((e) => !e.source)) {
      toast.error('У новой записи глоссария не заполнен оригинал.');
      return false;
    }
    setSaving(true);
    try {
      const saved = await api.bibleSave(projectId, { ...draft, glossary });
      const key = JSON.stringify(saved);
      setBaseKey(key);
      setDraft(saved);
      setRemoteChanged(false);
      setNewIds(new Set());
      onSaved(saved);
      return true;
    } catch (e) {
      toast.error(e);
      return false;
    } finally {
      setSaving(false);
    }
  }, [draft, projectId, onSaved, toast]);

  useEffect(() => {
    registerPendingSave('glossary', dirty ? save : null);
  }, [dirty, save, registerPendingSave]);
  useEffect(() => () => registerPendingSave('glossary', null), [registerPendingSave]);

  const discard = () => {
    setBaseKey(serverKey);
    setDraft(bible);
    setRemoteChanged(false);
    setNewIds(new Set());
  };

  const updateEntry = useCallback((id: string, patch: Partial<GlossaryEntry>) => {
    setDraft((d) => ({ ...d, glossary: d.glossary.map((e) => (e.id === id ? { ...e, ...patch } : e)) }));
  }, []);
  const deleteEntry = useCallback((id: string) => {
    setDraft((d) => ({ ...d, glossary: d.glossary.filter((e) => e.id !== id) }));
  }, []);
  const addEntry = useCallback((): string => {
    const id = newId();
    const entry: GlossaryEntry = { id, source: '', target: '', kind: 'character', gender: null, note: '', aliases: [], count: 0, locked: true };
    setNewIds((s) => new Set(s).add(id));
    setDraft((d) => ({ ...d, glossary: [entry, ...d.glossary] }));
    return id;
  }, []);
  const confirmEntries = useCallback((ids: string[]) => {
    const set = new Set(ids);
    setDraft((d) => ({ ...d, glossary: d.glossary.map((e) => (set.has(e.id) ? { ...e, locked: true } : e)) }));
  }, []);

  const open = draft.glossary.filter((e) => !e.locked).length;
  const empty = !draft.synopsis && !draft.style && draft.glossary.length === 0 && draft.chapterSummaries.length === 0;

  return (
    <div className="glossary-tab">
      {waiting && (
        <Notice
          tone="warn"
          title="Перевод ждёт вашей проверки"
          actions={
            <Button variant="primary" icon="check" busy={busy} onClick={onContinue}>
              Глоссарий проверен — продолжить
            </Button>
          }
        >
          Проверьте, как переведены имена и термины: исправьте перевод, род и пометки, отметьте «утверждено» — утверждённые записи модель использует как есть.
          {open > 0 && ` Не утверждено: ${count(open, W.entry)}.`} Изменения сохранятся сами при продолжении.
        </Notice>
      )}
      {remoteChanged && (
        <Notice tone="info" title="Глоссарий изменился" actions={<Button size="sm" onClick={discard}>Загрузить новую версию</Button>}>
          Пока вы редактировали, Folio обновил глоссарий. Можно сохранить свои правки поверх или загрузить новую версию (ваши несохранённые правки пропадут).
        </Notice>
      )}
      {empty && !waiting && (
        <Notice tone="info" title="Глоссарий ещё не составлен">
          Он появится после этапов «Анализ книги» и «Глоссарий и стиль». Можно заранее добавить имена и термины, которые важно перевести определённым образом.
        </Notice>
      )}

      <section className="card" aria-labelledby="bible-title">
        <h2 id="bible-title" className="card-title">
          О книге
        </h2>
        <div className="grid-2">
          <Field label="Краткое содержание" hint="Идёт в каждый запрос к модели: коротко и по существу.">
            {(id, d) => (
              <textarea id={id} aria-describedby={d} rows={7} value={draft.synopsis} onChange={(e) => setDraft((b) => ({ ...b, synopsis: e.target.value }))} />
            )}
          </Field>
          <Field label="Стиль перевода" hint="Жанр, тон, рассказчик, обращения героев — памятка для переводчика.">
            {(id, d) => (
              <textarea id={id} aria-describedby={d} rows={7} value={draft.style} onChange={(e) => setDraft((b) => ({ ...b, style: e.target.value }))} />
            )}
          </Field>
        </div>
        {draft.chapterSummaries.length > 0 && (
          <details className="summaries">
            <summary>Краткое содержание глав ({draft.chapterSummaries.length})</summary>
            <ol className="summary-list">
              {draft.chapterSummaries.map((s, i) => (
                <li key={i}>
                  <p className="summary-title">{chapters[i]?.title || `Глава ${i + 1}`}</p>
                  <p className="summary-text">{s || '—'}</p>
                </li>
              ))}
            </ol>
          </details>
        )}
      </section>

      <GlossaryTable
        entries={draft.glossary}
        newIds={newIds}
        onUpdate={updateEntry}
        onDelete={deleteEntry}
        onAdd={addEntry}
        onConfirm={confirmEntries}
      />

      {dirty && (
        <div className="savebar" role="region" aria-label="Несохранённые изменения">
          <span className="savebar-text">Глоссарий изменён</span>
          <Button onClick={discard} disabled={saving}>
            Отменить
          </Button>
          <Button variant="primary" busy={saving} onClick={() => void save().then((ok) => ok && toast.ok('Глоссарий сохранён'))}>
            Сохранить
          </Button>
        </div>
      )}
    </div>
  );
}

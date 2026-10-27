import { memo, useCallback, useMemo, useState } from 'react';
import { api } from '../../api/commands';
import type { ChapterInfo, Project, UnitView } from '../../api/types';
import { Button } from '../../components/Button';
import { Segmented } from '../../components/Field';
import { ErrorState, Notice } from '../../components/Notice';
import { Loading } from '../../components/Spinner';
import { useConfirm } from '../../hooks/confirm';
import { useProjectChanged } from '../../hooks/jobEvents';
import { useToast } from '../../hooks/toast';
import { useAsync } from '../../hooks/useAsync';
import { useIsPhone } from '../../hooks/useMediaQuery';
import { formatInt } from '../../lib/format';
import { languageName } from '../../lib/languages';
import { count, W } from '../../lib/plural';
import { ChapterNav } from './ChapterNav';
import { UnitRow } from './UnitRow';

type Filter = 'all' | 'issues' | 'untranslated';
const PAGE = 100;

const hasOpenIssues = (u: UnitView) => u.issues.some((i) => !i.fixed);
const untranslated = (u: UnitView) => u.translation === null || u.status === 'pending';

function firstChapter(chapters: ChapterInfo[]): number {
  return (chapters.find((c) => c.translated > 0 && c.translated < c.units) ?? chapters.find((c) => c.translated < c.units) ?? chapters[0])?.index ?? 0;
}

interface Props {
  project: Project;
  onProjectReload: () => void;
}

export const TextTab = memo(function TextTab({ project, onProjectReload }: Props) {
  const isPhone = useIsPhone();
  const toast = useToast();
  const confirm = useConfirm();
  const [chapter, setChapter] = useState(() => firstChapter(project.chapters));
  const [filter, setFilter] = useState<Filter>('all');
  const [limit, setLimit] = useState(PAGE);
  const [selected, setSelected] = useState<ReadonlySet<number>>(() => new Set());
  const [redoing, setRedoing] = useState(false);

  const hasText = project.chapters.length > 0;
  const units = useAsync(() => (hasText ? api.projectUnits(project.id, chapter) : Promise.resolve([])), [project.id, chapter, hasText]);
  const { reload, setData } = units;
  useProjectChanged(project.id, () => void reload(), 3000);

  const all = useMemo(() => units.data ?? [], [units.data]);
  const counts = useMemo(
    () => ({ all: all.length, issues: all.filter(hasOpenIssues).length, untranslated: all.filter(untranslated).length }),
    [all],
  );
  const filtered = useMemo(() => {
    const list = all.map((u, i) => ({ unit: u, index: i }));
    if (filter === 'issues') return list.filter((x) => hasOpenIssues(x.unit));
    if (filter === 'untranslated') return list.filter((x) => untranslated(x.unit));
    return list;
  }, [all, filter]);
  const shown = filtered.slice(0, limit);

  const selectChapter = (index: number) => {
    setChapter(index);
    setLimit(PAGE);
    setSelected(new Set());
  };

  const toggle = useCallback((id: number) => {
    setSelected((s) => {
      const next = new Set(s);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }, []);

  const allShownSelected = shown.length > 0 && shown.every((x) => selected.has(x.unit.id));
  const toggleAllShown = () => {
    setSelected((s) => {
      const next = new Set(s);
      for (const x of shown) {
        if (allShownSelected) next.delete(x.unit.id);
        else next.add(x.unit.id);
      }
      return next;
    });
  };

  const onSaved = useCallback(
    (u: UnitView) => {
      setData((list) => list?.map((x) => (x.id === u.id ? u : x)));
      onProjectReload();
    },
    [setData, onProjectReload],
  );

  const redo = async () => {
    const ids = [...selected];
    const ok = await confirm({
      title: `Перевести заново ${count(ids.length, W.unit)}?`,
      text: 'Их текущий перевод, в том числе ручные правки, будет заменён новым, когда перевод продолжится.',
      confirmLabel: 'Перевести заново',
    });
    if (!ok) return;
    setRedoing(true);
    try {
      await api.unitsRedo(project.id, ids);
      setSelected(new Set());
      toast.ok(`${count(ids.length, W.unit)} — в очереди на новый перевод. Запустите или продолжите перевод книги.`);
      await reload();
      onProjectReload();
    } catch (e) {
      toast.error(e);
    } finally {
      setRedoing(false);
    }
  };

  const current = project.chapters.find((c) => c.index === chapter);
  const filters = [
    { value: 'all' as const, label: 'Все', count: counts.all },
    { value: 'issues' as const, label: 'С замечаниями', count: counts.issues },
    { value: 'untranslated' as const, label: 'Без перевода', count: counts.untranslated },
  ];

  if (!hasText) {
    return (
      <Notice tone="info" title={project.scan ? 'Текст появится после распознавания' : 'В книге не найден текст'}>
        {project.scan
          ? 'Страницы этой книги — картинки. Когда они будут распознаны и проверены, здесь появится текст оригинала и перевод.'
          : 'Folio не нашёл в файле текста для перевода — подробности в журнале на вкладке «Ход работы».'}
      </Notice>
    );
  }

  return (
    <div className="text-tab">
      <ChapterNav chapters={project.chapters} value={chapter} onChange={selectChapter} compact={isPhone} />

      <section className="units-panel" aria-label="Текст главы">
        <div className="units-head">
          <h2 className="units-title">
            {current ? current.title || `Глава ${current.index + 1}` : 'Глава'}
          </h2>
          {current && (
            <span className="muted small">
              переведено {formatInt(current.translated)} из {formatInt(current.units)}
              {current.issues > 0 && ` · ${count(current.issues, W.issue)}`}
            </span>
          )}
        </div>

        <div className="toolbar">
          <Segmented label="Показать" value={filter} options={filters} onChange={(f) => { setFilter(f); setLimit(PAGE); }} />
          {shown.length > 0 && (
            <label className="check">
              <input type="checkbox" checked={allShownSelected} onChange={toggleAllShown} />
              <span>Выбрать показанные</span>
            </label>
          )}
        </div>

        {!isPhone && all.length > 0 && (
          <div className="units-columns" aria-hidden="true">
            <span />
            <span>Оригинал · {languageName(project.options.sourceLang)}</span>
            <span>Перевод · {languageName(project.options.targetLang)}</span>
          </div>
        )}

        {!units.data ? (
          units.error ? <ErrorState error={units.error} onRetry={() => void reload()} /> : <Loading text="Загружаю текст главы…" />
        ) : filtered.length === 0 ? (
          <p className="muted units-empty">
            {filter === 'issues' ? 'В этой главе нет открытых замечаний.' : filter === 'untranslated' ? 'Вся глава переведена.' : 'В этой главе нет текста.'}
          </p>
        ) : (
          <ol className="units">
            {shown.map(({ unit, index }) => (
              <UnitRow
                key={unit.id}
                unit={unit}
                index={index}
                projectId={project.id}
                sourceLang={project.options.sourceLang}
                targetLang={project.options.targetLang}
                selected={selected.has(unit.id)}
                onToggle={toggle}
                onSaved={onSaved}
              />
            ))}
          </ol>
        )}

        {filtered.length > limit && (
          <div className="more">
            <Button onClick={() => setLimit((l) => l + PAGE)}>
              Показать ещё {formatInt(Math.min(PAGE, filtered.length - limit))} · осталось {formatInt(filtered.length - limit)}
            </Button>
          </div>
        )}
      </section>

      {selected.size > 0 && (
        <div className="savebar" role="region" aria-label="Выбранные фрагменты">
          <span className="savebar-text">Выбрано: {count(selected.size, W.unit)}</span>
          <Button onClick={() => setSelected(new Set())} disabled={redoing}>
            Снять выделение
          </Button>
          <Button variant="primary" icon="refresh" busy={redoing} onClick={() => void redo()}>
            Перевести заново
          </Button>
        </div>
      )}
    </div>
  );
});

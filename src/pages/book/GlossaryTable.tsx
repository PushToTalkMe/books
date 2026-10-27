import { memo, useMemo, useState } from 'react';
import type { EntryKind, Gender, GlossaryEntry } from '../../api/types';
import { Button, IconButton } from '../../components/Button';
import { Icon } from '../../components/Icon';
import { formatInt } from '../../lib/format';
import { ENTRY_KIND_LABEL, ENTRY_KINDS, GENDER_LABEL, GENDER_TITLE, GENDERS } from '../../lib/labels';
import { count, W } from '../../lib/plural';

const PAGE = 200;

interface Props {
  entries: GlossaryEntry[];
  newIds: ReadonlySet<string>;
  onUpdate: (id: string, patch: Partial<GlossaryEntry>) => void;
  onDelete: (id: string) => void;
  onAdd: () => string;
  onConfirm: (ids: string[]) => void;
}

export function GlossaryTable({ entries, newIds, onUpdate, onDelete, onAdd, onConfirm }: Props) {
  const [query, setQuery] = useState('');
  const [kind, setKind] = useState<EntryKind | 'all'>('all');
  const [onlyOpen, setOnlyOpen] = useState(false);
  const [limit, setLimit] = useState(PAGE);
  const [focusId, setFocusId] = useState<string | null>(null);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return entries.filter((e) => {
      if (newIds.has(e.id)) return true; // rows being added stay visible
      if (kind !== 'all' && e.kind !== kind) return false;
      if (onlyOpen && e.locked) return false;
      if (!q) return true;
      return [e.source, e.target, e.note, ...e.aliases].some((s) => s.toLowerCase().includes(q));
    });
  }, [entries, newIds, query, kind, onlyOpen]);

  const shown = filtered.slice(0, limit);
  const openShown = filtered.filter((e) => !e.locked).map((e) => e.id);

  const add = () => {
    setFocusId(onAdd());
  };

  return (
    <section className="card glossary" aria-labelledby="glossary-title">
      <div className="card-head">
        <h2 id="glossary-title" className="card-title">
          Глоссарий <span className="muted">· {count(entries.length, W.entry)}</span>
        </h2>
        <Button icon="plus" onClick={add}>
          Добавить
        </Button>
      </div>

      <div className="toolbar">
        <label className="search">
          <Icon name="search" />
          <input
            type="search"
            placeholder="Поиск по глоссарию"
            aria-label="Поиск по глоссарию"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setLimit(PAGE);
            }}
          />
        </label>
        <select aria-label="Тип записи" value={kind} onChange={(e) => setKind(e.target.value as EntryKind | 'all')}>
          <option value="all">Все типы</option>
          {ENTRY_KINDS.map((k) => (
            <option key={k} value={k}>
              {ENTRY_KIND_LABEL[k]}
            </option>
          ))}
        </select>
        <label className="check">
          <input type="checkbox" checked={onlyOpen} onChange={(e) => setOnlyOpen(e.target.checked)} />
          <span>Только неутверждённые</span>
        </label>
        {openShown.length > 0 && (
          <Button size="sm" icon="check" onClick={() => onConfirm(openShown)}>
            Утвердить показанные ({formatInt(openShown.length)})
          </Button>
        )}
      </div>

      {filtered.length === 0 ? (
        <p className="muted gl-empty">{entries.length ? 'Ничего не найдено.' : 'Записей пока нет.'}</p>
      ) : (
        <div className="gl-table" role="table" aria-label="Глоссарий">
          <div className="gl-row gl-head" role="row">
            <span role="columnheader">Оригинал</span>
            <span role="columnheader">Перевод</span>
            <span role="columnheader">Тип</span>
            <span role="columnheader">Род</span>
            <span role="columnheader">Пометка</span>
            <span role="columnheader" title="Сколько раз встречается в книге">
              Встреч.
            </span>
            <span role="columnheader">Утверждено</span>
            <span role="columnheader">
              <span className="sr-only">Удалить</span>
            </span>
          </div>
          {shown.map((e) => (
            <GlossaryRow key={e.id} entry={e} isNew={newIds.has(e.id)} autoFocus={e.id === focusId} onUpdate={onUpdate} onDelete={onDelete} />
          ))}
        </div>
      )}
      {filtered.length > limit && (
        <div className="more">
          <Button onClick={() => setLimit((l) => l + PAGE)}>
            Показать ещё ({formatInt(Math.min(PAGE, filtered.length - limit))} из {formatInt(filtered.length - limit)})
          </Button>
        </div>
      )}
    </section>
  );
}

interface RowProps {
  entry: GlossaryEntry;
  isNew: boolean;
  autoFocus: boolean;
  onUpdate: (id: string, patch: Partial<GlossaryEntry>) => void;
  onDelete: (id: string) => void;
}

const GlossaryRow = memo(function GlossaryRow({ entry: e, isNew, autoFocus, onUpdate, onDelete }: RowProps) {
  const name = e.source || 'новая запись';
  return (
    <div className={e.locked ? 'gl-row is-locked' : 'gl-row'} role="row">
      <div className="gl-cell gl-source" role="cell">
        <span className="gl-label" aria-hidden="true">
          Оригинал
        </span>
        {isNew ? (
          <input value={e.source} autoFocus={autoFocus} placeholder="Как в книге" aria-label="Оригинал" onChange={(ev) => onUpdate(e.id, { source: ev.target.value })} />
        ) : (
          <div className="gl-source-text">
            <span>{e.source}</span>
            {e.aliases.length > 0 && <span className="gl-aliases">также: {e.aliases.join(', ')}</span>}
          </div>
        )}
      </div>
      <div className="gl-cell gl-target" role="cell">
        <span className="gl-label" aria-hidden="true">
          Перевод
        </span>
        <input value={e.target} aria-label={`Перевод: ${name}`} onChange={(ev) => onUpdate(e.id, { target: ev.target.value })} />
      </div>
      <div className="gl-cell gl-kind" role="cell">
        <span className="gl-label" aria-hidden="true">
          Тип
        </span>
        <select value={e.kind} aria-label={`Тип: ${name}`} onChange={(ev) => onUpdate(e.id, { kind: ev.target.value as EntryKind })}>
          {ENTRY_KINDS.map((k) => (
            <option key={k} value={k}>
              {ENTRY_KIND_LABEL[k]}
            </option>
          ))}
        </select>
      </div>
      <div className="gl-cell gl-gender" role="cell">
        <span className="gl-label" aria-hidden="true">
          Род
        </span>
        <select
          value={e.gender ?? ''}
          aria-label={`Род: ${name}`}
          title={e.gender ? GENDER_TITLE[e.gender] : 'не указан'}
          onChange={(ev) => onUpdate(e.id, { gender: (ev.target.value || null) as Gender | null })}
        >
          <option value="">—</option>
          {GENDERS.map((g) => (
            <option key={g} value={g} title={GENDER_TITLE[g]}>
              {GENDER_LABEL[g]}
            </option>
          ))}
        </select>
      </div>
      <div className="gl-cell gl-note" role="cell">
        <span className="gl-label" aria-hidden="true">
          Пометка
        </span>
        <input value={e.note} placeholder="Кто это или что" aria-label={`Пометка: ${name}`} onChange={(ev) => onUpdate(e.id, { note: ev.target.value })} />
      </div>
      <div className="gl-cell gl-count" role="cell">
        <span className="gl-label" aria-hidden="true">
          Встречается
        </span>
        <span className="num">{e.count > 0 ? formatInt(e.count) : '—'}</span>
      </div>
      <div className="gl-cell gl-locked" role="cell">
        <label className="check">
          <input type="checkbox" checked={e.locked} onChange={(ev) => onUpdate(e.id, { locked: ev.target.checked })} />
          <span>утверждено</span>
        </label>
      </div>
      <div className="gl-cell gl-actions" role="cell">
        <IconButton icon="trash" label={`Удалить «${name}»`} onClick={() => onDelete(e.id)} />
      </div>
    </div>
  );
});

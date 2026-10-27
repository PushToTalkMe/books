import { memo, useState } from 'react';
import { api } from '../../api/commands';
import type { Issue, UnitView } from '../../api/types';
import { Badge, SeverityBadge, UnitStatusBadge } from '../../components/Badge';
import { IconButton } from '../../components/Button';
import { Icon } from '../../components/Icon';
import { TaggedText } from '../../components/TaggedText';
import { useToast } from '../../hooks/toast';
import { issueKindLabel, UNIT_KIND_LABEL } from '../../lib/labels';
import { UnitEditor } from './UnitEditor';

interface Props {
  unit: UnitView;
  /** Position in the chapter, from 0. */
  index: number;
  projectId: string;
  sourceLang: string;
  targetLang: string;
  selected: boolean;
  onToggle: (id: number) => void;
  onSaved: (u: UnitView) => void;
}

function UnitRowImpl({ unit: u, index, projectId, sourceLang, targetLang, selected, onToggle, onSaved }: Props) {
  const toast = useToast();
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);

  const save = async (translation: string | null, locked: boolean) => {
    setSaving(true);
    try {
      onSaved(await api.unitSave(projectId, u.id, translation, locked));
      setEditing(false);
    } catch (e) {
      toast.error(e);
    } finally {
      setSaving(false);
    }
  };

  const open = u.issues.filter((i) => !i.fixed).length;
  const cls = ['unit', `kind-${u.kind}`, selected && 'is-selected', open > 0 && 'has-issues'].filter(Boolean).join(' ');

  return (
    <li className={cls}>
      <div className="unit-gutter">
        <input type="checkbox" checked={selected} onChange={() => onToggle(u.id)} aria-label={`Выбрать фрагмент ${index + 1}`} />
        <span className="unit-num">{index + 1}</span>
      </div>

      <div className="unit-source reading" lang={sourceLang}>
        <TaggedText text={u.source} />
      </div>

      <div className="unit-target">
        <div className="unit-meta">
          <UnitStatusBadge status={u.status} />
          {u.locked && u.status !== 'edited' && (
            <Badge tone="manual" title="Правка вручную: этапы перевода её не меняют">
              <Icon name="lock" size={12} /> закреплено
            </Badge>
          )}
          {u.kind !== 'paragraph' && <span className="unit-kind">{UNIT_KIND_LABEL[u.kind]}</span>}
          {!editing && <IconButton icon="edit" label={u.translation === null ? 'Перевести вручную' : 'Изменить перевод'} className="unit-edit" onClick={() => setEditing(true)} />}
        </div>

        {editing ? (
          <UnitEditor
            source={u.source}
            initial={u.translation ?? ''}
            locked={u.locked}
            saving={saving}
            onSave={(text) => void save(text, true)}
            onUnlock={() => void save(u.translation, false)}
            onCancel={() => setEditing(false)}
          />
        ) : u.translation !== null ? (
          <div
            className="unit-translation reading"
            lang={targetLang}
            role="button"
            tabIndex={0}
            title="Нажмите, чтобы изменить"
            onClick={() => {
              // Selecting text to copy shouldn't open the editor.
              if (!window.getSelection()?.toString()) setEditing(true);
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault();
                setEditing(true);
              }
            }}
          >
            <TaggedText text={u.translation} />
          </div>
        ) : (
          <p className="unit-empty">Ещё не переведено</p>
        )}

        {u.issues.length > 0 && <IssueList issues={u.issues} />}
      </div>
    </li>
  );
}

function IssueList({ issues }: { issues: Issue[] }) {
  return (
    <ul className="issues">
      {issues.map((i, k) => (
        <li key={k} className={`issue sev-${i.severity}${i.fixed ? ' is-fixed' : ''}`}>
          <SeverityBadge severity={i.severity} />
          <span className="issue-text">
            <span className="issue-kind">{issueKindLabel(i.kind)}:</span> {i.text}
          </span>
          {i.fixed && (
            <span className="issue-fixed">
              <Icon name="check" size={14} /> исправлено
            </span>
          )}
        </li>
      ))}
    </ul>
  );
}

const sameIssues = (a: Issue[], b: Issue[]) => a === b || JSON.stringify(a) === JSON.stringify(b);

// Reloads during a job bring new objects for every unit; re-render only the rows that actually changed.
export const UnitRow = memo(
  UnitRowImpl,
  (a, b) =>
    a.index === b.index &&
    a.selected === b.selected &&
    a.projectId === b.projectId &&
    a.sourceLang === b.sourceLang &&
    a.targetLang === b.targetLang &&
    a.onToggle === b.onToggle &&
    a.onSaved === b.onSaved &&
    a.unit.id === b.unit.id &&
    a.unit.source === b.unit.source &&
    a.unit.translation === b.unit.translation &&
    a.unit.status === b.unit.status &&
    a.unit.locked === b.unit.locked &&
    a.unit.kind === b.unit.kind &&
    sameIssues(a.unit.issues, b.unit.issues),
);

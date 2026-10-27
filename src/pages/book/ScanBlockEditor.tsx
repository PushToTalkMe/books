import { forwardRef, memo, useMemo } from 'react';
import type { BlockKind, ScanBlock } from '../../api/types';
import { Badge } from '../../components/Badge';
import { Button } from '../../components/Button';
import { Icon } from '../../components/Icon';
import { TaggedText } from '../../components/TaggedText';
import { formatPercent } from '../../lib/format';
import { BLOCK_KIND_LABEL, BLOCK_KINDS } from '../../lib/labels';
import { tagProblems } from '../../lib/tagged';
import { isFlagged } from './ScanFigure';

export interface BlockDraft {
  text: string;
  kind: BlockKind;
}

interface Props {
  block: ScanBlock;
  /** Number in reading order, from 1. */
  n: number;
  draft: BlockDraft | undefined;
  selected: boolean;
  saving: boolean;
  onSelect: (id: number) => void;
  onDraft: (id: number, draft: BlockDraft | null) => void;
  onSave: (id: number) => void;
}

const BlockEditorImpl = forwardRef<HTMLLIElement, Props>(function ScanBlockEditor({ block: b, n, draft, selected, saving, onSelect, onDraft, onSave }, ref) {
  const text = draft?.text ?? b.text;
  const kind = draft?.kind ?? b.kind;
  const dirty = draft !== undefined;
  const problems = useMemo(() => tagProblems(text), [text]);
  const rows = Math.min(12, Math.max(2, Math.ceil(text.length / 60) + 1));
  const update = (next: BlockDraft) => onDraft(b.id, next.text === b.text && next.kind === b.kind ? null : next);
  const cls = ['scan-block', `k-${kind}`, selected && 'is-selected', isFlagged(b) && 'is-flagged'].filter(Boolean).join(' ');

  return (
    <li ref={ref} className={cls} onFocusCapture={() => onSelect(b.id)} onClick={() => onSelect(b.id)}>
      <div className="scan-block-head">
        <span className={`scan-block-num k-${kind}`}>{n}</span>
        <select aria-label={`Тип блока ${n}`} value={kind} onChange={(e) => update({ text, kind: e.target.value as BlockKind })}>
          {BLOCK_KINDS.map((k) => (
            <option key={k} value={k}>
              {BLOCK_KIND_LABEL[k]}
            </option>
          ))}
        </select>
        <span className={b.confidence < 0.8 ? 'scan-conf is-low' : 'scan-conf'} title="Уверенность распознавания">
          {formatPercent(b.confidence)}
        </span>
        {b.edited && (
          <Badge tone="manual" title="Исправлено вручную">
            <Icon name="edit" size={12} /> исправлен
          </Badge>
        )}
      </div>

      {kind === 'picture' ? (
        <p className="muted small">Иллюстрация: текста нет, на странице она останется как есть.</p>
      ) : (
        <textarea
          className="reading"
          value={text}
          rows={rows}
          aria-label={`Текст блока ${n}`}
          spellCheck
          onChange={(e) => update({ text: e.target.value, kind })}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && dirty) {
              e.preventDefault();
              onSave(b.id);
            } else if (e.key === 'Escape' && dirty) {
              e.preventDefault();
              onDraft(b.id, null);
            }
          }}
        />
      )}
      {problems.length > 0 && (
        <p className="field-error" role="status">
          Проверьте теги: {problems.join('; ')}.
        </p>
      )}

      {b.flags.length > 0 && (
        <ul className={b.edited ? 'scan-flags is-resolved' : 'scan-flags'}>
          {b.flags.map((f, i) => (
            <li key={i}>
              <Icon name={b.edited ? 'check' : 'alert'} size={14} />
              {f}
            </li>
          ))}
        </ul>
      )}

      {(b.raw !== b.text || b.control !== null) && kind !== 'picture' && (
        <details className="scan-readings">
          <summary>Как прочитали</summary>
          <dl>
            {b.raw !== b.text && (
              <>
                <dt>Модель</dt>
                <dd className="reading">
                  <TaggedText text={b.raw} />
                </dd>
              </>
            )}
            {b.control !== null && (
              <>
                <dt>Tesseract</dt>
                <dd className="reading">{b.control}</dd>
              </>
            )}
          </dl>
        </details>
      )}

      {dirty && (
        <div className="scan-block-actions">
          <Button size="sm" variant="primary" busy={saving} onClick={() => onSave(b.id)}>
            Сохранить
          </Button>
          <Button size="sm" disabled={saving} onClick={() => onDraft(b.id, null)}>
            Отменить
          </Button>
          <span className="muted small">Ctrl+Enter — сохранить, Esc — отменить</span>
        </div>
      )}
    </li>
  );
});

export const ScanBlockEditor = memo(BlockEditorImpl);

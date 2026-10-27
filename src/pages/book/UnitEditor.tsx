import { useId, useMemo, useState, type KeyboardEvent } from 'react';
import { Button } from '../../components/Button';
import { compareTags } from '../../lib/tagged';

interface Props {
  source: string;
  initial: string;
  locked: boolean;
  saving: boolean;
  onSave: (text: string) => void;
  onUnlock: () => void;
  onCancel: () => void;
}

export function UnitEditor({ source, initial, locked, saving, onSave, onUnlock, onCancel }: Props) {
  const [text, setText] = useState(initial);
  const hintId = useId();
  const diff = useMemo(() => compareTags(source, text), [source, text]);
  const hasTags = /<\s*\/?\s*[A-Za-z]{1,4}\d/.test(source);
  const empty = text.trim() === '';
  const rows = Math.min(14, Math.max(3, Math.ceil(text.length / 70) + 1));

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      onCancel();
    } else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && !empty) {
      e.preventDefault();
      onSave(text);
    }
  };

  return (
    <div className="unit-editor">
      <textarea
        className="reading"
        value={text}
        rows={rows}
        autoFocus
        aria-label="Перевод фрагмента"
        aria-describedby={hintId}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKeyDown}
      />
      <p className="field-hint" id={hintId}>
        {hasTags
          ? 'Оставьте теги вроде <i1>…</i1> и <br2/> на своих местах — по ним восстанавливается оформление оригинала. '
          : ''}
        Ctrl+Enter — сохранить, Esc — отменить. Правка закрепляется: этапы перевода её больше не меняют.
      </p>
      {(diff.missing.length > 0 || diff.extra.length > 0) && (
        <p className="field-error" role="status">
          {diff.missing.length > 0 && `Не хватает тегов: ${diff.missing.join(' ')}. `}
          {diff.extra.length > 0 && `Лишние теги: ${diff.extra.join(' ')}.`}
        </p>
      )}
      <div className="unit-editor-actions">
        <Button variant="primary" size="sm" busy={saving} disabled={empty} onClick={() => onSave(text)}>
          Сохранить
        </Button>
        <Button size="sm" disabled={saving} onClick={onCancel}>
          Отменить
        </Button>
        {locked && (
          <Button size="sm" variant="ghost" icon="unlock" disabled={saving} onClick={onUnlock} title="Этапы перевода снова смогут менять этот фрагмент">
            Снять правку
          </Button>
        )}
      </div>
    </div>
  );
}

import type { ChapterInfo } from '../../api/types';
import { formatInt } from '../../lib/format';
import { count, W } from '../../lib/plural';

interface Props {
  chapters: ChapterInfo[];
  value: number;
  onChange: (index: number) => void;
  /** Phones: a select instead of the sidebar. */
  compact: boolean;
}

const titleOf = (c: ChapterInfo) => `${c.index + 1}. ${c.title || 'Без названия'}`;

export function ChapterNav({ chapters, value, onChange, compact }: Props) {
  if (compact) {
    return (
      <div className="chapter-select">
        <label className="field-label" htmlFor="chapter-select">
          Глава
        </label>
        <select id="chapter-select" value={value} onChange={(e) => onChange(Number(e.target.value))}>
          {chapters.map((c) => (
            <option key={c.index} value={c.index}>
              {titleOf(c)} — {formatInt(c.translated)}/{formatInt(c.units)}
              {c.issues > 0 ? ` · ${count(c.issues, W.issue)}` : ''}
            </option>
          ))}
        </select>
      </div>
    );
  }

  return (
    <nav className="chapters" aria-label="Главы">
      <ol>
        {chapters.map((c) => {
          const active = c.index === value;
          const share = c.units ? c.translated / c.units : 0;
          return (
            <li key={c.index}>
              <button type="button" className={active ? 'chapter is-active' : 'chapter'} aria-current={active ? 'true' : undefined} onClick={() => onChange(c.index)}>
                <span className="chapter-title">{titleOf(c)}</span>
                <span className="chapter-meta">
                  <span className="num">
                    {formatInt(c.translated)}/{formatInt(c.units)}
                  </span>
                  {c.issues > 0 && (
                    <span className="chapter-issues" title={count(c.issues, W.issue)}>
                      {formatInt(c.issues)}
                    </span>
                  )}
                </span>
                <span className="chapter-bar" aria-hidden="true">
                  <span style={{ width: `${share * 100}%` }} />
                </span>
              </button>
            </li>
          );
        })}
      </ol>
    </nav>
  );
}

import { useState } from 'react';
import type { ScanPageInfo } from '../../api/types';
import { PageStatusBadge } from '../../components/Badge';
import { Button } from '../../components/Button';
import { formatInt } from '../../lib/format';
import { PAGE_STATUS_LABEL } from '../../lib/labels';
import { count, W } from '../../lib/plural';

export type PageFilter = 'all' | 'flagged' | 'unchecked';

const PAGE = 200;

interface Props {
  /** Already filtered. */
  pages: ScanPageInfo[];
  current: number;
  /** Phones: a select instead of the list. */
  compact: boolean;
  onSelect: (index: number) => void;
}

export function ScanPageList({ pages, current, compact, onSelect }: Props) {
  const [limit, setLimit] = useState(PAGE);

  if (compact) {
    const inList = pages.some((p) => p.index === current);
    return (
      <div className="page-select">
        <label className="field-label" htmlFor="page-select">
          Страница
        </label>
        <select id="page-select" value={current} onChange={(e) => onSelect(Number(e.target.value))}>
          {!inList && <option value={current}>Страница {current + 1}</option>}
          {pages.map((p) => (
            <option key={p.index} value={p.index}>
              Страница {p.index + 1} — {PAGE_STATUS_LABEL[p.status]}
              {p.flagged > 0 ? ` · ${count(p.flagged, W.issue)}` : ''}
            </option>
          ))}
        </select>
      </div>
    );
  }

  // Keep the open page within the shown part of a long list.
  const position = pages.findIndex((p) => p.index === current);
  const shownLimit = position >= limit ? position + 50 : limit;
  const shown = pages.slice(0, shownLimit);

  return (
    <nav className="page-list" aria-label="Страницы книги">
      {pages.length === 0 ? (
        <p className="muted small page-list-empty">Таких страниц нет.</p>
      ) : (
        <ol>
          {shown.map((p) => {
            const active = p.index === current;
            return (
              <li key={p.index}>
                <button type="button" className={active ? 'page-item is-active' : 'page-item'} aria-current={active ? 'true' : undefined} onClick={() => onSelect(p.index)}>
                  <span className="page-item-num">{p.index + 1}</span>
                  <PageStatusBadge status={p.status} />
                  {p.flagged > 0 && (
                    <span className="page-item-flags" title={`Блоков с замечаниями: ${p.flagged}`}>
                      {formatInt(p.flagged)}
                    </span>
                  )}
                </button>
              </li>
            );
          })}
        </ol>
      )}
      {pages.length > shown.length && (
        <div className="more">
          <Button size="sm" onClick={() => setLimit(shownLimit + PAGE)}>
            Показать ещё · {formatInt(pages.length - shown.length)}
          </Button>
        </div>
      )}
    </nav>
  );
}

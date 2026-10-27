import type { CSSProperties } from 'react';
import type { BlockKind, ScanPage } from '../../api/types';
import { Spinner } from '../../components/Spinner';
import { BLOCK_KIND_LABEL } from '../../lib/labels';

interface Props {
  page: ScanPage;
  url: string | null;
  error: string | null;
  selected: number | null;
  onSelect: (blockId: number) => void;
}

const pct = (v: number) => `${Math.max(0, Math.min(100, v * 100))}%`;
export const isFlagged = (b: { flags: string[]; edited: boolean }) => b.flags.length > 0 && !b.edited;

/** The page picture with its blocks drawn over it; the overlay scales with the picture. */
export function ScanFigure({ page, url, error, selected, onSelect }: Props) {
  const w = Math.max(1, page.width);
  const h = Math.max(1, page.height);
  const style = { '--ratio': w / h, aspectRatio: `${w} / ${h}` } as CSSProperties;

  return (
    <figure className="scan-figure" style={style}>
      {url ? (
        <img src={url} alt={`Страница ${page.index + 1}`} draggable={false} />
      ) : (
        <div className="scan-figure-state">{error ? <span className="text-danger">{error}</span> : <Spinner size={22} label="Загружаю картинку страницы" />}</div>
      )}
      <svg className="scan-overlay" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" aria-hidden="true">
        {page.blocks.map((b, i) => {
          const [x0, y0, x1, y1] = b.bbox;
          const cls = ['ov', `k-${b.kind}`, isFlagged(b) && 'is-flagged', b.id === selected && 'is-selected'].filter(Boolean).join(' ');
          return (
            <rect key={b.id} className={cls} x={x0} y={y0} width={Math.max(1, x1 - x0)} height={Math.max(1, y1 - y0)} onClick={() => onSelect(b.id)}>
              <title>{`${i + 1}. ${BLOCK_KIND_LABEL[b.kind]}`}</title>
            </rect>
          );
        })}
      </svg>
      {page.blocks.map((b, i) => (
        <button
          key={b.id}
          type="button"
          className={['scan-tag', `k-${b.kind}`, isFlagged(b) && 'is-flagged', b.id === selected && 'is-selected'].filter(Boolean).join(' ')}
          style={{ left: pct(b.bbox[0] / w), top: pct(b.bbox[1] / h) }}
          aria-label={`Блок ${i + 1}: ${BLOCK_KIND_LABEL[b.kind]}${isFlagged(b) ? ', есть замечания' : ''}`}
          aria-pressed={b.id === selected}
          onClick={() => onSelect(b.id)}
        >
          {i + 1}
        </button>
      ))}
    </figure>
  );
}

const LEGEND: BlockKind[] = ['heading', 'paragraph', 'verse', 'note', 'caption', 'header', 'picture', 'other'];

export function ScanLegend() {
  return (
    <ul className="scan-legend" aria-label="Цвета блоков">
      {LEGEND.map((k) => (
        <li key={k}>
          <span className={`swatch k-${k}`} aria-hidden="true" />
          {BLOCK_KIND_LABEL[k]}
        </li>
      ))}
      <li>
        <span className="swatch is-flagged" aria-hidden="true" />
        Есть замечания
      </li>
    </ul>
  );
}

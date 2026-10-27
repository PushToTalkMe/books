import { formatPercent } from '../lib/format';

export type Tone = 'neutral' | 'accent' | 'info' | 'ok' | 'warn' | 'danger' | 'manual';

interface Props {
  /** 0..1 */
  value: number;
  tone?: Tone;
  /** Moving stripes while work is going on. */
  active?: boolean;
  size?: 'sm' | 'md';
  label?: string;
}

export function ProgressBar({ value, tone = 'accent', active = false, size = 'md', label }: Props) {
  const v = Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0));
  return (
    <div
      className={`progress progress-${size} tone-${tone}${active ? ' progress-active' : ''}`}
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(v * 100)}
      aria-valuetext={formatPercent(v)}
      aria-label={label}
    >
      <div className="progress-fill" style={{ width: `${v * 100}%` }} />
    </div>
  );
}

import type { ReactNode } from 'react';
import type { JobStatus, PageStatus, Severity, StageKey, UnitStatus } from '../api/types';
import { PAGE_STATUS_LABEL, SEVERITY_LABEL, STATUS_LABEL, UNIT_STATUS_LABEL } from '../lib/labels';
import type { Tone } from './ProgressBar';

export function Badge({ tone = 'neutral', children, title }: { tone?: Tone; children: ReactNode; title?: string }) {
  return (
    <span className={`badge tone-${tone}`} title={title}>
      {children}
    </span>
  );
}

export const JOB_TONE: Record<JobStatus, Tone> = {
  idle: 'neutral',
  running: 'accent',
  paused: 'info',
  waiting: 'warn',
  done: 'ok',
  error: 'danger',
};

/** `waiting`: what a waiting job asks the user to check. */
export function StatusBadge({ status, waiting = null }: { status: JobStatus; waiting?: StageKey | null }) {
  const label =
    status === 'waiting' ? (waiting === 'ocr' ? 'Ждёт проверки страниц' : waiting === 'glossary' ? 'Ждёт проверки глоссария' : STATUS_LABEL.waiting) : STATUS_LABEL[status];
  return (
    <Badge tone={JOB_TONE[status]}>
      {status === 'running' && <span className="pulse" aria-hidden="true" />}
      {label}
    </Badge>
  );
}

export const PAGE_TONE: Record<PageStatus, Tone> = { pending: 'neutral', recognized: 'info', corrected: 'accent', checked: 'ok' };

export function PageStatusBadge({ status }: { status: PageStatus }) {
  return <Badge tone={PAGE_TONE[status]}>{PAGE_STATUS_LABEL[status]}</Badge>;
}

const UNIT_TONE: Record<UnitStatus, Tone> = {
  pending: 'neutral',
  draft: 'info',
  reviewed: 'ok',
  polished: 'accent',
  edited: 'manual',
};

export function UnitStatusBadge({ status }: { status: UnitStatus }) {
  return <Badge tone={UNIT_TONE[status]}>{UNIT_STATUS_LABEL[status]}</Badge>;
}

export const SEVERITY_TONE: Record<Severity, Tone> = { critical: 'danger', major: 'warn', minor: 'neutral' };

export function SeverityBadge({ severity }: { severity: Severity }) {
  return <Badge tone={SEVERITY_TONE[severity]}>{SEVERITY_LABEL[severity]}</Badge>;
}

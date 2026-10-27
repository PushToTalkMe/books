import type { ReactNode } from 'react';
import type { JobStatus, Severity, UnitStatus } from '../api/types';
import { SEVERITY_LABEL, STATUS_LABEL, UNIT_STATUS_LABEL } from '../lib/labels';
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

export function StatusBadge({ status }: { status: JobStatus }) {
  return (
    <Badge tone={JOB_TONE[status]}>
      {status === 'running' && <span className="pulse" aria-hidden="true" />}
      {STATUS_LABEL[status]}
    </Badge>
  );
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

import type { ReactNode } from 'react';
import { Button } from './Button';
import { Icon, type IconName } from './Icon';

type NoticeTone = 'info' | 'warn' | 'danger' | 'ok';
const ICON: Record<NoticeTone, IconName> = { info: 'info', warn: 'alert', danger: 'alert', ok: 'check' };

interface Props {
  tone?: NoticeTone;
  title?: ReactNode;
  children?: ReactNode;
  actions?: ReactNode;
  className?: string;
}

export function Notice({ tone = 'info', title, children, actions, className }: Props) {
  return (
    <div className={['notice', `notice-${tone}`, className].filter(Boolean).join(' ')} role={tone === 'danger' ? 'alert' : undefined}>
      <Icon name={ICON[tone]} className="notice-icon" />
      <div className="notice-main">
        {title && <p className="notice-title">{title}</p>}
        {children && <div className="notice-text">{children}</div>}
        {actions && <div className="notice-actions">{actions}</div>}
      </div>
    </div>
  );
}

/** A failed load with a retry button. */
export function ErrorState({ error, onRetry }: { error: string; onRetry?: () => void }) {
  return (
    <Notice
      tone="danger"
      title="Не удалось загрузить"
      actions={
        onRetry && (
          <Button size="sm" icon="refresh" onClick={onRetry}>
            Повторить
          </Button>
        )
      }
    >
      {error}
    </Notice>
  );
}

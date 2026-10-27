import { useAllJobProgress } from '../hooks/jobEvents';
import { href, type Route } from '../hooks/useRoute';
import { useSettings } from '../hooks/settings';
import { formatPercent } from '../lib/format';
import { Icon } from './Icon';

export function TopBar({ route }: { route: Route }) {
  const progress = useAllJobProgress();
  const { dirty } = useSettings();
  const running = [...progress.values()].filter((p) => p.status === 'running');
  const first = running[0];

  return (
    <header className="topbar">
      <div className="topbar-inner">
        <a className="brand" href={href({ page: 'library' })} aria-label="Folio — библиотека">
          <Icon name="book" size={22} />
          <span>Folio</span>
        </a>
        <nav className="topnav" aria-label="Разделы">
          <a
            href={href({ page: 'library' })}
            className={route.page !== 'settings' ? 'topnav-link is-active' : 'topnav-link'}
            aria-current={route.page === 'library' ? 'page' : undefined}
          >
            <Icon name="library" />
            <span>Библиотека</span>
          </a>
          <a
            href={href({ page: 'settings' })}
            className={route.page === 'settings' ? 'topnav-link is-active' : 'topnav-link'}
            aria-current={route.page === 'settings' ? 'page' : undefined}
          >
            <Icon name="settings" />
            <span>Настройки</span>
            {dirty && <span className="dot" title="Есть несохранённые изменения" aria-label="есть несохранённые изменения" />}
          </a>
        </nav>
        {first && (
          <a className="running-pill" href={href({ page: 'book', id: first.projectId, tab: 'progress' })} title="Идёт перевод">
            <span className="pulse" aria-hidden="true" />
            <span className="running-pill-text">
              {running.length > 1 ? `Переводится книг: ${running.length}` : `Перевод · ${formatPercent(first.progress)}`}
            </span>
          </a>
        )}
      </div>
    </header>
  );
}

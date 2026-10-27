import { useEffect } from 'react';
import { TopBar } from './components/TopBar';
import { ConfirmProvider } from './hooks/confirm';
import { startJobEvents } from './hooks/jobEvents';
import { SettingsProvider } from './hooks/settings';
import { ToastProvider } from './hooks/toast';
import { useRoute } from './hooks/useRoute';
import { startOcrControl } from './ocr/control';
import { BookPage } from './pages/book/BookPage';
import { LibraryPage } from './pages/library/LibraryPage';
import { SettingsPage } from './pages/settings/SettingsPage';

export function App() {
  const route = useRoute();
  const pageKey = route.page === 'book' ? `book:${route.id}` : route.page;

  useEffect(() => startJobEvents(), []);
  // Answers the core's control OCR requests (in a browser, the sample core's).
  useEffect(() => startOcrControl(), []);

  useEffect(() => {
    window.scrollTo(0, 0);
    if (route.page !== 'book') document.title = route.page === 'settings' ? 'Настройки — Folio' : 'Библиотека — Folio';
    // Only when the page itself changes, not its tab.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pageKey]);

  return (
    <SettingsProvider>
      <ToastProvider>
        <ConfirmProvider>
          <a className="skip-link" href="#main">
            К содержимому
          </a>
          <TopBar route={route} />
          <main className="main" id="main" tabIndex={-1}>
            {route.page === 'library' && <LibraryPage />}
            {route.page === 'settings' && <SettingsPage />}
            {route.page === 'book' && <BookPage key={route.id} id={route.id} tab={route.tab} />}
          </main>
        </ConfirmProvider>
      </ToastProvider>
    </SettingsProvider>
  );
}

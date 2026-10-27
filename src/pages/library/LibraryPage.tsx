import { useEffect, useMemo, useState } from 'react';
import { api } from '../../api/commands';
import { pickBook } from '../../api/dialogs';
import type { ProjectSummary } from '../../api/types';
import { Button } from '../../components/Button';
import { Notice, ErrorState } from '../../components/Notice';
import { Loading } from '../../components/Spinner';
import { useConfirm } from '../../hooks/confirm';
import { clearProgress, useAllJobProgress, useProjectChanged } from '../../hooks/jobEvents';
import { useSettings } from '../../hooks/settings';
import { useToast } from '../../hooks/toast';
import { useAsync } from '../../hooks/useAsync';
import { href, navigate } from '../../hooks/useRoute';
import { count, W } from '../../lib/plural';
import { BookCard } from './BookCard';
import { LibraryEmpty } from './LibraryEmpty';
import './library.css';

export function LibraryPage() {
  const list = useAsync(() => api.projectList(), []);
  const progress = useAllJobProgress();
  const { saved: settings } = useSettings();
  const toast = useToast();
  const confirm = useConfirm();
  const [importing, setImporting] = useState(false);
  const noServers = settings !== null && settings.endpoints.length === 0;

  // Refresh the list when a job changes status or stage; counts catch up on "project-changed".
  const signature = [...progress.values()].map((p) => `${p.projectId}:${p.status}:${p.stage}`).join('|');
  const { reload } = list;
  useEffect(() => {
    if (signature) void reload();
  }, [signature, reload]);
  useProjectChanged(null, () => void reload(), 4000);

  const books = useMemo(() => {
    const merged = (list.data ?? []).map((s): ProjectSummary => {
      const live = progress.get(s.id);
      return live ? { ...s, status: live.status, stage: live.stage, progress: live.progress } : s;
    });
    return merged.sort((a, b) => b.updatedAt - a.updatedAt);
  }, [list.data, progress]);

  const addBook = async () => {
    let path: string | null;
    try {
      path = await pickBook();
    } catch (e) {
      toast.error(e);
      return;
    }
    if (!path) return;
    setImporting(true);
    try {
      const book = await api.projectImport(path);
      toast.ok(`Книга «${book.title}» добавлена`);
      navigate({ page: 'book', id: book.id, tab: 'progress' });
    } catch (e) {
      toast.error(e);
    } finally {
      setImporting(false);
    }
  };

  const remove = async (book: ProjectSummary) => {
    const ok = await confirm({
      title: `Удалить «${book.title}»?`,
      text: 'Перевод, глоссарий и все правки этой книги будут удалены. Сам файл книги на диске не изменится.',
      confirmLabel: 'Удалить',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.projectDelete(book.id);
      list.setData((d) => d?.filter((x) => x.id !== book.id));
      clearProgress(book.id);
      toast.ok('Книга удалена');
    } catch (e) {
      toast.error(e);
    }
  };

  const addButton = (
    <Button variant={noServers ? 'secondary' : 'primary'} icon="plus" busy={importing} onClick={addBook}>
      {importing ? 'Открываю книгу…' : 'Добавить книгу'}
    </Button>
  );

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1 className="page-title">Библиотека</h1>
          {books.length > 0 && <p className="page-sub">{count(books.length, W.book)}</p>}
        </div>
        {books.length > 0 && <div className="page-actions">{addButton}</div>}
      </div>

      {importing && (
        <p className="muted import-note" role="status">
          Folio разбирает книгу на главы и фрагменты. Большой PDF может открываться несколько секунд.
        </p>
      )}

      {noServers && books.length > 0 && (
        <Notice
          tone="warn"
          title="Не подключён сервер моделей"
          actions={
            <a className="btn btn-secondary btn-sm" href={href({ page: 'settings' })}>
              Открыть настройки
            </a>
          }
        >
          Чтобы переводить, укажите в настройках адрес компьютера в вашей сети, где запущена языковая модель (Ollama, LM Studio, llama.cpp…).
        </Notice>
      )}

      {list.loading && !list.data ? (
        <Loading text="Загружаю библиотеку…" />
      ) : list.error && !list.data ? (
        <ErrorState error={list.error} onRetry={() => void list.reload()} />
      ) : books.length === 0 ? (
        <LibraryEmpty noServers={noServers} addButton={addButton} />
      ) : (
        <ul className="book-grid">
          {books.map((b) => (
            <li key={b.id}>
              <BookCard book={b} onDelete={() => void remove(b)} />
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

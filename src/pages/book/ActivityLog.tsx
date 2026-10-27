import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { api } from '../../api/commands';
import type { LogEntry } from '../../api/types';
import { Button } from '../../components/Button';
import { Loading } from '../../components/Spinner';
import { useJobLog } from '../../hooks/jobEvents';
import { errorMessage } from '../../lib/errors';
import { formatLogTime } from '../../lib/format';

const MAX_LINES = 2000;
const LEVEL_LABEL: Record<LogEntry['level'], string> = { info: '', warn: 'Внимание', error: 'Ошибка' };
const keyOf = (e: LogEntry) => `${e.time}|${e.text}`;
const trim = (list: LogEntry[]) => (list.length > MAX_LINES ? list.slice(-MAX_LINES) : list);

export function ActivityLog({ projectId }: { projectId: string }) {
  const [entries, setEntries] = useState<LogEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  // Live entries that arrive while the saved log is loading; merged in afterwards.
  const buffer = useRef<LogEntry[] | null>([]);
  const box = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  useJobLog(projectId, (e) => {
    if (buffer.current) buffer.current.push(e);
    else setEntries((list) => trim([...list, e]));
  });

  const load = useCallback(() => {
    buffer.current = [];
    setLoading(true);
    setError(null);
    api
      .projectLog(projectId)
      .then((list) => {
        const seen = new Set(list.map(keyOf));
        const extra = (buffer.current ?? []).filter((e) => !seen.has(keyOf(e)));
        setEntries(trim([...list, ...extra]));
      })
      .catch((e: unknown) => setError(errorMessage(e)))
      .finally(() => {
        buffer.current = null;
        setLoading(false);
      });
  }, [projectId]);

  useEffect(load, [load]);

  // Follow new lines while the user is at the bottom; leave the scroll alone when they read older ones.
  useLayoutEffect(() => {
    const el = box.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [entries]);

  const onScroll = () => {
    const el = box.current;
    if (el) stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
  };

  if (loading && entries.length === 0) return <Loading text="Загружаю журнал…" />;
  if (error) {
    return (
      <div className="log-error">
        <p className="text-danger">{error}</p>
        <Button size="sm" icon="refresh" onClick={load}>
          Повторить
        </Button>
      </div>
    );
  }
  if (entries.length === 0) return <p className="muted">Пока пусто: здесь появятся сообщения о ходе работы.</p>;

  return (
    <div className="log" ref={box} onScroll={onScroll} role="log" aria-live="off" aria-label="Журнал работы" tabIndex={0}>
      {entries.map((e, i) => (
        <div key={i} className={`log-line log-${e.level}`}>
          <time className="log-time" dateTime={new Date(e.time).toISOString()}>
            {formatLogTime(e.time)}
          </time>
          <span className="log-text">
            {LEVEL_LABEL[e.level] && <span className="log-level">{LEVEL_LABEL[e.level]}: </span>}
            {e.text}
          </span>
        </div>
      ))}
    </div>
  );
}

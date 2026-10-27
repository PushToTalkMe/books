import { useState } from 'react';
import { api } from '../../api/commands';
import type { Hardware } from '../../api/types';
import { Button } from '../../components/Button';
import { Loading } from '../../components/Spinner';
import { errorMessage } from '../../lib/errors';
import { formatBytes, formatInt } from '../../lib/format';

/** Collapsible: loads hardware_info on first open. */
export function DeviceInfo() {
  const [hw, setHw] = useState<Hardware | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const load = () => {
    setLoading(true);
    setError(null);
    api
      .hardwareInfo()
      .then(setHw)
      .catch((e: unknown) => setError(errorMessage(e)))
      .finally(() => setLoading(false));
  };

  return (
    <details
      className="card device"
      onToggle={(e) => {
        if (e.currentTarget.open && !hw && !loading) load();
      }}
    >
      <summary className="card-title">Это устройство</summary>
      <p className="section-lead">Пригодится, только если сервер моделей работает на этом же устройстве.</p>
      {loading && <Loading text="Узнаю характеристики…" />}
      {error && (
        <div className="row-wrap">
          <p className="text-danger">{error}</p>
          <Button size="sm" icon="refresh" onClick={load}>
            Повторить
          </Button>
        </div>
      )}
      {hw && (
        <dl className="specs">
          <dt>Процессор</dt>
          <dd>
            {hw.cpu ?? 'неизвестно'}
            {hw.cores > 0 && <span className="muted"> · потоков: {formatInt(hw.cores)}</span>}
          </dd>
          <dt>Оперативная память</dt>
          <dd>{hw.ram !== null ? formatBytes(hw.ram) : 'неизвестно'}</dd>
          <dt>Видеокарты</dt>
          <dd>
            {hw.gpus.length === 0 ? (
              'не найдены'
            ) : (
              <ul className="plain-list">
                {hw.gpus.map((g, i) => (
                  <li key={i}>
                    {g.name}
                    {g.vram > 0 && <span className="muted"> · видеопамять {formatBytes(g.vram)}</span>}
                    {g.shared > 0 && <span className="muted"> · общая {formatBytes(g.shared)}</span>}
                  </li>
                ))}
              </ul>
            )}
          </dd>
          <dt>Система</dt>
          <dd>{hw.os}</dd>
        </dl>
      )}
    </details>
  );
}

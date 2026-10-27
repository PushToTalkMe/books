import { useState } from 'react';
import type { Endpoint, EndpointKind, ProbeResult } from '../../api/types';
import { Badge } from '../../components/Badge';
import { Button, IconButton } from '../../components/Button';
import { Field, Toggle } from '../../components/Field';
import { Icon } from '../../components/Icon';
import { Notice } from '../../components/Notice';
import { formatDecimal, formatInt } from '../../lib/format';
import { checkEndpoint } from './validate';

export interface ProbeState {
  busy: boolean;
  result?: ProbeResult;
  /** The command itself failed (not the server). */
  error?: string;
  /** Models from the last answer that listed any. */
  models?: string[];
}

const KIND_LABEL: Record<EndpointKind, string> = {
  ollama: 'Ollama',
  openai: 'OpenAI-совместимый (LM Studio, llama.cpp, vLLM, KoboldCpp, Jan)',
};
const KIND_SHORT: Record<EndpointKind, string> = { ollama: 'Ollama', openai: 'OpenAI-совместимый' };
const URL_PLACEHOLDER: Record<EndpointKind, string> = {
  ollama: 'http://192.168.1.10:11434',
  openai: 'http://192.168.1.10:1234/v1',
};
const MANUAL = '__manual__';

interface Props {
  endpoint: Endpoint;
  expanded: boolean;
  showErrors: boolean;
  probe: ProbeState | undefined;
  onToggle: () => void;
  onChange: (patch: Partial<Endpoint>) => void;
  onDelete: () => void;
  onProbe: () => void;
}

export function EndpointCard({ endpoint: e, expanded, showErrors, probe, onToggle, onChange, onDelete, onProbe }: Props) {
  const { errors, warnings } = checkEndpoint(e);
  const urlError = errors.url && (showErrors || e.url.trim() !== '') ? errors.url : null;
  const hasError = Object.keys(errors).length > 0;
  const editorId = `endpoint-${e.id}`;

  return (
    <article className={`endpoint card-inner${hasError && showErrors ? ' is-invalid' : ''}`}>
      <div className="endpoint-head">
        <div className="endpoint-summary">
          <p className="endpoint-name">
            <Icon name="server" />
            <span>{e.name.trim() || 'Новый сервер'}</span>
            {hasError && showErrors && <Badge tone="danger">ошибка</Badge>}
          </p>
          <p className="endpoint-line">
            <span>{KIND_SHORT[e.kind]}</span>
            {e.url && <span className="mono">{e.url}</span>}
            {e.model ? <span>{e.model}</span> : <span className="text-warn">модель не выбрана</span>}
            <span>контекст {formatInt(e.contextSize)}</span>
          </p>
        </div>
        <div className="endpoint-actions">
          <Button size="sm" icon="pulse" busy={probe?.busy} disabled={!!errors.url} onClick={onProbe}>
            Проверить связь
          </Button>
          <Button size="sm" variant="ghost" icon={expanded ? 'down' : 'edit'} aria-expanded={expanded} aria-controls={editorId} onClick={onToggle}>
            {expanded ? 'Свернуть' : 'Изменить'}
          </Button>
          <IconButton icon="trash" label="Удалить сервер" onClick={onDelete} />
        </div>
      </div>

      <ProbeLine probe={probe} />

      {expanded && (
        <div className="endpoint-editor" id={editorId}>
          <div className="grid-2">
            <Field label="Название" hint="Чтобы отличать серверы: где стоит и какая модель.">
              {(id, d) => (
                <input id={id} aria-describedby={d} value={e.name} placeholder="ПК в комнате — Gemma 3 27B" onChange={(ev) => onChange({ name: ev.target.value })} />
              )}
            </Field>
            <Field label="Тип сервера">
              {(id) => (
                <select id={id} value={e.kind} onChange={(ev) => onChange({ kind: ev.target.value as EndpointKind })}>
                  {(Object.keys(KIND_LABEL) as EndpointKind[]).map((k) => (
                    <option key={k} value={k}>
                      {KIND_LABEL[k]}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </div>

          <Field
            label="Адрес"
            error={urlError}
            hint={
              <>
                {warnings.url && <span className="text-warn">{warnings.url} </span>}
                Модель работает на другом устройстве, поэтому нужен его IP-адрес в локальной сети, а сервер должен принимать подключения из сети:{' '}
                {e.kind === 'ollama' ? (
                  <>
                    для Ollama задайте переменную <code>OLLAMA_HOST=0.0.0.0</code> и перезапустите её.
                  </>
                ) : (
                  <>
                    в LM Studio включите «Serve on Local Network»; llama.cpp запускайте с <code>--host 0.0.0.0</code>.
                  </>
                )}
              </>
            }
          >
            {(id, d) => (
              <input
                id={id}
                aria-describedby={d}
                aria-invalid={!!urlError}
                type="url"
                inputMode="url"
                autoComplete="off"
                spellCheck={false}
                value={e.url}
                placeholder={URL_PLACEHOLDER[e.kind]}
                onChange={(ev) => onChange({ url: ev.target.value })}
              />
            )}
          </Field>

          <div className="grid-2">
            <ModelField endpoint={e} models={probe?.models ?? []} warning={warnings.model} onChange={(model) => onChange({ model })} />
            <Field label="Ключ API" hint="Необязательно: локальным серверам он обычно не нужен.">
              {(id, d) => (
                <input
                  id={id}
                  aria-describedby={d}
                  type="password"
                  autoComplete="off"
                  value={e.apiKey}
                  placeholder="не нужен"
                  onChange={(ev) => onChange({ apiKey: ev.target.value })}
                />
              )}
            </Field>
          </div>

          <div className="grid-3">
            <ContextField endpoint={e} probe={probe?.result} error={errors.contextSize} warning={warnings.contextSize} onChange={(contextSize) => onChange({ contextSize })} />
            <Field
              label={
                <>
                  Температура: <span className="num">{formatDecimal(e.temperature)}</span>
                </>
              }
              hint="Ниже — точнее и суше, выше — свободнее. Для перевода обычно 0,3–0,5; проверка и анализ идут с более низкой."
            >
              {(id, d) => (
                <input
                  id={id}
                  aria-describedby={d}
                  type="range"
                  min={0}
                  max={1.5}
                  step={0.05}
                  value={e.temperature}
                  onChange={(ev) => onChange({ temperature: Number(ev.target.value) })}
                />
              )}
            </Field>
            <Field label="Параллельных запросов" hint="Сколько запросов сервер обрабатывает одновременно (OLLAMA_NUM_PARALLEL, --parallel у llama.cpp). Больше — быстрее, если хватает памяти.">
              {(id, d) => (
                <select id={id} aria-describedby={d} value={e.parallel} onChange={(ev) => onChange({ parallel: Number(ev.target.value) })}>
                  {[1, 2, 3, 4, 5, 6, 7, 8].map((n) => (
                    <option key={n} value={n}>
                      {n}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </div>

          <Toggle
            checked={e.thinking}
            onChange={(thinking) => onChange({ thinking })}
            label="Размышления"
            hint="Для моделей с режимом рассуждений (например, Qwen3): модель сначала думает, потом отвечает. Заметно медленнее, иногда точнее."
          />
        </div>
      )}
    </article>
  );
}

function ProbeLine({ probe }: { probe: ProbeState | undefined }) {
  if (!probe || probe.busy) return probe?.busy ? <p className="probe muted">Проверяю связь…</p> : null;
  if (probe.error) {
    return (
      <Notice tone="danger" className="probe">
        {probe.error}
      </Notice>
    );
  }
  const r = probe.result;
  if (!r) return null;
  if (!r.ok) {
    return (
      <Notice tone="danger" className="probe" title="Нет связи">
        {r.error ?? 'Сервер не ответил.'}
      </Notice>
    );
  }
  return (
    <Notice tone="ok" className="probe" title={`Связь есть · ${formatInt(r.ms)} мс`}>
      {r.reply ? (
        <p>
          Модель ответила: «<span className="reading">{r.reply}</span>»
        </p>
      ) : (
        <p>{r.models.length ? `На сервере моделей: ${r.models.length}. Выберите модель и проверьте ещё раз — Folio отправит ей короткий запрос.` : 'Сервер не сообщил список моделей — впишите имя модели вручную.'}</p>
      )}
    </Notice>
  );
}

function ModelField({ endpoint: e, models, warning, onChange }: { endpoint: Endpoint; models: string[]; warning?: string; onChange: (m: string) => void }) {
  const [manual, setManual] = useState(false);
  const inList = models.includes(e.model);
  const typing = models.length === 0 || manual || (e.model !== '' && !inList);
  const hint = models.length === 0 ? 'Нажмите «Проверить связь», чтобы получить список моделей сервера, или впишите имя вручную.' : undefined;

  return (
    <Field label="Модель" hint={warning ? <span className="text-warn">{warning}</span> : hint}>
      {(id, d) => (
        <div className="model-field">
          {models.length > 0 && (
            <select
              id={typing ? undefined : id}
              aria-label={typing ? 'Модель из списка сервера' : undefined}
              aria-describedby={d}
              value={typing ? MANUAL : e.model}
              onChange={(ev) => {
                if (ev.target.value === MANUAL) setManual(true);
                else {
                  setManual(false);
                  onChange(ev.target.value);
                }
              }}
            >
              {!typing && !e.model && <option value="">— выберите модель —</option>}
              {models.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
              <option value={MANUAL}>Другая — ввести вручную</option>
            </select>
          )}
          {typing && (
            <input
              id={id}
              aria-describedby={d}
              value={e.model}
              autoComplete="off"
              spellCheck={false}
              placeholder={e.kind === 'ollama' ? 'gemma3:27b' : 'google/gemma-3-27b'}
              onChange={(ev) => onChange(ev.target.value)}
            />
          )}
        </div>
      )}
    </Field>
  );
}

interface ContextProps {
  endpoint: Endpoint;
  probe: ProbeResult | undefined;
  error?: string;
  warning?: string;
  onChange: (n: number) => void;
}

function ContextField({ endpoint: e, probe, error, warning, onChange }: ContextProps) {
  const reported = probe?.ok ? probe.contextSize : null;
  // Ollama reports the model's maximum and takes the size per request; other servers report what they were started with.
  const suggested = reported ? (e.kind === 'ollama' ? Math.min(reported, 32768) : reported) : null;
  return (
    <Field
      label="Размер контекста, токенов"
      error={error}
      hint={
        <>
          {warning && <span className="text-warn">{warning} </span>}
          Минимум 8 192, лучше 16–32 тыс. Больше контекста — больше памяти на сервере.
          {suggested !== null && reported !== null && suggested !== e.contextSize && (
            <>
              {' '}
              Сервер сообщает: {formatInt(reported)}.{' '}
              <button type="button" className="link-btn" onClick={() => onChange(suggested)}>
                Взять {formatInt(suggested)}
              </button>
            </>
          )}
        </>
      }
    >
      {(id, d) => (
        <input
          id={id}
          aria-describedby={d}
          aria-invalid={!!error}
          type="number"
          inputMode="numeric"
          min={2048}
          max={262144}
          step={1024}
          value={Number.isFinite(e.contextSize) ? e.contextSize : ''}
          onChange={(ev) => onChange(ev.target.value === '' ? Number.NaN : Number(ev.target.value))}
        />
      )}
    </Field>
  );
}

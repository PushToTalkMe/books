import { useCallback, useState } from 'react';
import { api } from '../../api/commands';
import type { Endpoint } from '../../api/types';
import { Button } from '../../components/Button';
import { ErrorState } from '../../components/Notice';
import { Loading } from '../../components/Spinner';
import { useConfirm } from '../../hooks/confirm';
import { useSettings } from '../../hooks/settings';
import { useToast } from '../../hooks/toast';
import { errorMessage } from '../../lib/errors';
import { newId } from '../../lib/id';
import { DeviceInfo } from './DeviceInfo';
import { EndpointCard, type ProbeState } from './EndpointCard';
import { GeneralSection } from './GeneralSection';
import { KindleSection } from './KindleSection';
import { ModelAdvice } from './ModelAdvice';
import { OcrModelSection } from './OcrModelSection';
import { RolesSection } from './RolesSection';
import { ScanSection } from './ScanSection';
import { checkEndpoint, hasErrors, normalise, normaliseEndpoint } from './validate';
import './settings.css';

function newEndpoint(): Endpoint {
  return {
    id: newId(),
    name: '',
    kind: 'ollama',
    url: '',
    model: '',
    apiKey: '',
    contextSize: 16384,
    temperature: 0.4,
    parallel: 1,
    thinking: false,
  };
}

export function SettingsPage() {
  const { saved, draft, dirty, loading, error, reload, setDraft, resetDraft, save } = useSettings();
  const toast = useToast();
  const confirm = useConfirm();
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(() => new Set());
  const [probes, setProbes] = useState<Record<string, ProbeState>>({});
  const [saving, setSaving] = useState(false);
  const [showErrors, setShowErrors] = useState(false);

  const toggle = (id: string) =>
    setExpanded((s) => {
      const next = new Set(s);
      if (!next.delete(id)) next.add(id);
      return next;
    });

  const update = useCallback(
    (id: string, patch: Partial<Endpoint>) => setDraft((d) => ({ ...d, endpoints: d.endpoints.map((e) => (e.id === id ? { ...e, ...patch } : e)) })),
    [setDraft],
  );

  const add = () => {
    const e = newEndpoint();
    setDraft((d) => ({ ...d, endpoints: [...d.endpoints, e] }));
    setExpanded((s) => new Set(s).add(e.id));
  };

  const remove = async (e: Endpoint) => {
    const ok = await confirm({
      title: `Удалить сервер «${e.name || e.url || 'без названия'}»?`,
      text: 'Книги, где он выбран для какой-то роли, будут использовать сервер по умолчанию.',
      confirmLabel: 'Удалить',
      danger: true,
    });
    if (!ok) return;
    const drop = (id: string | null) => (id === e.id ? null : id);
    setDraft((d) => ({
      ...d,
      endpoints: d.endpoints.filter((x) => x.id !== e.id),
      translator: drop(d.translator),
      reviewer: drop(d.reviewer),
      editor: drop(d.editor),
      recognizer: drop(d.recognizer),
    }));
  };

  const probe = async (e: Endpoint) => {
    setProbes((p) => ({ ...p, [e.id]: { ...p[e.id], busy: true } }));
    try {
      const result = await api.llmProbe(normaliseEndpoint(e));
      setProbes((p) => ({ ...p, [e.id]: { busy: false, result, models: result.models.length ? result.models : (p[e.id]?.models ?? []) } }));
      if (result.ok && !e.model && result.models.length === 1) update(e.id, { model: result.models[0] });
    } catch (err) {
      setProbes((p) => ({ ...p, [e.id]: { busy: false, error: errorMessage(err), models: p[e.id]?.models ?? [] } }));
    }
  };

  const onSave = async () => {
    if (!draft) return;
    setShowErrors(true);
    if (hasErrors(draft)) {
      const invalid = draft.endpoints.filter((e) => Object.keys(checkEndpoint(e).errors).length > 0).map((e) => e.id);
      setExpanded((s) => new Set([...s, ...invalid]));
      toast.error('Исправьте ошибки в настройках серверов.');
      return;
    }
    setSaving(true);
    try {
      await save(normalise(draft));
      setShowErrors(false);
      toast.ok('Настройки сохранены');
    } catch (e) {
      toast.error(e);
    } finally {
      setSaving(false);
    }
  };

  if (!draft) {
    return (
      <div className="page">
        <h1 className="page-title">Настройки</h1>
        {error ? <ErrorState error={error} onRetry={reload} /> : loading && <Loading text="Загружаю настройки…" />}
      </div>
    );
  }

  return (
    <div className="page settings">
      <div className="page-head">
        <div>
          <h1 className="page-title">Настройки</h1>
          <p className="page-sub">Серверы моделей, роли и параметры по умолчанию</p>
        </div>
      </div>

      <section className="card" aria-labelledby="servers-title">
        <div className="card-head">
          <h2 id="servers-title" className="card-title">
            Серверы моделей
          </h2>
          <Button icon="plus" onClick={add}>
            Добавить сервер
          </Button>
        </div>
        <p className="section-lead">
          Модель работает на другом устройстве в вашей сети — на компьютере с видеокартой или на Mac. Folio отправляет туда текст и получает перевод; в интернет
          ничего не уходит. Подойдут Ollama, LM Studio, llama.cpp server, vLLM, KoboldCpp, Jan и другие серверы с OpenAI-совместимым API.
        </p>
        {draft.endpoints.length === 0 ? (
          <div className="endpoints-empty">
            <p>Пока нет ни одного сервера. Добавьте его, чтобы начать переводить.</p>
            <Button variant="primary" icon="plus" onClick={add}>
              Добавить сервер
            </Button>
          </div>
        ) : (
          <ul className="endpoints">
            {draft.endpoints.map((e) => (
              <li key={e.id}>
                <EndpointCard
                  endpoint={e}
                  expanded={expanded.has(e.id)}
                  showErrors={showErrors}
                  probe={probes[e.id]}
                  onToggle={() => toggle(e.id)}
                  onChange={(patch) => update(e.id, patch)}
                  onDelete={() => void remove(e)}
                  onProbe={() => void probe(e)}
                />
              </li>
            ))}
          </ul>
        )}
      </section>

      <RolesSection settings={draft} onChange={(patch) => setDraft((d) => ({ ...d, ...patch }))} />
      <ScanSection settings={draft} onChange={(patch) => setDraft((d) => ({ ...d, ...patch }))} />
      <OcrModelSection settings={draft} onChange={(patch) => setDraft((d) => ({ ...d, ...patch }))} />
      <GeneralSection settings={draft} onChange={(patch) => setDraft((d) => ({ ...d, ...patch }))} />
      <KindleSection settings={draft} saved={saved} onChange={(patch) => setDraft((d) => ({ ...d, ...patch }))} />
      <ModelAdvice />
      <DeviceInfo />

      {dirty && (
        <div className="savebar" role="region" aria-label="Несохранённые изменения">
          <span className="savebar-text">Изменения не сохранены</span>
          <Button
            disabled={saving}
            onClick={() => {
              resetDraft();
              setShowErrors(false);
            }}
          >
            Отменить
          </Button>
          <Button variant="primary" busy={saving} onClick={() => void onSave()}>
            Сохранить
          </Button>
        </div>
      )}
    </div>
  );
}

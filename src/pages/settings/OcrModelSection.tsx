import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api } from '../../api/commands';
import { subscribe } from '../../api/events';
import type { Endpoint, ModelPull, ServerInfo, ServerModel, Settings } from '../../api/types';
import { Badge } from '../../components/Badge';
import { Button } from '../../components/Button';
import { Field } from '../../components/Field';
import { Notice } from '../../components/Notice';
import { ProgressBar } from '../../components/ProgressBar';
import { Loading } from '../../components/Spinner';
import { useToast } from '../../hooks/toast';
import { errorMessage } from '../../lib/errors';
import { formatBytes, formatEta } from '../../lib/format';
import { newId } from '../../lib/id';
import { OCR_MODELS, olderThan, sameModel, serverBase, type OcrModel } from '../../lib/ocrModels';
import { normaliseEndpoint } from './validate';

interface Server {
  /** serverBase() of the address. */
  base: string;
  /** An endpoint of this server: its kind, address and key are used for the requests. */
  endpoint: Endpoint;
  label: string;
}

/** The distinct servers among the endpoints (several endpoints may use one server with different models). */
function serversOf(endpoints: Endpoint[]): Server[] {
  const out: Server[] = [];
  for (const raw of endpoints) {
    const e = normaliseEndpoint(raw);
    if (!/^https?:\/\/./i.test(e.url)) continue;
    const base = serverBase(e.url, e.kind);
    if (out.some((s) => s.base === base)) continue;
    out.push({ base, endpoint: e, label: `${hostOf(e.url)} · ${e.kind === 'ollama' ? 'Ollama' : 'OpenAI-совместимый'}` });
  }
  return out;
}

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

const onServer = (e: Endpoint, s: Server) => e.kind === s.endpoint.kind && serverBase(e.url, e.kind) === s.base;

const PHASE: Record<ModelPull['phase'], string> = {
  start: 'Сервер ищет модель в библиотеке…',
  download: 'Скачивается',
  verify: 'Сервер проверяет скачанное…',
  finish: 'Сервер устанавливает модель…',
};

/** Downloads of this session: loaded once, then kept current by the "model-pull" events. */
function useModelPulls(onFinished: (p: ModelPull) => void): ReadonlyMap<string, ModelPull> {
  const [pulls, setPulls] = useState<ReadonlyMap<string, ModelPull>>(() => new Map());
  const finished = useRef(onFinished);
  finished.current = onFinished;
  useEffect(() => {
    let live = true;
    const put = (p: ModelPull) =>
      setPulls((m) => {
        const old = m.get(p.key);
        // Events may overtake the initial list; an older snapshot never replaces a newer one.
        if (old && old.updated > p.updated) return m;
        const next = new Map(m);
        next.set(p.key, p);
        return next;
      });
    const unlisten = subscribe('model-pull', (p) => {
      if (!live) return;
      put(p);
      if (p.state !== 'running') finished.current(p);
    }).catch(() => null);
    api
      .modelPulls()
      .then((list) => live && list.forEach(put))
      .catch(() => undefined);
    return () => {
      live = false;
      void unlisten.then((un) => un?.());
    };
  }, []);
  return pulls;
}

type Load = { busy: boolean; info: ServerInfo | null; error: string | null };

export function OcrModelSection({ settings, onChange }: { settings: Settings; onChange: (patch: Partial<Settings>) => void }) {
  const toast = useToast();
  const servers = useMemo(() => serversOf(settings.endpoints), [settings.endpoints]);
  const recognizer = settings.endpoints.find((e) => e.id === settings.recognizer) ?? null;
  const [chosen, setChosen] = useState<string | null>(null);
  const server =
    servers.find((s) => s.base === chosen) ??
    servers.find((s) => recognizer !== null && onServer(recognizer, s)) ??
    servers.find((s) => s.endpoint.kind === 'ollama') ??
    servers[0] ??
    null;
  const [load, setLoad] = useState<Load>({ busy: false, info: null, error: null });
  const [custom, setCustom] = useState('');
  const [starting, setStarting] = useState<string | null>(null);
  const loadSeq = useRef(0);
  const serverRef = useRef<Server | null>(null);
  serverRef.current = server;
  // The address, the kind and the key are what matter: a renamed endpoint needs no new request.
  const target = server ? `${server.endpoint.kind}|${server.endpoint.url}|${server.endpoint.apiKey}` : '';

  const reload = useCallback(() => {
    const ep = serverRef.current?.endpoint;
    if (!ep) return;
    const seq = ++loadSeq.current;
    setLoad((l) => ({ ...l, busy: true, error: null }));
    api
      .serverModels(ep)
      .then((info) => seq === loadSeq.current && setLoad({ busy: false, info, error: null }))
      .catch((e: unknown) => seq === loadSeq.current && setLoad({ busy: false, info: null, error: errorMessage(e) }));
  }, []);

  useEffect(() => {
    if (!target) return;
    setLoad({ busy: true, info: null, error: null });
    // The address may be being typed in the server's card above: ask once it settles.
    const t = setTimeout(reload, 400);
    return () => clearTimeout(t);
  }, [target, reload]);

  const pulls = useModelPulls((p) => {
    if (p.state === 'done') {
      toast.ok(`Модель ${p.model} скачана на сервер`);
      if (serverRef.current?.base === p.server) reload();
    } else if (p.state === 'failed') {
      toast.error(`Модель ${p.model} не скачана: ${p.error ?? 'ошибка'}`);
    }
  });

  if (!server) {
    return (
      <section className="card" aria-labelledby="ocr-models-title">
        <h2 id="ocr-models-title" className="card-title">
          Модель для распознавания
        </h2>
        <p className="section-lead">Сначала добавьте сервер моделей — Folio покажет, какие модели для чтения сканов на нём есть, и поможет скачать подходящую.</p>
      </section>
    );
  }

  const info = load.info;
  const flavor = info?.server ?? (server.endpoint.kind === 'ollama' ? 'ollama' : null);
  const catalog = flavor === 'ollama' ? OCR_MODELS : [];
  const installed = info?.models ?? [];
  const pullOf = (model: string) => pulls.get(`${server.base}|${model.trim()}`);
  const isInstalled = (model: string) => installed.some((m) => sameModel(m.name, model));
  const currentHere = recognizer !== null && onServer(recognizer, server);
  const isCurrent = (model: string) => currentHere && sameModel(recognizer.model, model);
  const currentInfo = currentHere ? installed.find((m) => sameModel(m.name, recognizer.model)) : undefined;

  const use = (model: string, title: string, context = 16384) => {
    const existing = settings.endpoints.find((e) => onServer(e, server) && sameModel(e.model, model));
    if (existing) {
      onChange({ recognizer: existing.id });
    } else {
      const e: Endpoint = {
        id: newId(),
        name: `Распознаватель: ${title} (${hostOf(server.endpoint.url)})`,
        kind: server.endpoint.kind,
        url: server.endpoint.url,
        model,
        apiKey: server.endpoint.apiKey,
        contextSize: context,
        temperature: 0.1,
        parallel: 1,
        thinking: false,
      };
      onChange({ endpoints: [...settings.endpoints, e], recognizer: e.id });
    }
    toast.info(`Сканы будет читать ${model}. Не забудьте сохранить настройки.`);
  };

  const pull = async (model: string): Promise<boolean> => {
    setStarting(model);
    try {
      await api.modelPull(server.endpoint, model);
      return true;
    } catch (e) {
      toast.error(e);
      return false;
    } finally {
      setStarting(null);
    }
  };

  const stop = (p: ModelPull) => {
    api.modelPullCancel(p.key).catch((e: unknown) => toast.error(e));
  };

  const inCatalog = (name: string) => catalog.some((m) => sameModel(m.name, name));
  // Downloads of models outside the catalog (typed by hand) are shown too.
  const otherPulls = [...pulls.values()].filter((p) => p.server === server.base && !inCatalog(p.model));
  const otherVision = installed.filter((m) => m.vision === true && !inCatalog(m.name) && !otherPulls.some((p) => sameModel(p.model, m.name)));
  const customName = custom.trim();

  return (
    <section className="card" aria-labelledby="ocr-models-title">
      <div className="card-head">
        <h2 id="ocr-models-title" className="card-title">
          Модель для распознавания
        </h2>
        <Button size="sm" icon="refresh" busy={load.busy} onClick={reload}>
          Обновить
        </Button>
      </div>
      <p className="section-lead">
        Сканы читает vision-модель на сервере. Если подходящей там нет, Folio даст серверу команду скачать её — модель скачивает сам сервер (ему нужен
        интернет), на это устройство ничего не загружается. Ни одна из моделей не обещает русский язык явно: проверьте выбранную на нескольких страницах —
        вкладка «Страницы» и контрольный Tesseract покажут, где она ошибается.
      </p>

      {servers.length > 1 && (
        <Field label="Сервер">
          {(id) => (
            <select id={id} value={server.base} onChange={(e) => setChosen(e.target.value)}>
              {servers.map((s) => (
                <option key={s.base} value={s.base}>
                  {s.label}
                </option>
              ))}
            </select>
          )}
        </Field>
      )}

      <ServerLine server={server} load={load} current={currentHere ? recognizer.model : null} onRetry={reload} />

      {currentHere && currentInfo?.vision === false && (
        <Notice tone="warn" title={`${recognizer.model} не умеет читать картинки`}>
          Сервер сообщает, что у этой модели нет компьютерного зрения: сканы она не прочитает. Выберите другую модель.
        </Notice>
      )}
      {currentHere && info && !currentInfo && (
        <Notice tone="warn" title={`Модели ${recognizer.model} нет на сервере`}>
          Роль «Распознаватель» указывает на модель, которой на этом сервере нет. Скачайте её или выберите другую.
        </Notice>
      )}
      {info && !info.canPull && (
        <Notice tone="info" title="Этот сервер не скачивает модели по команде">
          По команде скачивают Ollama и LM Studio 0.4 и новее. Скачайте модель в окне самого сервера (например, «glm-ocr» или «qwen3-vl»), нажмите «Обновить» —
          и выберите её здесь.
        </Notice>
      )}

      {catalog.length > 0 && (info || load.busy) && (
        <ul className="ocr-models" aria-label="Модели для распознавания сканов">
          {catalog.map((m) => (
            <CatalogRow
              key={m.name}
              model={m}
              version={info?.version ?? null}
              canPull={info?.canPull ?? false}
              installed={isInstalled(m.name)}
              current={isCurrent(m.name)}
              pull={pullOf(m.name)}
              starting={starting === m.name}
              onPull={() => void pull(m.name)}
              onStop={stop}
              onUse={() => use(m.name, m.title, m.context)}
            />
          ))}
        </ul>
      )}
      {load.busy && !info && <Loading text="Узнаю, какие модели есть на сервере…" />}

      {(otherPulls.length > 0 || otherVision.length > 0) && (
        <>
          <h3 className="ocr-subtitle">{catalog.length > 0 ? 'Другие модели' : 'Модели сервера, которые читают картинки'}</h3>
          <ul className="ocr-models">
            {otherPulls.map((p) => (
              <OtherRow
                key={p.key}
                name={p.model}
                installed={isInstalled(p.model)}
                current={isCurrent(p.model)}
                pull={p}
                canPull={info?.canPull ?? false}
                starting={starting === p.model}
                onPull={() => void pull(p.model)}
                onStop={stop}
                onUse={() => use(p.model, p.model)}
              />
            ))}
            {otherVision.map((m) => (
              <OtherRow
                key={m.name}
                name={m.name}
                model={m}
                installed
                current={isCurrent(m.name)}
                canPull={false}
                onPull={() => undefined}
                onStop={stop}
                onUse={() => use(m.name, m.name)}
              />
            ))}
          </ul>
        </>
      )}
      {info && catalog.length === 0 && otherPulls.length === 0 && otherVision.length === 0 && (
        <p className="muted ocr-none">На сервере нет моделей, которые читают картинки.</p>
      )}

      {info?.canPull && (
        <form
          className="ocr-custom"
          onSubmit={(e) => {
            e.preventDefault();
            if (customName) void pull(customName).then((ok) => ok && setCustom(''));
          }}
        >
          <Field
            label={flavor === 'lmstudio' ? 'Скачать модель в LM Studio' : 'Другая модель из библиотеки Ollama'}
            hint={
              flavor === 'lmstudio' ? (
                <>
                  Идентификатор модели из каталога LM Studio (как на lmstudio.ai/models, вида <code>автор/модель</code>) или ссылка на репозиторий с GGUF на
                  Hugging Face. Нужна модель, которая читает картинки (vision).
                </>
              ) : (
                <>
                  Название как на ollama.com/library, например <code>qwen2.5vl:7b</code>, или модель с Hugging Face: <code>hf.co/автор/репозиторий:Q4_K_M</code>.
                  Нужна модель, которая читает картинки (vision).
                </>
              )
            }
          >
            {(id, d) => (
              <div className="input-row">
                <input
                  id={id}
                  aria-describedby={d}
                  value={custom}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={flavor === 'lmstudio' ? 'автор/модель' : 'qwen2.5vl:7b'}
                  onChange={(e) => setCustom(e.target.value)}
                />
                <Button type="submit" icon="save" busy={starting !== null && starting === customName} disabled={!customName}>
                  Скачать
                </Button>
              </div>
            )}
          </Field>
        </form>
      )}
    </section>
  );
}

function ServerLine({ server, load, current, onRetry }: { server: Server; load: Load; current: string | null; onRetry: () => void }) {
  if (load.error) {
    return (
      <Notice
        tone="danger"
        title={`Сервер ${hostOf(server.endpoint.url)} не ответил`}
        actions={
          <Button size="sm" icon="refresh" onClick={onRetry}>
            Повторить
          </Button>
        }
      >
        {load.error}
      </Notice>
    );
  }
  const info = load.info;
  if (!info) return null;
  const vision = info.models.filter((m) => m.vision === true).length;
  const name = info.server === 'ollama' ? `Ollama${info.version ? ` ${info.version}` : ''}` : info.server === 'lmstudio' ? 'LM Studio' : 'OpenAI-совместимый сервер';
  return (
    <p className="ocr-server muted">
      <span>{name}</span>
      <span>моделей: {info.models.length}</span>
      {info.models.some((m) => m.vision !== null) && <span>читают картинки: {vision}</span>}
      <span>{current ? `сейчас сканы читает ${current}` : 'распознаватель на этом сервере не выбран'}</span>
    </p>
  );
}

interface RowActions {
  canPull: boolean;
  installed: boolean;
  current: boolean;
  pull?: ModelPull;
  starting?: boolean;
  onPull: () => void;
  onStop: (p: ModelPull) => void;
  onUse: () => void;
}

function CatalogRow({ model: m, version, ...actions }: RowActions & { model: OcrModel; version: string | null }) {
  const tooOld = version !== null && !actions.installed && olderThan(version, m.minOllama);
  return (
    <li className={`ocr-model card-inner${actions.current ? ' is-current' : ''}`}>
      <div className="ocr-model-head">
        <div className="ocr-model-main">
          <p className="ocr-model-title">
            <span>{m.title}</span>
            <code className="ocr-model-name">{m.name}</code>
            {m.recommended && <Badge tone="accent">рекомендую</Badge>}
          </p>
          <p className="ocr-model-about">{m.about}</p>
          <p className="ocr-model-meta">
            <span>скачать ≈ {formatBytes(m.size)}</span>
            <span>памяти на сервере ≈ {m.memory} ГБ</span>
            <span className={tooOld ? 'text-warn' : undefined}>Ollama {m.minOllama} или новее</span>
          </p>
          {tooOld && actions.canPull && (
            <p className="field-hint text-warn">На сервере Ollama {version} — сначала обновите её, иначе модель не скачается или не заработает.</p>
          )}
        </div>
        <RowButtons {...actions} size={m.size} />
      </div>
      <PullLine pull={actions.pull} installed={actions.installed} onStop={actions.onStop} />
    </li>
  );
}

function OtherRow({ name, model, ...actions }: RowActions & { name: string; model?: ServerModel }) {
  return (
    <li className={`ocr-model card-inner${actions.current ? ' is-current' : ''}`}>
      <div className="ocr-model-head">
        <div className="ocr-model-main">
          <p className="ocr-model-title">
            <code className="ocr-model-name">{name}</code>
          </p>
          {model && (
            <p className="ocr-model-meta">
              {model.parameters && <span>{model.parameters} параметров</span>}
              {model.quantization && <span>{model.quantization}</span>}
              {model.size !== null && <span>{formatBytes(model.size)}</span>}
              <span>читает картинки</span>
            </p>
          )}
        </div>
        <RowButtons {...actions} />
      </div>
      <PullLine pull={actions.pull} installed={actions.installed} onStop={actions.onStop} />
    </li>
  );
}

function RowButtons({ canPull, installed, current, pull, starting, onPull, onUse, size }: RowActions & { size?: number }) {
  if (current) return <Badge tone="ok">читает сканы</Badge>;
  if (installed && pull?.state !== 'running') {
    return (
      <div className="ocr-model-actions">
        <Badge tone="info">на сервере</Badge>
        <Button size="sm" variant="primary" icon="check" onClick={onUse}>
          Использовать
        </Button>
      </div>
    );
  }
  if (pull?.state === 'running') return null;
  // LM Studio names a downloaded model its own way: it appears among the server's models.
  if (pull?.state === 'done') return <Badge tone="ok">скачана</Badge>;
  if (!canPull) return null;
  const again = pull?.state === 'cancelled' || pull?.state === 'failed';
  return (
    <div className="ocr-model-actions">
      <Button size="sm" icon="save" busy={starting} onClick={onPull}>
        {again ? 'Продолжить загрузку' : `Скачать${size ? ` · ${formatBytes(size)}` : ''}`}
      </Button>
    </div>
  );
}

function PullLine({ pull: p, installed, onStop }: { pull?: ModelPull; installed: boolean; onStop: (p: ModelPull) => void }) {
  if (!p) return null;
  if (p.state === 'failed' && !installed) {
    return (
      <p className="ocr-pull-error text-danger" role="alert">
        {p.error ?? 'Загрузка не удалась.'}
      </p>
    );
  }
  if (p.state === 'cancelled' && !installed) {
    return <p className="field-hint">Загрузка остановлена. Скачанное осталось на сервере — загрузка продолжится с того же места.</p>;
  }
  if (p.state !== 'running') return null;
  const share = p.total > 0 ? p.completed / p.total : 0;
  const left = p.speed && p.speed > 0 && p.total > p.completed ? (p.total - p.completed) / p.speed : null;
  return (
    <div className="ocr-pull">
      <ProgressBar value={share} active={p.phase !== 'download' || p.total === 0} size="sm" label={`Загрузка ${p.model}`} />
      <div className="ocr-pull-line">
        <span>{PHASE[p.phase]}</span>
        {p.phase === 'download' && p.total > 0 && (
          <span className="num">
            {formatBytes(p.completed)} из {formatBytes(p.total)}
          </span>
        )}
        {p.phase === 'download' && p.speed !== null && <span className="num">{formatBytes(p.speed)}/с</span>}
        {left !== null && <span>осталось {formatEta(left)}</span>}
        {p.cancellable ? (
          <Button size="sm" variant="ghost" icon="close" onClick={() => onStop(p)}>
            Остановить
          </Button>
        ) : (
          <span className="muted">остановить можно в окне LM Studio</span>
        )}
      </div>
    </div>
  );
}

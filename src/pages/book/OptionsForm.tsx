import { useCallback, useEffect, useState } from 'react';
import { api } from '../../api/commands';
import type { Endpoint, JobStatus, Project, ProjectOptions, Quality } from '../../api/types';
import { Button } from '../../components/Button';
import { Field, Toggle } from '../../components/Field';
import { roleEndpoint, useSettings } from '../../hooks/settings';
import { useToast } from '../../hooks/toast';
import { endpointLabel, endpointName } from '../../lib/endpoints';
import { formatInt } from '../../lib/format';
import { QUALITY_HINT, QUALITY_LABEL } from '../../lib/labels';
import { languageName, languageOptions } from '../../lib/languages';
import type { RegisterPendingSave } from './BookPage';

const QUALITIES: readonly Quality[] = ['fast', 'standard', 'best'];
const CHUNK_MIN = 300;
const CHUNK_MAX = 4000;

interface Props {
  project: Project;
  status: JobStatus;
  onSaved: (p: Project) => void;
  registerPendingSave: RegisterPendingSave;
}

export function OptionsForm({ project, status, onSaved, registerPendingSave }: Props) {
  const { saved: settings } = useSettings();
  const toast = useToast();
  const optionsKey = JSON.stringify(project.options);
  const [baseKey, setBaseKey] = useState(optionsKey);
  const [draft, setDraft] = useState<ProjectOptions>(project.options);
  const [saving, setSaving] = useState(false);
  const dirty = JSON.stringify(draft) !== baseKey;

  // New options from the core replace the form, unless the user is editing it.
  if (optionsKey !== baseKey && !dirty) {
    setBaseKey(optionsKey);
    setDraft(project.options);
  }

  const running = status === 'running';
  const set = <K extends keyof ProjectOptions>(key: K, value: ProjectOptions[K]) => setDraft((d) => ({ ...d, [key]: value }));

  const save = useCallback(async (): Promise<boolean> => {
    setSaving(true);
    try {
      const options = { ...draft, chunkTokens: clampChunk(draft.chunkTokens) };
      const next = await api.projectSetOptions(project.id, options);
      setBaseKey(JSON.stringify(next.options));
      setDraft(next.options);
      onSaved(next);
      return true;
    } catch (e) {
      toast.error(e);
      return false;
    } finally {
      setSaving(false);
    }
  }, [draft, project.id, onSaved, toast]);

  useEffect(() => {
    registerPendingSave('options', dirty ? save : null);
  }, [dirty, save, registerPendingSave]);
  useEffect(() => () => registerPendingSave('options', null), [registerPendingSave]);

  const reset = () => setDraft(JSON.parse(baseKey) as ProjectOptions);

  const chooseQuality = (q: Quality) => setDraft((d) => ({ ...d, quality: q, review: q !== 'fast', polish: q === 'best' }));

  const langHint = (() => {
    const parts: string[] = [];
    if (project.declaredLang) parts.push(`в файле указан: ${languageName(project.declaredLang).toLowerCase()}`);
    if (project.detectedLang) parts.push(`по тексту: ${languageName(project.detectedLang).toLowerCase()}`);
    return parts.length ? `${parts.join(' · ')}` : null;
  })();
  const langMismatch = project.detectedLang !== null && project.detectedLang !== draft.sourceLang;
  const lockedHint = running ? 'Нельзя менять во время перевода — сначала поставьте его на паузу.' : null;

  return (
    <section className="card options" aria-labelledby="options-title">
      <h2 id="options-title" className="card-title">
        Настройки книги
      </h2>

      <div className="grid-2">
        <Field
          label="Язык оригинала"
          hint={
            lockedHint ??
            (langHint && (
              <span className={langMismatch ? 'text-warn' : undefined}>
                {langMismatch ? `Проверьте: ${langHint}` : langHint}
              </span>
            ))
          }
        >
          {(id, d) => (
            <select id={id} aria-describedby={d} value={draft.sourceLang} disabled={running} onChange={(e) => set('sourceLang', e.target.value)}>
              {languageOptions(draft.sourceLang).map((l) => (
                <option key={l.code} value={l.code}>
                  {l.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label="Язык перевода">
          {(id, d) => (
            <select id={id} aria-describedby={d} value={draft.targetLang} disabled={running} onChange={(e) => set('targetLang', e.target.value)}>
              {languageOptions(draft.targetLang).map((l) => (
                <option key={l.code} value={l.code}>
                  {l.name}
                </option>
              ))}
            </select>
          )}
        </Field>
      </div>
      {draft.sourceLang === draft.targetLang && <p className="field-error">Язык оригинала и язык перевода совпадают.</p>}

      <fieldset className="fieldset">
        <legend className="field-label">Качество</legend>
        <div className="quality">
          {QUALITIES.map((q) => (
            <label key={q} className={draft.quality === q ? 'quality-option is-active' : 'quality-option'}>
              <input type="radio" name={`quality-${project.id}`} value={q} checked={draft.quality === q} onChange={() => chooseQuality(q)} />
              <span className="quality-name">{QUALITY_LABEL[q]}</span>
              <span className="quality-hint">{QUALITY_HINT[q]}</span>
            </label>
          ))}
        </div>
      </fieldset>

      <div className="toggles">
        {project.scan !== null && (
          <Toggle
            checked={draft.pauseAfterOcr}
            onChange={(v) => set('pauseAfterOcr', v)}
            label="Остановиться после распознавания"
            hint="Чтобы проверить распознанный текст страниц до перевода: исправленная ошибка распознавания не превратится в ошибку перевода."
          />
        )}
        <Toggle
          checked={draft.analysis}
          onChange={(v) => set('analysis', v)}
          label="Сначала прочитать книгу"
          hint="Краткое содержание глав, персонажи, глоссарий и памятка по стилю. Без этого перевод хуже держит имена и тон."
        />
        <Toggle
          checked={draft.pauseForGlossary && draft.analysis}
          disabled={!draft.analysis}
          onChange={(v) => set('pauseForGlossary', v)}
          label="Остановиться после глоссария"
          hint="Чтобы проверить имена и термины до начала перевода."
        />
        <Toggle
          checked={draft.review}
          onChange={(v) => set('review', v)}
          label="Проверка"
          hint="Второй проход сверяет перевод с оригиналом и исправляет пропуски и ошибки смысла; в конце — сверка имён и терминов по всей книге."
        />
        <Toggle
          checked={draft.polish}
          onChange={(v) => set('polish', v)}
          label="Литературная редактура"
          hint="Правка текста перевода: естественный язык, ритм, без калек и повторов. Дольше всего."
        />
      </div>

      <Field
        label={
          <>
            Размер фрагмента: <span className="num">{formatInt(draft.chunkTokens)}</span> токенов
          </>
        }
        hint={
          lockedHint ??
          'Сколько текста оригинала уходит в один запрос. Больше — больше контекста и связнее перевод, но медленнее и рискованнее на небольших моделях (они чаще пропускают куски). Для моделей до 14B — 800–1500.'
        }
      >
        {(id, d) => (
          <div className="range-row">
            <input
              id={id}
              type="range"
              min={CHUNK_MIN}
              max={CHUNK_MAX}
              step={100}
              value={draft.chunkTokens}
              disabled={running}
              aria-describedby={d}
              onChange={(e) => set('chunkTokens', Number(e.target.value))}
            />
            <input
              type="number"
              className="input-num"
              min={CHUNK_MIN}
              max={CHUNK_MAX}
              step={100}
              value={draft.chunkTokens}
              disabled={running}
              aria-label="Размер фрагмента в токенах"
              onChange={(e) => set('chunkTokens', Number(e.target.value) || CHUNK_MIN)}
              onBlur={() => set('chunkTokens', clampChunk(draft.chunkTokens))}
            />
          </div>
        )}
      </Field>

      <Field
        label="Указания переводчику"
        hint="Попадают в каждый запрос. Пишите коротко, по пункту в строке."
      >
        {(id, d) => (
          <textarea
            id={id}
            aria-describedby={d}
            rows={4}
            value={draft.notes}
            placeholder={'Например:\nгерои обращаются друг к другу на «ты»;\nанглийские названия брендов не переводить.'}
            onChange={(e) => set('notes', e.target.value)}
          />
        )}
      </Field>

      <fieldset className="fieldset">
        <legend className="field-label">Модели для этой книги</legend>
        <p className="field-hint">По умолчанию — как в настройках. Например, большую модель можно оставить для перевода, а проверку отдать другой.</p>
        <div className="role-list">
          <RoleSelect label="Переводчик" value={draft.translator} fallback={roleEndpoint(settings, settings?.translator ?? null)} endpoints={settings?.endpoints ?? []} onChange={(v) => set('translator', v)} />
          <RoleSelect label="Рецензент" value={draft.reviewer} fallback={roleEndpoint(settings, settings?.reviewer ?? null)} endpoints={settings?.endpoints ?? []} onChange={(v) => set('reviewer', v)} />
          <RoleSelect label="Редактор" value={draft.editor} fallback={roleEndpoint(settings, settings?.editor ?? null)} endpoints={settings?.endpoints ?? []} onChange={(v) => set('editor', v)} />
        </div>
      </fieldset>

      <div className="form-actions">
        {dirty && <span className="muted small">Изменения не сохранены</span>}
        <Button disabled={!dirty || saving} onClick={reset}>
          Отменить
        </Button>
        <Button variant="primary" busy={saving} disabled={!dirty} onClick={() => void save().then((ok) => ok && toast.ok('Настройки книги сохранены'))}>
          Сохранить
        </Button>
      </div>
    </section>
  );
}

function clampChunk(n: number): number {
  return Math.min(CHUNK_MAX, Math.max(CHUNK_MIN, Math.round(n / 50) * 50 || CHUNK_MIN));
}

interface RoleSelectProps {
  label: string;
  value: string | null;
  fallback: Endpoint | undefined;
  endpoints: Endpoint[];
  onChange: (v: string | null) => void;
}

function RoleSelect({ label, value, fallback, endpoints, onChange }: RoleSelectProps) {
  const missing = value !== null && !endpoints.some((e) => e.id === value);
  return (
    <Field label={label}>
      {(id) => (
        <select id={id} value={value ?? ''} onChange={(e) => onChange(e.target.value || null)}>
          <option value="">По умолчанию{fallback ? ` (${endpointName(fallback)})` : ''}</option>
          {missing && <option value={value}>Удалённый сервер</option>}
          {endpoints.map((e) => (
            <option key={e.id} value={e.id}>
              {endpointLabel(e)}
            </option>
          ))}
        </select>
      )}
    </Field>
  );
}

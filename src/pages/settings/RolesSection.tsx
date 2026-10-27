import type { Settings } from '../../api/types';
import { Field } from '../../components/Field';
import { endpointLabel, endpointName } from '../../lib/endpoints';

type Role = 'translator' | 'reviewer' | 'editor';

const ROLES: { key: Role; label: string; hint: string }[] = [
  {
    key: 'translator',
    label: 'Переводчик',
    hint: 'Читает книгу и переводит её. Самая важная роль — сюда лучшую модель, какая помещается в память сервера.',
  },
  {
    key: 'reviewer',
    label: 'Рецензент',
    hint: 'Сверяет перевод с оригиналом и исправляет ошибки. Другая модель замечает больше: у неё другие слабые места.',
  },
  {
    key: 'editor',
    label: 'Редактор',
    hint: 'Литературная правка перевода (качество «Максимум»).',
  },
];

export function RolesSection({ settings, onChange }: { settings: Settings; onChange: (patch: Partial<Settings>) => void }) {
  const first = settings.endpoints[0];
  const none = settings.endpoints.length === 0;
  return (
    <section className="card" aria-labelledby="roles-title">
      <h2 id="roles-title" className="card-title">
        Роли
      </h2>
      <p className="section-lead">
        Какой сервер чем занимается. Если две модели не помещаются в память сервера одновременно, он будет перезагружать их между этапами — это нормально:
        этапы идут один за другим, и смена модели занимает секунды.
      </p>
      <div className="grid-3">
        {ROLES.map((r) => {
          const value = settings[r.key];
          return (
            <Field key={r.key} label={r.label} hint={r.hint}>
              {(id, d) => (
                <select id={id} aria-describedby={d} disabled={none} value={value ?? ''} onChange={(e) => onChange({ [r.key]: e.target.value || null })}>
                  <option value="">{none ? 'Сначала добавьте сервер' : `Первый в списке${first ? ` (${endpointName(first)})` : ''}`}</option>
                  {settings.endpoints.map((e) => (
                    <option key={e.id} value={e.id}>
                      {endpointLabel(e)}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          );
        })}
      </div>
    </section>
  );
}

import { pickFolder } from '../../api/dialogs';
import type { Settings } from '../../api/types';
import { Button } from '../../components/Button';
import { Field } from '../../components/Field';
import { Icon } from '../../components/Icon';
import { Notice } from '../../components/Notice';
import { useKindle } from '../../hooks/kindle';
import { useToast } from '../../hooks/toast';
import { isDesktop } from '../../lib/platform';

/** Kindle's KFX through calibre and jhowell's plugins: what is installed, and calibre's folder. Desktop only. */
export function KindleSection({ settings, saved, onChange }: { settings: Settings; saved: Settings | null; onChange: (patch: Partial<Settings>) => void }) {
  const toast = useToast();
  const { status, loading, error, refresh } = useKindle();
  if (!isDesktop) return null;

  const choose = async () => {
    try {
      const dir = await pickFolder();
      if (dir) onChange({ calibreDir: dir });
    } catch (e) {
      toast.error(e);
    }
  };
  // The core looks in the saved folder: a changed one counts after "Сохранить".
  const unsaved = saved !== null && saved.calibreDir !== settings.calibreDir;

  const rows: { label: string; value: string | null; need: string }[] = status
    ? [
        { label: 'calibre', value: status.calibre ? `${status.calibreVersion ?? ''} · ${status.calibre}`.replace(/^ · /, '') : null, need: 'нужен для KFX' },
        { label: 'Плагин KFX Output', value: status.kfxOutput, need: 'нужен, чтобы сохранять в KFX' },
        { label: 'Плагин KFX Input', value: status.kfxInput, need: 'нужен, чтобы открывать книги KFX' },
        { label: 'Kindle Previewer 3', value: status.previewer, need: 'нужен плагину KFX Output' },
      ]
    : [];

  return (
    <section className="card" aria-labelledby="kindle-title">
      <div className="card-head">
        <h2 id="kindle-title" className="card-title">
          Kindle (KFX)
        </h2>
        <Button size="sm" icon="refresh" busy={loading} onClick={() => void refresh()}>
          Проверить снова
        </Button>
      </div>
      <p className="section-lead">
        Перевод можно сохранить сразу в KFX — формат Kindle, — а книги KFX без DRM открывать для перевода. Это делает calibre с плагинами KFX Output и KFX
        Input (автор — jhowell), а KFX Output использует Kindle Previewer 3 от Amazon. Всё ставится одной командой: <code>npm run install-tools -- kindle</code>{' '}
        (или <code>install.cmd kindle</code>).
      </p>

      {error && <Notice tone="danger">{error}</Notice>}
      {status && (
        <dl className="specs kindle-specs">
          {rows.map((r) => (
            <div key={r.label} className="kindle-row">
              <dt>{r.label}</dt>
              <dd>
                {r.value ? (
                  <span className="kindle-ok">
                    <Icon name="check" size={16} /> {r.value}
                  </span>
                ) : (
                  <span className="text-warn">не найден — {r.need}</span>
                )}
              </dd>
            </div>
          ))}
        </dl>
      )}
      {status && (
        <p className="field-hint kindle-summary">
          {status.canExport && status.canImport
            ? 'Готово: при сохранении перевода можно выбрать KFX, а книги KFX открываются как обычные.'
            : status.canExport
              ? 'Сохранять в KFX можно; чтобы открывать книги KFX, установите плагин KFX Input.'
              : 'Пока KFX недоступен — установите недостающее и нажмите «Проверить снова».'}
        </p>
      )}

      <Field
        label="Папка calibre"
        hint={
          unsaved
            ? 'Сохраните настройки, затем нажмите «Проверить снова».'
            : 'Необязательно: Folio сам находит calibre в обычных местах. Укажите папку, где лежат calibre-debug и ebook-convert, если calibre стоит в другом месте (например, портативная версия).'
        }
      >
        {(id, d) => (
          <div className="input-row">
            <input
              id={id}
              aria-describedby={d}
              value={settings.calibreDir}
              placeholder={status?.calibre ?? 'Найти самостоятельно'}
              spellCheck={false}
              onChange={(e) => onChange({ calibreDir: e.target.value })}
            />
            <Button icon="folder" onClick={() => void choose()}>
              Выбрать папку
            </Button>
            {settings.calibreDir && (
              <Button variant="ghost" onClick={() => onChange({ calibreDir: '' })}>
                Очистить
              </Button>
            )}
          </div>
        )}
      </Field>
    </section>
  );
}

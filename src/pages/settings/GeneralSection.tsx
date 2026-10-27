import { pickFolder } from '../../api/dialogs';
import type { Settings } from '../../api/types';
import { Button } from '../../components/Button';
import { Field } from '../../components/Field';
import { useToast } from '../../hooks/toast';
import { languageOptions } from '../../lib/languages';
import { isDesktop } from '../../lib/platform';

export function GeneralSection({ settings, onChange }: { settings: Settings; onChange: (patch: Partial<Settings>) => void }) {
  const toast = useToast();

  const choose = async () => {
    try {
      const dir = await pickFolder();
      if (dir) onChange({ fontDir: dir });
    } catch (e) {
      toast.error(e);
    }
  };

  return (
    <section className="card" aria-labelledby="general-title">
      <h2 id="general-title" className="card-title">
        Книги
      </h2>
      <div className="grid-2">
        <Field label="Язык перевода для новых книг" hint="У каждой книги его можно поменять в её настройках.">
          {(id, d) => (
            <select id={id} aria-describedby={d} value={settings.targetLang} onChange={(e) => onChange({ targetLang: e.target.value })}>
              {languageOptions(settings.targetLang).map((l) => (
                <option key={l.code} value={l.code}>
                  {l.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field
          label="Папка со шрифтами для PDF"
          hint="Необязательно. Нужна, только если системные шрифты не покрывают алфавит перевода (например, армянский, грузинский или хинди) — положите туда файлы .ttf или .otf."
        >
          {(id, d) => (
            <div className="input-row">
              <input
                id={id}
                aria-describedby={d}
                value={settings.fontDir}
                placeholder="Только системные шрифты"
                spellCheck={false}
                onChange={(e) => onChange({ fontDir: e.target.value })}
              />
              {isDesktop && (
                <Button icon="folder" onClick={() => void choose()}>
                  Выбрать папку
                </Button>
              )}
              {settings.fontDir && (
                <Button variant="ghost" onClick={() => onChange({ fontDir: '' })}>
                  Очистить
                </Button>
              )}
            </div>
          )}
        </Field>
      </div>
    </section>
  );
}

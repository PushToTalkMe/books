import { useEffect, useState } from 'react';
import type { Settings } from '../../api/types';
import { Toggle } from '../../components/Field';
import { bundledOcrLangs, ocrLangName } from '../../ocr/langs';

export function ScanSection({ settings, onChange }: { settings: Settings; onChange: (patch: Partial<Settings>) => void }) {
  const [langs, setLangs] = useState<string[] | null>(null);

  useEffect(() => {
    let cancelled = false;
    void bundledOcrLangs().then((l) => {
      if (!cancelled) setLangs(l);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <section className="card" aria-labelledby="scans-title">
      <h2 id="scans-title" className="card-title">
        Сканированные книги
      </h2>
      <p className="section-lead">
        Если страницы книги — картинки (скан PDF или EPUB из изображений), Folio сначала распознаёт их моделью из роли «Распознаватель», а текстовая модель
        исправляет ошибки распознавания. Потом идёт обычный перевод.
      </p>
      <Toggle
        checked={settings.controlOcr}
        onChange={(controlOcr) => onChange({ controlOcr })}
        label="Контрольное распознавание (встроенный Tesseract)"
        hint="Каждая страница читается ещё и встроенным Tesseract прямо на этом устройстве, без интернета; где он расходится с моделью, блок помечается для проверки."
      />
      <p className="field-hint scan-langs">
        {langs === null
          ? 'Языки встроенного Tesseract: …'
          : langs.length > 0
            ? `Языки встроенного Tesseract: ${langs.map((l) => ocrLangName(l).toLowerCase()).join(', ')}.`
            : 'Данные языков Tesseract не установлены — выполните npm run fetch-tessdata и соберите приложение заново.'}
      </p>
    </section>
  );
}

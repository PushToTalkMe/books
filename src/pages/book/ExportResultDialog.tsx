import { useState } from 'react';
import { api } from '../../api/commands';
import type { ExportResult } from '../../api/types';
import { Button } from '../../components/Button';
import { Modal } from '../../components/Modal';
import { Notice } from '../../components/Notice';
import { useToast } from '../../hooks/toast';
import { isDesktop } from '../../lib/platform';
import { count, W } from '../../lib/plural';

export function ExportResultDialog({ result, onClose }: { result: ExportResult; onClose: () => void }) {
  const toast = useToast();
  const [revealing, setRevealing] = useState(false);

  const reveal = async () => {
    setRevealing(true);
    try {
      await api.revealPath(result.path);
    } catch (e) {
      toast.error(e);
    } finally {
      setRevealing(false);
    }
  };

  return (
    <Modal
      title="Перевод сохранён"
      onClose={onClose}
      footer={
        <>
          {isDesktop && (
            <Button icon="folder" busy={revealing} onClick={reveal}>
              Показать в папке
            </Button>
          )}
          <Button variant="primary" onClick={onClose} autoFocus>
            Готово
          </Button>
        </>
      }
    >
      <p className="muted small">Файл:</p>
      <p className="path">{result.path}</p>
      {result.untranslated > 0 ? (
        <Notice tone="warn" title={`${count(result.untranslated, W.unit)} ещё без перевода`}>
          Они записаны на языке оригинала. Когда перевод будет закончен, сохраните книгу ещё раз.
        </Notice>
      ) : (
        <Notice tone="ok">Переведены все фрагменты книги.</Notice>
      )}
      {result.warnings.length > 0 && (
        <div className="export-warnings">
          <p className="field-label">Замечания при сохранении</p>
          <ul className="plain-list">
            {result.warnings.map((w, i) => (
              <li key={i}>{w}</li>
            ))}
          </ul>
        </div>
      )}
    </Modal>
  );
}

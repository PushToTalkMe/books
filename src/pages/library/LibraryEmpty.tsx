import type { ReactNode } from 'react';
import { Icon } from '../../components/Icon';
import { href } from '../../hooks/useRoute';

const STEPS = [
  {
    title: 'Читает книгу целиком',
    text: 'Краткое содержание глав, персонажи, глоссарий имён и терминов, памятка по стилю — всё это потом идёт в каждый запрос к модели.',
  },
  {
    title: 'Переводит и проверяет',
    text: 'Фрагмент за фрагментом с контекстом книги; второй проход сверяет перевод с оригиналом и исправляет ошибки, по желанию — литературная редактура.',
  },
  {
    title: 'Сохраняет в том же формате',
    text: 'EPUB, FB2 или PDF — с оформлением оригинала. Работа идёт часами, её можно ставить на паузу и продолжать.',
  },
];

export function LibraryEmpty({ noServers, addButton }: { noServers: boolean; addButton: ReactNode }) {
  return (
    <section className="empty card" aria-labelledby="empty-title">
      <div className="empty-icon">
        <Icon name="book" size={36} />
      </div>
      <h2 id="empty-title" className="empty-title">
        Литературный перевод книг локальной моделью
      </h2>
      <p className="empty-lead">
        Folio переводит книги EPUB, FB2 и PDF языковой моделью, которая работает на компьютере в вашей сети — без облака и без отправки текста в интернет.
      </p>
      <ol className="steps">
        {STEPS.map((s, i) => (
          <li key={s.title}>
            <span className="step-num" aria-hidden="true">
              {i + 1}
            </span>
            <div>
              <p className="step-title">{s.title}</p>
              <p className="step-text">{s.text}</p>
            </div>
          </li>
        ))}
      </ol>
      {noServers ? (
        <div className="empty-cta">
          <p className="empty-cta-text">
            <strong>Сначала подключите сервер моделей.</strong> Запустите Ollama или LM Studio на компьютере с видеокартой и укажите его адрес в настройках.
          </p>
          <div className="row-wrap">
            <a className="btn btn-primary" href={href({ page: 'settings' })}>
              <Icon name="server" />
              <span className="btn-label">Настроить сервер моделей</span>
            </a>
            {addButton}
          </div>
        </div>
      ) : (
        <div className="empty-cta">{addButton}</div>
      )}
    </section>
  );
}

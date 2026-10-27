const ROWS: { memory: string; models: string; expect: string }[] = [
  {
    memory: '8 ГБ',
    models: 'Aya Expanse 8B, Qwen3 8B (Q4_K_M–Q6_K)',
    expect: 'Понятный черновик; имена и стиль держит хуже, проверка особенно полезна.',
  },
  {
    memory: '12 ГБ',
    models: 'Gemma 3 12B (Q4_K_M–Q6_K), Qwen3 14B (Q4_K_M)',
    expect: 'Добротный перевод художественного текста с небольшими шероховатостями.',
  },
  {
    memory: '16 ГБ',
    models: 'Qwen3 14B (Q5_K_M–Q6_K), Gemma 3 12B (Q8_0), Mistral Small 3.x 24B (Q3_K_M — впритык)',
    expect: 'То же, но с запасом под контекст 16–32 тыс. токенов.',
  },
  {
    memory: '24 ГБ',
    models: 'Gemma 3 27B (Q4_K_M), Mistral Small 3.x 24B (Q5_K_M), Qwen3 32B или Aya Expanse 32B (Q4_K_M)',
    expect: 'Заметно живее и точнее: лучше держит интонацию, диалоги и игру слов.',
  },
  {
    memory: '32–48 ГБ и больше',
    models: 'Gemma 3 27B или Qwen3 32B (Q6_K–Q8_0), Aya Expanse 32B (Q6_K); от 48 ГБ — модели 70B в Q4_K_M',
    expect: 'Лучшее, что сейчас доступно локально; можно держать переводчика и рецензента одновременно.',
  },
];

export function ModelAdvice() {
  return (
    <section className="card" aria-labelledby="advice-title">
      <h2 id="advice-title" className="card-title">
        Какая модель подойдёт
      </h2>
      <p className="section-lead">
        Всё решает память <strong>сервера</strong>, где работает модель: видеопамять видеокарты или общая память Mac (модели доступно примерно ⅔–¾ её объёма).
        Ниже — примеры открытых моделей, которые неплохо справляются с литературным текстом. Это ориентиры, а не обещания: проверьте модель на паре страниц своей
        книги.
      </p>
      <div className="advice-table-wrap">
        <table className="advice-table">
          <thead>
            <tr>
              <th scope="col">Память сервера</th>
              <th scope="col">Примеры моделей</th>
              <th scope="col">Чего ждать</th>
            </tr>
          </thead>
          <tbody>
            {ROWS.map((r) => (
              <tr key={r.memory}>
                <th scope="row">{r.memory}</th>
                <td data-label="Модели">{r.models}</td>
                <td data-label="Чего ждать">{r.expect}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <ul className="advice-notes">
        <li>Для художественного текста размер модели важен: 27–32B переводят заметно лучше, чем 8–14B.</li>
        <li>Важно, насколько хорошо модель знает язык перевода — у Gemma 3, Qwen3, Aya Expanse и Mistral Small с русским всё неплохо.</li>
        <li>Q4_K_M — разумный минимум сжатия; Q5_K_M–Q6_K чуть точнее, если память позволяет. Контекст тоже занимает память: 16–32 тыс. токенов — ещё 1–4 ГБ.</li>
      </ul>
    </section>
  );
}

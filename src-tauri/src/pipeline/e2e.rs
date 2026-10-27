//! The whole job against a fake Ollama server: analysis, glossary, translation (with a lost block that has to
//! be asked for again), review with fixes, editing, the final pass, a pause for the glossary and resuming.

use super::{Emit, prepare, run};
use crate::book::{Chapter, Unit, UnitKind, tagged};
use crate::llm::{Endpoint, EndpointKind};
use crate::project::*;
use crate::store::Store;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Latin letters → Cyrillic, tags and entities kept: a "translation" that passes the automatic checks.
fn cyr(s: &str) -> String {
  let map = |c: char| -> String {
    let lower = c.to_ascii_lowercase();
    let t = match lower {
      'a' => "а", 'b' => "б", 'c' => "ц", 'd' => "д", 'e' => "е", 'f' => "ф", 'g' => "г", 'h' => "х", 'i' => "и",
      'j' => "й", 'k' => "к", 'l' => "л", 'm' => "м", 'n' => "н", 'o' => "о", 'p' => "п", 'q' => "к", 'r' => "р",
      's' => "с", 't' => "т", 'u' => "у", 'v' => "в", 'w' => "в", 'x' => "кс", 'y' => "ы", 'z' => "з",
      _ => return c.to_string(),
    };
    if c.is_ascii_uppercase() { t.to_uppercase() } else { t.to_string() }
  };
  let mut out = String::new();
  let mut chars = s.chars().peekable();
  while let Some(c) = chars.next() {
    if c == '<' || c == '&' {
      let end = if c == '<' { '>' } else { ';' };
      out.push(c);
      for d in chars.by_ref() {
        out.push(d);
        if d == end {
          break;
        }
      }
    } else {
      out.push_str(&map(c));
    }
  }
  out
}

/// The "[[N]]" blocks after a heading line, with the text of the line starting with `field` (or the whole block).
fn blocks_after(user: &str, heading: &str, field: Option<&str>) -> Vec<(usize, String)> {
  let Some(pos) = user.find(heading) else { return Vec::new() };
  let mut out = Vec::new();
  for (n, block) in crate::pipeline::text::parse_blocks_raw(&user[pos..]) {
    let text = match field {
      Some(f) => block.lines().find_map(|l| l.strip_prefix(f)).unwrap_or("").trim().to_string(),
      None => block.trim().to_string(),
    };
    out.push((n, text));
  }
  out
}

struct Mock {
  translate_calls: AtomicUsize,
  requests: Mutex<Vec<String>>,
}

fn answer(mock: &Mock, system: &str, user: &str) -> String {
  mock.requests.lock().unwrap().push(system.chars().take(60).collect());
  if system.contains("You are a literary analyst") {
    let mut entities = Vec::new();
    if user.contains("Tobias") {
      entities.push(json!({"name": "Tobias Wren", "aliases": ["Tobias", "Wren"], "kind": "character", "gender": "m", "description": "смотритель маяка"}));
    }
    if user.contains("Marlow") {
      entities.push(json!({"name": "Marlow", "aliases": [], "kind": "place", "gender": null, "description": "рыбацкий посёлок"}));
    }
    return json!({"summary": "Сводка фрагмента о маяке.", "entities": entities, "narrator": "третье лицо"}).to_string();
  }
  if system.contains("Merge the partial summaries") {
    return "Объединённая сводка главы.".into();
  }
  if system.contains("You write the synopsis") {
    return "Синопсис: смотритель маяка Тобиас Врен ждёт корабль.".into();
  }
  if system.contains("You are the lead translator planning") {
    return "- Жанр: камерная проза.\n- Рассказчик: третье лицо.\n- Герои на «ты».".into();
  }
  if system.contains("preparing the glossary") {
    let entries: Vec<Value> = user
      .lines()
      .filter_map(|l| {
        let (n, rest) = l.split_once(". \"")?;
        let name = rest.split('"').next()?;
        Some(json!({"id": n.trim().parse::<u32>().ok()?, "target": cyr(name), "aliases": {}, "note": ""}))
      })
      .collect();
    return json!({ "entries": entries }).to_string();
  }
  if system.contains("senior editor") {
    // Every review finds one serious problem in its first block, so fixing is exercised.
    return json!({"issues": [{"id": 1, "kind": "style", "severity": "major", "problem": "Тяжеловесная фраза", "fix": "проще"}]}).to_string();
  }
  if system.contains("brilliant literary editor") {
    let blocks = blocks_after(user, "# Polish these translations", Some("Translation:"));
    return blocks.iter().map(|(n, t)| format!("[[{n}]]\n{t}")).collect::<Vec<_>>().join("\n\n");
  }
  if system.contains("master literary translator") {
    if user.contains("# Correct these translations") {
      let blocks = blocks_after(user, "# Correct these translations", Some("Current translation:"));
      return blocks.iter().map(|(n, t)| format!("[[{n}]]\n{t}")).collect::<Vec<_>>().join("\n\n");
    }
    let blocks = blocks_after(user, "# Translate into", None);
    let call = mock.translate_calls.fetch_add(1, Ordering::SeqCst);
    let mut out: Vec<String> = blocks.iter().map(|(n, t)| format!("[[{n}]]\n{}", cyr(t))).collect();
    if call == 0 && out.len() > 1 {
      out.pop(); // the first answer loses its last block
    }
    return out.join("\n\n");
  }
  "Не понимаю запрос".into()
}

fn serve(listener: TcpListener, mock: Arc<Mock>) {
  for stream in listener.incoming() {
    let Ok(mut stream) = stream else { continue };
    let mock = mock.clone();
    std::thread::spawn(move || {
      let mut reader = BufReader::new(stream.try_clone().unwrap());
      let mut first = String::new();
      if reader.read_line(&mut first).is_err() {
        return;
      }
      let mut length = 0usize;
      loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
          break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
          length = v.trim().parse().unwrap_or(0);
        }
      }
      let mut body = vec![0u8; length];
      let _ = reader.read_exact(&mut body);
      let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
      let reply = match path.as_str() {
        "/api/tags" => json!({"models": [{"name": "mock"}]}).to_string(),
        "/api/show" => json!({"model_info": {"llama.context_length": 32768}}).to_string(),
        "/api/chat" => {
          let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
          let system = req.pointer("/messages/0/content").and_then(Value::as_str).unwrap_or("");
          let user = req.pointer("/messages/1/content").and_then(Value::as_str).unwrap_or("");
          let text = answer(&mock, system, user);
          // Streamed in small pieces, as Ollama does.
          let chars: Vec<char> = text.chars().collect();
          let mut lines: Vec<String> = chars
            .chunks(17)
            .map(|c| json!({"message": {"role": "assistant", "content": c.iter().collect::<String>()}, "done": false}).to_string())
            .collect();
          lines.push(json!({"done": true, "done_reason": "stop", "prompt_eval_count": 100, "eval_count": chars.len() / 3 + 1}).to_string());
          lines.join("\n") + "\n"
        }
        _ => "{}".into(),
      };
      let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", reply.len());
      let _ = stream.write_all(head.as_bytes());
      let _ = stream.write_all(reply.as_bytes());
    });
  }
}

fn book() -> BookUnits {
  let texts: Vec<(u32, UnitKind, &str)> = vec![
    (0, UnitKind::Heading, "Chapter One"),
    (0, UnitKind::Paragraph, "Tobias Wren climbed the <i1>narrow</i1> stairs of the lighthouse every evening at seven."),
    (0, UnitKind::Paragraph, "From the gallery he could see the whole of Marlow, its roofs and its quiet harbour."),
    (0, UnitKind::Paragraph, "The lamp needed oil, the glass needed cleaning, and the log needed a careful entry<a1>1</a1>."),
    (0, UnitKind::Paragraph, "Nobody in Marlow remembered a night when the light had failed."),
    (1, UnitKind::Heading, "Chapter Two"),
    (1, UnitKind::Paragraph, "That winter a ship with grey sails appeared on the horizon and did not come closer."),
    (1, UnitKind::Paragraph, "Tobias watched it for three days, writing down its position in the log."),
    (1, UnitKind::Verse, "The sea is wide,<br1/>the night is long."),
    (1, UnitKind::Note, "The log was kept in a waterproof box under the lamp."),
    (2, UnitKind::Toc, "<a1>Chapter One</a1>"),
    (2, UnitKind::Toc, "<a1>Chapter Two</a1>"),
  ];
  BookUnits {
    chapters: vec![Chapter { title: "Chapter One".into() }, Chapter { title: "Chapter Two".into() }, Chapter { title: "Оглавление".into() }],
    units: texts.into_iter().enumerate().map(|(i, (chapter, kind, text))| Unit { id: i as u32, chapter, kind, text: text.into() }).collect(),
  }
}

fn setup(pause: bool) -> (Arc<Store>, String, Arc<Mock>, std::path::PathBuf) {
  let listener = TcpListener::bind("127.0.0.1:0").unwrap();
  let port = listener.local_addr().unwrap().port();
  let mock = Arc::new(Mock { translate_calls: AtomicUsize::new(0), requests: Mutex::new(Vec::new()) });
  let m = mock.clone();
  std::thread::spawn(move || serve(listener, m));
  let dir = std::env::temp_dir().join(format!("folio-e2e-{}-{}", std::process::id(), port));
  let store = Arc::new(Store::new(dir.clone()));
  let endpoint = Endpoint {
    id: "e1".into(),
    name: "Тестовый сервер".into(),
    kind: EndpointKind::Ollama,
    url: format!("http://127.0.0.1:{port}"),
    model: "mock".into(),
    api_key: String::new(),
    context_size: 16384,
    temperature: 0.4,
    parallel: 2,
    thinking: false,
  };
  store.save_settings(&Settings { endpoints: vec![endpoint], ..Default::default() }).unwrap();
  let book = book();
  let mut options = ProjectOptions::new("en".into(), "ru".into());
  options.quality = Quality::Best;
  options.polish = true;
  options.pause_for_glossary = pause;
  options.chunk_tokens = 300;
  let meta = ProjectMeta {
    id: "p1".into(),
    title: "The Keeper".into(),
    authors: vec!["Test Author".into()],
    format: crate::book::Format::Epub,
    file_name: "keeper.epub".into(),
    created_at: now_ms(),
    updated_at: now_ms(),
    options,
    status: JobStatus::Idle,
    error: None,
    stages: Vec::new(),
    warnings: Vec::new(),
    declared_lang: None,
    detected_lang: Some("en".into()),
    units: book.units.len() as u32,
    words: 100,
    translated: 0,
  };
  let work = Work { units: vec![UnitWork::default(); book.units.len()] };
  store.create(&meta, b"not used", &book, &work, &Bible::default()).unwrap();
  (store, "p1".into(), mock, dir)
}

fn collector() -> (Emit, Arc<Mutex<Vec<String>>>) {
  let events = Arc::new(Mutex::new(Vec::new()));
  let e = events.clone();
  let emit: Emit = Arc::new(move |name: &str, _payload: Value| e.lock().unwrap().push(name.to_string()));
  (emit, events)
}

#[tokio::test]
async fn whole_job_translates_reviews_and_finishes() {
  let (store, id, mock, dir) = setup(false);
  let (emit, events) = collector();
  let ctx = prepare(emit, store.clone(), &id).unwrap();
  run(ctx).await;

  let meta = store.meta(&id).unwrap();
  let log: Vec<String> = store.read_log(&id, 100).into_iter().map(|e| e.text).collect();
  assert_eq!(meta.status, JobStatus::Done, "error: {:?}\nlog: {log:#?}", meta.error);
  let book = store.book(&id).unwrap();
  let work = store.work(&id).unwrap();
  for (u, w) in book.units.iter().zip(&work.units) {
    let t = w.text.as_deref().unwrap_or_else(|| panic!("unit {} untranslated; log: {log:#?}", u.id));
    assert!(tagged::check(&u.text, t).is_ok(), "tags of unit {}: {t}", u.id);
    assert!(t.chars().any(|c| ('а'..='я').contains(&c.to_lowercase().next().unwrap())), "not Cyrillic: {t}");
    assert!(w.reviewed && w.checked, "unit {} not through all stages", u.id);
  }
  // The TOC took the headings' translations instead of new requests.
  assert_eq!(tagged::plain(work.units[10].text.as_deref().unwrap()), tagged::plain(work.units[0].text.as_deref().unwrap()));
  // The review's serious remarks were fixed.
  assert!(work.units.iter().flat_map(|w| &w.issues).any(|i| i.stage == "review" && i.fixed));
  let bible = store.bible(&id).unwrap();
  assert_eq!(bible.chapter_summaries.len(), 3);
  assert!(!bible.synopsis.is_empty() && !bible.style.is_empty());
  let wren = bible.glossary.iter().find(|g| g.source == "Tobias Wren").expect("glossary entry");
  assert_eq!(wren.target, "Тобиас Врен");
  assert_eq!(wren.gender.as_deref(), Some("m"));
  assert!(wren.count >= 2);
  // The lost block was asked for again.
  assert!(mock.translate_calls.load(Ordering::SeqCst) >= 2);
  let ev = events.lock().unwrap();
  assert!(ev.iter().any(|e| e == "job-progress") && ev.iter().any(|e| e == "job-log") && ev.iter().any(|e| e == "project-changed"));
  assert!(meta.stages.iter().all(|s| s.state == StageState::Done), "{:?}", meta.stages);
  let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn pause_for_glossary_then_resume() {
  let (store, id, _mock, dir) = setup(true);
  let (emit, _) = collector();
  run(prepare(emit.clone(), store.clone(), &id).unwrap()).await;
  let meta = store.meta(&id).unwrap();
  assert_eq!(meta.status, JobStatus::Waiting);
  assert!(store.work(&id).unwrap().units.iter().all(|w| w.text.is_none()));
  // The user fixes a name; the translation must use it.
  let mut bible = store.bible(&id).unwrap();
  let g = bible.glossary.iter_mut().find(|g| g.source == "Tobias Wren").unwrap();
  g.target = "Тобайас Рен".into();
  g.locked = true;
  store.save_bible(&id, &bible).unwrap();
  run(prepare(emit, store.clone(), &id).unwrap()).await;
  let meta = store.meta(&id).unwrap();
  assert_eq!(meta.status, JobStatus::Done, "{:?}", meta.error);
  let bible = store.bible(&id).unwrap();
  assert_eq!(bible.glossary.iter().find(|g| g.source == "Tobias Wren").unwrap().target, "Тобайас Рен");
  let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn unreachable_server_stops_with_a_clear_error() {
  let (store, id, _mock, dir) = setup(false);
  let mut s = store.settings();
  s.endpoints[0].url = "http://127.0.0.1:9".into();
  s.endpoints[0].model = "mock".into();
  store.save_settings(&s).unwrap();
  let (emit, _) = collector();
  let ctx = prepare(emit, store.clone(), &id).unwrap();
  // Pressing pause while it waits for the server ends the job as paused, not as an error.
  let stop = ctx.stop.clone();
  let job = tokio::spawn(run(ctx));
  tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
  stop.store(true, Ordering::SeqCst);
  job.await.unwrap();
  let meta = store.meta(&id).unwrap();
  assert_eq!(meta.status, JobStatus::Paused, "{:?}", meta.error);
  let log: Vec<String> = store.read_log(&id, 50).into_iter().map(|e| e.text).collect();
  assert!(log.iter().any(|l| l.contains("нет связи с сервером модели")), "{log:#?}");
  let _ = std::fs::remove_dir_all(dir);
}

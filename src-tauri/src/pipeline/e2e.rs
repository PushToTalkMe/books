//! The whole job against a fake Ollama server: analysis, glossary, translation (with a lost block that has to
//! be asked for again), review with fixes, editing, the final pass, a pause for the glossary and resuming.

use super::control::{ControlLine, ControlOcr, ControlResult};
use super::{Emit, JobDeps, prepare, run};
use crate::book::scan::{PageStatus, ScanKind};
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

/// What the fake vision model reads on the page of a scan (the page is told by the picture's width: 400 + index).
fn page_answer(page: u32) -> String {
  let blocks = match page {
    0 => json!([
      {"type": "heading", "bbox": [100, 60, 900, 110], "text": "Chapter One"},
      {"type": "paragraph", "bbox": [100, 150, 900, 250], "text": "The ferry docked at dawn and teh harbour was still asleep."},
      {"type": "paragraph", "bbox": [100, 400, 900, 520], "text": "Mara carried her bag along the pier, past the nets and the"},
      {"type": "page_number", "bbox": [480, 950, 520, 980], "text": "7"},
    ]),
    _ => json!([
      {"type": "header", "bbox": [300, 20, 700, 50], "text": "THE QUIET COAST"},
      {"type": "paragraph", "bbox": [100, 100, 900, 200], "text": "boats that had not left in years."},
      {"type": "paragraph", "bbox": [100, 250, 900, 400], "text": "She knocked on the *keeper's* door and waited for an answer."},
    ]),
  };
  json!({ "blocks": blocks }).to_string()
}

/// What the fake Tesseract reads: mostly the same, one paragraph garbled, one line the model skipped.
fn control_lines(page: u32) -> Vec<ControlLine> {
  let l = |b: [f32; 4], t: &str, p: u32| ControlLine { bbox: b, text: t.into(), confidence: 90.0, paragraph: p };
  match page {
    0 => vec![
      l([60.0, 40.0, 340.0, 62.0], "Chapter One", 0),
      l([40.0, 95.0, 360.0, 115.0], "The ferry docked at dawn and", 1),
      l([40.0, 125.0, 360.0, 145.0], "teh harbour was still asleep.", 1),
      l([40.0, 180.0, 360.0, 200.0], "A gull cried somewhere above the roofs.", 2),
      l([40.0, 245.0, 360.0, 265.0], "Mora carned hcr bng alcng thc", 3),
      l([40.0, 275.0, 360.0, 295.0], "picr, pnst thc ncts nnd thc", 3),
      l([195.0, 572.0, 205.0, 586.0], "7", 4),
    ],
    _ => vec![
      l([130.0, 14.0, 270.0, 28.0], "THE QUIET COAST", 0),
      l([40.0, 65.0, 360.0, 85.0], "boats that had not left in years.", 1),
      l([40.0, 155.0, 360.0, 175.0], "She knocked on the keeper's door and", 2),
      l([40.0, 185.0, 250.0, 205.0], "waited for an answer.", 2),
    ],
  }
}

fn answer(mock: &Mock, system: &str, user: &str, image: Option<(u32, u32)>) -> String {
  mock.requests.lock().unwrap().push(system.chars().take(60).collect());
  if system.contains("meticulous OCR engine") {
    return page_answer(image.map(|(w, _)| w.saturating_sub(400)).unwrap_or(0));
  }
  if system.starts_with("You restore the structure of a printed book") {
    // No printed contents in the test scan; the chapter title is named by its label.
    if user.contains("\"contents\"") {
      return json!({ "contents": [], "titles": [] }).to_string();
    }
    let label = regex::Regex::new(r"\[(\d+:\d+)\] Chapter One").unwrap().captures(user).map(|c| c[1].to_string());
    return json!({ "headings": label.into_iter().collect::<Vec<_>>() }).to_string();
  }
  if system.starts_with("You proofread the OCR") {
    let blocks = blocks_after(user, "# Blocks of this page", None);
    return blocks
      .iter()
      .map(|(n, t)| {
        let text = t.split("Control reading:").next().unwrap_or("").trim().replace("teh", "the");
        format!("[[{n}]]\n{text}")
      })
      .collect::<Vec<_>>()
      .join("\n\n");
  }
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
          let image = req.pointer("/messages/1/images/0").and_then(Value::as_str).and_then(|b64| {
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
            image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()
          });
          let text = answer(&mock, system, user, image);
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
    scan: None,
    pages: 0,
    waiting: None,
    scan_hash: None,
    structure_hash: None,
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
  run_to_end(emit, store.clone(), &id, JobDeps::default()).await;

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
  // Recognition and the structure stage are for scans only.
  assert!(
    meta.stages.iter().all(|s| s.state == StageState::Done || (matches!(s.key, StageKey::Ocr | StageKey::Structure) && s.state == StageState::Skipped)),
    "{:?}",
    meta.stages
  );
  let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn pause_for_glossary_then_resume() {
  let (store, id, _mock, dir) = setup(true);
  let (emit, _) = collector();
  run_to_end(emit.clone(), store.clone(), &id, JobDeps::default()).await;
  let meta = store.meta(&id).unwrap();
  assert_eq!(meta.status, JobStatus::Waiting);
  assert!(store.work(&id).unwrap().units.iter().all(|w| w.text.is_none()));
  // The user fixes a name; the translation must use it.
  let mut bible = store.bible(&id).unwrap();
  let g = bible.glossary.iter_mut().find(|g| g.source == "Tobias Wren").unwrap();
  g.target = "Тобайас Рен".into();
  g.locked = true;
  store.save_bible(&id, &bible).unwrap();
  run_to_end(emit, store.clone(), &id, JobDeps::default()).await;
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
  let ctx = prepare(emit, store.clone(), &id, JobDeps::default()).unwrap();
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

/// Runs a job until it stops, continuing when it reloads the book (a scan after recognition).
async fn run_to_end(emit: Emit, store: Arc<Store>, id: &str, deps: JobDeps) {
  loop {
    let ctx = prepare(emit.clone(), store.clone(), id, deps.clone()).unwrap();
    if !run(ctx).await {
      break;
    }
  }
}

fn page_picture(width: u32) -> Vec<u8> {
  let img = image::RgbImage::from_pixel(width, 600, image::Rgb([250, 247, 238]));
  let mut out = Vec::new();
  image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80).encode_image(&img).unwrap();
  out
}

/// A two-page scan (an EPUB of page pictures), the pictures already in the project's cache.
fn setup_scan() -> (Arc<Store>, String, JobDeps, std::path::PathBuf) {
  let (store, _, _, dir) = setup(false);
  let mut settings = store.settings();
  let mut vision = settings.endpoints[0].clone();
  vision.id = "e2".into();
  vision.name = "Распознаватель".into();
  vision.model = "qwen3-vl:8b".into();
  settings.endpoints.push(vision);
  settings.recognizer = Some("e2".into());
  settings.control_ocr = true;
  store.save_settings(&settings).unwrap();
  let mut options = ProjectOptions::new("en".into(), "ru".into());
  options.quality = Quality::Standard;
  let meta = ProjectMeta {
    id: "s1".into(),
    title: "The Quiet Coast".into(),
    authors: vec![],
    format: crate::book::Format::Epub,
    file_name: "coast.epub".into(),
    created_at: now_ms(),
    updated_at: now_ms(),
    options,
    status: JobStatus::Idle,
    error: None,
    stages: Vec::new(),
    warnings: Vec::new(),
    declared_lang: None,
    detected_lang: None,
    units: 0,
    words: 0,
    translated: 0,
    scan: Some(ScanKind::EpubImages),
    pages: 2,
    waiting: None,
    scan_hash: None,
    structure_hash: None,
  };
  store.create(&meta, b"pictures are cached", &BookUnits { chapters: vec![], units: vec![] }, &Work::default(), &Bible::default()).unwrap();
  for page in 0..2u32 {
    store.save_page_image("s1", page, &page_picture(400 + page), "image/jpeg").unwrap();
  }
  let reader: super::control::Reader = Arc::new(|bytes: &[u8], langs: &str| {
    assert_eq!(langs, "eng");
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
    Some(ControlResult { width: w, height: h, lines: control_lines(w - 400) })
  });
  let deps = JobDeps { env: Default::default(), control: Arc::new(ControlOcr::with_reader(reader, vec!["eng".into()])) };
  (store, "s1".into(), deps, dir)
}

#[tokio::test]
async fn scans_are_recognized_checked_and_translated() {
  let (store, id, deps, dir) = setup_scan();
  let (emit, _) = collector();
  // First run: recognition, then a stop for the user to check the pages.
  run_to_end(emit.clone(), store.clone(), &id, deps.clone()).await;
  let meta = store.meta(&id).unwrap();
  let log: Vec<String> = store.read_log(&id, 100).into_iter().map(|e| e.text).collect();
  assert_eq!(meta.status, JobStatus::Waiting, "error: {:?}\nlog: {log:#?}", meta.error);
  assert_eq!(meta.waiting, Some(StageKey::Ocr));
  let pages = store.ocr(&id);
  assert_eq!(pages.len(), 2);
  assert!(pages.iter().all(|p| p.status == PageStatus::Corrected), "{:?}", pages.iter().map(|p| p.status).collect::<Vec<_>>());
  let p0 = &pages[0];
  // The OCR slip was corrected by the text model, with a note.
  let ferry = p0.blocks.iter().find(|b| b.text.contains("ferry")).unwrap();
  assert_eq!(ferry.text, "The ferry docked at dawn and the harbour was still asleep.");
  assert!(ferry.flags.iter().any(|f| f == "Исправлено моделью"));
  // Where Tesseract read something else, both readings are kept and the block is flagged.
  let mara = p0.blocks.iter().find(|b| b.text.starts_with("Mara")).unwrap();
  assert!(mara.flags.iter().any(|f| f.contains("Расходится")), "{:?}", mara.flags);
  assert!(mara.control.as_deref().is_some_and(|c| c.contains("Mora")));
  // A line only Tesseract saw is added in its place, before the paragraph below it.
  let order: Vec<&str> = p0.blocks.iter().map(|b| b.text.as_str()).collect();
  let gull = order.iter().position(|t| t.contains("gull")).expect("the skipped line");
  assert!(gull < order.iter().position(|t| t.starts_with("Mara")).unwrap());
  assert!(store.book(&id).unwrap().units.is_empty());
  // The structure stage ran before the pause: the model was asked, and its answer is in the pages.
  assert!(log.iter().any(|l| l.starts_with("Структура книги: печатного оглавления не найдено; заголовков частей и глав — 1")), "{log:#?}");
  assert_eq!(p0.blocks.iter().find(|b| b.text == "Chapter One").map(|b| b.kind), Some(crate::book::scan::BlockKind::Heading));
  assert_eq!(meta.structure_hash, Some(super::structure::text_fingerprint(&pages)));

  // Continue: the units are built and the translation runs to the end.
  run_to_end(emit, store.clone(), &id, deps).await;
  let meta = store.meta(&id).unwrap();
  let log: Vec<String> = store.read_log(&id, 200).into_iter().map(|e| e.text).collect();
  assert_eq!(meta.status, JobStatus::Done, "error: {:?}\nlog: {log:#?}", meta.error);
  let book = store.book(&id).unwrap();
  let texts: Vec<&str> = book.units.iter().map(|u| u.text.as_str()).collect();
  // The paragraph cut by the page end is one unit; the running head is a Header; the page number is no unit.
  assert!(texts.contains(&"Mara carried her bag along the pier, past the nets and the boats that had not left in years."), "{texts:#?}");
  assert!(book.units.iter().any(|u| u.kind == UnitKind::Header && u.text == "THE QUIET COAST"));
  assert!(!texts.contains(&"7"));
  assert!(texts.contains(&"She knocked on the <i1>keeper's</i1> door and waited for an answer."));
  assert_eq!(book.units.last().unwrap().kind, UnitKind::Meta);
  let work = store.work(&id).unwrap();
  assert!(work.units.iter().all(|w| w.text.is_some()), "untranslated left; log: {log:#?}");
  assert_eq!(meta.scan_hash, Some(super::ocr::fingerprint(&store.ocr(&id))));
  let _ = std::fs::remove_dir_all(dir);
}
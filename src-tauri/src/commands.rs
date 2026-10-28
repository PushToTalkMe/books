//! Commands the interface calls (src/api/commands.ts). Errors are Russian sentences shown to the user as is.

use crate::book::scan::{self, BlockKind, PageStatus, Picture, ScanKind, ScanPage, ScanSource, TextBook};
use crate::book::{self, Env, Format, UnitKind, WriteOptions, lang, tagged};
use crate::kindle;
use crate::llm::{self, Endpoint, ProbeResult};
use crate::models;
use crate::pipeline::control::{ControlOcr, ControlResult};
use crate::pipeline::{Emit, JobDeps, Jobs, ocr, text::plain};
use crate::project::*;
use crate::store::Store;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_fs::{FilePath, FsExt, OpenOptions};

pub struct AppState {
  pub store: Arc<Store>,
  pub jobs: Arc<Jobs>,
  /// Tesseract in the app's window, for the control readings of scans.
  pub control: Arc<ControlOcr>,
  /// Models the server downloads at the user's request.
  pub pulls: Arc<models::Pulls>,
}

type Res<T> = Result<T, String>;

// ---------------------------------------------------------------- settings and servers

#[tauri::command]
pub fn settings_get(state: State<AppState>) -> Settings {
  state.store.settings()
}

#[tauri::command]
pub fn settings_save(state: State<AppState>, settings: Settings) -> Res<Settings> {
  for e in &settings.endpoints {
    if !(e.url.starts_with("http://") || e.url.starts_with("https://")) {
      return Err(format!("Адрес сервера «{}» должен начинаться с http:// или https://", e.name));
    }
    if e.context_size < 2048 {
      return Err(format!("У сервера «{}» слишком маленький контекст: нужно хотя бы 2048 токенов (лучше 16 000 и больше)", e.name));
    }
  }
  state.store.save_settings(&settings).map_err(|e| format!("Не удалось сохранить настройки: {e}"))?;
  Ok(settings)
}

#[tauri::command]
pub async fn llm_probe(endpoint: Endpoint) -> ProbeResult {
  llm::probe(&endpoint).await
}

/// calibre, the KFX plugins and Kindle Previewer on this computer. `refresh` asks calibre again instead of the
/// answer from the last few minutes.
#[tauri::command]
pub async fn kindle_status(state: State<'_, AppState>, refresh: bool) -> Res<kindle::KindleStatus> {
  let setting = state.store.settings().calibre_dir;
  tauri::async_runtime::spawn_blocking(move || kindle::status(&setting, refresh)).await.map_err(|e| e.to_string())
}

/// The models on the server of `endpoint` and which of them read pictures.
#[tauri::command]
pub async fn server_models(endpoint: Endpoint) -> Res<models::ServerInfo> {
  models::server_info(&endpoint).await.map_err(|e| e.describe())
}

/// The server of `endpoint` starts downloading `model`; the progress comes as "model-pull" events.
#[tauri::command]
pub fn model_pull(app: AppHandle, state: State<AppState>, endpoint: Endpoint, model: String) -> Res<models::ModelPull> {
  use tauri::Emitter;
  let emit: Emit = Arc::new(move |event, payload| {
    let _ = app.emit(event, payload);
  });
  state.pulls.start(&endpoint, &model, emit)
}

#[tauri::command]
pub fn model_pull_cancel(state: State<AppState>, key: String) -> bool {
  state.pulls.cancel(&key)
}

/// This session's downloads: running and recently finished.
#[tauri::command]
pub fn model_pulls(state: State<AppState>) -> Vec<models::ModelPull> {
  state.pulls.list()
}

// ---------------------------------------------------------------- importing a book

/// The file's name from a path or an Android content:// URI ("…/document/primary%3ADownload%2Fbook.epub").
fn file_name_of(path: &str, format: Format) -> String {
  let decoded = percent_decode(path);
  let last = decoded.rsplit(['/', '\\', ':']).next().unwrap_or("").trim().to_string();
  let ext = format.extension();
  let lower = last.to_lowercase();
  if lower.ends_with(&format!(".{}", ext.rsplit('.').next().unwrap_or(ext))) || (format == Format::Kfx && KFX_EXTS.iter().any(|e| lower.ends_with(e))) {
    last
  } else {
    format!("book.{ext}")
  }
}

/// Names a KFX book comes under (all read by KFX Input).
const KFX_EXTS: [&str; 4] = [".kfx", ".kfx-zip", ".kpf", ".azw8"];

fn percent_decode(s: &str) -> String {
  let bytes = s.as_bytes();
  let mut out = Vec::with_capacity(bytes.len());
  let mut i = 0;
  while i < bytes.len() {
    if bytes[i] == b'%'
      && i + 2 < bytes.len()
      && let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16)
    {
      out.push(b);
      i += 3;
      continue;
    }
    out.push(bytes[i]);
    i += 1;
  }
  String::from_utf8_lossy(&out).into_owned()
}

fn new_id() -> String {
  use std::hash::{BuildHasher, Hasher};
  let mut h = std::collections::hash_map::RandomState::new().build_hasher();
  h.write_u64(now_ms());
  format!("{:x}{:06x}", now_ms(), h.finish() & 0xFF_FFFF)
}

fn env(app: &AppHandle, settings: &Settings) -> Env {
  let pdfium = app.path().resource_dir().ok().map(|d| d.join(if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" })).filter(|p| p.is_file());
  let font_dirs = if settings.font_dir.trim().is_empty() { Vec::new() } else { vec![PathBuf::from(settings.font_dir.trim())] };
  Env { pdfium, font_dirs }
}

fn read_file(app: &AppHandle, path: &str) -> Res<Vec<u8>> {
  let fp = FilePath::from_str(path).unwrap();
  app.fs().read(fp).map_err(|e| format!("Не удалось прочитать файл: {e}"))
}

fn write_file(app: &AppHandle, path: &str, bytes: &[u8]) -> Res<()> {
  let fp = FilePath::from_str(path).unwrap();
  let mut opts = OpenOptions::new();
  opts.write(true).create(true).truncate(true);
  let mut f = app.fs().open(fp, opts).map_err(|e| format!("Не удалось записать файл: {e}"))?;
  f.write_all(bytes).map_err(|e| format!("Не удалось записать файл: {e}"))?;
  f.flush().map_err(|e| format!("Не удалось записать файл: {e}"))
}

fn count_words(units: &[book::Unit]) -> u64 {
  units.iter().map(|u| plain(&u.text).split_whitespace().count() as u64).sum()
}

enum Imported {
  Book(Vec<u8>, book::Parsed),
  Scan(Vec<u8>, ScanSource, Format),
}

/// The pair of languages for a new book: the target from the settings, unless the book is already in it.
fn languages(source: String, settings: &Settings) -> ProjectOptions {
  let mut target = lang::normalize(&settings.target_lang);
  if target == source {
    target = if source == "en" { "ru".into() } else { "en".into() };
  }
  ProjectOptions::new(source, target)
}

/// Placeholders converters put into metadata: "Unknown", a hash for a title.
fn meaningless(s: &str) -> bool {
  let t = s.trim();
  let lower = t.to_lowercase();
  t.is_empty()
    || ["unknown", "untitled", "неизвестен", "неизвестный автор", "без названия", "автор неизвестен"].contains(&lower.as_str())
    || (t.len() >= 16 && t.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
}

fn title_or_file(title: Option<String>, file_name: &str, format: Format) -> String {
  title.filter(|t| !meaningless(t)).unwrap_or_else(|| {
    let ext = format!(".{}", format.extension());
    let lower = file_name.to_lowercase();
    let cut = if format == Format::Kfx { KFX_EXTS.iter().find(|e| lower.ends_with(*e)).map_or(0, |e| e.len()) } else { 0 };
    if cut > 0 { file_name[..file_name.len() - cut].to_string() } else { file_name.strip_suffix(&ext).unwrap_or(file_name).to_string() }
  })
}

fn real_authors(authors: Vec<String>) -> Vec<String> {
  authors.into_iter().filter(|a| !meaningless(a)).collect()
}

#[tauri::command]
pub async fn project_import(app: AppHandle, state: State<'_, AppState>, path: String) -> Res<ProjectSummary> {
  let store = state.store.clone();
  let settings = store.settings();
  let env = env(&app, &settings);
  let app2 = app.clone();
  let path2 = path.clone();
  let calibre_dir = settings.calibre_dir.clone();
  let imported = tauri::async_runtime::spawn_blocking(move || -> Res<Imported> {
    let bytes = read_file(&app2, &path2)?;
    let format = book::detect(&bytes).ok_or("Формат файла не распознан. Поддерживаются EPUB, FB2 (и FB2 в zip), PDF и KFX.")?;
    // KFX: calibre's KFX Input makes an EPUB; the EPUB is translated, and the translation is saved as KFX again.
    let (bytes, mut notes) = if format == Format::Kfx {
      let (epub, mut warnings) = kindle::kfx_to_epub(&calibre_dir, &bytes)?;
      warnings.insert(0, "Книга в формате KFX: Folio переводит её EPUB-версию (calibre, KFX Input), а перевод сохранит снова в KFX (KFX Output).".into());
      (epub, warnings)
    } else {
      (bytes, Vec::new())
    };
    // Pages that are pictures are recognized first; ordinary books are parsed.
    if let Some(scan) = book::scan_info(&bytes, &env) {
      return Ok(Imported::Scan(bytes, scan, format));
    }
    let mut parsed = book::parse(&bytes, &env)?;
    if format == Format::Kfx {
      parsed.format = Format::Kfx;
      notes.append(&mut parsed.warnings);
      parsed.warnings = notes;
    }
    Ok(Imported::Book(bytes, parsed))
  })
  .await
  .map_err(|e| e.to_string())??;
  let (bytes, parsed) = match imported {
    Imported::Book(bytes, parsed) => (bytes, parsed),
    Imported::Scan(bytes, scan, format) => return import_scan(&store, &settings, &path, bytes, scan, format),
  };
  if parsed.units.is_empty() {
    return Err("В книге не найден текст для перевода.".into());
  }
  let sample: String = parsed
    .units
    .iter()
    .filter(|u| u.kind == UnitKind::Paragraph)
    .map(|u| plain(&u.text))
    .take(400)
    .collect::<Vec<_>>()
    .join(" ");
  let detected = lang::detect(&sample);
  let declared = parsed.language.as_deref().map(lang::normalize).filter(|l| !l.is_empty());
  let source_lang = detected.clone().or(declared.clone()).unwrap_or_else(|| "en".into());
  let file_name = file_name_of(&path, parsed.format);
  let title = title_or_file(parsed.title.clone(), &file_name, parsed.format);
  let now = now_ms();
  let meta = ProjectMeta {
    id: new_id(),
    title,
    authors: real_authors(parsed.authors.clone()),
    format: parsed.format,
    file_name,
    created_at: now,
    updated_at: now,
    options: languages(source_lang, &settings),
    status: JobStatus::Idle,
    error: None,
    stages: StageKey::ALL.iter().map(|&key| StageInfo { key, state: StageState::Pending, done: 0, total: 0 }).collect(),
    warnings: parsed.warnings.clone(),
    declared_lang: declared,
    detected_lang: detected,
    units: parsed.units.len() as u32,
    words: count_words(&parsed.units),
    translated: 0,
    scan: None,
    pages: 0,
    waiting: None,
    scan_hash: None,
    structure_hash: None,
  };
  let book = BookUnits { chapters: parsed.chapters, units: parsed.units };
  let work = Work { units: vec![UnitWork::default(); book.units.len()] };
  store.create(&meta, &bytes, &book, &work, &Bible::default()).map_err(|e| format!("Не удалось сохранить книгу: {e}"))?;
  let entry = LogEntry {
    time: now,
    level: "info".into(),
    text: format!(
      "Книга добавлена: {} фрагментов, {} слов, {} глав; {} → {}",
      meta.units,
      meta.words,
      book.chapters.len(),
      lang::name_ru(&meta.options.source_lang),
      lang::name_ru(&meta.options.target_lang)
    ),
  };
  store.log(&meta.id, &entry);
  Ok(ProjectSummary::from(&meta))
}

/// A book whose pages are pictures: no units yet — the job recognizes the pages first.
fn import_scan(store: &Store, settings: &Settings, path: &str, bytes: Vec<u8>, scan: ScanSource, format: Format) -> Res<ProjectSummary> {
  let declared = scan.language.as_deref().map(lang::normalize).filter(|l| !l.is_empty());
  // Checked against the recognized text later; the user can set it before starting.
  let source_lang = declared.clone().unwrap_or_else(|| if lang::normalize(&settings.target_lang) == "en" { "ru".into() } else { "en".into() });
  let file_name = file_name_of(path, format);
  let n = scan.pages;
  let note = match scan.kind {
    ScanKind::PdfImages => format!("Книга — скан: {n} стр. картинками. Сначала страницы распознаются, перевод будет набран поверх страниц."),
    ScanKind::PdfOcrLayer => format!("Скан с готовым слоем распознанного текста ({n} стр.): текст возьмётся из этого слоя, ошибки распознавания исправит модель."),
    ScanKind::EpubImages => format!("EPUB из картинок страниц ({n} стр.): страницы распознаются, а перевод сохранится обычной текстовой книгой EPUB."),
  };
  let now = now_ms();
  let meta = ProjectMeta {
    id: new_id(),
    title: title_or_file(scan.title.clone(), &file_name, format),
    authors: real_authors(scan.authors.clone()),
    format,
    file_name,
    created_at: now,
    updated_at: now,
    options: languages(source_lang, settings),
    status: JobStatus::Idle,
    error: None,
    stages: StageKey::ALL.iter().map(|&key| StageInfo { key, state: StageState::Pending, done: 0, total: 0 }).collect(),
    warnings: vec![note.clone()],
    declared_lang: declared,
    detected_lang: None,
    units: 0,
    words: 0,
    translated: 0,
    scan: Some(scan.kind),
    pages: n,
    waiting: None,
    scan_hash: None,
    structure_hash: None,
  };
  let book = BookUnits { chapters: Vec::new(), units: Vec::new() };
  store.create(&meta, &bytes, &book, &Work::default(), &Bible::default()).map_err(|e| format!("Не удалось сохранить книгу: {e}"))?;
  store.log(&meta.id, &LogEntry { time: now, level: "info".into(), text: format!("Книга добавлена. {note}") });
  Ok(ProjectSummary::from(&meta))
}

// ---------------------------------------------------------------- reading projects

/// The freshest state: the running job's memory, else the files.
fn load_meta(state: &AppState, id: &str) -> Res<ProjectMeta> {
  match state.jobs.ctx(id) {
    Some(ctx) => Ok(ctx.state.lock().unwrap().meta.clone()),
    None => state.store.meta(id),
  }
}

fn load_work(state: &AppState, id: &str, units: usize) -> Res<Work> {
  let mut w = match state.jobs.ctx(id) {
    Some(ctx) => ctx.state.lock().unwrap().work.clone(),
    None => state.store.work(id)?,
  };
  w.units.resize_with(units, UnitWork::default);
  Ok(w)
}

#[tauri::command]
pub fn project_list(state: State<AppState>) -> Vec<ProjectSummary> {
  state
    .store
    .list()
    .into_iter()
    .map(|m| match state.jobs.ctx(&m.id) {
      Some(ctx) => ProjectSummary::from(&ctx.state.lock().unwrap().meta),
      None => ProjectSummary::from(&m),
    })
    .collect()
}

fn view(state: &AppState, id: &str) -> Res<ProjectView> {
  let meta = load_meta(state, id)?;
  let book = state.store.book(id)?;
  let work = load_work(state, id, book.units.len())?;
  let mut chapters: Vec<ChapterInfo> = book
    .chapters
    .iter()
    .enumerate()
    .map(|(i, c)| ChapterInfo { index: i as u32, title: c.title.clone(), units: 0, translated: 0, issues: 0 })
    .collect();
  for (u, w) in book.units.iter().zip(&work.units) {
    if let Some(c) = chapters.get_mut(u.chapter as usize) {
      c.units += 1;
      c.translated += w.text.is_some() as u32;
      c.issues += w.open_issues() as u32;
    }
  }
  Ok(ProjectView {
    summary: ProjectSummary::from(&meta),
    options: meta.options.clone(),
    stages: StageKey::ALL
      .iter()
      .map(|&k| {
        let mut s = meta.stage(k).cloned().unwrap_or(StageInfo { key: k, state: StageState::Pending, done: 0, total: 0 });
        if !meta.enabled(k) && s.state != StageState::Done {
          s.state = StageState::Skipped;
        }
        s
      })
      .collect(),
    chapters,
    warnings: meta.warnings.clone(),
    declared_lang: meta.declared_lang.clone(),
    detected_lang: meta.detected_lang.clone(),
  })
}

#[tauri::command]
pub fn project_get(state: State<AppState>, id: String) -> Res<ProjectView> {
  view(&state, &id)
}

#[tauri::command]
pub fn project_set_options(state: State<AppState>, id: String, options: ProjectOptions) -> Res<ProjectView> {
  let mut options = options;
  options.source_lang = lang::normalize(&options.source_lang);
  options.target_lang = lang::normalize(&options.target_lang);
  options.chunk_tokens = options.chunk_tokens.clamp(300, 4000);
  if options.source_lang == options.target_lang {
    return Err("Язык оригинала и язык перевода совпадают.".into());
  }
  match state.jobs.ctx(&id) {
    Some(ctx) => {
      {
        let mut st = ctx.state.lock().unwrap();
        let old = &st.meta.options;
        if old.source_lang != options.source_lang || old.target_lang != options.target_lang {
          return Err("Языки нельзя менять во время перевода — сначала поставьте паузу.".into());
        }
        st.meta.options = options;
      }
      ctx.save(true);
    }
    None => {
      let mut meta = state.store.meta(&id)?;
      let languages_changed = meta.options.source_lang != options.source_lang || meta.options.target_lang != options.target_lang;
      meta.options = options;
      if languages_changed {
        // What was made for the other language pair no longer fits.
        let started = meta.stages.iter().any(|s| s.done > 0 || s.state == StageState::Done);
        if started {
          meta.warnings.retain(|w| !w.starts_with("Языки изменены"));
          meta.warnings.push("Языки изменены после начала работы: уже переведённое стоит перевести заново («Текст» → «Перевести заново»).".into());
        }
      }
      meta.updated_at = now_ms();
      state.store.save_meta(&meta)?;
    }
  }
  view(&state, &id)
}

#[tauri::command]
pub async fn project_delete(state: State<'_, AppState>, id: String) -> Res<()> {
  if state.jobs.pause(&id) {
    // The job writes its files once more as it stops; the folder goes after that.
    for _ in 0..40 {
      if !state.jobs.is_running(&id) {
        break;
      }
      tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
  }
  state.store.delete(&id).map_err(|e| format!("Не удалось удалить книгу: {e}"))
}

fn unit_view(u: &book::Unit, w: &UnitWork) -> UnitView {
  UnitView {
    id: u.id,
    chapter: u.chapter,
    kind: u.kind,
    source: u.text.clone(),
    translation: w.text.clone(),
    status: w.status,
    issues: w.issues.clone(),
    locked: w.locked,
  }
}

#[tauri::command]
pub fn project_units(state: State<AppState>, id: String, chapter: u32) -> Res<Vec<UnitView>> {
  let book = state.store.book(&id)?;
  let work = load_work(&state, &id, book.units.len())?;
  Ok(book.units.iter().zip(&work.units).filter(|(u, _)| u.chapter == chapter).map(|(u, w)| unit_view(u, w)).collect())
}

/// Changes units in the running job's memory or in the files.
fn edit_work<T>(state: &AppState, id: &str, f: impl FnOnce(&mut Work) -> T) -> Res<T> {
  if let Some(ctx) = state.jobs.ctx(id) {
    let r = ctx.with_work(f);
    ctx.save(true);
    return Ok(r);
  }
  let book = state.store.book(id)?;
  let mut work = state.store.work(id)?;
  work.units.resize_with(book.units.len(), UnitWork::default);
  let r = f(&mut work);
  state.store.save_work(id, &work)?;
  let mut meta = state.store.meta(id)?;
  meta.translated = work.units.iter().filter(|u| u.text.is_some()).count() as u32;
  meta.updated_at = now_ms();
  if meta.status == JobStatus::Done {
    // Something changed after the end: the stages will look at it again on the next run.
    meta.status = JobStatus::Paused;
  }
  state.store.save_meta(&meta)?;
  Ok(r)
}

#[tauri::command]
pub fn unit_save(state: State<AppState>, id: String, unit_id: u32, translation: Option<String>, locked: bool) -> Res<UnitView> {
  let book = state.store.book(&id)?;
  let unit = book.units.get(unit_id as usize).ok_or("Фрагмент не найден")?.clone();
  if let Some(t) = &translation
    && let Err(e) = tagged::check(&unit.text, t)
  {
    return Err(format!("Разметка повреждена: {e}. Теги вида <i1>…</i1> должны остаться как в оригинале."));
  }
  let w = edit_work(&state, &id, |work| {
    let w = &mut work.units[unit_id as usize];
    let was_locked = w.locked;
    if let Some(t) = translation {
      w.text = Some(tagged::collapse_space(t.trim()));
    }
    if locked {
      w.status = UnitStatus::Edited;
    } else if was_locked || w.status == UnitStatus::Edited {
      // Back into the pipeline: the next run reviews and edits this text like any other.
      w.status = if w.text.is_some() { UnitStatus::Draft } else { UnitStatus::Pending };
      w.reviewed = false;
      w.polished = false;
      w.checked = false;
    }
    w.locked = locked;
    w.clone()
  })?;
  if !locked && !state.jobs.is_running(&id) {
    let mut meta = state.store.meta(&id)?;
    if meta.status == JobStatus::Done {
      meta.status = JobStatus::Paused;
      state.store.save_meta(&meta)?;
    }
  }
  Ok(unit_view(&unit, &w))
}

#[tauri::command]
pub fn units_redo(state: State<AppState>, id: String, unit_ids: Vec<u32>) -> Res<()> {
  edit_work(&state, &id, |work| {
    for uid in unit_ids {
      if let Some(w) = work.units.get_mut(uid as usize) {
        w.reset();
      }
    }
  })?;
  if !state.jobs.is_running(&id) {
    let mut meta = state.store.meta(&id)?;
    for s in meta.stages.iter_mut() {
      if matches!(s.key, StageKey::Translate | StageKey::Review | StageKey::Polish | StageKey::Final) && s.state == StageState::Done {
        s.state = StageState::Pending;
      }
    }
    if meta.status == JobStatus::Done {
      meta.status = JobStatus::Paused;
    }
    state.store.save_meta(&meta)?;
  }
  Ok(())
}

#[tauri::command]
pub fn bible_get(state: State<AppState>, id: String) -> Res<Bible> {
  match state.jobs.ctx(&id) {
    Some(ctx) => Ok(ctx.state.lock().unwrap().bible.clone()),
    None => Ok(state.store.bible(&id).unwrap_or_default()),
  }
}

#[tauri::command]
pub fn bible_save(state: State<AppState>, id: String, bible: Bible) -> Res<Bible> {
  let mut bible = bible;
  for (i, g) in bible.glossary.iter_mut().enumerate() {
    if g.id.trim().is_empty() {
      g.id = format!("u{}-{i}", now_ms());
    }
    g.source = g.source.trim().to_string();
    g.target = g.target.trim().to_string();
  }
  bible.glossary.retain(|g| !g.source.is_empty());
  match state.jobs.ctx(&id) {
    Some(ctx) => {
      ctx.with_bible(|b| {
        // The interface doesn't know the analysis notes: they stay.
        let narrator = std::mem::take(&mut b.narrator);
        *b = bible.clone();
        if b.narrator.is_empty() {
          b.narrator = narrator;
        }
      });
      ctx.save(true);
    }
    None => {
      if bible.narrator.is_empty() {
        bible.narrator = state.store.bible(&id).map(|b| b.narrator).unwrap_or_default();
      }
      state.store.save_bible(&id, &bible).map_err(|e| format!("Не удалось сохранить глоссарий: {e}"))?
    }
  }
  Ok(bible)
}

// ---------------------------------------------------------------- the job

#[tauri::command]
pub fn job_start(app: AppHandle, state: State<AppState>, id: String) -> Res<()> {
  let deps = JobDeps { env: env(&app, &state.store.settings()), control: state.control.clone() };
  state.jobs.start(app, state.store.clone(), id, deps)
}

#[tauri::command]
pub fn job_pause(state: State<AppState>, id: String) {
  state.jobs.pause(&id);
}

#[tauri::command]
pub fn project_log(state: State<AppState>, id: String) -> Vec<LogEntry> {
  state.store.read_log(&id, 300)
}

// ---------------------------------------------------------------- export

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
  path: String,
  warnings: Vec<String>,
  untranslated: u32,
}

/// Saves the translation. `format`: "kfx" — a Kindle KFX (calibre's KFX Output); "native" — the book's own file
/// (for a KFX book, its EPUB); none — the format the book came in (KFX for a KFX book).
#[tauri::command]
pub async fn project_export(app: AppHandle, state: State<'_, AppState>, id: String, path: String, format: Option<String>) -> Res<ExportResult> {
  let store = state.store.clone();
  let meta = load_meta(&state, &id)?;
  let book_units = store.book(&id)?;
  let work = load_work(&state, &id, book_units.units.len())?;
  let source = store.source(&id)?;
  let settings = store.settings();
  let env = env(&app, &settings);
  let want_kfx = match format.as_deref() {
    Some("kfx") => true,
    Some("native") | Some("") => false,
    Some(other) => return Err(format!("Неизвестный формат сохранения: {other}")),
    None => meta.format == Format::Kfx,
  };
  let calibre_dir = settings.calibre_dir.clone();
  let translations: HashMap<u32, String> =
    work.units.iter().enumerate().filter_map(|(i, w)| w.text.clone().map(|t| (i as u32, t))).collect();
  let untranslated = (book_units.units.len() - translations.len()) as u32;
  if meta.scan.is_some() && meta.scan_hash.is_none() {
    return Err("Страницы ещё не распознаны: сначала запустите перевод — он начнётся с распознавания.".into());
  }
  let app2 = app.clone();
  let path2 = path.clone();
  let store2 = store.clone();
  let id2 = id.clone();
  let warnings = tauri::async_runtime::spawn_blocking(move || -> Res<Vec<String>> {
    let opts = WriteOptions { translations: &translations, source_lang: &meta.options.source_lang, target_lang: &meta.options.target_lang };
    let written = match meta.scan {
      Some(kind) => write_scan_book(&store2, &id2, kind, &source, &book_units, &opts, &meta, &env),
      None => book::write(&source, &opts, &env),
    }
    .map_err(|e| format!("Не удалось собрать книгу: {e}"))?;
    if !want_kfx {
      write_file(&app2, &path2, &written.bytes)?;
      return Ok(written.warnings);
    }
    // KFX is made from the written book: EPUB as it is, FB2 through calibre's EPUB.
    let written_format = book::detect(&written.bytes).unwrap_or(Format::Epub);
    let (kfx, kfx_warnings) = kindle::book_to_kfx(&calibre_dir, &written.bytes, written_format)?;
    write_file(&app2, &path2, &kfx)?;
    Ok(written.warnings.into_iter().chain(kfx_warnings).collect())
  })
  .await
  .map_err(|e| e.to_string())??;
  if let Some(ctx) = state.jobs.ctx(&id) {
    ctx.log("info", format!("Перевод сохранён: {path}"));
  } else {
    store.log(&id, &LogEntry { time: now_ms(), level: "info".into(), text: format!("Перевод сохранён: {path}") });
  }
  Ok(ExportResult { path, warnings, untranslated })
}

/// A scan written back: a PDF keeps its page pictures with the translation set over them; an EPUB of pictures
/// becomes a text EPUB with the illustrations cut out of the pages.
#[allow(clippy::too_many_arguments)]
fn write_scan_book(
  store: &Store,
  id: &str,
  kind: ScanKind,
  source: &[u8],
  book: &BookUnits,
  opts: &WriteOptions,
  meta: &ProjectMeta,
  env: &Env,
) -> Res<book::Written> {
  let pages = store.ocr(id);
  let (built_chapters, built, mut map) = scan::build_units(&pages);
  // The units were made from these pages; the book's title (a Meta unit) comes last.
  let title_unit = book.units.iter().rposition(|u| u.kind == UnitKind::Meta && u.id as usize >= built.len());
  let body = title_unit.unwrap_or(book.units.len());
  if built.len() != body || built.iter().zip(&book.units).any(|(a, b)| a.text != b.text) {
    return Err("страницы изменились после того, как из них собраны фрагменты — продолжите перевод, чтобы обновить их, и сохраните снова".into());
  }
  // The same units (texts and ids), with the kinds and chapters the pages give today — a book recognized before
  // printed tables of contents were told apart gets them too.
  let last_chapter = built_chapters.len().saturating_sub(1) as u32;
  let units: Vec<book::Unit> = built
    .into_iter()
    .chain(book.units[body..].iter().cloned().map(|mut u| {
      u.chapter = last_chapter;
      u
    }))
    .collect();
  let book = BookUnits { chapters: built_chapters, units };
  map.resize(book.units.len(), Vec::new());
  match kind {
    ScanKind::PdfImages | ScanKind::PdfOcrLayer => book::pdf::write_scan(source, &pages, &book.units, &map, opts, env),
    ScanKind::EpubImages => {
      let pictures = pictures_of(store, id, kind, source, &pages, &map, &book.units, env);
      let title = title_unit
        .and_then(|i| opts.translations.get(&(i as u32)))
        .map(|t| tagged::plain(t).trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| meta.title.clone());
      let text_book = TextBook {
        title,
        authors: meta.authors.clone(),
        language: meta.options.target_lang.clone(),
        chapters: &book.chapters,
        units: &book.units,
        translations: opts.translations,
        pictures,
      };
      book::epub::write_text_book(source, &text_book)
    }
  }
}

/// Illustrations of a scan cut out of its page pictures, each placed after the unit that comes before it.
#[allow(clippy::too_many_arguments)]
fn pictures_of(
  store: &Store,
  id: &str,
  kind: ScanKind,
  source: &[u8],
  pages: &[ScanPage],
  map: &scan::UnitBlocks,
  units: &[book::Unit],
  env: &Env,
) -> Vec<Picture> {
  let position = |page: u32, block: u32| -> (u32, usize) {
    let k = pages.iter().find(|p| p.index == page).and_then(|p| p.blocks.iter().position(|b| b.id == block)).unwrap_or(0);
    (page, k)
  };
  let starts: Vec<(u32, usize)> = map.iter().map(|blocks| blocks.first().map(|&(p, b)| position(p, b)).unwrap_or((u32::MAX, 0))).collect();
  let mut out = Vec::new();
  for page in pages {
    for (k, b) in page.blocks.iter().enumerate() {
      let [x0, y0, x1, y1] = b.bbox;
      if b.kind != BlockKind::Picture || x1 - x0 < 40.0 || y1 - y0 < 40.0 {
        continue;
      }
      let Ok(img) = ocr::page_image(store, id, kind, source, env, page.index) else { continue };
      let Ok(decoded) = image::load_from_memory(&img.bytes) else { continue };
      let (sx, sy) = (decoded.width() as f32 / page.width.max(1) as f32, decoded.height() as f32 / page.height.max(1) as f32);
      let x = (x0 * sx).max(0.0) as u32;
      let y = (y0 * sy).max(0.0) as u32;
      let w = ((x1 * sx) as u32).min(decoded.width()).saturating_sub(x);
      let h = ((y1 * sy) as u32).min(decoded.height()).saturating_sub(y);
      if w < 20 || h < 20 {
        continue;
      }
      let rgb = decoded.crop_imm(x, y, w, h).to_rgb8();
      let mut bytes = Vec::new();
      if image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 88).encode_image(&rgb).is_err() {
        continue;
      }
      let here = (page.index, k);
      let after = starts.iter().enumerate().filter(|(_, s)| **s < here).map(|(i, _)| i as u32).max();
      let chapter = after.map(|u| units[u as usize].chapter).unwrap_or(0);
      out.push(Picture { chapter, after_unit: after, bytes, mime: "image/jpeg".into(), width: rgb.width(), height: rgb.height() });
    }
  }
  out
}

// ---------------------------------------------------------------- scans: checking the pages

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanPageInfo {
  index: u32,
  status: PageStatus,
  blocks: u32,
  flagged: u32,
}

fn not_while_running(state: &AppState, id: &str) -> Res<()> {
  if state.jobs.is_running(id) {
    return Err("Сейчас идёт работа над книгой — поставьте паузу, чтобы править страницы.".into());
  }
  Ok(())
}

fn page_mut(pages: &mut [ScanPage], page: u32) -> Res<&mut ScanPage> {
  pages.iter_mut().find(|p| p.index == page).ok_or_else(|| "Страница не найдена".to_string())
}

/// After an edit of the pages: units rebuilt (if they were built already), the job's later stages look at the
/// changed units again.
fn pages_changed(store: &Store, id: &str, pages: &[ScanPage]) -> Res<()> {
  store.save_ocr(id, pages)?;
  let mut meta = store.meta(id)?;
  if meta.scan_hash.is_some() {
    let old = store.book(id)?;
    let old_work = store.work(id)?;
    let r = ocr::rebuild(pages, &meta.title, &old, &old_work);
    store.save_book(id, &r.book)?;
    store.save_work(id, &r.work)?;
    if r.chapters_changed {
      let mut bible = store.bible(id).unwrap_or_default();
      bible.chapter_summaries.clear();
      store.save_bible(id, &bible)?;
    }
    meta.units = r.book.units.len() as u32;
    meta.words = count_words(&r.book.units);
    meta.translated = r.work.units.iter().filter(|u| u.text.is_some()).count() as u32;
    meta.scan_hash = Some(ocr::fingerprint(pages));
    if r.changed > 0 {
      for s in meta.stages.iter_mut() {
        if s.key != StageKey::Ocr && s.state == StageState::Done {
          s.state = StageState::Pending;
        }
      }
    }
  }
  if meta.status == JobStatus::Done {
    meta.status = JobStatus::Paused;
  }
  meta.updated_at = now_ms();
  store.save_meta(&meta)
}

#[tauri::command]
pub fn scan_pages(state: State<AppState>, id: String) -> Res<Vec<ScanPageInfo>> {
  let meta = state.store.meta(&id)?;
  let pages = state.store.ocr(&id);
  // Before recognition every page is waiting.
  let infos = (0..meta.pages)
    .map(|i| match pages.iter().find(|p| p.index == i) {
      Some(p) => ScanPageInfo {
        index: i,
        status: p.status,
        blocks: p.blocks.len() as u32,
        flagged: p.blocks.iter().filter(|b| !b.edited && b.flags.iter().any(|f| !f.starts_with("Исправлено"))).count() as u32,
      },
      None => ScanPageInfo { index: i, status: PageStatus::Pending, blocks: 0, flagged: 0 },
    })
    .collect();
  Ok(infos)
}

#[tauri::command]
pub fn scan_page(state: State<AppState>, id: String, page: u32) -> Res<ScanPage> {
  let meta = state.store.meta(&id)?;
  if page >= meta.pages {
    return Err("Страница не найдена".into());
  }
  Ok(state.store.ocr(&id).into_iter().find(|p| p.index == page).unwrap_or(ScanPage { index: page, ..Default::default() }))
}

/// The page's picture (rendered or taken from the book on first use, then kept).
#[tauri::command]
pub async fn scan_page_image(app: AppHandle, state: State<'_, AppState>, id: String, page: u32) -> Res<tauri::ipc::Response> {
  let store = state.store.clone();
  let meta = store.meta(&id)?;
  let kind = meta.scan.ok_or("Это не скан")?;
  let env = env(&app, &store.settings());
  let bytes = tauri::async_runtime::spawn_blocking(move || -> Res<Vec<u8>> {
    if let Some((bytes, _)) = store.page_image(&id, page) {
      return Ok(bytes);
    }
    let source = store.source(&id)?;
    Ok(ocr::page_image(&store, &id, kind, &source, &env, page)?.bytes)
  })
  .await
  .map_err(|e| e.to_string())??;
  Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn scan_block_save(state: State<AppState>, id: String, page: u32, block: u32, text: String, kind: BlockKind) -> Res<ScanPage> {
  not_while_running(&state, &id)?;
  let mut pages = state.store.ocr(&id);
  let p = page_mut(&mut pages, page)?;
  let b = p.blocks.iter_mut().find(|b| b.id == block).ok_or("Блок не найден")?;
  // The user's text is the source now: tags only need to be well formed.
  b.text = tagged::render(&tagged::tokenize(&tagged::collapse_space(text.trim())));
  b.kind = kind;
  b.edited = true;
  let result = p.clone();
  pages_changed(&state.store, &id, &pages)?;
  Ok(result)
}

#[tauri::command]
pub fn scan_page_check(state: State<AppState>, id: String, page: u32, checked: bool) -> Res<ScanPage> {
  not_while_running(&state, &id)?;
  let mut pages = state.store.ocr(&id);
  let p = page_mut(&mut pages, page)?;
  if checked {
    p.status = PageStatus::Checked;
  } else if p.status == PageStatus::Checked {
    p.status = PageStatus::Corrected;
  }
  let result = p.clone();
  state.store.save_ocr(&id, &pages)?;
  Ok(result)
}

/// The page is read again on the next run (the user's edits on it are lost).
#[tauri::command]
pub fn scan_page_redo(state: State<AppState>, id: String, page: u32) -> Res<()> {
  not_while_running(&state, &id)?;
  let mut pages = state.store.ocr(&id);
  let p = page_mut(&mut pages, page)?;
  *p = ScanPage { index: page, ..Default::default() };
  pages_changed(&state.store, &id, &pages)?;
  let mut meta = state.store.meta(&id)?;
  if let Some(s) = meta.stages.iter_mut().find(|s| s.key == StageKey::Ocr) {
    s.state = StageState::Pending;
  }
  if matches!(meta.status, JobStatus::Done | JobStatus::Waiting) {
    meta.status = JobStatus::Paused;
    meta.waiting = None;
  }
  state.store.save_meta(&meta)
}

// ---------------------------------------------------------------- the control OCR in this window

#[tauri::command]
pub fn ocr_control_ready(state: State<AppState>, langs: Vec<String>) {
  state.control.ready(langs);
}

#[tauri::command]
pub fn ocr_control_result(state: State<AppState>, request_id: u64, result: Option<ControlResult>, error: Option<String>) {
  if let Some(e) = error {
    log::warn!("control OCR {request_id}: {e}");
  }
  state.control.answer(request_id, result);
}

/// Opens the folder with the file selected (desktop).
#[tauri::command]
pub fn reveal_path(path: String) -> Res<()> {
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    // Explorer reads its own command line: the path must be quoted after "/select,", not the whole argument.
    std::process::Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn().map_err(|e| e.to_string())?;
    Ok(())
  }
  #[cfg(all(not(windows), not(target_os = "android")))]
  {
    let dir = std::path::Path::new(&path).parent().unwrap_or(std::path::Path::new("/")).to_path_buf();
    std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(dir).spawn().map_err(|e| e.to_string())?;
    Ok(())
  }
  #[cfg(target_os = "android")]
  {
    let _ = path;
    Err("На Android папку открывает приложение «Файлы».".into())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn placeholder_metadata_is_ignored() {
    assert!(meaningless("be01772dbc4331f6e90f54304f212fa9"));
    assert!(meaningless("Unknown"));
    assert!(!meaningless("The Quiet Coast"));
    assert_eq!(title_or_file(Some("Unknown".into()), "Coast.epub", Format::Epub), "Coast");
    assert_eq!(real_authors(vec!["Unknown".into(), "A. Writer".into()]), vec!["A. Writer".to_string()]);
  }

  #[test]
  fn names_from_paths_and_uris() {
    assert_eq!(file_name_of(r"C:\Books\Моя книга.epub", Format::Epub), "Моя книга.epub");
    assert_eq!(file_name_of("content://com.android.providers.downloads.documents/document/primary%3ADownload%2Fnovel.fb2", Format::Fb2), "novel.fb2");
    assert_eq!(file_name_of("content://x/document/12345", Format::Pdf), "book.pdf");
    assert_eq!(file_name_of("/sdcard/a.fb2.zip", Format::Fb2Zip), "a.fb2.zip");
    assert_eq!(file_name_of(r"D:\Kindle\Novel.kpf", Format::Kfx), "Novel.kpf");
    assert_eq!(title_or_file(None, "Novel.kfx-zip", Format::Kfx), "Novel");
  }
}

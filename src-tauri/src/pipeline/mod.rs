//! The translation job: stages run one after another (one model loaded at a time on the server), each stage
//! finds its own remaining work from the saved state, so a job can be paused, closed and resumed at any point
//! and loses at most the request that was in flight.
//!
//!   analysis  — read the book chapter by chapter: summaries, characters, places, terms, the narrator
//!   glossary  — renderings of names and terms, the synopsis, the style guide (optional pause for the user)
//!   translate — chunk by chunk with the book's context, the previous text and automatic checks
//!   review    — a second model (or pass) compares source and translation; problems are fixed
//!   polish    — literary editing of the translation against the original
//!   final     — consistency of names and terms across the book, last automatic checks

mod analysis;
pub mod checks;
#[cfg(test)]
mod e2e;
mod prompts;
mod stages;
pub mod text;

use crate::book::{Unit, UnitKind};
use crate::llm::{self, Endpoint, LlmError, Reply, Request, Stream};
use crate::project::*;
use crate::store::Store;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Sends an event to the interface ("job-progress", "job-log", "project-changed").
pub type Emit = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

/// Why a job stopped before the end.
#[derive(Debug, Clone)]
pub enum Stop {
  /// The user pressed "Пауза" (or another worker failed and the rest were stopped).
  Cancelled,
  Fatal(String),
}

pub type Res<T> = Result<T, Stop>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
  Translator,
  Reviewer,
  Editor,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct JobProgress {
  project_id: String,
  status: JobStatus,
  stage: Option<StageKey>,
  done: u32,
  total: u32,
  progress: f64,
  message: String,
  tokens_per_sec: Option<f64>,
  eta_sec: Option<f64>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct JobLog {
  project_id: String,
  entry: LogEntry,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProjectChanged {
  pub project_id: String,
}

/// What the job keeps in memory and writes back as it goes.
pub struct State {
  pub meta: ProjectMeta,
  pub work: Work,
  pub bible: Bible,
  work_dirty: bool,
  bible_dirty: bool,
  last_save: Instant,
}

struct Speed {
  /// (when, answer tokens) of recent answers.
  recent: VecDeque<(Instant, u32)>,
  live: Option<f64>,
  started: Instant,
  progress_at_start: f64,
  last_emit: Instant,
  message: String,
}

pub struct Ctx {
  emit: Emit,
  pub store: Arc<Store>,
  pub id: String,
  pub stop: Arc<AtomicBool>,
  fatal: Mutex<Option<String>>,
  pub book: Vec<Unit>,
  pub chapter_titles: Vec<String>,
  pub state: Mutex<State>,
  endpoints: HashMap<Role, Endpoint>,
  /// Requests in flight per endpoint stay within its parallel slots.
  slots: HashMap<String, Arc<tokio::sync::Semaphore>>,
  speed: Mutex<Speed>,
}

impl Ctx {
  pub fn endpoint(&self, role: Role) -> &Endpoint {
    &self.endpoints[&role]
  }

  pub fn stopped(&self) -> bool {
    self.stop.load(Ordering::Relaxed)
  }

  pub fn check_stop(&self) -> Res<()> {
    if self.stopped() { Err(self.stop_reason()) } else { Ok(()) }
  }

  fn stop_reason(&self) -> Stop {
    match self.fatal.lock().unwrap().clone() {
      Some(msg) => Stop::Fatal(msg),
      None => Stop::Cancelled,
    }
  }

  pub fn opts(&self) -> ProjectOptions {
    self.state.lock().unwrap().meta.options.clone()
  }

  pub fn log(&self, level: &str, text: impl Into<String>) {
    let entry = LogEntry { time: now_ms(), level: level.into(), text: text.into() };
    log::info!("[{}] {}", self.id, entry.text);
    self.store.log(&self.id, &entry);
    self.send("job-log", JobLog { project_id: self.id.clone(), entry });
  }

  fn send<T: Serialize>(&self, event: &str, payload: T) {
    if let Ok(v) = serde_json::to_value(payload) {
      (self.emit)(event, v);
    }
  }

  /// Sends a request to the model of the role: waits for a free slot, retries when the server is
  /// unreachable for a while (the other device may sleep or reboot), gives up with a clear message.
  pub async fn ask(&self, role: Role, req: &Request) -> Result<Reply, AskError> {
    let ep = self.endpoint(role);
    let permit = self.slots[&ep.id].clone().acquire_owned().await.map_err(|_| AskError::Stop(Stop::Cancelled))?;
    let mut attempt = 0u32;
    let started = Instant::now();
    loop {
      if self.stopped() {
        return Err(AskError::Stop(self.stop_reason()));
      }
      let req_started = Instant::now();
      let on_tokens = |n: u32| {
        let secs = req_started.elapsed().as_secs_f64();
        if secs > 2.0 {
          let mut sp = self.speed.lock().unwrap();
          sp.live = Some(n as f64 / secs);
        }
        self.emit_progress(false);
      };
      let live = Stream { cancel: &self.stop, on_tokens: &on_tokens };
      match llm::chat(ep, req, &live).await {
        Ok(reply) => {
          drop(permit);
          log::info!(
            "[{}] {:?}: {} answer tokens in {:.1} s (prompt {:?})",
            self.id,
            role,
            reply.output_tokens,
            reply.seconds,
            reply.prompt_tokens
          );
          let mut sp = self.speed.lock().unwrap();
          sp.recent.push_back((Instant::now(), reply.output_tokens));
          while sp.recent.len() > 50 {
            sp.recent.pop_front();
          }
          return Ok(reply);
        }
        Err(LlmError::Cancelled) => return Err(AskError::Stop(self.stop_reason())),
        Err(LlmError::Runaway(why)) => return Err(AskError::Runaway(why)),
        Err(e) => {
          attempt += 1;
          let waited = started.elapsed();
          // Unreachable server: keep trying for ~10 minutes; an error the server reports: a few tries.
          let give_up = if e.retryable() { waited > Duration::from_secs(600) } else { attempt >= 3 };
          if give_up {
            let msg = format!("{} ({}: {})", e.describe(), ep.name, ep.url);
            return Err(AskError::Stop(Stop::Fatal(msg)));
          }
          let pause = Duration::from_secs(match attempt {
            1 => 5,
            2 => 15,
            3 => 30,
            _ => 60,
          });
          self.log("warn", format!("{} — повтор через {} с", e.describe(), pause.as_secs()));
          self.message(format!("Жду сервер модели… ({})", e.describe()));
          let until = Instant::now() + pause;
          while Instant::now() < until {
            if self.stopped() {
              return Err(AskError::Stop(self.stop_reason()));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
          }
        }
      }
    }
  }

  // ------------------------------------------------------------ stages and progress

  pub fn stage_begin(&self, key: StageKey, total: u32, done: u32) {
    {
      let mut st = self.state.lock().unwrap();
      let s = st.meta.stage_mut(key);
      s.state = StageState::Running;
      s.total = total;
      s.done = done.min(total);
    }
    self.save(true);
    self.emit_progress(true);
  }

  pub fn stage_advance(&self, key: StageKey, n: u32) {
    {
      let mut st = self.state.lock().unwrap();
      let s = st.meta.stage_mut(key);
      s.done = (s.done + n).min(s.total);
    }
    self.emit_progress(false);
  }

  pub fn stage_end(&self, key: StageKey, state: StageState) {
    {
      let mut st = self.state.lock().unwrap();
      let s = st.meta.stage_mut(key);
      s.state = state;
      if state == StageState::Done {
        s.done = s.total;
      }
    }
    self.save(true);
    self.emit_progress(true);
  }

  pub fn message(&self, text: impl Into<String>) {
    self.speed.lock().unwrap().message = text.into();
    self.emit_progress(true);
  }

  pub fn emit_progress(&self, force: bool) {
    let (status, stage, done, total, progress) = {
      let st = self.state.lock().unwrap();
      let stage = st.meta.current_stage();
      let (done, total) = stage.and_then(|k| st.meta.stage(k)).map(|s| (s.done, s.total)).unwrap_or((0, 0));
      (st.meta.status, stage, done, total, st.meta.progress())
    };
    let mut sp = self.speed.lock().unwrap();
    if !force && sp.last_emit.elapsed() < Duration::from_millis(700) {
      return;
    }
    sp.last_emit = Instant::now();
    // Answer tokens per second over the last minutes, or the live rate of the answer being written.
    let window = Duration::from_secs(180);
    let now = Instant::now();
    let recent: Vec<&(Instant, u32)> = sp.recent.iter().filter(|(t, _)| now.duration_since(*t) < window).collect();
    let tokens_per_sec = if recent.len() >= 2 {
      let span = now.duration_since(recent[0].0).as_secs_f64().max(1.0);
      Some(recent.iter().skip(1).map(|(_, n)| *n as f64).sum::<f64>() / span)
    } else {
      sp.live
    };
    let gained = progress - sp.progress_at_start;
    let elapsed = sp.started.elapsed().as_secs_f64();
    let eta_sec = (gained > 0.002 && elapsed > 30.0).then(|| elapsed / gained * (1.0 - progress));
    let message = sp.message.clone();
    drop(sp);
    self.send(
      "job-progress",
      JobProgress {
        project_id: self.id.clone(),
        status,
        stage,
        done,
        total,
        progress,
        message,
        tokens_per_sec: tokens_per_sec.map(|v| (v * 10.0).round() / 10.0),
        eta_sec,
      },
    );
  }

  // ------------------------------------------------------------ saving

  pub fn with_work<T>(&self, f: impl FnOnce(&mut Work) -> T) -> T {
    let mut st = self.state.lock().unwrap();
    st.work_dirty = true;
    f(&mut st.work)
  }

  pub fn with_bible<T>(&self, f: impl FnOnce(&mut Bible) -> T) -> T {
    let mut st = self.state.lock().unwrap();
    st.bible_dirty = true;
    f(&mut st.bible)
  }

  /// Writes what changed; without `force` at most every few seconds.
  pub fn save(&self, force: bool) {
    let (meta, work, bible) = {
      let mut st = self.state.lock().unwrap();
      if !force && st.last_save.elapsed() < Duration::from_secs(4) {
        return;
      }
      st.last_save = Instant::now();
      st.meta.updated_at = now_ms();
      st.meta.translated = st.work.units.iter().filter(|u| u.text.is_some()).count() as u32;
      let work = st.work_dirty.then(|| st.work.clone());
      let bible = st.bible_dirty.then(|| st.bible.clone());
      st.work_dirty = false;
      st.bible_dirty = false;
      (st.meta.clone(), work, bible)
    };
    let mut changed = false;
    if let Some(w) = work {
      changed = true;
      if let Err(e) = self.store.save_work(&self.id, &w) {
        self.log("error", format!("Не удалось сохранить перевод: {e}"));
      }
    }
    if let Some(b) = bible {
      changed = true;
      if let Err(e) = self.store.save_bible(&self.id, &b) {
        self.log("error", format!("Не удалось сохранить глоссарий: {e}"));
      }
    }
    if let Err(e) = self.store.save_meta(&meta) {
      self.log("error", format!("Не удалось сохранить проект: {e}"));
    }
    if changed {
      self.send("project-changed", ProjectChanged { project_id: self.id.clone() });
    }
  }

  // ------------------------------------------------------------ parallel work

  /// Runs `f` over the items with up to `n` at once. The first failure stops the rest.
  pub async fn parallel<T, F, Fut>(self: &Arc<Self>, items: Vec<T>, n: usize, f: F) -> Res<()>
  where
    T: Send + 'static,
    F: Fn(Arc<Ctx>, T) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Res<()>> + Send + 'static,
  {
    let f = Arc::new(f);
    let mut set = tokio::task::JoinSet::new();
    let mut items = items.into_iter();
    let mut failure: Option<Stop> = None;
    loop {
      while set.len() < n.max(1) && failure.is_none() && !self.stopped() {
        let Some(item) = items.next() else { break };
        let (ctx, f) = (self.clone(), f.clone());
        set.spawn(async move { f(ctx, item).await });
      }
      match set.join_next().await {
        None => break,
        Some(Ok(Ok(()))) => {}
        Some(Ok(Err(e))) => {
          if failure.is_none() {
            if let Stop::Fatal(msg) = &e {
              self.fail(msg.clone());
            }
            failure = Some(e);
          }
        }
        Some(Err(e)) => {
          let msg = format!("внутренняя ошибка: {e}");
          self.fail(msg.clone());
          failure.get_or_insert(Stop::Fatal(msg));
        }
      }
    }
    match failure {
      Some(e) => Err(e),
      None => self.check_stop(),
    }
  }

  /// Stops all workers with this reason.
  pub fn fail(&self, msg: String) {
    self.fatal.lock().unwrap().get_or_insert(msg);
    self.stop.store(true, Ordering::SeqCst);
  }
}

#[derive(Debug)]
pub enum AskError {
  Stop(Stop),
  /// The model ran away (looping or far too long): retry differently.
  Runaway(String),
}

// ---------------------------------------------------------------- the job

/// Which endpoint does what: the book's own choice, then the settings, then the first endpoint.
fn resolve_endpoints(settings: &Settings, opts: &ProjectOptions) -> Result<HashMap<Role, Endpoint>, String> {
  let first = settings.endpoints.first().ok_or("Не настроен сервер модели: добавьте его в «Настройках».")?;
  let pick = |own: &Option<String>, global: &Option<String>, fallback: &Endpoint| -> Endpoint {
    own
      .as_ref()
      .or(global.as_ref())
      .and_then(|id| settings.endpoints.iter().find(|e| &e.id == id))
      .unwrap_or(fallback)
      .clone()
  };
  let translator = pick(&opts.translator, &settings.translator, first);
  let reviewer = pick(&opts.reviewer, &settings.reviewer, &translator);
  let editor = pick(&opts.editor, &settings.editor, &translator);
  for ep in [&translator, &reviewer, &editor] {
    if ep.model.trim().is_empty() {
      return Err(format!("У сервера «{}» не выбрана модель.", ep.name));
    }
    if !(ep.url.starts_with("http://") || ep.url.starts_with("https://")) {
      return Err(format!("У сервера «{}» неверный адрес: {}", ep.name, ep.url));
    }
  }
  Ok(HashMap::from([(Role::Translator, translator), (Role::Reviewer, reviewer), (Role::Editor, editor)]))
}

/// Jobs running now, by project id. Edits the user makes while a job runs go into the job's own state
/// (it would overwrite the files with its copy otherwise).
#[derive(Default)]
pub struct Jobs {
  running: Mutex<HashMap<String, Arc<Ctx>>>,
}

impl Jobs {
  pub fn is_running(&self, id: &str) -> bool {
    self.running.lock().unwrap().contains_key(id)
  }

  pub fn ctx(&self, id: &str) -> Option<Arc<Ctx>> {
    self.running.lock().unwrap().get(id).cloned()
  }

  pub fn pause(&self, id: &str) -> bool {
    match self.ctx(id) {
      Some(ctx) => {
        ctx.stop.store(true, Ordering::SeqCst);
        ctx.message("Останавливаю…");
        true
      }
      None => false,
    }
  }

  /// The app is closing: everything in memory goes to disk, the jobs stop.
  pub fn stop_all(&self) {
    let all: Vec<Arc<Ctx>> = self.running.lock().unwrap().values().cloned().collect();
    for ctx in all {
      ctx.stop.store(true, Ordering::SeqCst);
      {
        let mut st = ctx.state.lock().unwrap();
        st.meta.status = JobStatus::Paused;
      }
      ctx.save(true);
    }
  }

  /// Starts (or resumes) the job of a project in the background.
  pub fn start(self: &Arc<Self>, app: tauri::AppHandle, store: Arc<Store>, id: String) -> Result<(), String> {
    use tauri::Emitter;
    if self.is_running(&id) {
      return Ok(());
    }
    let emit: Emit = Arc::new(move |event, payload| {
      let _ = app.emit(event, payload);
    });
    let ctx = prepare(emit, store, &id)?;
    self.running.lock().unwrap().insert(id.clone(), ctx.clone());
    let jobs = self.clone();
    tauri::async_runtime::spawn(async move {
      run(ctx).await;
      jobs.running.lock().unwrap().remove(&id);
    });
    Ok(())
  }
}

/// Loads a project into memory for a job and marks it running.
pub fn prepare(emit: Emit, store: Arc<Store>, id: &str) -> Result<Arc<Ctx>, String> {
  let mut meta = store.meta(id)?;
  let settings = store.settings();
  let endpoints = resolve_endpoints(&settings, &meta.options)?;
  let book = store.book(id)?;
  let mut work = store.work(id)?;
  work.units.resize_with(book.units.len(), UnitWork::default);
  let bible = store.bible(id).unwrap_or_default();
  meta.status = JobStatus::Running;
  meta.error = None;
  store.save_meta(&meta)?;
  let slots = endpoints
    .values()
    .map(|e| (e.id.clone(), Arc::new(tokio::sync::Semaphore::new(e.parallel.clamp(1, 16) as usize))))
    .collect();
  let progress = meta.progress();
  Ok(Arc::new(Ctx {
    emit,
    store,
    id: id.to_string(),
    stop: Arc::new(AtomicBool::new(false)),
    fatal: Mutex::new(None),
    chapter_titles: book.chapters.iter().map(|c| c.title.clone()).collect(),
    book: book.units,
    state: Mutex::new(State { meta, work, bible, work_dirty: false, bible_dirty: false, last_save: Instant::now() }),
    endpoints,
    slots,
    speed: Mutex::new(Speed {
      recent: VecDeque::new(),
      live: None,
      started: Instant::now(),
      progress_at_start: progress,
      last_emit: Instant::now() - Duration::from_secs(10),
      message: "Запуск…".into(),
    }),
  }))
}

enum Outcome {
  Done,
  /// Glossary ready, waiting for the user.
  Waiting,
}

pub async fn run(ctx: Arc<Ctx>) {
  {
    let ep = ctx.endpoint(Role::Translator);
    ctx.log("info", format!("Старт: переводчик — {} ({})", ep.model, ep.name));
  }
  ctx.emit_progress(true);
  let result = run_stages(&ctx).await;
  let (status, error) = match result {
    Ok(Outcome::Done) => {
      ctx.log("info", "Перевод готов. Его можно сохранить кнопкой «Сохранить перевод».");
      (JobStatus::Done, None)
    }
    Ok(Outcome::Waiting) => {
      ctx.log("info", "Глоссарий и стиль готовы. Проверьте имена и термины на вкладке «Глоссарий», затем продолжите.");
      (JobStatus::Waiting, None)
    }
    Err(Stop::Cancelled) => {
      ctx.log("info", "Пауза. Сделанное сохранено, можно продолжить в любой момент.");
      (JobStatus::Paused, None)
    }
    Err(Stop::Fatal(msg)) => {
      ctx.log("error", format!("Остановлено: {msg}"));
      (JobStatus::Error, Some(msg))
    }
  };
  {
    let mut st = ctx.state.lock().unwrap();
    st.meta.status = status;
    st.meta.error = error;
    for s in st.meta.stages.iter_mut() {
      if s.state == StageState::Running {
        s.state = StageState::Pending;
      }
    }
  }
  ctx.speed.lock().unwrap().message = match status {
    JobStatus::Done => "Готово".into(),
    JobStatus::Waiting => "Ждёт проверки глоссария".into(),
    JobStatus::Paused => "Пауза".into(),
    _ => "Остановлено из-за ошибки".into(),
  };
  ctx.save(true);
  ctx.emit_progress(true);
}

async fn run_stages(ctx: &Arc<Ctx>) -> Res<Outcome> {
  for key in StageKey::ALL {
    ctx.check_stop()?;
    let (enabled, was_done) = {
      let st = ctx.state.lock().unwrap();
      (st.meta.enabled(key), st.meta.stage(key).is_some_and(|s| s.state == StageState::Done))
    };
    if !enabled {
      let mut st = ctx.state.lock().unwrap();
      let s = st.meta.stage_mut(key);
      if s.state != StageState::Done {
        s.state = StageState::Skipped;
      }
      continue;
    }
    match key {
      StageKey::Analysis => analysis::analyse(ctx).await?,
      StageKey::Glossary => {
        let made_now = analysis::glossary(ctx).await?;
        let pause = ctx.opts().pause_for_glossary;
        if made_now && pause && !was_done {
          ctx.stage_end(key, StageState::Done);
          return Ok(Outcome::Waiting);
        }
      }
      StageKey::Translate => stages::translate(ctx).await?,
      StageKey::Review => stages::review(ctx).await?,
      StageKey::Polish => stages::polish(ctx).await?,
      StageKey::Final => stages::final_pass(ctx).await?,
    }
    ctx.stage_end(key, StageState::Done);
  }
  Ok(Outcome::Done)
}

/// Units of a chapter in reading order.
pub fn chapter_units(book: &[Unit], chapter: u32) -> impl Iterator<Item = &Unit> {
  book.iter().filter(move |u| u.chapter == chapter)
}

/// Whether the model should see this unit as running text (running headers and TOC entries are not).
pub fn is_prose(kind: UnitKind) -> bool {
  !matches!(kind, UnitKind::Header | UnitKind::Toc)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn endpoints_fall_back_sensibly() {
    let ep = |id: &str| Endpoint {
      id: id.into(),
      name: id.into(),
      kind: llm::EndpointKind::Ollama,
      url: "http://10.0.0.2:11434".into(),
      model: "m".into(),
      api_key: String::new(),
      context_size: 8192,
      temperature: 0.4,
      parallel: 1,
      thinking: false,
    };
    let settings = Settings { endpoints: vec![ep("a"), ep("b")], reviewer: Some("b".into()), ..Default::default() };
    let opts = ProjectOptions::new("en".into(), "ru".into());
    let r = resolve_endpoints(&settings, &opts).unwrap();
    assert_eq!(r[&Role::Translator].id, "a");
    assert_eq!(r[&Role::Reviewer].id, "b");
    assert_eq!(r[&Role::Editor].id, "a");
    assert!(resolve_endpoints(&Settings::default(), &opts).is_err());
  }
}

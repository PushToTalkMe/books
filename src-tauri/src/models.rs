//! Models on the model server: which are installed and which of them read pictures, and downloading a new one when
//! the user asks. The server fetches the model from its own library — Folio only gives the command and follows the
//! progress. A download runs in the background while the user does other things in the app.
//! - Ollama (POST /api/pull) streams the progress; stopping breaks the connection, and the next start goes on from
//!   where it stopped (Ollama keeps the parts it already has).
//! - LM Studio 0.4+ (POST /api/v1/models/download) starts a job that is polled; its API has no command to stop it.

use crate::llm::{self, Endpoint, EndpointKind, LlmError};
use crate::pipeline::Emit;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

// ---------------------------------------------------------------- what the server has

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerModel {
  /// As the server names it: "glm-ocr:latest", "qwen/qwen3-vl-8b".
  pub name: String,
  /// Bytes on the server's disk.
  pub size: Option<u64>,
  /// The model reads pictures; None — the server did not say.
  pub vision: Option<bool>,
  /// "8.8B".
  pub parameters: Option<String>,
  /// "Q4_K_M", "BF16".
  pub quantization: Option<String>,
}

/// Which server it is, as far as its API tells.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Flavor {
  Ollama,
  /// LM Studio 0.4 or later (its own REST API v1).
  Lmstudio,
  Other,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
  pub kind: EndpointKind,
  pub server: Flavor,
  /// Ollama's version ("0.13.5").
  pub version: Option<String>,
  /// The server takes a command to download a model.
  pub can_pull: bool,
  pub models: Vec<ServerModel>,
}

pub async fn server_info(ep: &Endpoint) -> Result<ServerInfo, LlmError> {
  match ep.kind {
    EndpointKind::Ollama => ollama_info(ep).await,
    EndpointKind::Openai => openai_info(ep).await,
  }
}

fn text_at(v: &Value, pointer: &str) -> Option<String> {
  v.pointer(pointer).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

async fn ollama_info(ep: &Endpoint) -> Result<ServerInfo, LlmError> {
  let base = llm::ollama_base(&ep.url);
  let tags = llm::get_json(ep, &format!("{base}/api/tags")).await?;
  let version = llm::get_json(ep, &format!("{base}/api/version")).await.ok().and_then(|v| text_at(&v, "/version"));
  let mut models: Vec<ServerModel> = tags
    .get("models")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(|m| {
      Some(ServerModel {
        name: text_at(m, "/name").or_else(|| text_at(m, "/model"))?,
        size: m.get("size").and_then(Value::as_u64),
        vision: None,
        parameters: text_at(m, "/details/parameter_size"),
        quantization: text_at(m, "/details/quantization_level"),
      })
    })
    .collect();
  models.sort_by(|a, b| a.name.cmp(&b.name));
  // Which of them read pictures: from each model's description, a few requests at a time.
  let gate = Arc::new(Semaphore::new(6));
  let mut asks = tokio::task::JoinSet::new();
  for (i, m) in models.iter().enumerate() {
    let (ep, name, gate) = (ep.clone(), m.name.clone(), gate.clone());
    asks.spawn(async move {
      let _turn = gate.acquire_owned().await;
      (i, ollama_vision(&ep, &name).await)
    });
  }
  while let Some(answer) = asks.join_next().await {
    if let Ok((i, vision)) = answer {
      models[i].vision = vision;
    }
  }
  Ok(ServerInfo { kind: EndpointKind::Ollama, server: Flavor::Ollama, version, can_pull: true, models })
}

/// Ollama lists what a model can do ("capabilities": ["completion", "vision"]); older servers only describe the
/// model, where a picture projector or vision weights give it away.
async fn ollama_vision(ep: &Endpoint, model: &str) -> Option<bool> {
  let v = llm::post_json(ep, &format!("{}/api/show", llm::ollama_base(&ep.url)), &json!({ "model": model })).await.ok()?;
  if let Some(caps) = v.get("capabilities").and_then(Value::as_array) {
    return Some(caps.iter().any(|c| c.as_str() == Some("vision")));
  }
  let projector = v.get("projector_info").and_then(Value::as_object).is_some_and(|o| !o.is_empty());
  let info = v.get("model_info").and_then(Value::as_object)?;
  Some(projector || info.keys().any(|k| k.contains(".vision.")))
}

async fn openai_info(ep: &Endpoint) -> Result<ServerInfo, LlmError> {
  let root = llm::server_root(&ep.url);
  // LM Studio 0.4 and later: its own API lists the models with what they can do, and downloads new ones.
  if let Ok(v) = llm::get_json(ep, &format!("{root}/api/v1/models")).await
    && let Some(list) = v.get("models").and_then(Value::as_array)
  {
    let models = list
      .iter()
      .filter(|m| !matches!(m.get("type").and_then(Value::as_str), Some("embedding" | "embeddings")))
      .filter_map(|m| {
        Some(ServerModel {
          name: text_at(m, "/key")?,
          size: m.get("size_bytes").and_then(Value::as_u64),
          vision: m
            .pointer("/capabilities/vision")
            .and_then(Value::as_bool)
            .or_else(|| m.get("has_vision_adapter").and_then(Value::as_bool)),
          parameters: text_at(m, "/params_string"),
          quantization: text_at(m, "/quantization/name"),
        })
      })
      .collect();
    return Ok(ServerInfo { kind: EndpointKind::Openai, server: Flavor::Lmstudio, version: None, can_pull: true, models });
  }
  // Older LM Studio: which models read pictures ("type": "vlm"), but no downloads.
  if let Ok(v) = llm::get_json(ep, &format!("{root}/api/v0/models")).await
    && let Some(list) = v.get("data").and_then(Value::as_array)
  {
    let models = list
      .iter()
      .filter(|m| m.get("type").and_then(Value::as_str) != Some("embeddings"))
      .filter_map(|m| {
        Some(ServerModel {
          name: text_at(m, "/id")?,
          size: None,
          vision: m.get("type").and_then(Value::as_str).map(|t| t == "vlm"),
          parameters: None,
          quantization: text_at(m, "/quantization"),
        })
      })
      .collect();
    return Ok(ServerInfo { kind: EndpointKind::Openai, server: Flavor::Other, version: None, can_pull: false, models });
  }
  let models = llm::models(ep)
    .await?
    .into_iter()
    .map(|name| ServerModel { name, size: None, vision: None, parameters: None, quantization: None })
    .collect();
  Ok(ServerInfo { kind: EndpointKind::Openai, server: Flavor::Other, version: None, can_pull: false, models })
}

// ---------------------------------------------------------------- downloading

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PullState {
  Running,
  Done,
  Failed,
  Cancelled,
}

/// Where a download is: Ollama's own steps.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PullPhase {
  /// The server looks the model up in its library.
  Start,
  /// The model's files are coming.
  Download,
  /// The server checks what came.
  Verify,
  /// The server registers the model.
  Finish,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPull {
  /// "<server>|<model>": one download of a model to a server at a time.
  pub key: String,
  /// The server's address.
  pub server: String,
  pub model: String,
  pub state: PullState,
  pub phase: PullPhase,
  /// Folio can stop it (Ollama); LM Studio's downloads are stopped in its own window.
  pub cancellable: bool,
  /// Bytes downloaded and to download, over the files the server has named so far.
  pub completed: u64,
  pub total: u64,
  /// Bytes a second over the last few seconds.
  pub speed: Option<f64>,
  pub error: Option<String>,
  /// Milliseconds since 1970.
  pub started: u64,
  pub updated: u64,
}

pub struct Progress {
  pub phase: PullPhase,
  pub completed: u64,
  pub total: u64,
}

struct Entry {
  view: ModelPull,
  cancel: Arc<AtomicBool>,
  /// When the last event went out.
  emitted: Option<Instant>,
  /// The last speed sample: when, and how many bytes had come by then.
  sample: Option<(Instant, u64)>,
}

/// The downloads of this session: running ones and the last finished ones (so a page opened later still shows how
/// they ended).
#[derive(Default)]
pub struct Pulls {
  map: Mutex<HashMap<String, Entry>>,
}

const EVENT: &str = "model-pull";
/// How many finished downloads are remembered.
const KEEP_FINISHED: usize = 10;

fn now_ms() -> u64 {
  SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A name from the Ollama library ("glm-ocr", "qwen3-vl:8b", "user/model:tag") or Hugging Face ("hf.co/user/repo:Q4_K_M").
pub fn check_name(model: &str) -> Result<(), String> {
  let ok = !model.is_empty()
    && model.len() <= 200
    && model.chars().all(|c| c.is_ascii_alphanumeric() || "._-:/".contains(c))
    && !model.starts_with(['/', ':', '.', '-'])
    && !model.ends_with(['/', ':']);
  if ok { Ok(()) } else { Err("Название модели — как в библиотеке Ollama: например, glm-ocr или qwen3-vl:8b.".into()) }
}

impl Pulls {
  pub fn list(&self) -> Vec<ModelPull> {
    let mut all: Vec<ModelPull> = self.map.lock().unwrap().values().map(|e| e.view.clone()).collect();
    all.sort_by_key(|p| std::cmp::Reverse(p.started));
    all
  }

  /// Stops a running download; false when there is none with this key.
  pub fn cancel(&self, key: &str) -> bool {
    match self.map.lock().unwrap().get(key) {
      Some(e) if e.view.state == PullState::Running && e.view.cancellable => {
        e.cancel.store(true, Ordering::SeqCst);
        true
      }
      _ => false,
    }
  }

  /// Starts downloading `model` to the server of `ep` — or returns the download already under way.
  pub fn start(self: &Arc<Self>, ep: &Endpoint, model: &str, emit: Emit) -> Result<ModelPull, String> {
    let model = model.trim();
    check_name(model)?;
    let (server, cancellable) = match ep.kind {
      EndpointKind::Ollama => (llm::ollama_base(&ep.url), true),
      EndpointKind::Openai => (llm::server_root(&ep.url), false),
    };
    let key = format!("{server}|{model}");
    let cancel = Arc::new(AtomicBool::new(false));
    let view = {
      let mut map = self.map.lock().unwrap();
      if let Some(e) = map.get(&key)
        && e.view.state == PullState::Running
      {
        return Ok(e.view.clone());
      }
      let now = now_ms();
      let view = ModelPull {
        key: key.clone(),
        server,
        model: model.to_string(),
        state: PullState::Running,
        phase: PullPhase::Start,
        cancellable,
        completed: 0,
        total: 0,
        speed: None,
        error: None,
        started: now,
        updated: now,
      };
      map.insert(key.clone(), Entry { view: view.clone(), cancel: cancel.clone(), emitted: None, sample: None });
      forget_old(&mut map);
      view
    };
    emit(EVENT, serde_json::to_value(&view).unwrap_or_default());
    let pulls = self.clone();
    let ep = ep.clone();
    let model = model.to_string();
    tauri::async_runtime::spawn(async move {
      let on = |p: Progress| pulls.progress(&key, p, &emit);
      let result = match ep.kind {
        EndpointKind::Ollama => ollama_pull(&ep, &model, &cancel, &on).await,
        EndpointKind::Openai => lmstudio_pull(&ep, &model, &cancel, &on).await,
      };
      pulls.finish(&key, result, &emit);
    });
    Ok(view)
  }

  fn progress(&self, key: &str, p: Progress, emit: &Emit) {
    let event = {
      let mut map = self.map.lock().unwrap();
      let Some(e) = map.get_mut(key) else { return };
      let now = Instant::now();
      let phase_changed = e.view.phase != p.phase;
      e.view.phase = p.phase;
      e.view.completed = p.completed;
      e.view.total = p.total;
      e.view.updated = now_ms();
      if p.phase != PullPhase::Download {
        e.view.speed = None;
        e.sample = None;
      } else {
        match e.sample {
          Some((t, bytes)) if now.duration_since(t) >= Duration::from_secs(2) => {
            let recent = p.completed.saturating_sub(bytes) as f64 / now.duration_since(t).as_secs_f64();
            e.view.speed = Some(e.view.speed.map_or(recent, |s| s * 0.5 + recent * 0.5));
            e.sample = Some((now, p.completed));
          }
          None => e.sample = Some((now, p.completed)),
          _ => {}
        }
      }
      if !phase_changed && e.emitted.is_some_and(|t| now.duration_since(t) < Duration::from_millis(400)) {
        return;
      }
      e.emitted = Some(now);
      serde_json::to_value(&e.view).unwrap_or_default()
    };
    emit(EVENT, event);
  }

  fn finish(&self, key: &str, result: Result<(), LlmError>, emit: &Emit) {
    let event = {
      let mut map = self.map.lock().unwrap();
      let Some(e) = map.get_mut(key) else { return };
      match result {
        Ok(()) => {
          e.view.state = PullState::Done;
          e.view.completed = e.view.total;
        }
        Err(LlmError::Cancelled) => e.view.state = PullState::Cancelled,
        Err(err) => {
          log::warn!("pull {key}: {err:?}");
          e.view.state = PullState::Failed;
          e.view.error = Some(pull_error(&err));
        }
      }
      e.view.speed = None;
      e.view.updated = now_ms();
      serde_json::to_value(&e.view).unwrap_or_default()
    };
    emit(EVENT, event);
  }
}

fn forget_old(map: &mut HashMap<String, Entry>) {
  let mut finished: Vec<(u64, String)> =
    map.iter().filter(|(_, e)| e.view.state != PullState::Running).map(|(k, e)| (e.view.updated, k.clone())).collect();
  if finished.len() > KEEP_FINISHED {
    finished.sort();
    for (_, k) in &finished[..finished.len() - KEEP_FINISHED] {
      map.remove(k);
    }
  }
}

/// How long the server may stay silent: checking a big model's files takes a while.
const QUIET: Duration = Duration::from_secs(600);

/// Has Ollama download a model, reporting the progress; Ok once the server says "success".
pub async fn ollama_pull(ep: &Endpoint, model: &str, cancel: &AtomicBool, on: &(dyn Fn(Progress) + Send + Sync)) -> Result<(), LlmError> {
  let url = format!("{}/api/pull", llm::ollama_base(&ep.url));
  let body = json!({ "model": model, "stream": true });
  let mut resp = llm::with_auth(llm::client().post(&url), ep)
    .header("Content-Type", "application/json")
    .body(body.to_string())
    .send()
    .await
    .map_err(llm::connection_error)?;
  if !resp.status().is_success() {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    return Err(LlmError::Server(llm::error_text(status, &text)));
  }
  let mut lines = llm::Lines::default();
  // Each file of the model (by digest): bytes downloaded, bytes in all.
  let mut files: HashMap<String, (u64, u64)> = HashMap::new();
  let mut phase = PullPhase::Start;
  let mut read = |line: &str, phase: &mut PullPhase| -> Result<bool, LlmError> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Ok(false) };
    if let Some(e) = v.get("error").and_then(Value::as_str) {
      return Err(LlmError::Server(llm::short(e)));
    }
    let status = v.get("status").and_then(Value::as_str).unwrap_or("");
    if status == "success" {
      return Ok(true);
    }
    if let Some(digest) = v.get("digest").and_then(Value::as_str) {
      let f = files.entry(digest.to_string()).or_default();
      f.1 = f.1.max(v.get("total").and_then(Value::as_u64).unwrap_or(0));
      f.0 = f.0.max(v.get("completed").and_then(Value::as_u64).unwrap_or(0));
      *phase = PullPhase::Download;
    } else if status.starts_with("verifying") {
      *phase = PullPhase::Verify;
    } else if status.starts_with("writing") || status.starts_with("removing") {
      *phase = PullPhase::Finish;
    }
    let (completed, total) = files.values().fold((0, 0), |(c, t), f| (c + f.0.min(f.1), t + f.1));
    on(Progress { phase: *phase, completed, total });
    Ok(false)
  };
  loop {
    let Some(bytes) = llm::next_chunk(&mut resp, cancel, QUIET).await? else { break };
    for line in lines.push(&bytes) {
      if read(&line, &mut phase)? {
        return Ok(());
      }
    }
  }
  if let Some(line) = lines.rest()
    && read(&line, &mut phase)?
  {
    return Ok(());
  }
  Err(LlmError::Connection("сервер прервал загрузку".into()))
}

/// How often LM Studio is asked how its download goes.
const POLL: Duration = Duration::from_millis(1000);

/// Has LM Studio (0.4+) download a model — a catalog id ("publisher/model") or a Hugging Face link — and follows the
/// job until it ends. Stopping only stops following: LM Studio has no command to break a download off.
pub async fn lmstudio_pull(ep: &Endpoint, model: &str, cancel: &AtomicBool, on: &(dyn Fn(Progress) + Send + Sync)) -> Result<(), LlmError> {
  let root = llm::server_root(&ep.url);
  let mut job = llm::post_json(ep, &format!("{root}/api/v1/models/download"), &json!({ "model": model })).await?;
  let id = text_at(&job, "/job_id");
  let mut total = 0;
  let mut done = 0;
  let mut failures = 0;
  loop {
    total = job.get("total_size_bytes").and_then(Value::as_u64).unwrap_or(total);
    done = job.get("downloaded_bytes").and_then(Value::as_u64).unwrap_or(done);
    match job.get("status").and_then(Value::as_str).unwrap_or("") {
      "completed" | "already_downloaded" => {
        on(Progress { phase: PullPhase::Finish, completed: total, total });
        return Ok(());
      }
      "failed" => {
        let why = text_at(&job, "/error")
          .or_else(|| text_at(&job, "/error/message"))
          .or_else(|| text_at(&job, "/message"))
          .unwrap_or_else(|| "LM Studio не смог скачать модель".into());
        return Err(LlmError::Server(llm::short(&why)));
      }
      _ => on(Progress { phase: if total > 0 { PullPhase::Download } else { PullPhase::Start }, completed: done.min(total), total }),
    }
    let Some(id) = &id else {
      return Err(LlmError::Server(llm::short(&format!("LM Studio ответил непонятно: {job}"))));
    };
    let wake = Instant::now() + POLL;
    while Instant::now() < wake {
      if cancel.load(Ordering::Relaxed) {
        return Err(LlmError::Cancelled);
      }
      tokio::time::sleep(Duration::from_millis(100)).await;
    }
    match llm::get_json(ep, &format!("{root}/api/v1/models/download/status/{id}")).await {
      Ok(next) => {
        failures = 0;
        job = next;
      }
      // The connection may blink; LM Studio goes on downloading meanwhile.
      Err(e) if e.retryable() && failures < 10 => failures += 1,
      Err(e) => return Err(e),
    }
  }
}

/// What went wrong, in words the user can act on.
pub fn pull_error(e: &LlmError) -> String {
  let text = match e {
    LlmError::Server(s) | LlmError::Connection(s) | LlmError::Runaway(s) => s.as_str(),
    LlmError::Timeout => {
      return "Сервер слишком долго не сообщал о ходе загрузки, и она прервана. Нажмите «Скачать» ещё раз — загрузка продолжится с того же места.".into();
    }
    LlmError::Cancelled => return "остановлено".into(),
  };
  let low = text.to_lowercase();
  if low.contains("file does not exist") || (low.contains("manifest") && low.contains("not found")) {
    return "Такой модели нет в библиотеке Ollama — проверьте название.".into();
  }
  if low.contains("requires macos") {
    return "Этот вариант модели работает только на Mac (MLX). Выберите вариант без -mlx в названии.".into();
  }
  if low.contains("newer version") || low.contains("requires ollama version") || low.contains(": 412") || low.starts_with("412 ") {
    return format!("Эта модель требует более новой версии Ollama: обновите Ollama на сервере и попробуйте снова. ({text})");
  }
  if low.starts_with("404 ") || low.starts_with("405 ") {
    return "Этот сервер не скачивает модели по команде (у LM Studio это умеет версия 0.4 и новее). Скачайте модель в окне самого сервера.".into();
  }
  if low.contains("no space left") || low.contains("not enough space") || low.contains("disk full") {
    return "На сервере не хватает места на диске для этой модели.".into();
  }
  if matches!(e, LlmError::Server(_))
    && ["no such host", "dial tcp", "lookup ", "i/o timeout", "tls handshake", "connection refused", "network is unreachable"]
      .iter()
      .any(|k| low.contains(k))
  {
    return format!("Сервер не смог связаться с библиотекой моделей — ему нужен интернет. ({text})");
  }
  if matches!(e, LlmError::Connection(_)) {
    return format!("Загрузка прервалась: {text}. Нажмите «Скачать» ещё раз — она продолжится с того же места.");
  }
  e.describe()
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::{BufRead, BufReader, Read, Write};
  use std::net::TcpListener;
  use std::sync::atomic::AtomicUsize;

  /// A tiny Ollama: three installed models, and downloads that stream their progress line by line.
  fn fake_ollama(pull_lines: Vec<String>, pull_status: u16, line_delay_ms: u64) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let pulls = Arc::new(AtomicUsize::new(0));
    let counter = pulls.clone();
    let polls = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
      for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let (lines, counter, polls) = (pull_lines.clone(), counter.clone(), polls.clone());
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
          let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
          let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
          let reply = |stream: &mut std::net::TcpStream, status: u16, text: String| {
            let head = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", text.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(text.as_bytes());
          };
          match path.as_str() {
            "/api/version" => reply(&mut stream, 200, json!({ "version": "0.13.5" }).to_string()),
            "/api/tags" => reply(
              &mut stream,
              200,
              json!({ "models": [
                { "name": "qwen3:14b", "size": 9_300_000_000u64, "details": { "parameter_size": "14.8B", "quantization_level": "Q4_K_M" } },
                { "name": "glm-ocr:latest", "size": 2_200_000_000u64, "details": { "parameter_size": "1.1B", "quantization_level": "BF16" } },
                { "name": "llava:7b", "size": 4_700_000_000u64, "details": {} },
              ]})
              .to_string(),
            ),
            "/api/show" => {
              let answer = match body["model"].as_str().unwrap_or("") {
                "qwen3:14b" => json!({ "capabilities": ["completion", "tools", "thinking"], "model_info": { "qwen3.context_length": 40960 } }),
                "glm-ocr:latest" => json!({ "capabilities": ["completion", "vision"], "model_info": {} }),
                // An older server: no capabilities, but a projector.
                _ => json!({ "model_info": { "llama.context_length": 4096 }, "projector_info": { "clip.has_vision_encoder": true } }),
              };
              reply(&mut stream, 200, answer.to_string());
            }
            "/api/pull" => {
              counter.fetch_add(1, Ordering::SeqCst);
              assert!(body["model"].as_str().is_some_and(|m| !m.is_empty()));
              if pull_status != 200 {
                reply(&mut stream, pull_status, lines.join("\n"));
                return;
              }
              let head = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n";
              if stream.write_all(head.as_bytes()).is_err() {
                return;
              }
              for l in &lines {
                if stream.write_all(format!("{l}\n").as_bytes()).is_err() || stream.flush().is_err() {
                  return; // the client went away
                }
                std::thread::sleep(Duration::from_millis(line_delay_ms));
              }
            }
            // LM Studio 0.4+.
            "/api/v1/models" => reply(
              &mut stream,
              200,
              json!({ "models": [
                { "type": "llm", "key": "qwen/qwen3-vl-8b", "size_bytes": 6_000_000_000u64, "params_string": "8B",
                  "quantization": { "name": "Q4_K_M", "bits_per_weight": 4 }, "capabilities": { "vision": true, "trained_for_tool_use": true } },
                { "type": "llm", "key": "qwen/qwen3-14b", "size_bytes": 9_000_000_000u64, "capabilities": { "vision": false } },
                { "type": "embedding", "key": "nomic-embed-text" },
              ]})
              .to_string(),
            ),
            "/api/v1/models/download" => {
              let answer = match body["model"].as_str().unwrap_or("") {
                "already/there" => json!({ "status": "already_downloaded" }),
                "broken/model" => json!({ "job_id": "job_bad", "status": "downloading", "total_size_bytes": 1000 }),
                _ => json!({ "job_id": "job_1", "status": "downloading", "total_size_bytes": 1000, "started_at": "2026-10-28T10:00:00Z" }),
              };
              reply(&mut stream, 200, answer.to_string());
            }
            "/api/v1/models/download/status/job_1" => {
              let n = polls.fetch_add(1, Ordering::SeqCst) as u64;
              let answer = if n < 2 {
                json!({ "status": "downloading", "downloaded_bytes": 400 * (n + 1), "total_size_bytes": 1000, "bytes_per_second": 400 })
              } else {
                json!({ "status": "completed", "downloaded_bytes": 1000, "total_size_bytes": 1000 })
              };
              reply(&mut stream, 200, answer.to_string());
            }
            "/api/v1/models/download/status/job_bad" => reply(&mut stream, 200, json!({ "status": "failed", "error": "No space left on device" }).to_string()),
            _ => reply(&mut stream, 404, "{\"error\":\"not found\"}".into()),
          }
        });
      }
    });
    (url, pulls)
  }

  fn endpoint(url: &str) -> Endpoint {
    Endpoint {
      id: "e".into(),
      name: "Тест".into(),
      kind: EndpointKind::Ollama,
      url: url.into(),
      model: String::new(),
      api_key: String::new(),
      context_size: 16384,
      temperature: 0.2,
      parallel: 1,
      thinking: false,
    }
  }

  fn good_pull() -> Vec<String> {
    let mut lines = vec![json!({ "status": "pulling manifest" }).to_string()];
    for done in [0u64, 400, 1000] {
      lines.push(json!({ "status": "pulling aaa", "digest": "sha256:aaa", "total": 1000, "completed": done }).to_string());
    }
    lines.push(json!({ "status": "pulling bbb", "digest": "sha256:bbb", "total": 200 }).to_string());
    lines.push(json!({ "status": "pulling bbb", "digest": "sha256:bbb", "total": 200, "completed": 200 }).to_string());
    lines.push(json!({ "status": "verifying sha256 digest" }).to_string());
    lines.push(json!({ "status": "writing manifest" }).to_string());
    lines.push(json!({ "status": "success" }).to_string());
    lines
  }

  #[tokio::test]
  async fn installed_models_and_which_read_pictures() {
    let (url, _) = fake_ollama(vec![], 200, 0);
    let info = server_info(&endpoint(&url)).await.unwrap();
    assert_eq!(info.version.as_deref(), Some("0.13.5"));
    assert!(info.can_pull);
    let vision: Vec<(&str, Option<bool>)> = info.models.iter().map(|m| (m.name.as_str(), m.vision)).collect();
    assert_eq!(vision, vec![("glm-ocr:latest", Some(true)), ("llava:7b", Some(true)), ("qwen3:14b", Some(false))]);
    assert_eq!(info.models[2].quantization.as_deref(), Some("Q4_K_M"));
    assert_eq!(info.models[0].size, Some(2_200_000_000));
  }

  #[tokio::test]
  async fn a_download_reports_its_progress_and_ends_with_success() {
    let (url, _) = fake_ollama(good_pull(), 200, 0);
    let seen = Mutex::new(Vec::new());
    let on = |p: Progress| seen.lock().unwrap().push((p.phase, p.completed, p.total));
    ollama_pull(&endpoint(&url), "glm-ocr", &AtomicBool::new(false), &on).await.unwrap();
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.first().unwrap().0, PullPhase::Start);
    assert!(seen.contains(&(PullPhase::Download, 400, 1000)));
    // The second file joins the total once the server names it.
    assert!(seen.contains(&(PullPhase::Download, 1000, 1200)));
    assert_eq!(*seen.last().unwrap(), (PullPhase::Finish, 1200, 1200));
    assert!(seen.iter().any(|s| s.0 == PullPhase::Verify));
  }

  #[tokio::test]
  async fn errors_are_explained() {
    // An unknown model: the error comes in the stream.
    let lines = vec![json!({ "status": "pulling manifest" }).to_string(), json!({ "error": "pull model manifest: file does not exist" }).to_string()];
    let (url, _) = fake_ollama(lines, 200, 0);
    let err = ollama_pull(&endpoint(&url), "no-such-model", &AtomicBool::new(false), &|_| {}).await.unwrap_err();
    assert!(pull_error(&err).contains("нет в библиотеке"), "{err:?}");
    // Too new for this server: an HTTP error.
    let body = vec![json!({ "error": "pull model manifest: 412: The model you are attempting to pull requires a newer version of Ollama." }).to_string()];
    let (url, _) = fake_ollama(body, 500, 0);
    let err = ollama_pull(&endpoint(&url), "glm-ocr", &AtomicBool::new(false), &|_| {}).await.unwrap_err();
    assert!(pull_error(&err).contains("более новой версии Ollama"), "{err:?}");
    // A stream that stops before "success".
    let (url, _) = fake_ollama(good_pull()[..3].to_vec(), 200, 0);
    let err = ollama_pull(&endpoint(&url), "glm-ocr", &AtomicBool::new(false), &|_| {}).await.unwrap_err();
    assert!(matches!(err, LlmError::Connection(_)));
    assert!(pull_error(&err).contains("продолжится"));
  }

  #[tokio::test]
  async fn a_download_can_be_stopped() {
    let lines: Vec<String> =
      (0..200).map(|i| json!({ "status": "pulling aaa", "digest": "sha256:aaa", "total": 1000, "completed": i }).to_string()).collect();
    let (url, _) = fake_ollama(lines, 200, 50);
    let cancel = AtomicBool::new(false);
    let count = AtomicUsize::new(0);
    let on = |_: Progress| {
      if count.fetch_add(1, Ordering::SeqCst) == 3 {
        cancel.store(true, Ordering::SeqCst);
      }
    };
    let started = Instant::now();
    let err = ollama_pull(&endpoint(&url), "big-model", &cancel, &on).await.unwrap_err();
    assert_eq!(err, LlmError::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(5));
  }

  #[test]
  fn downloads_run_in_the_background_once_per_model() {
    let (url, pulls_seen) = fake_ollama(good_pull(), 200, 30);
    let pulls = Arc::new(Pulls::default());
    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let ev = events.clone();
    let emit: Emit = Arc::new(move |name: &str, v| {
      assert_eq!(name, EVENT);
      ev.lock().unwrap().push(v);
    });
    let ep = endpoint(&format!("{url}/"));
    let first = pulls.start(&ep, " glm-ocr ", emit.clone()).unwrap();
    let again = pulls.start(&ep, "glm-ocr", emit.clone()).unwrap();
    assert_eq!(first.key, again.key);
    assert_eq!(first.key, format!("{url}|glm-ocr"));
    assert!(pulls.start(&ep, "glm ocr", emit.clone()).is_err());
    assert!(first.cancellable);
    let deadline = Instant::now() + Duration::from_secs(10);
    while pulls.list()[0].state == PullState::Running && Instant::now() < deadline {
      std::thread::sleep(Duration::from_millis(20));
    }
    let done = &pulls.list()[0];
    assert_eq!(done.state, PullState::Done);
    assert_eq!((done.completed, done.total), (1200, 1200));
    assert_eq!(pulls_seen.load(Ordering::SeqCst), 1, "the second start joined the first download");
    let events = events.lock().unwrap();
    assert_eq!(events.first().unwrap()["state"], "running");
    assert_eq!(events.last().unwrap()["state"], "done");
    assert!(!pulls.cancel(&done.key), "a finished download has nothing to stop");
  }

  #[tokio::test]
  async fn lm_studio_lists_models_and_downloads_by_job() {
    let (url, _) = fake_ollama(vec![], 200, 0);
    let mut ep = endpoint(&format!("{url}/v1"));
    ep.kind = EndpointKind::Openai;
    let info = server_info(&ep).await.unwrap();
    assert_eq!(info.server, Flavor::Lmstudio);
    assert!(info.can_pull);
    let vision: Vec<(&str, Option<bool>)> = info.models.iter().map(|m| (m.name.as_str(), m.vision)).collect();
    assert_eq!(vision, vec![("qwen/qwen3-vl-8b", Some(true)), ("qwen/qwen3-14b", Some(false))]);
    assert_eq!(info.models[0].quantization.as_deref(), Some("Q4_K_M"));

    let seen = Mutex::new(Vec::new());
    let on = |p: Progress| seen.lock().unwrap().push((p.phase, p.completed, p.total));
    lmstudio_pull(&ep, "qwen/qwen3-vl-4b", &AtomicBool::new(false), &on).await.unwrap();
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.first(), Some(&(PullPhase::Download, 0, 1000)));
    assert!(seen.contains(&(PullPhase::Download, 800, 1000)));
    assert_eq!(seen.last(), Some(&(PullPhase::Finish, 1000, 1000)));

    lmstudio_pull(&ep, "already/there", &AtomicBool::new(false), &|_| {}).await.unwrap();
    let err = lmstudio_pull(&ep, "broken/model", &AtomicBool::new(false), &|_| {}).await.unwrap_err();
    assert!(pull_error(&err).contains("места на диске"), "{err:?}");
  }

  #[test]
  fn names() {
    for good in ["glm-ocr", "qwen3-vl:8b-instruct", "hf.co/user/Repo-GGUF:Q4_K_M", "user/model:tag", "https://huggingface.co/user/Repo-GGUF"] {
      assert!(check_name(good).is_ok(), "{good}");
    }
    for bad in ["", "glm ocr", "/x", "x:", "model;rm", "модель"] {
      assert!(check_name(bad).is_err(), "{bad}");
    }
  }
}

//! Talking to the model server — usually another device on the local network. Two dialects: Ollama's own API
//! (the context size is set per request) and the OpenAI-compatible one (LM Studio, llama.cpp server, vLLM,
//! KoboldCpp, Jan…). Answers are streamed: the user sees the speed, "Пауза" stops a long answer at once, and an
//! answer that runs away (a model stuck repeating itself) is cut off instead of eating an hour.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri_plugin_http::reqwest;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum EndpointKind {
  Ollama,
  Openai,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
  pub id: String,
  pub name: String,
  pub kind: EndpointKind,
  pub url: String,
  pub model: String,
  #[serde(default)]
  pub api_key: String,
  pub context_size: u32,
  pub temperature: f32,
  #[serde(default = "one")]
  pub parallel: u32,
  #[serde(default)]
  pub thinking: bool,
}

fn one() -> u32 {
  1
}

pub struct Request {
  pub system: String,
  pub user: String,
  pub temperature: f32,
  /// Most tokens the answer may have.
  pub max_tokens: u32,
  /// Ask the server for JSON (Ollama's "format": "json"); the prompt asks for it anyway.
  pub json: bool,
  /// The answer is cut off past this many bytes of text (a runaway guard); 0 — no limit.
  pub max_bytes: usize,
}

#[derive(Debug, Clone)]
pub struct Reply {
  pub text: String,
  pub prompt_tokens: Option<u32>,
  pub output_tokens: u32,
  /// Generation time, seconds (from the first answer token to the end).
  pub seconds: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LlmError {
  Cancelled,
  /// The server can't be reached or dropped the connection: worth trying again later.
  Connection(String),
  /// The server answered with an error: a wrong model name, out of memory, a bad request…
  Server(String),
  /// No answer in time.
  Timeout,
  /// The answer ran away: too long or repeating itself.
  Runaway(String),
}

impl LlmError {
  pub fn retryable(&self) -> bool {
    matches!(self, LlmError::Connection(_) | LlmError::Timeout)
  }

  /// In Russian, for the log and the error line.
  pub fn describe(&self) -> String {
    match self {
      LlmError::Cancelled => "остановлено".into(),
      LlmError::Connection(e) => format!("нет связи с сервером модели ({e})"),
      LlmError::Server(e) => format!("сервер модели ответил ошибкой: {e}"),
      LlmError::Timeout => "сервер модели не ответил вовремя".into(),
      LlmError::Runaway(e) => format!("модель зациклилась ({e})"),
    }
  }
}

/// Live numbers while an answer is being generated.
pub struct Stream<'a> {
  pub cancel: &'a AtomicBool,
  /// Called with the number of answer tokens so far (approximate while streaming).
  pub on_tokens: &'a (dyn Fn(u32) + Send + Sync),
}

pub(crate) fn client() -> &'static reqwest::Client {
  static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
  CLIENT.get_or_init(|| {
    reqwest::Client::builder()
      .connect_timeout(Duration::from_secs(15))
      // The server is on the local network: a system proxy would only get in the way.
      .no_proxy()
      .user_agent("Folio/0.1 (book translator)")
      .build()
      .expect("http client")
  })
}

/// OpenAI-compatible base: "http://host:1234" → "http://host:1234/v1" (servers that need the /v1 prefix).
fn openai_base(url: &str) -> String {
  let url = url.trim().trim_end_matches('/');
  let path_empty = url.splitn(4, '/').nth(3).is_none_or(str::is_empty);
  if path_empty { format!("{url}/v1") } else { url.to_string() }
}

pub(crate) fn ollama_base(url: &str) -> String {
  let url = url.trim().trim_end_matches('/');
  url.strip_suffix("/api").unwrap_or(url).to_string()
}

/// The server's own root (no /v1): llama.cpp's /props and LM Studio's /api/v0 live there.
pub(crate) fn server_root(url: &str) -> String {
  let base = openai_base(url);
  base.strip_suffix("/v1").unwrap_or(&base).to_string()
}

pub(crate) fn with_auth(req: reqwest::RequestBuilder, ep: &Endpoint) -> reqwest::RequestBuilder {
  if ep.api_key.trim().is_empty() { req } else { req.header("Authorization", format!("Bearer {}", ep.api_key.trim())) }
}

pub(crate) fn connection_error(e: reqwest::Error) -> LlmError {
  if e.is_timeout() {
    LlmError::Timeout
  } else if e.is_connect() || e.is_request() || e.is_body() {
    LlmError::Connection(short(&e.to_string()))
  } else {
    LlmError::Server(short(&e.to_string()))
  }
}

pub(crate) fn short(s: &str) -> String {
  let s = s.trim();
  if s.chars().count() > 300 { s.chars().take(300).collect::<String>() + "…" } else { s.to_string() }
}

/// The error text a server puts in its body: {"error": "..."} or {"error": {"message": "..."}}.
pub(crate) fn error_text(status: reqwest::StatusCode, body: &str) -> String {
  let msg = serde_json::from_str::<Value>(body)
    .ok()
    .and_then(|v| {
      let e = v.get("error")?;
      e.as_str().map(str::to_string).or_else(|| e.get("message").and_then(Value::as_str).map(str::to_string))
    })
    .unwrap_or_else(|| body.to_string());
  short(&format!("{} {}", status.as_u16(), msg))
}

/// Ollama models that said they can't switch thinking off: the field is not sent to them again.
fn no_think_field() -> &'static Mutex<HashSet<String>> {
  static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
  SET.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Waits for a chunk of the answer, giving up on cancel or after `limit`.
pub(crate) async fn next_chunk(resp: &mut reqwest::Response, cancel: &AtomicBool, limit: Duration) -> Result<Option<Vec<u8>>, LlmError> {
  // A stream that never pauses must stop too.
  if cancel.load(Ordering::Relaxed) {
    return Err(LlmError::Cancelled);
  }
  let started = Instant::now();
  let chunk = resp.chunk();
  tokio::pin!(chunk);
  loop {
    tokio::select! {
      r = &mut chunk => return r.map(|c| c.map(|b| b.to_vec())).map_err(connection_error),
      _ = tokio::time::sleep(Duration::from_millis(250)) => {
        if cancel.load(Ordering::Relaxed) {
          return Err(LlmError::Cancelled);
        }
        if started.elapsed() > limit {
          return Err(LlmError::Timeout);
        }
      }
    }
  }
}

/// Splits streamed bytes into complete lines (a UTF-8 character may be cut between chunks).
#[derive(Default)]
pub(crate) struct Lines {
  buf: Vec<u8>,
}

impl Lines {
  pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<String> {
    self.buf.extend_from_slice(bytes);
    let mut out = Vec::new();
    while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
      let line: Vec<u8> = self.buf.drain(..=pos).collect();
      let s = String::from_utf8_lossy(&line).trim().to_string();
      if !s.is_empty() {
        out.push(s);
      }
    }
    out
  }

  pub(crate) fn rest(&mut self) -> Option<String> {
    let s = String::from_utf8_lossy(&self.buf).trim().to_string();
    self.buf.clear();
    (!s.is_empty()).then_some(s)
  }
}

/// A model stuck in a loop repeats the same stretch of text over and over at the end of its answer:
/// the last 60 characters occur again and again within the last few thousand.
pub fn looks_looping(text: &str) -> bool {
  let tail_start = text.char_indices().rev().nth(3999).map_or(0, |(i, _)| i);
  let hay = &text[tail_start..];
  if hay.chars().count() < 400 {
    return false;
  }
  let needle_start = hay.char_indices().rev().nth(59).map_or(0, |(i, _)| i);
  let needle = &hay[needle_start..];
  hay.matches(needle).count() >= 5
}

/// Removes reasoning the model wrote into its answer.
pub fn strip_thinking(text: &str) -> String {
  let mut s = text.to_string();
  for (open, close) in [("<think>", "</think>"), ("<thinking>", "</thinking>"), ("<reasoning>", "</reasoning>")] {
    while let Some(a) = s.find(open) {
      match s[a..].find(close) {
        Some(b) => s.replace_range(a..a + b + close.len(), ""),
        // Thinking that never ended: everything after it is thinking.
        None => s.truncate(a),
      }
    }
    // Some templates put only the closing tag in the answer.
    if let Some(b) = s.find(close) {
      s.replace_range(..b + close.len(), "");
    }
  }
  s.trim().to_string()
}

/// Rough token count without the model's tokenizer: Latin text ~4 characters per token, Cyrillic and other
/// alphabets ~2.6, CJK ~1 character per token. Erring on the high side keeps prompts inside the context.
pub fn estimate_tokens(text: &str) -> u32 {
  let mut t = 0f64;
  for c in text.chars() {
    t += match c as u32 {
      0..=0x7F => 0.27,
      0x80..=0x2FF => 0.35,
      0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF => 1.1,
      _ => 0.42,
    };
  }
  t.ceil() as u32 + 1
}

/// A picture sent along with the user's message (a page of a scan for a vision model).
#[derive(Clone, Copy)]
pub struct Image<'a> {
  pub bytes: &'a [u8],
  /// "image/jpeg", "image/png".
  pub mime: &'a str,
}

fn base64_of(bytes: &[u8]) -> String {
  use base64::Engine;
  base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub async fn chat(ep: &Endpoint, req: &Request, live: &Stream<'_>) -> Result<Reply, LlmError> {
  chat_with_images(ep, req, &[], live).await
}

/// A request with pictures: Ollama gets them in the message's "images", OpenAI-compatible servers as
/// "image_url" parts with data URLs (LM Studio, llama.cpp server, vLLM).
pub async fn chat_with_images(ep: &Endpoint, req: &Request, images: &[Image<'_>], live: &Stream<'_>) -> Result<Reply, LlmError> {
  if live.cancel.load(Ordering::Relaxed) {
    return Err(LlmError::Cancelled);
  }
  match ep.kind {
    EndpointKind::Ollama => chat_ollama(ep, req, images, live).await,
    EndpointKind::Openai => chat_openai(ep, req, images, live).await,
  }
}

/// Time for the first piece of an answer: the server may be loading the model and reading a long prompt.
const FIRST_CHUNK: Duration = Duration::from_secs(900);
/// Time between pieces once the answer flows.
const NEXT_CHUNK: Duration = Duration::from_secs(240);

struct Collect {
  text: String,
  thinking_chars: usize,
  tokens: u32,
  first_token: Option<Instant>,
}

impl Collect {
  fn new() -> Self {
    Self { text: String::new(), thinking_chars: 0, tokens: 0, first_token: None }
  }

  fn add(&mut self, piece: &str, req: &Request, live: &Stream<'_>) -> Result<(), LlmError> {
    if piece.is_empty() {
      return Ok(());
    }
    self.first_token.get_or_insert_with(Instant::now);
    self.text.push_str(piece);
    self.tokens += 1;
    if self.tokens.is_multiple_of(8) {
      (live.on_tokens)(self.tokens);
    }
    if req.max_bytes > 0 && self.text.len() > req.max_bytes {
      return Err(LlmError::Runaway("ответ намного длиннее ожидаемого".into()));
    }
    if self.tokens.is_multiple_of(64) && looks_looping(&self.text) {
      return Err(LlmError::Runaway("модель повторяет один и тот же текст".into()));
    }
    Ok(())
  }

  fn think(&mut self, piece: &str) -> Result<(), LlmError> {
    self.first_token.get_or_insert_with(Instant::now);
    self.thinking_chars += piece.len();
    // Reasoning that goes on and on is a loop too.
    if self.thinking_chars > 200_000 {
      return Err(LlmError::Runaway("рассуждения модели не заканчиваются".into()));
    }
    Ok(())
  }

  fn finish(self, prompt_tokens: Option<u32>, output_tokens: Option<u32>) -> Reply {
    let seconds = self.first_token.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
    let text = strip_thinking(&self.text);
    Reply { output_tokens: output_tokens.unwrap_or_else(|| estimate_tokens(&text)), text, prompt_tokens, seconds }
  }
}

async fn chat_ollama(ep: &Endpoint, req: &Request, images: &[Image<'_>], live: &Stream<'_>) -> Result<Reply, LlmError> {
  let url = format!("{}/api/chat", ollama_base(&ep.url));
  let key = format!("{}|{}", ep.url, ep.model);
  let send_think = !no_think_field().lock().unwrap().contains(&key);
  let mut user = json!({ "role": "user", "content": req.user });
  if !images.is_empty() {
    user["images"] = json!(images.iter().map(|i| base64_of(i.bytes)).collect::<Vec<_>>());
  }
  let mut body = json!({
    "model": ep.model,
    "messages": [
      { "role": "system", "content": req.system },
      user,
    ],
    "stream": true,
    "keep_alive": "30m",
    "options": {
      "temperature": req.temperature,
      "top_p": 0.9,
      "repeat_penalty": 1.05,
      "num_ctx": ep.context_size,
      "num_predict": req.max_tokens,
    },
  });
  if req.json {
    body["format"] = json!("json");
  }
  if send_think {
    body["think"] = json!(ep.thinking);
  }
  let resp = with_auth(client().post(&url), ep)
    .header("Content-Type", "application/json")
    .body(body.to_string())
    .send()
    .await
    .map_err(connection_error)?;
  if !resp.status().is_success() {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    // Older servers and models without a thinking switch reject the field: try once more without it.
    if send_think && text.contains("think") {
      no_think_field().lock().unwrap().insert(key);
      return Box::pin(chat_ollama(ep, req, images, live)).await;
    }
    return Err(LlmError::Server(error_text(status, &text)));
  }
  let mut resp = resp;
  let mut lines = Lines { buf: Vec::new() };
  let mut got = Collect::new();
  let (mut prompt_tokens, mut output_tokens) = (None, None);
  let mut limit = FIRST_CHUNK;
  loop {
    let Some(bytes) = next_chunk(&mut resp, live.cancel, limit).await? else { break };
    limit = NEXT_CHUNK;
    for line in lines.push(&bytes) {
      let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
      if let Some(e) = v.get("error").and_then(Value::as_str) {
        return Err(LlmError::Server(short(e)));
      }
      if let Some(t) = v.pointer("/message/thinking").and_then(Value::as_str) {
        got.think(t)?;
      }
      if let Some(t) = v.pointer("/message/content").and_then(Value::as_str) {
        got.add(t, req, live)?;
      }
      if v.get("done").and_then(Value::as_bool) == Some(true) {
        prompt_tokens = v.get("prompt_eval_count").and_then(Value::as_u64).map(|n| n as u32);
        output_tokens = v.get("eval_count").and_then(Value::as_u64).map(|n| n as u32);
        if v.get("done_reason").and_then(Value::as_str) == Some("length") && got.text.trim().is_empty() {
          return Err(LlmError::Runaway("ответ не уместился в лимит".into()));
        }
      }
    }
  }
  if let Some(line) = lines.rest()
    && let Ok(v) = serde_json::from_str::<Value>(&line)
    && let Some(t) = v.pointer("/message/content").and_then(Value::as_str)
  {
    got.add(t, req, live)?;
  }
  Ok(got.finish(prompt_tokens, output_tokens))
}

async fn chat_openai(ep: &Endpoint, req: &Request, images: &[Image<'_>], live: &Stream<'_>) -> Result<Reply, LlmError> {
  let url = format!("{}/chat/completions", openai_base(&ep.url));
  let content = if images.is_empty() {
    json!(req.user)
  } else {
    let mut parts = vec![json!({ "type": "text", "text": req.user })];
    for i in images {
      parts.push(json!({ "type": "image_url", "image_url": { "url": format!("data:{};base64,{}", i.mime, base64_of(i.bytes)) } }));
    }
    json!(parts)
  };
  let mut body = json!({
    "model": ep.model,
    "messages": [
      { "role": "system", "content": req.system },
      { "role": "user", "content": content },
    ],
    "stream": true,
    "stream_options": { "include_usage": true },
    "temperature": req.temperature,
    "top_p": 0.9,
    "max_tokens": req.max_tokens,
  });
  if !ep.thinking {
    // llama.cpp and vLLM pass this to the chat template (Qwen3 and similar stop thinking); others ignore it.
    body["chat_template_kwargs"] = json!({ "enable_thinking": false });
  }
  let send = |body: &Value| {
    with_auth(client().post(&url), ep).header("Content-Type", "application/json").body(body.to_string()).send()
  };
  let mut resp = send(&body).await.map_err(connection_error)?;
  if resp.status().as_u16() == 400 || resp.status().as_u16() == 422 {
    // A strict server may refuse the optional fields: once more with the bare minimum.
    let text = resp.text().await.unwrap_or_default();
    if text.contains("stream_options") || text.contains("chat_template_kwargs") || text.contains("top_p") {
      let obj = body.as_object_mut().unwrap();
      obj.remove("stream_options");
      obj.remove("chat_template_kwargs");
      obj.remove("top_p");
      resp = send(&body).await.map_err(connection_error)?;
    } else {
      return Err(LlmError::Server(error_text(reqwest::StatusCode::BAD_REQUEST, &text)));
    }
  }
  if !resp.status().is_success() {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    return Err(LlmError::Server(error_text(status, &text)));
  }
  let streaming = resp
    .headers()
    .get("content-type")
    .and_then(|v| v.to_str().ok())
    .is_some_and(|v| v.contains("event-stream"));
  let mut got = Collect::new();
  let (mut prompt_tokens, mut output_tokens) = (None, None);
  if !streaming {
    // Some servers ignore "stream": the whole answer at once.
    let text = resp.text().await.map_err(connection_error)?;
    let v: Value = serde_json::from_str(&text).map_err(|_| LlmError::Server(short(&text)))?;
    if let Some(t) = v.pointer("/choices/0/message/content").and_then(Value::as_str) {
      got.add(t, req, live)?;
    }
    prompt_tokens = v.pointer("/usage/prompt_tokens").and_then(Value::as_u64).map(|n| n as u32);
    output_tokens = v.pointer("/usage/completion_tokens").and_then(Value::as_u64).map(|n| n as u32);
    return Ok(got.finish(prompt_tokens, output_tokens));
  }
  let mut lines = Lines { buf: Vec::new() };
  let mut limit = FIRST_CHUNK;
  'read: loop {
    let Some(bytes) = next_chunk(&mut resp, live.cancel, limit).await? else { break };
    limit = NEXT_CHUNK;
    for line in lines.push(&bytes) {
      let Some(data) = line.strip_prefix("data:") else { continue };
      let data = data.trim();
      if data == "[DONE]" {
        break 'read;
      }
      let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
      if let Some(e) = v.get("error") {
        let msg = e.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| e.to_string());
        return Err(LlmError::Server(short(&msg)));
      }
      for key in ["/choices/0/delta/reasoning_content", "/choices/0/delta/reasoning"] {
        if let Some(t) = v.pointer(key).and_then(Value::as_str) {
          got.think(t)?;
        }
      }
      if let Some(t) = v.pointer("/choices/0/delta/content").and_then(Value::as_str) {
        got.add(t, req, live)?;
      }
      if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
        prompt_tokens = u.get("prompt_tokens").and_then(Value::as_u64).map(|n| n as u32);
        output_tokens = u.get("completion_tokens").and_then(Value::as_u64).map(|n| n as u32);
      }
    }
  }
  Ok(got.finish(prompt_tokens, output_tokens))
}

// ---------------------------------------------------------------- what the server offers

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
  pub ok: bool,
  pub models: Vec<String>,
  pub context_size: Option<u32>,
  pub reply: Option<String>,
  pub ms: u64,
  pub error: Option<String>,
}

pub(crate) async fn get_json(ep: &Endpoint, url: &str) -> Result<Value, LlmError> {
  let resp = with_auth(client().get(url), ep).timeout(Duration::from_secs(20)).send().await.map_err(connection_error)?;
  json_of(resp).await
}

pub(crate) async fn post_json(ep: &Endpoint, url: &str, body: &Value) -> Result<Value, LlmError> {
  let resp = with_auth(client().post(url), ep)
    .header("Content-Type", "application/json")
    .timeout(Duration::from_secs(20))
    .body(body.to_string())
    .send()
    .await
    .map_err(connection_error)?;
  json_of(resp).await
}

async fn json_of(resp: reqwest::Response) -> Result<Value, LlmError> {
  let status = resp.status();
  let text = resp.text().await.map_err(connection_error)?;
  if !status.is_success() {
    return Err(LlmError::Server(error_text(status, &text)));
  }
  serde_json::from_str(&text).map_err(|_| LlmError::Server(short(&text)))
}

pub async fn models(ep: &Endpoint) -> Result<Vec<String>, LlmError> {
  let mut names: Vec<String> = match ep.kind {
    EndpointKind::Ollama => {
      let v = get_json(ep, &format!("{}/api/tags", ollama_base(&ep.url))).await?;
      v.get("models")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|m| m.get("name").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default()
    }
    EndpointKind::Openai => {
      let v = get_json(ep, &format!("{}/models", openai_base(&ep.url))).await?;
      v.get("data")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default()
    }
  };
  names.sort();
  names.dedup();
  Ok(names)
}

/// The context the server has (or the model allows), when the server tells.
pub async fn context_size(ep: &Endpoint) -> Option<u32> {
  match ep.kind {
    EndpointKind::Ollama => {
      let body = json!({ "model": ep.model }).to_string();
      let resp = with_auth(client().post(format!("{}/api/show", ollama_base(&ep.url))), ep)
        .header("Content-Type", "application/json")
        .timeout(Duration::from_secs(20))
        .body(body)
        .send()
        .await
        .ok()?;
      let v: Value = serde_json::from_str(&resp.text().await.ok()?).ok()?;
      let info = v.get("model_info")?.as_object()?;
      info.iter().find(|(k, _)| k.ends_with(".context_length")).and_then(|(_, v)| v.as_u64()).map(|n| n as u32)
    }
    EndpointKind::Openai => {
      let root = server_root(&ep.url);
      // llama.cpp server
      if let Ok(v) = get_json(ep, &format!("{root}/props")).await
        && let Some(n) = v.pointer("/default_generation_settings/n_ctx").and_then(Value::as_u64)
      {
        return Some(n as u32);
      }
      // LM Studio
      if let Ok(v) = get_json(ep, &format!("{root}/api/v0/models/{}", ep.model)).await {
        for key in ["loaded_context_length", "max_context_length"] {
          if let Some(n) = v.get(key).and_then(Value::as_u64) {
            return Some(n as u32);
          }
        }
      }
      // vLLM
      if let Ok(v) = get_json(ep, &format!("{}/models", openai_base(&ep.url))).await {
        let found = v.get("data").and_then(Value::as_array).and_then(|a| {
          a.iter().find(|m| m.get("id").and_then(Value::as_str) == Some(ep.model.as_str()))?.get("max_model_len")?.as_u64()
        });
        if let Some(n) = found {
          return Some(n as u32);
        }
      }
      None
    }
  }
}

/// "Проверить связь": the models on the server, and a tiny real request when a model is chosen.
pub async fn probe(ep: &Endpoint) -> ProbeResult {
  let started = Instant::now();
  let mut result = ProbeResult::default();
  match models(ep).await {
    Ok(m) => result.models = m,
    Err(e) => {
      result.error = Some(e.describe());
      result.ms = started.elapsed().as_millis() as u64;
      return result;
    }
  }
  if ep.model.trim().is_empty() {
    result.ok = true;
    result.ms = started.elapsed().as_millis() as u64;
    return result;
  }
  result.context_size = context_size(ep).await;
  let cancel = AtomicBool::new(false);
  let live = Stream { cancel: &cancel, on_tokens: &|_| {} };
  let req = Request {
    system: "You are a translator. Answer with the translation only.".into(),
    user: "Translate into Russian: \"The lighthouse keeper waved at the passing ship.\"".into(),
    temperature: 0.2,
    max_tokens: 200,
    json: false,
    max_bytes: 4000,
  };
  let t = Instant::now();
  match chat(ep, &req, &live).await {
    Ok(r) => {
      result.ok = true;
      result.reply = Some(r.text);
    }
    Err(e) => result.error = Some(e.describe()),
  }
  result.ms = t.elapsed().as_millis() as u64;
  result
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn bases() {
    assert_eq!(openai_base("http://10.0.0.5:1234"), "http://10.0.0.5:1234/v1");
    assert_eq!(openai_base("http://10.0.0.5:1234/v1/"), "http://10.0.0.5:1234/v1");
    assert_eq!(openai_base("http://h:8080/custom/v1"), "http://h:8080/custom/v1");
    assert_eq!(server_root("http://h:1234/v1"), "http://h:1234");
    assert_eq!(ollama_base("http://h:11434/api/"), "http://h:11434");
  }

  #[test]
  fn thinking_is_removed() {
    assert_eq!(strip_thinking("<think>hmm\nok</think>\n\nОтвет"), "Ответ");
    assert_eq!(strip_thinking("reasoning…</think>Ответ"), "Ответ");
    assert_eq!(strip_thinking("Ответ<think>never ends"), "Ответ");
  }

  #[test]
  fn loops_are_noticed() {
    let mut s = String::from("Начало текста. ");
    for _ in 0..40 {
      s.push_str("И снова то же самое предложение. ");
    }
    assert!(looks_looping(&s));
    let normal: String = (0..200).map(|i| format!("Фраза номер {i}. ")).collect();
    assert!(!looks_looping(&normal));
  }

  #[test]
  fn token_estimates_are_sane() {
    let en = estimate_tokens("The quick brown fox jumps over the lazy dog.");
    let ru = estimate_tokens("Съешь же ещё этих мягких французских булок.");
    assert!((10..=16).contains(&en), "{en}");
    assert!(ru > en);
  }
}

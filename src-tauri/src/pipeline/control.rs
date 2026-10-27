//! The control OCR: Tesseract (tesseract.js) in the app's own window reads the same page picture as the vision
//! model on the server. It is plain and literal — it does not invent text — so where the two readings differ the
//! page is worth a second look, and lines the model skipped are found. The job asks the window with an event and
//! waits for the answer command; without a window (or when it does not answer) a page goes without the control.

use super::Emit;
use crate::book::scan::Rect;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ControlLine {
  /// Pixels of the image sent.
  pub bbox: Rect,
  pub text: String,
  /// 0..100, as Tesseract reports it.
  pub confidence: f32,
  /// Tesseract's paragraph (counted over the page, in its own order).
  #[serde(default)]
  pub paragraph: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ControlResult {
  pub width: u32,
  pub height: u32,
  pub lines: Vec<ControlLine>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ControlRequest {
  request_id: u64,
  image: String,
  mime: String,
  langs: String,
}

/// Reads a page directly (tests): image bytes, Tesseract languages.
pub type Reader = Arc<dyn Fn(&[u8], &str) -> Option<ControlResult> + Send + Sync>;

/// How long one page may take in the window (a phone reads a big page in tens of seconds).
const PAGE_TIMEOUT: Duration = Duration::from_secs(240);

#[derive(Default)]
pub struct ControlOcr {
  pending: Mutex<HashMap<u64, oneshot::Sender<Option<ControlResult>>>>,
  next: AtomicU64,
  /// Tesseract languages the window has data for; empty — no window ready.
  langs: Mutex<Vec<String>>,
  reader: Option<Reader>,
}

impl ControlOcr {
  #[cfg(test)]
  pub fn with_reader(reader: Reader, langs: Vec<String>) -> Self {
    Self { reader: Some(reader), langs: Mutex::new(langs), ..Default::default() }
  }

  /// The window has its Tesseract ready for these languages.
  pub fn ready(&self, langs: Vec<String>) {
    *self.langs.lock().unwrap() = langs;
  }

  pub fn languages(&self) -> Vec<String> {
    self.langs.lock().unwrap().clone()
  }

  /// The window's answer to request `id` (None — it could not read the page).
  pub fn answer(&self, id: u64, result: Option<ControlResult>) {
    if let Some(tx) = self.pending.lock().unwrap().remove(&id) {
      let _ = tx.send(result);
    }
  }

  /// Tesseract's reading of a page, or None when there is no window, no data for the language, an error or no
  /// answer in time.
  pub async fn read(&self, emit: &Emit, image: &[u8], mime: &str, langs: &str, stop: &AtomicBool) -> Option<ControlResult> {
    if let Some(reader) = &self.reader {
      return reader(image, langs);
    }
    if self.languages().is_empty() {
      return None;
    }
    let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
    let (tx, mut rx) = oneshot::channel();
    self.pending.lock().unwrap().insert(id, tx);
    let request = ControlRequest {
      request_id: id,
      image: {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(image)
      },
      mime: mime.to_string(),
      langs: langs.to_string(),
    };
    if let Ok(v) = serde_json::to_value(request) {
      emit("ocr-control-request", v);
    }
    let started = Instant::now();
    loop {
      tokio::select! {
        r = &mut rx => return r.ok().flatten(),
        _ = tokio::time::sleep(Duration::from_millis(250)) => {
          if stop.load(Ordering::Relaxed) || started.elapsed() > PAGE_TIMEOUT {
            self.pending.lock().unwrap().remove(&id);
            if started.elapsed() > PAGE_TIMEOUT {
              log::warn!("control OCR: no answer for request {id}");
            }
            return None;
          }
        }
      }
    }
  }
}

/// Tesseract's language codes for a book language: the language itself, plus English for the Latin words books in
/// other scripts are full of — when the window has their data.
pub fn tesseract_langs(lang: &str, available: &[String]) -> Option<String> {
  let code = match crate::book::lang::normalize(lang).as_str() {
    "en" => "eng",
    "ru" => "rus",
    "uk" => "ukr",
    "be" => "bel",
    "de" => "deu",
    "fr" => "fra",
    "es" => "spa",
    "it" => "ita",
    "pl" => "pol",
    "pt" => "por",
    "nl" => "nld",
    "cs" => "ces",
    "sk" => "slk",
    "bg" => "bul",
    "sr" => "srp",
    "hr" => "hrv",
    "sv" => "swe",
    "nb" => "nor",
    "da" => "dan",
    "fi" => "fin",
    "hu" => "hun",
    "ro" => "ron",
    "el" => "ell",
    "tr" => "tur",
    _ => return None,
  };
  if !available.iter().any(|a| a == code) {
    return None;
  }
  if code != "eng" && available.iter().any(|a| a == "eng") {
    Some(format!("{code}+eng"))
  } else {
    Some(code.to_string())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn languages_for_tesseract() {
    let have = vec!["eng".to_string(), "rus".to_string()];
    assert_eq!(tesseract_langs("ru", &have).as_deref(), Some("rus+eng"));
    assert_eq!(tesseract_langs("en-GB", &have).as_deref(), Some("eng"));
    assert_eq!(tesseract_langs("de", &have), None);
  }

  #[tokio::test]
  async fn the_window_answers_or_the_page_goes_without() {
    let control = Arc::new(ControlOcr::default());
    let emit: Emit = Arc::new(|_: &str, _| {});
    let stop = AtomicBool::new(false);
    // No window ready: nothing asked, nothing awaited.
    assert!(control.read(&emit, b"img", "image/png", "eng", &stop).await.is_none());
    // A window that answers every request at once.
    control.ready(vec!["eng".into()]);
    let c2 = control.clone();
    let answering: Emit = Arc::new(move |_: &str, v| {
      let id = v["requestId"].as_u64().unwrap();
      let c3 = c2.clone();
      std::thread::spawn(move || {
        c3.answer(
          id,
          Some(ControlResult {
            width: 10,
            height: 10,
            lines: vec![ControlLine { bbox: [0.0, 0.0, 5.0, 5.0], text: "ok".into(), confidence: 90.0, paragraph: 0 }],
          }),
        )
      });
    });
    let r = control.read(&answering, b"img", "image/png", "eng", &stop).await.unwrap();
    assert_eq!(r.lines[0].text, "ok");
  }
}

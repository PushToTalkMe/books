//! A project is one book being translated: its options, the progress of each stage, the translation of every
//! unit and what the app learned reading the book (the "bible": synopsis, style guide, glossary).
//! The shapes here are what the interface sees (src/api/types.ts) and what is kept on disk.

use crate::book::scan::ScanKind;
use crate::book::{Chapter, Format, Unit, UnitKind};
use crate::llm::Endpoint;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
  #[serde(default)]
  pub endpoints: Vec<Endpoint>,
  #[serde(default)]
  pub translator: Option<String>,
  #[serde(default)]
  pub reviewer: Option<String>,
  #[serde(default)]
  pub editor: Option<String>,
  /// The endpoint with a vision model that reads scanned pages.
  #[serde(default)]
  pub recognizer: Option<String>,
  /// Check the recognizer with the built-in Tesseract of the app's window.
  #[serde(default = "yes")]
  pub control_ocr: bool,
  #[serde(default = "default_target")]
  pub target_lang: String,
  #[serde(default)]
  pub font_dir: String,
  /// calibre's folder (with calibre-debug) for KFX; '' — found on its own.
  #[serde(default)]
  pub calibre_dir: String,
}

fn default_target() -> String {
  "ru".into()
}

fn yes() -> bool {
  true
}

impl Default for Settings {
  fn default() -> Self {
    Self {
      endpoints: Vec::new(),
      translator: None,
      reviewer: None,
      editor: None,
      recognizer: None,
      control_ocr: true,
      target_lang: default_target(),
      font_dir: String::new(),
      calibre_dir: String::new(),
    }
  }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
  Fast,
  Standard,
  Best,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectOptions {
  pub source_lang: String,
  pub target_lang: String,
  pub quality: Quality,
  pub analysis: bool,
  pub review: bool,
  pub polish: bool,
  pub pause_for_glossary: bool,
  /// Scans: stop after recognition for the user to check the pages.
  #[serde(default = "yes")]
  pub pause_after_ocr: bool,
  pub chunk_tokens: u32,
  #[serde(default)]
  pub notes: String,
  #[serde(default)]
  pub translator: Option<String>,
  #[serde(default)]
  pub reviewer: Option<String>,
  #[serde(default)]
  pub editor: Option<String>,
}

impl ProjectOptions {
  pub fn new(source_lang: String, target_lang: String) -> Self {
    Self {
      source_lang,
      target_lang,
      quality: Quality::Standard,
      analysis: true,
      review: true,
      polish: false,
      pause_for_glossary: false,
      pause_after_ocr: true,
      chunk_tokens: 1200,
      notes: String::new(),
      translator: None,
      reviewer: None,
      editor: None,
    }
  }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
  Idle,
  Running,
  Paused,
  /// Stopped for the user to check something: the recognized pages or the glossary (`ProjectMeta::waiting`).
  Waiting,
  Done,
  Error,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum StageKey {
  /// Scans only: reading the page pictures.
  Ocr,
  /// Scans only: the text model marks the printed table of contents and the chapter titles.
  Structure,
  Analysis,
  Glossary,
  Translate,
  Review,
  Polish,
  Final,
}

impl StageKey {
  pub const ALL: [StageKey; 8] = [
    StageKey::Ocr,
    StageKey::Structure,
    StageKey::Analysis,
    StageKey::Glossary,
    StageKey::Translate,
    StageKey::Review,
    StageKey::Polish,
    StageKey::Final,
  ];

  /// Share of the whole job, for the overall progress and the time estimate.
  pub fn weight(self) -> f64 {
    match self {
      StageKey::Ocr => 0.3,
      StageKey::Structure => 0.03,
      StageKey::Analysis => 0.14,
      StageKey::Glossary => 0.04,
      StageKey::Translate => 0.46,
      StageKey::Review => 0.2,
      StageKey::Polish => 0.12,
      StageKey::Final => 0.04,
    }
  }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StageState {
  Pending,
  Running,
  Done,
  Skipped,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageInfo {
  pub key: StageKey,
  pub state: StageState,
  pub done: u32,
  pub total: u32,
}

/// project.json
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMeta {
  pub id: String,
  pub title: String,
  pub authors: Vec<String>,
  pub format: Format,
  pub file_name: String,
  pub created_at: u64,
  pub updated_at: u64,
  pub options: ProjectOptions,
  pub status: JobStatus,
  #[serde(default)]
  pub error: Option<String>,
  pub stages: Vec<StageInfo>,
  #[serde(default)]
  pub warnings: Vec<String>,
  #[serde(default)]
  pub declared_lang: Option<String>,
  #[serde(default)]
  pub detected_lang: Option<String>,
  pub units: u32,
  pub words: u64,
  /// Units with a translation; kept here so the library needn't open every book's work file.
  #[serde(default)]
  pub translated: u32,
  /// Set for a book whose pages are pictures: its units come from recognition (ocr.json).
  #[serde(default)]
  pub scan: Option<ScanKind>,
  #[serde(default)]
  pub pages: u32,
  /// With status Waiting: what the user is asked to check (Ocr — the pages, Glossary).
  #[serde(default)]
  pub waiting: Option<StageKey>,
  /// Fingerprint of the recognized pages the current units were built from.
  #[serde(default)]
  pub scan_hash: Option<u64>,
  /// Fingerprint of the pages' text the structure stage last marked (it marks again when the text changes).
  #[serde(default)]
  pub structure_hash: Option<u64>,
}

impl ProjectMeta {
  pub fn stage(&self, key: StageKey) -> Option<&StageInfo> {
    self.stages.iter().find(|s| s.key == key)
  }

  pub fn stage_mut(&mut self, key: StageKey) -> &mut StageInfo {
    if !self.stages.iter().any(|s| s.key == key) {
      self.stages.push(StageInfo { key, state: StageState::Pending, done: 0, total: 0 });
    }
    self.stages.iter_mut().find(|s| s.key == key).unwrap()
  }

  pub fn enabled(&self, key: StageKey) -> bool {
    let o = &self.options;
    match key {
      StageKey::Ocr | StageKey::Structure => self.scan.is_some(),
      StageKey::Analysis | StageKey::Glossary => o.analysis,
      StageKey::Translate => true,
      StageKey::Review => o.review,
      StageKey::Polish => o.polish,
      // Cheap (only mismatches go to the model) and catches names that drifted: whenever there is a review.
      StageKey::Final => o.review || o.polish,
    }
  }

  /// Overall progress 0..1 over the enabled stages.
  pub fn progress(&self) -> f64 {
    let mut total = 0.0;
    let mut done = 0.0;
    for key in StageKey::ALL {
      if !self.enabled(key) {
        continue;
      }
      total += key.weight();
      if let Some(s) = self.stage(key) {
        done += key.weight()
          * match s.state {
            StageState::Done | StageState::Skipped => 1.0,
            _ if s.total > 0 => (s.done as f64 / s.total as f64).min(1.0),
            _ => 0.0,
          };
      }
    }
    if total > 0.0 { done / total } else { 0.0 }
  }

  /// The stage running now or the first one not finished.
  pub fn current_stage(&self) -> Option<StageKey> {
    StageKey::ALL.into_iter().find(|k| {
      self.enabled(*k) && self.stage(*k).is_none_or(|s| matches!(s.state, StageState::Pending | StageState::Running))
    })
  }
}

/// book.json — the units as parsed on import (parsing again would give the same).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BookUnits {
  pub chapters: Vec<Chapter>,
  pub units: Vec<Unit>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum UnitStatus {
  #[default]
  Pending,
  Draft,
  Reviewed,
  Polished,
  Edited,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
  Minor,
  Major,
  Critical,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
  pub kind: String,
  pub severity: Severity,
  pub text: String,
  /// "check" for the automatic checks, else the stage key.
  pub stage: String,
  pub fixed: bool,
}

/// The translation of one unit and where it is in the pipeline.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UnitWork {
  /// The current best translation.
  #[serde(default)]
  pub text: Option<String>,
  #[serde(default)]
  pub draft: Option<String>,
  #[serde(default)]
  pub status: UnitStatus,
  #[serde(default)]
  pub locked: bool,
  #[serde(default)]
  pub issues: Vec<Issue>,
  #[serde(default)]
  pub reviewed: bool,
  #[serde(default)]
  pub polished: bool,
  #[serde(default)]
  pub checked: bool,
}

impl UnitWork {
  /// Back to the start: the next run translates it again.
  pub fn reset(&mut self) {
    *self = UnitWork::default();
  }

  pub fn open_issues(&self) -> usize {
    self.issues.iter().filter(|i| !i.fixed).count()
  }
}

/// work.json — one entry per unit, by id.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Work {
  pub units: Vec<UnitWork>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
  Character,
  Place,
  Organization,
  Term,
  Other,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GlossaryEntry {
  pub id: String,
  pub source: String,
  #[serde(default)]
  pub target: String,
  pub kind: EntryKind,
  /// "m", "f", "n", "pl".
  #[serde(default)]
  pub gender: Option<String>,
  #[serde(default)]
  pub note: String,
  #[serde(default)]
  pub aliases: Vec<String>,
  #[serde(default)]
  pub count: u32,
  #[serde(default)]
  pub locked: bool,
}

/// bible.json
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Bible {
  #[serde(default)]
  pub synopsis: String,
  #[serde(default)]
  pub style: String,
  /// One per chapter, filled as the analysis goes.
  #[serde(default)]
  pub chapter_summaries: Vec<String>,
  #[serde(default)]
  pub glossary: Vec<GlossaryEntry>,
  /// Who tells the story, as the analysis understood it.
  #[serde(default)]
  pub narrator: String,
}

// ---------------------------------------------------------------- what the interface gets

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
  pub id: String,
  pub title: String,
  pub authors: Vec<String>,
  pub format: Format,
  pub file_name: String,
  pub created_at: u64,
  pub updated_at: u64,
  pub source_lang: String,
  pub target_lang: String,
  pub status: JobStatus,
  pub stage: Option<StageKey>,
  pub progress: f64,
  pub units: u32,
  pub translated: u32,
  pub words: u64,
  pub error: Option<String>,
  pub scan: Option<ScanKind>,
  pub pages: u32,
  pub waiting: Option<StageKey>,
}

impl From<&ProjectMeta> for ProjectSummary {
  fn from(m: &ProjectMeta) -> Self {
    Self {
      id: m.id.clone(),
      title: m.title.clone(),
      authors: m.authors.clone(),
      format: m.format,
      file_name: m.file_name.clone(),
      created_at: m.created_at,
      updated_at: m.updated_at,
      source_lang: m.options.source_lang.clone(),
      target_lang: m.options.target_lang.clone(),
      status: m.status,
      stage: if m.status == JobStatus::Done { None } else { m.current_stage() },
      progress: m.progress(),
      units: m.units,
      translated: m.translated,
      words: m.words,
      error: m.error.clone(),
      scan: m.scan,
      pages: m.pages,
      waiting: if m.status == JobStatus::Waiting { m.waiting } else { None },
    }
  }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChapterInfo {
  pub index: u32,
  pub title: String,
  pub units: u32,
  pub translated: u32,
  pub issues: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
  #[serde(flatten)]
  pub summary: ProjectSummary,
  pub options: ProjectOptions,
  pub stages: Vec<StageInfo>,
  pub chapters: Vec<ChapterInfo>,
  pub warnings: Vec<String>,
  pub declared_lang: Option<String>,
  pub detected_lang: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitView {
  pub id: u32,
  pub chapter: u32,
  pub kind: UnitKind,
  pub source: String,
  pub translation: Option<String>,
  pub status: UnitStatus,
  pub issues: Vec<Issue>,
  pub locked: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
  pub time: u64,
  pub level: String,
  pub text: String,
}

pub fn now_ms() -> u64 {
  std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

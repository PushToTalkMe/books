//! Everything on disk lives in the app's data folder:
//!   settings.json
//!   projects/<id>/project.json  source.bin  book.json  work.json  bible.json  log.jsonl
//!   scans also: ocr.json (the recognized pages), pages/0001.jpg … (the page pictures recognition read)
//! Files are replaced atomically (written next to the old one, then renamed): a job killed mid-write, or the
//! power going off after hours of translation, never leaves a broken file behind.

use crate::book::scan::ScanPage;
use crate::project::{Bible, BookUnits, LogEntry, ProjectMeta, Settings, Work};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Store {
  root: PathBuf,
  /// One writer at a time per file kind is enough; it also keeps rename-over-open-file races away on Windows.
  lock: Mutex<()>,
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
  let dir = path.parent().ok_or("bad path")?;
  std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
  let tmp = path.with_extension("tmp");
  {
    let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
  }
  // Windows refuses to rename over a file another process holds open for a moment (antivirus): retry briefly.
  let mut attempt = 0;
  loop {
    match std::fs::rename(&tmp, path) {
      Ok(()) => return Ok(()),
      Err(e) if attempt < 10 => {
        attempt += 1;
        log::warn!("rename {}: {e}", path.display());
        std::thread::sleep(std::time::Duration::from_millis(50 * attempt));
      }
      Err(e) => return Err(e.to_string()),
    }
  }
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
  let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
  write_atomic(path, &bytes)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
  let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
  serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

impl Store {
  pub fn new(root: PathBuf) -> Self {
    let _ = std::fs::create_dir_all(root.join("projects"));
    Self { root, lock: Mutex::new(()) }
  }

  fn dir(&self, id: &str) -> PathBuf {
    self.root.join("projects").join(id)
  }

  fn file(&self, id: &str, name: &str) -> PathBuf {
    self.dir(id).join(name)
  }

  // ------------------------------------------------------------ settings

  pub fn settings(&self) -> Settings {
    read_json(&self.root.join("settings.json")).unwrap_or_default()
  }

  pub fn save_settings(&self, s: &Settings) -> Result<(), String> {
    let _g = self.lock.lock().unwrap();
    write_json(&self.root.join("settings.json"), s)
  }

  // ------------------------------------------------------------ projects

  pub fn create(&self, meta: &ProjectMeta, source: &[u8], book: &BookUnits, work: &Work, bible: &Bible) -> Result<(), String> {
    let _g = self.lock.lock().unwrap();
    let id = &meta.id;
    write_atomic(&self.file(id, "source.bin"), source)?;
    write_json(&self.file(id, "book.json"), book)?;
    write_json(&self.file(id, "work.json"), work)?;
    write_json(&self.file(id, "bible.json"), bible)?;
    // project.json last: a project without it is an unfinished import and is not listed.
    write_json(&self.file(id, "project.json"), meta)
  }

  pub fn list(&self) -> Vec<ProjectMeta> {
    let Ok(entries) = std::fs::read_dir(self.root.join("projects")) else { return Vec::new() };
    let mut out: Vec<ProjectMeta> = entries
      .flatten()
      .filter_map(|e| read_json::<ProjectMeta>(&e.path().join("project.json")).ok())
      .collect();
    out.sort_by_key(|m| std::cmp::Reverse(m.updated_at));
    out
  }

  /// Folders left by an import that never finished.
  pub fn clean_unfinished(&self) {
    let Ok(entries) = std::fs::read_dir(self.root.join("projects")) else { return };
    for e in entries.flatten() {
      if e.path().is_dir() && !e.path().join("project.json").exists() {
        let _ = std::fs::remove_dir_all(e.path());
      }
    }
  }

  pub fn meta(&self, id: &str) -> Result<ProjectMeta, String> {
    read_json(&self.file(id, "project.json")).map_err(|_| "Книга не найдена".to_string())
  }

  pub fn save_meta(&self, meta: &ProjectMeta) -> Result<(), String> {
    let _g = self.lock.lock().unwrap();
    write_json(&self.file(&meta.id, "project.json"), meta)
  }

  pub fn source(&self, id: &str) -> Result<Vec<u8>, String> {
    std::fs::read(self.file(id, "source.bin")).map_err(|e| e.to_string())
  }

  pub fn book(&self, id: &str) -> Result<BookUnits, String> {
    read_json(&self.file(id, "book.json"))
  }

  /// A scan's units, built from its recognized pages.
  pub fn save_book(&self, id: &str, book: &BookUnits) -> Result<(), String> {
    let _g = self.lock.lock().unwrap();
    write_json(&self.file(id, "book.json"), book)
  }

  pub fn work(&self, id: &str) -> Result<Work, String> {
    read_json(&self.file(id, "work.json"))
  }

  pub fn save_work(&self, id: &str, work: &Work) -> Result<(), String> {
    let _g = self.lock.lock().unwrap();
    write_json(&self.file(id, "work.json"), work)
  }

  pub fn bible(&self, id: &str) -> Result<Bible, String> {
    read_json(&self.file(id, "bible.json"))
  }

  pub fn save_bible(&self, id: &str, bible: &Bible) -> Result<(), String> {
    let _g = self.lock.lock().unwrap();
    write_json(&self.file(id, "bible.json"), bible)
  }

  // ------------------------------------------------------------ scans

  /// The recognized pages (empty before recognition).
  pub fn ocr(&self, id: &str) -> Vec<ScanPage> {
    read_json(&self.file(id, "ocr.json")).unwrap_or_default()
  }

  pub fn save_ocr(&self, id: &str, pages: &[ScanPage]) -> Result<(), String> {
    let _g = self.lock.lock().unwrap();
    write_json(&self.file(id, "ocr.json"), &pages)
  }

  fn page_path(&self, id: &str, page: u32, ext: &str) -> PathBuf {
    self.dir(id).join("pages").join(format!("{:04}.{ext}", page + 1))
  }

  /// The page picture recognition used (and the review screen shows): bytes and MIME type.
  pub fn page_image(&self, id: &str, page: u32) -> Option<(Vec<u8>, String)> {
    for (ext, mime) in [("jpg", "image/jpeg"), ("png", "image/png"), ("gif", "image/gif"), ("webp", "image/webp")] {
      if let Ok(bytes) = std::fs::read(self.page_path(id, page, ext)) {
        return Some((bytes, mime.to_string()));
      }
    }
    None
  }

  pub fn save_page_image(&self, id: &str, page: u32, bytes: &[u8], mime: &str) -> Result<(), String> {
    let ext = match mime {
      "image/png" => "png",
      "image/gif" => "gif",
      "image/webp" => "webp",
      _ => "jpg",
    };
    write_atomic(&self.page_path(id, page, ext), bytes)
  }

  pub fn delete(&self, id: &str) -> Result<(), String> {
    let _g = self.lock.lock().unwrap();
    let dir = self.dir(id);
    if dir.exists() {
      std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    Ok(())
  }

  // ------------------------------------------------------------ the activity log

  pub fn log(&self, id: &str, entry: &LogEntry) {
    let path = self.file(id, "log.jsonl");
    let Ok(line) = serde_json::to_string(entry) else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
      let _ = writeln!(f, "{line}");
    }
  }

  /// The last `n` entries.
  pub fn read_log(&self, id: &str, n: usize) -> Vec<LogEntry> {
    let Ok(text) = std::fs::read_to_string(self.file(id, "log.jsonl")) else { return Vec::new() };
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.len().saturating_sub(n);
    lines[from..].iter().filter_map(|l| serde_json::from_str(l).ok()).collect()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn atomic_write_replaces() {
    let dir = std::env::temp_dir().join(format!("folio-store-{}", std::process::id()));
    let p = dir.join("a.json");
    write_atomic(&p, b"1").unwrap();
    write_atomic(&p, b"22").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"22");
    assert!(!p.with_extension("tmp").exists());
    let _ = std::fs::remove_dir_all(dir);
  }
}

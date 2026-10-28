//! Kindle's KFX through calibre and jhowell's plugins (mobileread.com threads 272407 and 291290): "KFX Output" makes a
//! KFX from an EPUB — it drives Amazon's Kindle Previewer 3 — and "KFX Input" turns a KFX book (.kfx, .kfx-zip, .kpf,
//! .azw8) into an EPUB. Folio runs calibre's own command line, `calibre-debug -r "<plugin>" -- …`; calibre, the plugins
//! and Kindle Previewer are installed separately (scripts/install.mjs). Desktop only: there is no calibre on Android.
//! Books with DRM are not opened: KFX Input refuses them, and so does Folio.

use regex::Regex;
use serde::Serialize;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KindleStatus {
  /// KFX can work on this system at all (not on Android).
  pub supported: bool,
  /// calibre's folder (with calibre-debug).
  pub calibre: Option<String>,
  pub calibre_version: Option<String>,
  /// The plugins' versions, when they are installed.
  pub kfx_output: Option<String>,
  pub kfx_input: Option<String>,
  /// Kindle Previewer 3, which KFX Output drives (the plugin finds it on its own; this is for the user to see).
  pub previewer: Option<String>,
  /// KFX can be made: calibre with KFX Output.
  pub can_export: bool,
  /// KFX books can be opened: calibre with KFX Input.
  pub can_import: bool,
}

fn exe(name: &str) -> String {
  if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

fn env_path(var: &str) -> Option<PathBuf> {
  std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The folder with calibre's programs: the one in the settings, FOLIO_CALIBRE_DIR (.env in development), PATH, or
/// where calibre's installers put it.
pub fn find_calibre(setting: &str) -> Option<PathBuf> {
  if cfg!(mobile) {
    return None;
  }
  let mut candidates: Vec<PathBuf> = Vec::new();
  if !setting.trim().is_empty() {
    candidates.push(PathBuf::from(setting.trim()));
  }
  candidates.extend(env_path("FOLIO_CALIBRE_DIR"));
  if let Some(path) = std::env::var_os("PATH") {
    candidates.extend(std::env::split_paths(&path));
  }
  if cfg!(windows) {
    for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
      candidates.extend(env_path(var).map(|p| p.join("Calibre2")));
    }
    candidates.extend(env_path("LOCALAPPDATA").map(|p| p.join("Programs").join("Calibre2")));
  } else if cfg!(target_os = "macos") {
    candidates.push("/Applications/calibre.app/Contents/MacOS".into());
  } else {
    candidates.push("/opt/calibre".into());
  }
  candidates.into_iter().find(|d| d.join(exe("calibre-debug")).is_file() && d.join(exe("calibre-customize")).is_file())
}

/// Kindle Previewer 3, where its installer puts it.
pub fn find_previewer() -> Option<PathBuf> {
  if cfg!(mobile) {
    return None;
  }
  let mut candidates: Vec<PathBuf> = env_path("FOLIO_KINDLE_PREVIEWER").into_iter().collect();
  if cfg!(windows) {
    let exe = "Kindle Previewer 3.exe";
    let rel = Path::new("Amazon").join("Kindle Previewer 3").join(exe);
    for var in ["LOCALAPPDATA", "ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
      candidates.extend(env_path(var).map(|p| p.join(&rel)));
    }
    // Where its installer was told to go: the folder in HKCU\Software\Amazon\Kindle Previewer 3 (the plugin looks there too).
    if let Ok(out) = run(Path::new("reg"), &["query".into(), r"HKCU\Software\Amazon\Kindle Previewer 3".into(), "/ve".into()], Duration::from_secs(10))
      && let Some(dir) = out.text.lines().find_map(|l| l.split("REG_SZ").nth(1)).map(str::trim).filter(|d| !d.is_empty())
    {
      candidates.push(Path::new(dir).join(exe));
    }
  } else if cfg!(target_os = "macos") {
    candidates.push("/Applications/Kindle Previewer 3.app".into());
    candidates.extend(env_path("HOME").map(|h| h.join("Applications").join("Kindle Previewer 3.app")));
    // Previewer 4 works too (the plugin's author recommends 3).
    candidates.push("/Applications/Kindle Previewer 4.app".into());
  }
  candidates.into_iter().find(|p| p.exists())
}

/// "KFX Output" → "2.22.0" from `calibre-customize --list-plugins` (a table whose first column — the plugin's
/// type — is in the user's language).
pub fn plugin_versions(list: &str) -> (Option<String>, Option<String>) {
  static RE: OnceLock<Regex> = OnceLock::new();
  let re = RE.get_or_init(|| Regex::new(r"(?m)(?:^|\s{2,}|\t)(KFX (?:Output|Input))\s+\((\d+(?:,\s*\d+)*)\)").unwrap());
  let (mut output, mut input) = (None, None);
  for c in re.captures_iter(list) {
    let version = c[2].split(',').map(str::trim).collect::<Vec<_>>().join(".");
    if &c[1] == "KFX Output" { output = Some(version) } else { input = Some(version) }
  }
  (output, input)
}

/// What is installed. Asking calibre takes a few seconds, so the answer is kept for a while.
pub fn status(setting: &str, refresh: bool) -> KindleStatus {
  static CACHE: Mutex<Option<(String, Instant, KindleStatus)>> = Mutex::new(None);
  if !refresh
    && let Some((s, at, st)) = CACHE.lock().unwrap().as_ref()
    && s == setting
    && at.elapsed() < Duration::from_secs(600)
  {
    return st.clone();
  }
  let st = look(setting);
  *CACHE.lock().unwrap() = Some((setting.to_string(), Instant::now(), st.clone()));
  st
}

fn look(setting: &str) -> KindleStatus {
  let mut st = KindleStatus { supported: !cfg!(mobile), previewer: find_previewer().map(|p| p.display().to_string()), ..Default::default() };
  let Some(dir) = find_calibre(setting) else { return st };
  st.calibre = Some(dir.display().to_string());
  if let Ok(out) = run(&dir.join(exe("ebook-convert")), &["--version".into()], Duration::from_secs(60)) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"calibre\s+([\d.]+)").unwrap());
    st.calibre_version = re.captures(&out.text).map(|c| c[1].to_string());
  }
  if let Ok(out) = run(&dir.join(exe("calibre-customize")), &["--list-plugins".into()], Duration::from_secs(120)) {
    (st.kfx_output, st.kfx_input) = plugin_versions(&out.text);
  }
  st.can_export = st.kfx_output.is_some();
  st.can_import = st.kfx_input.is_some();
  st
}

struct Output {
  ok: bool,
  text: String,
}

/// Runs a program without a console window, collecting what it prints; killed after `timeout`.
fn run(program: &Path, args: &[OsString], timeout: Duration) -> Result<Output, String> {
  let mut cmd = Command::new(program);
  cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).env("PYTHONIOENCODING", "utf-8");
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
  }
  let mut child = cmd.spawn().map_err(|e| format!("не удалось запустить {}: {e}", program.display()))?;
  let readers: Vec<_> = [child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)]
    .into_iter()
    .flatten()
    .map(|mut r| {
      std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = r.read_to_end(&mut b);
        b
      })
    })
    .collect();
  let started = Instant::now();
  let status = loop {
    if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
      break s;
    }
    if started.elapsed() > timeout {
      let _ = child.kill();
      let _ = child.wait();
      // The readers may wait on a program calibre started (Kindle Previewer): they are left to finish alone.
      return Err(format!("calibre не закончил за {} мин — остановлен", timeout.as_secs() / 60));
    }
    std::thread::sleep(Duration::from_millis(200));
  };
  let text = readers.into_iter().map(|t| String::from_utf8_lossy(&t.join().unwrap_or_default()).into_owned()).collect::<Vec<_>>().join("\n");
  Ok(Output { ok: status.success(), text })
}

/// The plugins' own "ERROR: …" lines: they report bad input this way and may still end with success.
fn error_lines(text: &str) -> Vec<&str> {
  text.lines().map(str::trim).filter_map(|l| l.strip_prefix("ERROR:")).map(str::trim).filter(|l| !l.is_empty()).collect()
}

/// The line of calibre's output that says what went wrong, in words the user can act on.
fn explain(what: &str, text: &str) -> String {
  let low = text.to_lowercase();
  if low.contains("drm") {
    return "Книга защищена DRM: KFX Input такие книги не открывает, и Folio тоже. Нужна книга без защиты.".into();
  }
  if low.contains("kindle previewer") && (low.contains("not found") || low.contains("not installed") || low.contains("cannot find") || low.contains("could not find")) {
    return "Не найден Kindle Previewer 3 — без него плагин KFX Output не делает KFX. Установите его (npm run install-tools -- kindle или с сайта Amazon).".into();
  }
  let lines: Vec<&str> = text.lines().map(str::trim).collect();
  // Kindle Previewer's own reason, under "****** Conversion Failure Reason ******".
  let reason = lines
    .iter()
    .position(|l| l.contains("Conversion Failure Reason"))
    .and_then(|i| lines[i + 1..].iter().find(|l| !l.is_empty() && !l.starts_with('*')).copied());
  let errors = error_lines(text);
  let line = reason
    .or_else(|| errors.last().copied())
    .or_else(|| lines.iter().rev().find(|l| l.starts_with("Exception:") || l.starts_with("Error") || l.contains("Error:")).copied())
    .or_else(|| lines.iter().rev().find(|l| !l.is_empty()).copied())
    .unwrap_or("calibre ничего не сообщил");
  let line = line.strip_prefix("Exception:").unwrap_or(line).trim();
  let short: String = line.chars().take(400).collect();
  format!("{what}: {short}")
}

/// calibre, ready to convert.
pub struct Calibre {
  dir: PathBuf,
}

/// How long a conversion may take: Kindle Previewer is slow on big books.
const CONVERT: Duration = Duration::from_secs(45 * 60);

impl Calibre {
  /// The calibre to use, or why there is none.
  pub fn find(setting: &str) -> Result<Calibre, String> {
    if cfg!(mobile) {
      return Err("KFX на телефоне недоступен: для него нужен calibre на компьютере.".into());
    }
    find_calibre(setting).map(|dir| Calibre { dir }).ok_or_else(|| {
      "Для KFX нужен calibre с плагинами KFX Output и KFX Input — он не найден. Установите его (npm run install-tools -- kindle) или укажите его папку в настройках, раздел «Kindle (KFX)».".into()
    })
  }

  fn plugin(&self, plugin: &str, mut args: Vec<OsString>) -> Result<String, String> {
    let mut all: Vec<OsString> = vec!["-r".into(), plugin.into(), "--".into()];
    all.append(&mut args);
    let out = run(&self.dir.join(exe("calibre-debug")), &all, CONVERT)?;
    // The plugins report bad input with "ERROR: …" and may still exit with success.
    if out.ok && error_lines(&out.text).is_empty() { Ok(out.text) } else { Err(explain(&format!("calibre ({plugin}) не справился"), &out.text)) }
  }

  /// EPUB (or DOCX, KPF…) → KFX, as a personal document with approximate page numbers. Returns the plugin's warnings.
  pub fn to_kfx(&self, input: &Path, output: &Path) -> Result<Vec<String>, String> {
    let text = self.plugin("KFX Output", vec!["-p".into(), "0".into(), "-t".into(), input.into(), output.into()])?;
    if !output.is_file() {
      return Err(explain("KFX Output не создал файл", &text));
    }
    Ok(warnings(&text))
  }

  /// KFX (.kfx, .kfx-zip, .kpf, .azw8) → EPUB 3.
  pub fn kfx_to_epub_file(&self, input: &Path, output: &Path) -> Result<Vec<String>, String> {
    let text = self.plugin("KFX Input", vec!["-e".into(), input.into(), output.into()])?;
    if !output.is_file() {
      return Err(explain("KFX Input не создал EPUB", &text));
    }
    Ok(warnings(&text))
  }

  /// Any book calibre reads (FB2…) → EPUB, through calibre's own conversion.
  pub fn to_epub(&self, input: &Path, output: &Path) -> Result<(), String> {
    let out = run(&self.dir.join(exe("ebook-convert")), &[input.into(), output.into()], CONVERT)?;
    if out.ok && output.is_file() { Ok(()) } else { Err(explain("calibre не смог сделать EPUB", &out.text)) }
  }
}

fn warnings(text: &str) -> Vec<String> {
  text
    .lines()
    .map(str::trim)
    .filter_map(|l| l.strip_prefix("WARNING:"))
    .map(|l| format!("KFX: {}", l.trim()))
    .filter(|l| !l.contains("approximate page numbers previously produced"))
    .take(10)
    .collect()
}

/// A folder for one conversion, removed when dropped.
pub struct WorkDir(pub PathBuf);

impl WorkDir {
  pub fn new() -> Result<WorkDir, String> {
    let dir = std::env::temp_dir().join(format!("folio-kfx-{}-{}", std::process::id(), Instant::now().elapsed().as_nanos() ^ rand_part()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("не удалось создать временную папку: {e}"))?;
    Ok(WorkDir(dir))
  }
}

fn rand_part() -> u128 {
  use std::hash::{BuildHasher, Hasher};
  let mut h = std::collections::hash_map::RandomState::new().build_hasher();
  h.write_u64(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64));
  h.finish() as u128
}

impl Drop for WorkDir {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

/// The extension KFX Input expects for these bytes: a KFX container, or a zip of KFX pieces / a Kindle Create package.
pub fn kfx_extension(bytes: &[u8]) -> &'static str {
  if bytes.starts_with(b"CONT") {
    return "kfx";
  }
  let Ok(zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else { return "kfx" };
  let kpf = zip.file_names().any(|n| n.is_ok_and(|n| n.to_lowercase().ends_with(".kdf")));
  if kpf { "kpf" } else { "kfx-zip" }
}

/// Opens a KFX book: its EPUB (from KFX Input) and the plugin's warnings.
pub fn kfx_to_epub(setting: &str, bytes: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
  let calibre = Calibre::find(setting)?;
  let st = status(setting, false);
  if !st.can_import {
    return Err("Чтобы открыть KFX, в calibre нужен плагин KFX Input — он не установлен (npm run install-tools -- kindle).".into());
  }
  let work = WorkDir::new()?;
  let input = work.0.join(format!("book.{}", kfx_extension(bytes)));
  std::fs::write(&input, bytes).map_err(|e| format!("не удалось записать временный файл: {e}"))?;
  let output = work.0.join("book.epub");
  let warnings = calibre.kfx_to_epub_file(&input, &output)?;
  let epub = std::fs::read(&output).map_err(|e| format!("не удалось прочитать EPUB от KFX Input: {e}"))?;
  Ok((epub, warnings))
}

/// Makes a KFX of a written book (EPUB; FB2 goes through calibre's EPUB first). Returns the KFX and warnings.
pub fn book_to_kfx(setting: &str, bytes: &[u8], format: crate::book::Format) -> Result<(Vec<u8>, Vec<String>), String> {
  use crate::book::Format;
  let calibre = Calibre::find(setting)?;
  let st = status(setting, false);
  if !st.can_export {
    return Err("Чтобы сохранить в KFX, в calibre нужен плагин KFX Output — он не установлен (npm run install-tools -- kindle).".into());
  }
  let work = WorkDir::new()?;
  let epub = match format {
    Format::Epub | Format::Kfx => {
      let p = work.0.join("book.epub");
      std::fs::write(&p, bytes).map_err(|e| format!("не удалось записать временный файл: {e}"))?;
      p
    }
    Format::Fb2 | Format::Fb2Zip => {
      let src = work.0.join(if format == Format::Fb2 { "book.fb2" } else { "book.fb2.zip" });
      std::fs::write(&src, bytes).map_err(|e| format!("не удалось записать временный файл: {e}"))?;
      let p = work.0.join("book.epub");
      calibre.to_epub(&src, &p)?;
      p
    }
    Format::Pdf => return Err("PDF в KFX не сохраняется: KFX делается из EPUB и FB2.".into()),
  };
  let out = work.0.join("book.kfx");
  let warnings = calibre.to_kfx(&epub, &out)?;
  let kfx = std::fs::read(&out).map_err(|e| format!("не удалось прочитать KFX: {e}"))?;
  Ok((kfx, warnings))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn plugin_list_in_any_language() {
    let list = "Тип файла                              Package KFX (from KFX Input)                          (2, 34, 2)     False      \n\t Import Amazon KFX format\nВывод для конвертации                  KFX Output                                            (2, 22, 0)     False      \n\t Преобразовать электронные книги в формат KFX\nЗапись метаданных                      Set KFX metadata (from KFX Output)                    (2, 22, 0)     False\nConversion input                       KFX Input                                             (2, 34, 2)     False\n";
    assert_eq!(plugin_versions(list), (Some("2.22.0".into()), Some("2.34.2".into())));
    assert_eq!(plugin_versions("Conversion output    EPUB Output    (9, 17, 0)    False"), (None, None));
  }

  #[test]
  fn errors_name_the_cause() {
    let trace = "Traceback (most recent call last):\n  File \"x\", line 1\nException: Unable to determine KFX container type of book.kfx (01 02 03)\n";
    assert_eq!(explain("calibre (KFX Input) не справился", trace), "calibre (KFX Input) не справился: Unable to determine KFX container type of book.kfx (01 02 03)");
    assert!(explain("x", "Exception: The book is protected by DRM").contains("DRM"));
    // The plugin's own errors, which may come with a successful exit.
    assert_eq!(error_lines("Processing…\nERROR: Output file must have .kfx extension\n"), vec!["Output file must have .kfx extension"]);
    assert_eq!(explain("KFX", "ERROR: Input file does not exist: a.epub"), "KFX: Input file does not exist: a.epub");
    let failure = "****** Conversion Failure Reason ******\nE21027: The book has no content.\n******\nException: Conversion error: E21027";
    assert_eq!(explain("KFX", failure), "KFX: E21027: The book has no content.");
    assert!(explain("KFX", "Amazon Kindle Previewer was not found. That program must be installed").contains("Kindle Previewer 3"));
  }

  #[test]
  fn kfx_kinds() {
    assert_eq!(kfx_extension(b"CONT\x02\x00rest"), "kfx");
    let mut buf = std::io::Cursor::new(Vec::new());
    {
      let mut z = zip::ZipWriter::new(&mut buf);
      z.start_file("resources/book.kdf", zip::write::SimpleFileOptions::default()).unwrap();
      std::io::Write::write_all(&mut z, b"x").unwrap();
      z.finish().unwrap();
    }
    assert_eq!(kfx_extension(buf.get_ref()), "kpf");
    assert_eq!(crate::book::detect(buf.get_ref()), Some(crate::book::Format::Kfx));
  }

  /// A real check that Kindle gets the chapters: a translation whose contents lines lost their link tags (as a model
  /// may drop them) is written, made into KFX and read back with KFX Input — the table of contents must survive.
  /// Run with: cargo test --lib kindle -- --ignored --nocapture
  #[test]
  #[ignore]
  fn kfx_keeps_the_table_of_contents() {
    use crate::book::{UnitKind, WriteOptions, epub};
    use std::collections::HashMap;
    let source = two_chapter_epub();
    let parsed = epub::parse(&source).unwrap();
    // Every unit "translated"; the contents lines without their <a1> tags.
    let translations: HashMap<u32, String> = parsed
      .units
      .iter()
      .map(|u| {
        let t = if u.kind == UnitKind::Toc { crate::book::tagged::plain(&u.text).replace("Chapter", "Глава") } else { u.text.replace("keeper", "смотритель") };
        (u.id, t)
      })
      .collect();
    let opts = WriteOptions { translations: &translations, source_lang: "en", target_lang: "ru" };
    let written = crate::book::write(&source, &opts, &crate::book::Env::default()).unwrap();
    let nav = zip_entry(&written.bytes, "OEBPS/nav.xhtml");
    assert!(nav.contains("<a href=\"c1.xhtml\">Глава One</a>") && nav.contains("<a href=\"c2.xhtml\">Глава Two</a>"), "{nav}");

    let (kfx, _) = book_to_kfx("", &written.bytes, crate::book::Format::Epub).unwrap();
    let (back, _) = kfx_to_epub("", &kfx).unwrap();
    let back = epub::parse(&back).unwrap();
    let toc: Vec<String> = back.units.iter().filter(|u| u.kind == UnitKind::Toc).map(|u| u.text.clone()).collect();
    println!("contents in the KFX: {toc:?}");
    // KFX Input rebuilds the EPUB's navigation from the KFX's own table of contents: both chapters are in it.
    assert!(toc.iter().any(|t| t == "Глава One") && toc.iter().any(|t| t == "Глава Two"), "{toc:?}");
  }

  fn zip_entry(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    std::io::Read::read_to_string(&mut z.by_name(name).unwrap(), &mut s).unwrap();
    s
  }

  fn two_chapter_epub() -> Vec<u8> {
    let chapter = |n: &str, word: &str| {
      format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" lang="en"><head><title>Chapter {n}</title></head><body><h1>Chapter {n}</h1><p>The keeper {word} the lamp.</p><p>The night was long and the sea was calm.</p></body></html>"#
      )
    };
    build_epub(&[
      ("OEBPS/content.opf", r#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">urn:uuid:folio-toc-test</dc:identifier><dc:title>The Keeper</dc:title><dc:language>en</dc:language><meta property="dcterms:modified">2026-10-28T00:00:00Z</meta></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#.into()),
      ("OEBPS/nav.xhtml", r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Chapter One</a></li><li><a href="c2.xhtml">Chapter Two</a></li></ol></nav></body></html>"#.into()),
      ("OEBPS/c1.xhtml", chapter("One", "lit")),
      ("OEBPS/c2.xhtml", chapter("Two", "cleaned")),
    ])
  }

  fn build_epub(files: &[(&str, String)]) -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    w.start_file("mimetype", SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
    w.write_all(b"application/epub+zip").unwrap();
    w.start_file("META-INF/container.xml", SimpleFileOptions::default()).unwrap();
    w.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
    for (name, text) in files {
      w.start_file(*name, SimpleFileOptions::default()).unwrap();
      w.write_all(text.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
  }

  /// A small valid EPUB 3 with two chapters.
  fn tiny_epub() -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let files: [(&str, String); 5] = [
      ("mimetype", "application/epub+zip".into()),
      ("META-INF/container.xml", r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.into()),
      ("OEBPS/content.opf", r#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">urn:uuid:folio-kfx-test</dc:identifier><dc:title>The Keeper</dc:title><dc:creator>Folio Test</dc:creator><dc:language>en</dc:language><meta property="dcterms:modified">2026-10-28T00:00:00Z</meta></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#.into()),
      ("OEBPS/nav.xhtml", r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Chapter One</a></li></ol></nav></body></html>"#.into()),
      ("OEBPS/c1.xhtml", r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" lang="en"><head><title>Chapter One</title></head><body><h1>Chapter One</h1><p>The keeper climbed the stairs of the lighthouse every evening.</p><p>From the gallery he could see the whole harbour.</p></body></html>"#.into()),
    ];
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in &files {
      let method = if *name == "mimetype" { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
      w.start_file(*name, SimpleFileOptions::default().compression_method(method)).unwrap();
      w.write_all(text.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
  }

  /// A real round trip when calibre with both plugins is installed here: EPUB → KFX → EPUB.
  /// Run with: cargo test --lib kindle -- --ignored --nocapture
  #[test]
  #[ignore]
  fn real_calibre_round_trip() {
    let st = status("", true);
    println!("{st:?}");
    assert!(st.can_export && st.can_import, "calibre with KFX Output and KFX Input is needed");
    let epub = tiny_epub();
    assert!(crate::book::epub::parse(&epub).is_ok_and(|p| !p.units.is_empty()));
    let (kfx, warnings) = book_to_kfx("", &epub, crate::book::Format::Epub).unwrap();
    println!("KFX {} bytes, warnings {warnings:?}", kfx.len());
    assert_eq!(crate::book::detect(&kfx), Some(crate::book::Format::Kfx));
    let (back, _) = kfx_to_epub("", &kfx).unwrap();
    let parsed = crate::book::epub::parse(&back).unwrap();
    assert!(parsed.units.iter().any(|u| u.text.contains("lighthouse")), "{:?}", parsed.units);
  }
}

//! One PDFium for the whole process, loaded on first use.

use super::super::Env;
use pdfium_render::prelude::*;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/// PDFium is not thread-safe even with each call serialised (two documents worked on from two threads crash it),
/// so a whole `parse` or `write` holds this.
pub fn exclusive() -> MutexGuard<'static, ()> {
  static LOCK: Mutex<()> = Mutex::new(());
  LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// The bound library; a failed attempt is not remembered, so a later call with a better path can still succeed.
pub fn pdfium(env: &Env) -> Result<&'static Pdfium, String> {
  static BOUND: Mutex<Option<&'static Pdfium>> = Mutex::new(None);
  let mut bound = BOUND.lock().unwrap_or_else(|e| e.into_inner());
  if let Some(p) = *bound {
    return Ok(p);
  }
  let mut candidates: Vec<PathBuf> = Vec::new();
  if let Some(p) = &env.pdfium {
    candidates.push(p.clone());
  }
  if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) {
    candidates.push(Pdfium::pdfium_platform_library_name_at_path(&dir));
  }
  if let Ok(dir) = std::env::current_dir() {
    candidates.push(Pdfium::pdfium_platform_library_name_at_path(&dir));
  }
  let mut errors: Vec<String> = Vec::new();
  let keep = |p: Pdfium, bound: &mut Option<&'static Pdfium>| -> &'static Pdfium {
    let p: &'static Pdfium = Box::leak(Box::new(p));
    *bound = Some(p);
    p
  };
  for path in candidates {
    if !path.is_file() {
      continue;
    }
    match Pdfium::bind_to_library(&path) {
      Ok(bindings) => return Ok(keep(Pdfium::new(bindings), &mut bound)),
      // Someone in this process already loaded it: `default` reuses those bindings.
      Err(PdfiumError::PdfiumLibraryBindingsAlreadyInitialized) => return Ok(keep(Pdfium::default(), &mut bound)),
      Err(e) => errors.push(format!("{}: {e}", path.display())),
    }
  }
  // By name: the system library, or libpdfium.so from the APK's native libraries on Android.
  match Pdfium::bind_to_system_library() {
    Ok(bindings) => Ok(keep(Pdfium::new(bindings), &mut bound)),
    Err(PdfiumError::PdfiumLibraryBindingsAlreadyInitialized) => Ok(keep(Pdfium::default(), &mut bound)),
    Err(e) => {
      errors.push(format!("{}: {e}", Pdfium::pdfium_platform_library_name().to_string_lossy()));
      Err(format!(
        "Не удалось загрузить библиотеку PDFium, без неё PDF не открыть. Переустановите приложение. Подробности: {}",
        errors.join("; ")
      ))
    }
  }
}

pub fn open<'a>(pdfium: &'a Pdfium, bytes: &'a [u8]) -> Result<PdfDocument<'a>, String> {
  pdfium.load_pdf_from_byte_slice(bytes, None).map_err(|e| match e {
    PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
      "PDF защищён паролем — откройте его в программе для PDF, снимите пароль и попробуйте снова.".to_string()
    }
    PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::SecurityError) => {
      "PDF зашифрован способом, который PDFium не поддерживает.".to_string()
    }
    PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError)
    | PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FileError) => {
      "Файл повреждён или это не PDF.".to_string()
    }
    other => format!("Не удалось открыть PDF: {other}"),
  })
}

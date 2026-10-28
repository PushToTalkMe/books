//! Books as the translator sees them: chapters of units (paragraphs, headings, verse lines, notes…), each unit's
//! text in tagged form (see `tagged`). A format module turns a file into units and later writes the same file
//! back with the units' translations put in place — everything else (images, styles, layout, metadata) as it was.
//!
//! Contract every format module keeps:
//! * `parse` is deterministic: the same bytes give the same units with the same ids. `write` parses the original
//!   bytes again the same way and replaces unit by unit, so nothing format-specific has to be stored in between.
//! * Unit ids are 0, 1, 2… in reading order; `chapter` never decreases as the id grows.
//! * A unit has at least one letter of text. Numbers, "* * *", empty paragraphs are not units and stay untouched.
//! * Translations missing from `WriteOptions::translations` keep the original text.
//! * A translation with broken tags is still written: `tagged::repair` makes it safe first.
//! * The module depends only on `model` and `tagged` (and its own files), so it can be built and tested alone.

pub mod epub;
pub mod fb2;
pub mod lang;
mod model;
pub mod pdf;
#[cfg(test)]
mod samples;
pub mod scan;
pub mod tagged;
pub mod xml;

pub use model::*;

/// The format from the content, not from the name (Android gives content:// URIs without one).
pub fn detect(bytes: &[u8]) -> Option<Format> {
  if bytes.starts_with(b"%PDF") || bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-") {
    return Some(Format::Pdf);
  }
  // A KFX container (.kfx, .azw8).
  if bytes.starts_with(b"CONT") {
    return Some(Format::Kfx);
  }
  if bytes.starts_with(b"PK\x03\x04") {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    if zip.by_name("META-INF/container.xml").is_ok() {
      return Some(Format::Epub);
    }
    if let Ok(mut f) = zip.by_name("mimetype") {
      let mut s = String::new();
      let _ = std::io::Read::read_to_string(&mut f, &mut s);
      if s.trim() == "application/epub+zip" {
        return Some(Format::Epub);
      }
    }
    if zip.file_names().any(|n| n.is_ok_and(|n| n.to_lowercase().ends_with(".fb2"))) {
      return Some(Format::Fb2Zip);
    }
    // KFX-ZIP (the .kfx pieces of a book) and KPF (Kindle Create's package with book.kdf).
    if zip.file_names().any(|n| n.is_ok_and(|n| [".kfx", ".kdf", ".kcb"].iter().any(|e| n.to_lowercase().ends_with(e)))) {
      return Some(Format::Kfx);
    }
    return None;
  }
  // FB2: XML whose root is FictionBook, in UTF-8, UTF-16 or a single-byte encoding.
  let start = &bytes[..bytes.len().min(4096)];
  let head: String = if start.starts_with(&[0xFF, 0xFE]) {
    encoding_rs::UTF_16LE.decode(start).0.into_owned()
  } else if start.starts_with(&[0xFE, 0xFF]) {
    encoding_rs::UTF_16BE.decode(start).0.into_owned()
  } else {
    String::from_utf8_lossy(start).into_owned()
  };
  if head.contains("<FictionBook") {
    return Some(Format::Fb2);
  }
  None
}

pub fn parse(bytes: &[u8], env: &Env) -> Result<Parsed, String> {
  match detect(bytes) {
    Some(Format::Epub) => epub::parse(bytes),
    Some(Format::Fb2) => fb2::parse(bytes),
    Some(Format::Fb2Zip) => fb2::parse_zip(bytes),
    Some(Format::Pdf) => pdf::parse(bytes, env),
    Some(Format::Kfx) => Err(KFX_NEEDS_CALIBRE.into()),
    None => Err("unknown-format".into()),
  }
}

/// KFX is read and written through calibre (src-tauri/src/kindle.rs), never by a module here.
pub const KFX_NEEDS_CALIBRE: &str = "kfx-needs-calibre";

/// Whether the file is a scan — pages as pictures — and what kind (see `scan`).
pub fn scan_info(bytes: &[u8], env: &Env) -> Option<scan::ScanSource> {
  match detect(bytes) {
    Some(Format::Pdf) => pdf::scan_info(bytes, env),
    Some(Format::Epub) => epub::scan_info(bytes),
    _ => None,
  }
}

pub fn write(bytes: &[u8], opts: &WriteOptions, env: &Env) -> Result<Written, String> {
  match detect(bytes) {
    Some(Format::Epub) => epub::write(bytes, opts),
    Some(Format::Fb2) => fb2::write(bytes, opts),
    Some(Format::Fb2Zip) => fb2::write_zip(bytes, opts),
    Some(Format::Pdf) => pdf::write(bytes, opts, env),
    Some(Format::Kfx) => Err(KFX_NEEDS_CALIBRE.into()),
    None => Err("unknown-format".into()),
  }
}

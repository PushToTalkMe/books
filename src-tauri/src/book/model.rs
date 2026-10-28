//! The types every format module shares (see the contract in `book/mod.rs`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Format {
  Epub,
  Fb2,
  /// FB2 packed in a zip archive (".fb2.zip"), written back packed the same way.
  Fb2Zip,
  Pdf,
  /// Kindle's KFX (.kfx, .kfx-zip, .kpf, .azw8). No module reads it: calibre's KFX Input turns it into an EPUB,
  /// which is translated, and KFX Output makes a KFX again (src-tauri/src/kindle.rs).
  Kfx,
}

impl Format {
  pub fn extension(self) -> &'static str {
    match self {
      Format::Epub => "epub",
      Format::Fb2 => "fb2",
      Format::Fb2Zip => "fb2.zip",
      Format::Pdf => "pdf",
      Format::Kfx => "kfx",
    }
  }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum UnitKind {
  /// Book, part, chapter and section titles, subtitles.
  Heading,
  /// Ordinary body text, including epigraphs and quotations.
  Paragraph,
  /// A line or a stanza of poetry.
  Verse,
  /// Footnote or endnote text.
  Note,
  /// Captions, table cells, list items that are labels rather than prose.
  Caption,
  /// PDF running headers and footers that repeat page after page.
  Header,
  /// Table of contents entries (EPUB navigation, NCX).
  Toc,
  /// Metadata shown to the reader: the book's title, its annotation.
  Meta,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Unit {
  pub id: u32,
  pub chapter: u32,
  pub kind: UnitKind,
  /// Tagged text, white space collapsed.
  pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Chapter {
  /// Plain text title (from the table of contents, the first heading, or made up: "Глава 3", "Стр. 21–40").
  pub title: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Parsed {
  pub format: Format,
  pub title: Option<String>,
  pub authors: Vec<String>,
  /// The language the file declares (BCP-47 such as "en", "en-US"), if any.
  pub language: Option<String>,
  pub chapters: Vec<Chapter>,
  pub units: Vec<Unit>,
  /// Things the user should know, in Russian: "В PDF нет текстового слоя", "Книга защищена DRM"…
  pub warnings: Vec<String>,
}

/// What the app gives a format module besides the file itself.
#[derive(Clone, Debug, Default)]
pub struct Env {
  /// The PDFium library (pdfium.dll, libpdfium.so); `None` — look next to the program and in the system.
  pub pdfium: Option<PathBuf>,
  /// Extra folders with .ttf/.otf fonts to typeset translated PDF pages with (searched before the system's).
  pub font_dirs: Vec<PathBuf>,
}

pub struct WriteOptions<'a> {
  /// Unit id → translated tagged text.
  pub translations: &'a HashMap<u32, String>,
  /// BCP-47 codes, e.g. "en" → "ru". Written into the file's language fields.
  pub source_lang: &'a str,
  pub target_lang: &'a str,
}

pub struct Written {
  pub bytes: Vec<u8>,
  /// In Russian: "Абзац на стр. 12 не поместился и набран мельче", "В фрагменте 517 потеряно выделение"…
  pub warnings: Vec<String>,
}

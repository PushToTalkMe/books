//! Books whose pages are pictures: a PDF of scans (with or without an invisible OCR layer), an EPUB of page images.
//! Their text comes from recognition (see `pipeline::ocr`), is kept as pages of blocks with positions, and is turned
//! into ordinary units here, so the translation stages work on it as on any book. Writing goes back to the format:
//! a PDF keeps its page pictures with the text areas painted over and the translation set on top
//! (`pdf::write_scan`); an EPUB of pictures becomes a real text EPUB (`epub::write_text_book`).
//!
//! Coordinates are pixels of the page image the blocks were recognized on (`ScanPage::width` × `height`), origin at
//! the top left. For PDF that image is the whole page (its crop box) rendered by `pdf::render_page`, so the page's
//! size in points maps onto it by a plain scale.

use super::{Chapter, Unit, UnitKind, tagged};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ScanKind {
  /// PDF pages that are pictures, no text layer.
  PdfImages,
  /// PDF pages that are pictures under an invisible OCR text layer (FineReader and the like).
  PdfOcrLayer,
  /// An EPUB whose pages are pictures.
  EpubImages,
}

/// What import learns about a scanned book.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScanSource {
  pub kind: ScanKind,
  pub pages: u32,
  pub title: Option<String>,
  pub authors: Vec<String>,
  /// Declared language (BCP-47), if any.
  pub language: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum BlockKind {
  Heading,
  Paragraph,
  /// Lines of poetry.
  Verse,
  /// Footnote text.
  Note,
  /// Caption of a picture or a table.
  Caption,
  /// Running head or foot repeated page after page.
  Header,
  PageNumber,
  /// An illustration: no text, kept as a picture.
  Picture,
  Table,
  Other,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum PageStatus {
  #[default]
  Pending,
  /// Read by the recognizer (and the control OCR).
  Recognized,
  /// Recognition errors fixed by the text model.
  Corrected,
  /// Looked at and confirmed by the user.
  Checked,
}

/// x0, y0, x1, y1 in page-image pixels, origin top left.
pub type Rect = [f32; 4];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScanBlock {
  /// Unique within its page.
  pub id: u32,
  pub kind: BlockKind,
  pub bbox: Rect,
  /// Tagged text (`<i1>…</i1>`, `<b2>…</b2>`, `<sup3>…</sup3>`) after correction: what is translated.
  pub text: String,
  /// What the recognizer read, before correction.
  #[serde(default)]
  pub raw: String,
  /// The control OCR's reading of the same area, kept when it differs from the recognizer's.
  #[serde(default)]
  pub control: Option<String>,
  /// 0..1 — how much the readings agree (or the engine's own confidence).
  #[serde(default)]
  pub confidence: f32,
  /// Notes for the user, in Russian: "Расходится с контрольным распознаванием", "Исправлено моделью"…
  #[serde(default)]
  pub flags: Vec<String>,
  /// Edited by the user: no stage changes it.
  #[serde(default)]
  pub edited: bool,
  /// Height of one line of its text, px — the type size to set a translation in.
  #[serde(default)]
  pub line_height: Option<f32>,
  /// "left", "justify", "center", "right".
  #[serde(default)]
  pub align: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanPage {
  /// 0-based page number in the book.
  pub index: u32,
  /// The page image the blocks refer to, px.
  pub width: u32,
  pub height: u32,
  #[serde(default)]
  pub status: PageStatus,
  /// The model (or "OCR-слой PDF") the text came from.
  #[serde(default)]
  pub engine: String,
  /// Blocks in reading order.
  #[serde(default)]
  pub blocks: Vec<ScanBlock>,
  #[serde(default)]
  pub warnings: Vec<String>,
}

/// For every unit, the blocks its text came from: (page index, block id) in reading order.
pub type UnitBlocks = Vec<Vec<(u32, u32)>>;

/// A page image as stored or sent to a recognizer: encoded bytes (JPEG or PNG) and its size.
#[derive(Clone, Debug)]
pub struct PageImage {
  pub bytes: Vec<u8>,
  /// "image/jpeg", "image/png"…
  pub mime: String,
  pub width: u32,
  pub height: u32,
}

/// An illustration kept in a text EPUB made from a scan.
#[derive(Clone, Debug)]
pub struct Picture {
  pub chapter: u32,
  /// Placed after this unit; `None` — at the start of the chapter.
  pub after_unit: Option<u32>,
  pub bytes: Vec<u8>,
  pub mime: String,
  pub width: u32,
  pub height: u32,
}

/// Everything a text EPUB is made of, for `epub::write_text_book`.
pub struct TextBook<'a> {
  /// Already translated where a translation exists.
  pub title: String,
  pub authors: Vec<String>,
  /// The language the book is written in now (the target language).
  pub language: String,
  pub chapters: &'a [Chapter],
  /// Units in reading order; each written as its translation, or as the original when there is none.
  pub units: &'a [Unit],
  pub translations: &'a std::collections::HashMap<u32, String>,
  pub pictures: Vec<Picture>,
}

fn unit_kind(kind: BlockKind) -> Option<UnitKind> {
  match kind {
    BlockKind::Heading => Some(UnitKind::Heading),
    BlockKind::Paragraph | BlockKind::Table | BlockKind::Other => Some(UnitKind::Paragraph),
    BlockKind::Verse => Some(UnitKind::Verse),
    BlockKind::Note => Some(UnitKind::Note),
    BlockKind::Caption => Some(UnitKind::Caption),
    BlockKind::Header => Some(UnitKind::Header),
    BlockKind::PageNumber | BlockKind::Picture => None,
  }
}

/// A paragraph that stops without closing punctuation goes on in the next text block (next column or page).
fn ends_open(text: &str) -> bool {
  let plain = tagged::plain(text);
  let last = plain.trim_end().chars().last();
  !matches!(last, Some('.' | '!' | '?' | '…' | ':' | ';' | '»' | '"' | '”' | ')' | '—') | None)
}

fn starts_lower(text: &str) -> bool {
  tagged::plain(text).trim_start().chars().find(|c| c.is_alphanumeric()).is_some_and(|c| c.is_lowercase())
}

/// Joins two tagged texts into one: the second's tags are renumbered after the first's; a word hyphenated at
/// the end of the first ("transla-") is joined without the hyphen.
pub fn join_tagged(a: &str, b: &str) -> String {
  let max = tagged::tokenize(a)
    .iter()
    .filter_map(|t| match t {
      tagged::Token::Open(_, n) | tagged::Token::Close(_, n) | tagged::Token::Empty(_, n) => Some(*n),
      tagged::Token::Text(_) => None,
    })
    .max()
    .unwrap_or(0);
  let shifted: Vec<tagged::Token> = tagged::tokenize(b)
    .into_iter()
    .map(|t| match t {
      tagged::Token::Open(name, n) => tagged::Token::Open(name, n + max),
      tagged::Token::Close(name, n) => tagged::Token::Close(name, n + max),
      tagged::Token::Empty(name, n) => tagged::Token::Empty(name, n + max),
      other => other,
    })
    .collect();
  let b = tagged::render(&shifted);
  let a = a.trim_end();
  let hyphenated = a.ends_with(['-', '\u{ad}']) && a.chars().rev().nth(1).is_some_and(char::is_alphabetic) && starts_lower(&b);
  if hyphenated {
    let cut = a.char_indices().last().map(|(i, _)| i).unwrap_or(a.len());
    format!("{}{}", &a[..cut], b.trim_start())
  } else {
    format!("{a} {}", b.trim_start())
  }
}

/// Units and chapters of recognized pages — deterministic, so writing can map translations back to blocks.
/// Page numbers and pictures are not units; running heads are Header units; a paragraph cut by a column or page
/// end (no closing punctuation, the next text block starts in lower case) is one unit. Chapters start at headings
/// (when the chapter so far has some text), else every ten pages.
pub fn build_units(pages: &[ScanPage]) -> (Vec<Chapter>, Vec<Unit>, UnitBlocks) {
  let mut units: Vec<Unit> = Vec::new();
  let mut map: UnitBlocks = Vec::new();
  let mut chapters: Vec<Chapter> = Vec::new();
  let mut chapter_text_units = 0usize;
  let mut open: Option<usize> = None;
  let headings = pages.iter().flat_map(|p| &p.blocks).filter(|b| b.kind == BlockKind::Heading).count();
  let mut pages_chapter: Option<u32> = None;
  // A chapter by pages starts with its first unit (pages of pictures alone make none).
  let mut wanted: Option<String> = None;
  for page in pages {
    if headings == 0 {
      let block = page.index / 10;
      if pages_chapter != Some(block) {
        pages_chapter = Some(block);
        let last = pages.iter().map(|p| p.index).filter(|&i| i / 10 == block).max().unwrap_or(page.index);
        let first = block * 10;
        wanted = Some(if first == last { format!("Стр. {}", first + 1) } else { format!("Стр. {}–{}", first + 1, last + 1) });
      }
    }
    for b in &page.blocks {
      let Some(kind) = unit_kind(b.kind) else { continue };
      if !b.text.chars().any(char::is_alphabetic) {
        continue;
      }
      if kind == UnitKind::Paragraph
        && let Some(u) = open
        && starts_lower(&b.text)
      {
        units[u].text = join_tagged(&units[u].text, &b.text);
        map[u].push((page.index, b.id));
        if !ends_open(&b.text) {
          open = None;
        }
        continue;
      }
      if let Some(title) = wanted.take() {
        chapters.push(Chapter { title });
      }
      if kind == UnitKind::Heading && headings > 0 {
        let after_heading = units.last().is_some_and(|u| u.kind == UnitKind::Heading && u.chapter as usize + 1 == chapters.len());
        if chapters.is_empty() || (chapter_text_units >= 3 && !after_heading) {
          chapters.push(Chapter { title: tagged::plain(&b.text).trim().to_string() });
          chapter_text_units = 0;
        } else if after_heading && chapter_text_units == 0 {
          // "Chapter 3" followed by its name: one title.
          let c = chapters.last_mut().unwrap();
          c.title = format!("{}. {}", c.title.trim_end_matches('.'), tagged::plain(&b.text).trim());
        }
      }
      if chapters.is_empty() {
        chapters.push(Chapter { title: "Начало".into() });
      }
      let id = units.len() as u32;
      units.push(Unit { id, chapter: chapters.len() as u32 - 1, kind, text: tagged::collapse_space(b.text.trim()) });
      map.push(vec![(page.index, b.id)]);
      if matches!(kind, UnitKind::Paragraph | UnitKind::Verse) {
        chapter_text_units += 1;
      }
      match kind {
        UnitKind::Paragraph => open = ends_open(&b.text).then_some(units.len() - 1),
        UnitKind::Heading | UnitKind::Verse => open = None,
        // Running heads, notes and captions between the two halves of a paragraph do not end it.
        _ => {}
      }
    }
  }
  if chapters.is_empty() {
    chapters.push(Chapter { title: "Начало".into() });
  }
  (chapters, units, map)
}

/// Running heads and page numbers the recognizer did not label: short blocks at the very top or bottom of the
/// page whose text (digits aside) repeats on several pages, or that are only a number.
pub fn mark_running_heads(pages: &mut [ScanPage]) {
  use std::collections::HashMap;
  let key = |t: &str| -> String { tagged::plain(t).chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect() };
  let edge = |p: &ScanPage, b: &ScanBlock| b.bbox[3] < p.height as f32 * 0.1 || b.bbox[1] > p.height as f32 * 0.9;
  let mut seen: HashMap<String, usize> = HashMap::new();
  for p in pages.iter() {
    for b in &p.blocks {
      if edge(p, b) && tagged::plain(&b.text).chars().count() <= 80 {
        let k = key(&b.text);
        if !k.is_empty() {
          *seen.entry(k).or_default() += 1;
        }
      }
    }
  }
  for p in pages.iter_mut() {
    let (w, h) = (p.width, p.height);
    let probe = ScanPage { width: w, height: h, ..Default::default() };
    for b in p.blocks.iter_mut() {
      if b.edited || !matches!(b.kind, BlockKind::Paragraph | BlockKind::Other | BlockKind::Heading) || !edge(&probe, b) {
        continue;
      }
      let plain = tagged::plain(&b.text);
      if !plain.chars().any(char::is_alphabetic) && plain.chars().any(|c| c.is_ascii_digit()) && plain.trim().chars().count() <= 8 {
        b.kind = BlockKind::PageNumber;
      } else if seen.get(&key(&b.text)).copied().unwrap_or(0) >= 3 {
        b.kind = BlockKind::Header;
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn block(id: u32, kind: BlockKind, y: f32, text: &str) -> ScanBlock {
    ScanBlock {
      id,
      kind,
      bbox: [100.0, y, 900.0, y + 40.0],
      text: text.into(),
      raw: text.into(),
      control: None,
      confidence: 1.0,
      flags: vec![],
      edited: false,
      line_height: Some(20.0),
      align: None,
    }
  }

  fn page(index: u32, blocks: Vec<ScanBlock>) -> ScanPage {
    ScanPage { index, width: 1000, height: 1400, status: PageStatus::Corrected, engine: "test".into(), blocks, warnings: vec![] }
  }

  #[test]
  fn paragraphs_continue_across_pages_and_chapters_start_at_headings() {
    let pages = vec![
      page(0, vec![
        block(1, BlockKind::Heading, 200.0, "Chapter One"),
        block(2, BlockKind::Paragraph, 300.0, "The tide came in <i1>slowly</i1> that night."),
        block(3, BlockKind::Paragraph, 400.0, "Nobody on the pier saw the boat until it was close enough to hear the oars, and even then they"),
        block(4, BlockKind::Note, 1200.0, "<sup1>1</sup1> A note."),
        block(5, BlockKind::PageNumber, 1350.0, "7"),
      ]),
      page(1, vec![
        block(1, BlockKind::Header, 20.0, "THE QUIET HARBOUR"),
        block(2, BlockKind::Paragraph, 100.0, "took it for a <i1>trick</i1> of the light."),
        block(3, BlockKind::Paragraph, 200.0, "Morning came grey and still."),
        block(4, BlockKind::Paragraph, 300.0, "The keeper wrote it down."),
        block(5, BlockKind::Picture, 400.0, ""),
        block(6, BlockKind::Heading, 900.0, "Chapter Two"),
        block(7, BlockKind::Paragraph, 1000.0, "A new day began."),
      ]),
    ];
    let (chapters, units, map) = build_units(&pages);
    let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Chapter One", "Chapter Two"]);
    let joined = units.iter().find(|u| u.text.contains("even then they took")).expect("joined paragraph");
    assert_eq!(joined.text, "Nobody on the pier saw the boat until it was close enough to hear the oars, and even then they took it for a <i1>trick</i1> of the light.");
    assert_eq!(map[joined.id as usize], vec![(0, 3), (1, 2)]);
    assert!(units.iter().any(|u| u.kind == UnitKind::Note));
    assert!(units.iter().any(|u| u.kind == UnitKind::Header));
    assert!(!units.iter().any(|u| u.text == "7"));
    assert!(units.windows(2).all(|w| w[0].chapter <= w[1].chapter));
    assert_eq!(units.last().unwrap().chapter, 1);
  }

  #[test]
  fn tags_are_renumbered_and_hyphens_joined() {
    assert_eq!(join_tagged("a <i1>b</i1> trans-", "lation <i1>c</i1>"), "a <i1>b</i1> translation <i2>c</i2>");
    assert_eq!(join_tagged("Self-", "Made"), "Self- Made");
  }

  #[test]
  fn running_heads_and_numbers_are_found() {
    let mut pages: Vec<ScanPage> = (0..4)
      .map(|i| {
        page(i, vec![
          block(1, BlockKind::Paragraph, 30.0, &format!("THE QUIET HARBOUR {}", i + 10)),
          block(2, BlockKind::Paragraph, 500.0, "Body text of the page goes here."),
          block(3, BlockKind::Paragraph, 1340.0, &format!("{}", i + 10)),
        ])
      })
      .collect();
    mark_running_heads(&mut pages);
    assert!(pages.iter().all(|p| p.blocks[0].kind == BlockKind::Header && p.blocks[2].kind == BlockKind::PageNumber));
    assert!(pages.iter().all(|p| p.blocks[1].kind == BlockKind::Paragraph));
  }
}

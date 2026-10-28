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
  /// The printed table of contents: its heading and its entries (their page numbers mean nothing in a new book).
  Contents,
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
  /// What the structure stage changed on this page — (block id, the kind it had before) — undone before it marks
  /// the book again.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub marked: Vec<(u32, BlockKind)>,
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
    BlockKind::Contents => Some(UnitKind::Toc),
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

/// Words that head a printed table of contents.
const CONTENTS_TITLES: &[&str] = &[
  "содержание", "оглавление", "зміст", "змест", "съдържание", "contents", "table of contents", "inhalt", "inhaltsverzeichnis",
  "sommaire", "table des matières", "table des matieres", "índice", "indice", "sumário", "spis treści", "obsah", "innehåll",
  "indhold", "innhold", "inhoud", "sisällys", "tartalom", "içindekiler", "cuprins", "sadržaj", "садржај",
];

/// "Содержание", "Contents"… — the heading of a printed table of contents.
pub fn contents_title(text: &str) -> bool {
  let p = tagged::collapse_space(&tagged::plain(text)).trim().trim_end_matches(['.', ':']).to_lowercase();
  CONTENTS_TITLES.contains(&p.as_str())
}

/// A block of a printed table of contents — short entries, each words and then a page number
/// ("Глава первая. Маяк ........ 7", "Preface  v"), one or several of them — and its last page number (0 for a
/// roman one). Four digits count only after leader dots: otherwise it is a year in a sentence.
fn contents_lines(text: &str) -> Option<u32> {
  use std::sync::OnceLock;
  static ENTRY: OnceLock<regex::Regex> = OnceLock::new();
  static LAST: OnceLock<regex::Regex> = OnceLock::new();
  let entry = ENTRY.get_or_init(|| regex::Regex::new(r"\p{L}[^\n]*?[\s.·•…_]+(\d{1,4}|[IVXLCDM]{1,7}|[ivxlcdm]{1,7})(?:\s|$)").unwrap());
  // The page number, apart from the words: after leader dots, or after a space.
  let last = LAST.get_or_init(|| regex::Regex::new(r"(?:(\.{2,}|…+|·+)\s*|\s+)(\d{1,4}|[IVXLCDM]{1,7}|[ivxlcdm]{1,7})$").unwrap());
  let plain = tagged::collapse_space(&tagged::plain(text));
  let plain = plain.trim();
  if !plain.chars().any(char::is_alphabetic) {
    return None;
  }
  let m = last.captures(plain)?;
  if m.get(0)?.start() == 0 {
    return None;
  }
  let leader = m.get(1).is_some();
  let number = &m[2];
  let page = if number.chars().all(|c| c.is_ascii_digit()) {
    // Four digits without leader dots are a year in a sentence.
    if number.len() == 4 && !leader {
      return None;
    }
    number.parse().ok()?
  } else if leader {
    0
  } else {
    // A roman number without leader dots is as likely the end of a sentence ("…said I").
    return None;
  };
  let entries = entry.find_iter(plain).count().max(1);
  (plain.chars().count() / entries <= 120).then_some(page)
}

/// The blocks of printed tables of contents (page, block): a page titled "Contents" with entries, a page mostly of
/// entries, and the pages of entries right after such a page. Their page numbers mean nothing in a new book, so they
/// become Toc units: a text EPUB shows its own linked contents in their place.
fn contents_blocks(pages: &[ScanPage]) -> std::collections::HashSet<(u32, u32)> {
  // Marked by the recognizer, the structure stage or the user: those, and nothing guessed.
  let marked: std::collections::HashSet<(u32, u32)> =
    pages.iter().flat_map(|p| p.blocks.iter().filter(|b| b.kind == BlockKind::Contents).map(move |b| (p.index, b.id))).collect();
  if !marked.is_empty() {
    return marked;
  }
  let mut out = std::collections::HashSet::new();
  let mut previous = false;
  for page in pages {
    let text: Vec<&ScanBlock> = page
      .blocks
      .iter()
      .filter(|b| matches!(unit_kind(b.kind), Some(UnitKind::Heading | UnitKind::Paragraph | UnitKind::Verse | UnitKind::Caption)))
      .filter(|b| b.text.chars().any(char::is_alphabetic))
      .collect();
    let title = text.iter().find(|b| contents_title(&b.text));
    let lines: Vec<(&&ScanBlock, u32)> = text.iter().filter_map(|b| contents_lines(&b.text).map(|n| (b, n))).collect();
    let mostly = lines.len() * 2 >= text.len();
    // Without a "Contents" title, the page numbers must go up as the entries do.
    let rising = lines.windows(2).all(|w| w[1].1 == 0 || w[0].1 <= w[1].1);
    let is = !text.is_empty() && ((title.is_some() && !lines.is_empty()) || (lines.len() >= 3 && mostly && rising) || (previous && lines.len() >= 2 && mostly && rising));
    if is {
      out.extend(title.map(|b| (page.index, b.id)));
      out.extend(lines.iter().map(|(b, _)| (page.index, b.id)));
    }
    previous = is;
  }
  out
}

/// Letters and digits only, lowercased, single spaces: "ГЛАВА I. Маяк…" → "глава i маяк".
fn norm_title(s: &str) -> String {
  let plain = tagged::plain(s).to_lowercase().replace('ё', "е");
  plain.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The titles a printed table of contents lists, in order: each entry without its leader dots and page number.
fn contents_entries(text: &str) -> Vec<String> {
  use std::sync::OnceLock;
  static ENTRY: OnceLock<regex::Regex> = OnceLock::new();
  let entry = ENTRY.get_or_init(|| regex::Regex::new(r"(\p{L}[^\n]*?)(?:\.{2,}|…+|·+|\s)\s*(\d{1,4}|[IVXLCDM]{1,7}|[ivxlcdm]{1,7})(?:\s+|$)").unwrap());
  let plain = tagged::collapse_space(&tagged::plain(text));
  entry.captures_iter(plain.trim()).map(|c| norm_title(&c[1])).filter(|t| t.chars().filter(|c| c.is_alphabetic()).count() >= 3).collect()
}

/// How alike two titles are, 0..1 (edit distance over the longer length): OCR misreads a letter here and there.
fn alike(a: &str, b: &str) -> f32 {
  let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
  if a.is_empty() || b.is_empty() {
    return 0.0;
  }
  let mut prev: Vec<usize> = (0..=b.len()).collect();
  for (i, ca) in a.iter().enumerate() {
    let mut cur = vec![i + 1; b.len() + 1];
    for (j, cb) in b.iter().enumerate() {
      cur[j + 1] = (prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
    }
    prev = cur;
  }
  1.0 - prev[b.len()] as f32 / a.len().max(b.len()) as f32
}

/// "Глава первая", "ГЛАВА 3", "Chapter IV", "Часть вторая", "Пролог", a lone roman number — a line that names a chapter.
fn chapter_line(text: &str) -> bool {
  use std::sync::OnceLock;
  static RE: OnceLock<regex::Regex> = OnceLock::new();
  let re = RE.get_or_init(|| {
    regex::Regex::new(
      r"(?i)^(?:(?:глава|часть|книга|раздел|розділ|chapter|part|book|section|kapitel|teil|chapitre|partie|capítulo|capitolo|rozdział)\s+(?:\d{1,3}|[ivxlcdm]{1,7}|\p{L}{3,20})(?:\s+\p{L}{3,20})?|пролог|эпилог|епілог|предисловие|послесловие|введение|заключение|от автора|вместо предисловия|prologue|epilogue|preface|foreword|introduction|afterword|conclusion|prolog|epilog|vorwort|nachwort|[ivxlcdm]{1,6})\.?$",
    )
    .unwrap()
  });
  let plain = tagged::collapse_space(&tagged::plain(text));
  let plain = plain.trim();
  plain.chars().count() <= 40 && re.is_match(plain)
}

/// Headings of pages whose recognizer marked none — the built-in Tesseract never does. Two signs, both kept:
/// the titles of the printed table of contents found again in the text, and lines that name a chapter ("Глава 3"),
/// with the short line right after one (its name). Without them a scan would be cut into chapters every ten pages.
fn inferred_headings(pages: &[ScanPage], contents: &std::collections::HashSet<(u32, u32)>) -> std::collections::HashSet<(u32, u32)> {
  let mut out = std::collections::HashSet::new();
  let titles: Vec<String> = pages
    .iter()
    .flat_map(|p| p.blocks.iter().filter(|b| contents.contains(&(p.index, b.id))).flat_map(|b| contents_entries(&b.text)))
    .collect();
  // Text blocks in reading order, the printed contents left out.
  let blocks: Vec<(u32, &ScanBlock)> = pages
    .iter()
    .flat_map(|p| p.blocks.iter().map(move |b| (p.index, b)))
    .filter(|(page, b)| matches!(unit_kind(b.kind), Some(UnitKind::Paragraph | UnitKind::Heading)) && !contents.contains(&(*page, b.id)))
    .filter(|(_, b)| b.text.chars().any(char::is_alphabetic))
    .collect();
  let short = |b: &ScanBlock| tagged::plain(&b.text).chars().count() <= 120;
  // 1. The printed contents' titles, in their order (a title may be split in two lines: "Глава первая" + "Маяк").
  let mut next = 0;
  let mut k = 0;
  while k < blocks.len() && next < titles.len() {
    let (page, b) = blocks[k];
    if short(b) {
      let t = norm_title(&b.text);
      // The title this line begins, looking a few entries ahead (an entry may be missing in the text).
      let hit = (next..titles.len().min(next + 4)).find(|&i| alike(&t, &titles[i]) >= 0.85 || (t.len() >= 4 && titles[i].starts_with(&t)));
      if let Some(i) = hit {
        out.insert((page, b.id));
        // The rest of a title split over two lines.
        let partial = titles[i].starts_with(&t) && t.len() < titles[i].len();
        if partial
          && let Some(&(p2, b2)) = blocks.get(k + 1)
          && p2 == page
          && short(b2)
          && alike(&format!("{t} {}", norm_title(&b2.text)), &titles[i]) >= 0.85
        {
          out.insert((p2, b2.id));
          k += 1;
        }
        next = i + 1;
      }
    }
    k += 1;
  }
  // 2. Lines that name a chapter, and a short name line right after one on the same page.
  for (k, &(page, b)) in blocks.iter().enumerate() {
    if !chapter_line(&b.text) {
      continue;
    }
    out.insert((page, b.id));
    if let Some(&(p2, b2)) = blocks.get(k + 1) {
      let plain = tagged::collapse_space(&tagged::plain(&b2.text));
      let plain = plain.trim();
      if p2 == page && plain.chars().count() <= 80 && !plain.ends_with(['.', ',', ';', ':', '!', '?', '…']) && !chapter_line(&b2.text) {
        out.insert((p2, b2.id));
      }
    }
  }
  out
}

/// The units of the last of `n_chapters` chapters, last first.
fn in_chapter(units: &[Unit], n_chapters: usize) -> impl Iterator<Item = &Unit> {
  units.iter().rev().take_while(move |u| u.chapter as usize + 1 == n_chapters)
}

/// Units and chapters of recognized pages — deterministic, so writing can map translations back to blocks.
/// Page numbers and pictures are not units; running heads are Header units; a printed table of contents is Toc
/// units; a paragraph cut by a column or page end (no closing punctuation, the next text block starts in lower case)
/// is one unit. Chapters start at headings (when the chapter so far has some text), else every ten pages.
pub fn build_units(pages: &[ScanPage]) -> (Vec<Chapter>, Vec<Unit>, UnitBlocks) {
  let contents = contents_blocks(pages);
  // When the recognizer marked no headings, they are found from the printed contents and the look of the lines.
  let marked = pages.iter().any(|p| p.blocks.iter().any(|b| b.kind == BlockKind::Heading && !contents.contains(&(p.index, b.id))));
  let inferred = if marked { std::collections::HashSet::new() } else { inferred_headings(pages, &contents) };
  let built = assemble(pages, &contents, &inferred, true);
  // Guessed headings that leave most of the book in one chapter cut it worse than pages do: chapters by pages
  // then, the guessed lines still set as headings. (Headings the recognizer or the model marked are trusted.)
  if !inferred.is_empty() && pages.len() > 15 && lopsided(&built.0, &built.1) {
    return assemble(pages, &contents, &inferred, false);
  }
  built
}

/// One chapter holds more than 60 % of the book's text.
fn lopsided(chapters: &[Chapter], units: &[Unit]) -> bool {
  let mut per = vec![0usize; chapters.len().max(1)];
  let mut total = 0;
  for u in units.iter().filter(|u| matches!(u.kind, UnitKind::Paragraph | UnitKind::Verse)) {
    let k = (u.chapter as usize).min(per.len() - 1);
    per[k] += 1;
    total += 1;
  }
  total > 0 && per.iter().max().copied().unwrap_or(0) * 10 > total * 6
}

/// The units and chapters; `by_headings` — chapters start at headings (when there are any), else every ten pages.
fn assemble(
  pages: &[ScanPage],
  contents: &std::collections::HashSet<(u32, u32)>,
  inferred: &std::collections::HashSet<(u32, u32)>,
  by_headings: bool,
) -> (Vec<Chapter>, Vec<Unit>, UnitBlocks) {
  let mut units: Vec<Unit> = Vec::new();
  let mut map: UnitBlocks = Vec::new();
  let mut chapters: Vec<Chapter> = Vec::new();
  let mut chapter_text_units = 0usize;
  let mut open: Option<usize> = None;
  let headings = if by_headings {
    pages
      .iter()
      .flat_map(|p| p.blocks.iter().map(move |b| (p.index, b)))
      .filter(|(page, b)| (b.kind == BlockKind::Heading || inferred.contains(&(*page, b.id))) && !contents.contains(&(*page, b.id)))
      .count()
  } else {
    0
  };
  let mut pages_chapter: Option<u32> = None;
  // A chapter by pages starts with its first unit (pages of pictures alone make none).
  let mut wanted: Option<String> = None;
  // The name of the current ten pages, for text that goes on after a printed contents among them.
  let mut block_title = String::new();
  for page in pages {
    if headings == 0 {
      let block = page.index / 10;
      if pages_chapter != Some(block) {
        pages_chapter = Some(block);
        let last = pages.iter().map(|p| p.index).filter(|&i| i / 10 == block).max().unwrap_or(page.index);
        let first = block * 10;
        block_title = if first == last { format!("Стр. {}", first + 1) } else { format!("Стр. {}–{}", first + 1, last + 1) };
        wanted = Some(block_title.clone());
      }
    }
    for b in &page.blocks {
      let Some(kind) = unit_kind(b.kind) else { continue };
      if !b.text.chars().any(char::is_alphabetic) {
        continue;
      }
      let kind = if contents.contains(&(page.index, b.id)) {
        UnitKind::Toc
      } else if inferred.contains(&(page.index, b.id)) {
        UnitKind::Heading
      } else {
        kind
      };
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
        chapter_text_units = 0;
      }
      // What the current chapter holds so far: only the printed contents, or some of the book's text too.
      let only_contents = !chapters.is_empty()
        && in_chapter(&units, chapters.len()).any(|u| u.kind == UnitKind::Toc)
        && in_chapter(&units, chapters.len()).all(|u| matches!(u.kind, UnitKind::Toc | UnitKind::Header));
      // The printed contents are a chapter of their own, wherever they are in the book.
      if kind == UnitKind::Toc && !only_contents && in_chapter(&units, chapters.len()).any(|u| !matches!(u.kind, UnitKind::Toc | UnitKind::Header)) {
        let title = if contents_title(&b.text) { tagged::plain(&b.text).trim().to_string() } else { "Содержание".into() };
        chapters.push(Chapter { title });
        chapter_text_units = 0;
      }
      let mut started = false;
      if kind == UnitKind::Heading && headings > 0 {
        let after_heading = units.last().is_some_and(|u| u.kind == UnitKind::Heading && u.chapter as usize + 1 == chapters.len());
        if chapters.is_empty() || only_contents || (chapter_text_units >= 3 && !after_heading) {
          chapters.push(Chapter { title: tagged::plain(&b.text).trim().to_string() });
          chapter_text_units = 0;
          started = true;
        } else if after_heading && chapter_text_units == 0 {
          // "Chapter 3" followed by its name: one title.
          let c = chapters.last_mut().unwrap();
          c.title = format!("{}. {}", c.title.trim_end_matches('.'), tagged::plain(&b.text).trim());
        }
      }
      // Text right after the printed contents (no heading between) opens a chapter of its own.
      if !started && only_contents && !matches!(kind, UnitKind::Toc | UnitKind::Header) {
        chapters.push(Chapter { title: if headings == 0 { block_title.clone() } else { "Начало".into() } });
        chapter_text_units = 0;
      }
      if chapters.is_empty() {
        let title = if kind != UnitKind::Toc {
          "Начало".into()
        } else if contents_title(&b.text) {
          tagged::plain(&b.text).trim().to_string()
        } else {
          "Содержание".into()
        };
        chapters.push(Chapter { title });
      }
      let id = units.len() as u32;
      units.push(Unit { id, chapter: chapters.len() as u32 - 1, kind, text: tagged::collapse_space(b.text.trim()) });
      map.push(vec![(page.index, b.id)]);
      if matches!(kind, UnitKind::Paragraph | UnitKind::Verse) {
        chapter_text_units += 1;
      }
      match kind {
        UnitKind::Paragraph => open = ends_open(&b.text).then_some(units.len() - 1),
        UnitKind::Heading | UnitKind::Verse | UnitKind::Toc => open = None,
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
    ScanPage { index, width: 1000, height: 1400, status: PageStatus::Corrected, engine: "test".into(), blocks, ..Default::default() }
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

  fn text_page(index: u32, heading: &str, lines: &[&str]) -> ScanPage {
    let mut blocks = vec![block(1, BlockKind::Heading, 100.0, heading)];
    blocks.extend(lines.iter().enumerate().map(|(k, t)| block(k as u32 + 2, BlockKind::Paragraph, 200.0 + 60.0 * k as f32, t)));
    page(index, blocks)
  }

  #[test]
  fn printed_contents_are_their_own_chapter_and_start_no_chapters() {
    let story = ["The lamp was lit at dusk.", "The keeper climbed the stairs.", "The sea was calm that night.", "Nobody came."];
    // Contents first: the title is recognized as a heading, entries as headings and paragraphs.
    let pages = vec![
      page(0, vec![
        block(1, BlockKind::Heading, 100.0, "Contents"),
        block(2, BlockKind::Heading, 200.0, "Chapter One. The Lamp ........ 3"),
        block(3, BlockKind::Paragraph, 260.0, "Chapter Two. The Storm ....... 12"),
        block(4, BlockKind::Paragraph, 320.0, "Afterword 31"),
      ]),
      text_page(1, "Chapter One. The Lamp", &story),
      text_page(2, "Chapter Two. The Storm", &story),
    ];
    let (chapters, units, _) = build_units(&pages);
    let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Contents", "Chapter One. The Lamp", "Chapter Two. The Storm"]);
    let toc: Vec<&Unit> = units.iter().filter(|u| u.kind == UnitKind::Toc).collect();
    assert_eq!(toc.len(), 4);
    assert!(toc.iter().all(|u| u.chapter == 0));

    // Contents at the end (as Russian books have them): a chapter of their own after the text.
    let pages = vec![
      text_page(0, "Глава первая", &story),
      text_page(1, "Глава вторая", &story),
      page(2, vec![
        block(1, BlockKind::Heading, 100.0, "Содержание"),
        block(2, BlockKind::Paragraph, 200.0, "Глава первая . . . . . 5 Глава вторая . . . . . 17"),
        block(3, BlockKind::Paragraph, 260.0, "Послесловие ........ 40"),
      ]),
    ];
    let (chapters, units, _) = build_units(&pages);
    let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Глава первая", "Глава вторая", "Содержание"]);
    assert_eq!(units.iter().filter(|u| u.kind == UnitKind::Toc).count(), 3);

    // Ordinary text that happens to end with numbers is not contents.
    let pages = vec![text_page(0, "Chapter One", &["He was born in 1901", "She left in 1923", "They met again in 1950"])];
    let (_, units, _) = build_units(&pages);
    assert!(!units.iter().any(|u| u.kind == UnitKind::Toc), "{units:?}");
  }

  /// A page as the built-in Tesseract gives it: every block a paragraph.
  fn plain_page(index: u32, lines: &[&str]) -> ScanPage {
    page(index, lines.iter().enumerate().map(|(k, t)| block(k as u32 + 1, BlockKind::Paragraph, 100.0 + 60.0 * k as f32, t)).collect())
  }

  #[test]
  fn chapters_are_found_when_the_recognizer_marked_no_headings() {
    let story = ["The lamp was lit at dusk.", "The keeper climbed the stairs.", "The sea was calm that night.", "Nobody came."];
    let with = |head: &[&'static str]| -> Vec<&'static str> { head.iter().chain(story.iter()).copied().collect() };
    // Lines that name chapters, a chapter's name on the next line, and the printed contents at the end.
    let pages = vec![
      plain_page(0, &with(&["ГЛАВА ПЕРВАЯ", "Маяк"])),
      plain_page(1, &story),
      plain_page(2, &with(&["Глава вторая", "Шторм"])),
      plain_page(3, &["Содержание", "Глава первая. Маяк ....... 3", "Глава вторая. Шторм ....... 9"]),
    ];
    let (chapters, units, _) = build_units(&pages);
    let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["ГЛАВА ПЕРВАЯ. Маяк", "Глава вторая. Шторм", "Содержание"]);
    assert_eq!(units.iter().filter(|u| u.kind == UnitKind::Heading).count(), 4);

    // Titles that only the printed contents tell apart (no "Chapter" word), contents first.
    let pages = vec![
      plain_page(0, &["Contents", "The Lamp ........ 2", "The Storm ........ 3", "Afterword ........ 4"]),
      plain_page(1, &with(&["The Lamp"])),
      plain_page(2, &with(&["The Storm"])),
      plain_page(3, &with(&["Aftervord"])),
    ];
    let (chapters, _, _) = build_units(&pages);
    let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Contents", "The Lamp", "The Storm", "Aftervord"]);

    // Nothing to go by: chapters of ten pages, as before.
    let pages: Vec<ScanPage> = (0..12).map(|i| plain_page(i, &story)).collect();
    let (chapters, _, _) = build_units(&pages);
    let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Стр. 1–10", "Стр. 11–12"]);

    // A single guessed title near the end would leave almost all the book in one chapter: pages cut it better,
    // and the line is still a heading.
    let mut pages: Vec<ScanPage> = (0..20).map(|i| plain_page(i, &story)).collect();
    pages[18] = plain_page(18, &with(&["Глава вторая"]));
    let (chapters, units, _) = build_units(&pages);
    let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Стр. 1–10", "Стр. 11–20"]);
    assert!(units.iter().any(|u| u.kind == UnitKind::Heading && u.text == "Глава вторая"));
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

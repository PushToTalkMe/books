//! Recognition of scans (stage "Распознавание"): page pictures become pages of text blocks with positions.
//!
//! Per page the vision model on the server reads the picture — general vision models give blocks with boxes
//! (JSON), OCR specialists give Markdown (DeepSeek-OCR also boxes in its own markup) — while the control OCR
//! (Tesseract in the app's window) reads it too. The two are fused: where they disagree the block is flagged and
//! both readings are kept, lines the model skipped are added from the control, and without boxes from the model the
//! control's paragraphs give the layout. Then the text model, knowing the book, fixes recognition errors page by
//! page with strict limits on how much it may change. Recognition and correction are two passes, so the server
//! loads each model once. At the end the pages become ordinary units (`scan::build_units`).

use super::control::{ControlLine, ControlResult, tesseract_langs};
use super::text::{json_str, parse_blocks, parse_json};
use super::{AskError, Ctx, Res, Role, Stop};
use crate::book::scan::{self, BlockKind, PageImage, PageStatus, Rect, ScanBlock, ScanKind, ScanPage};
use crate::book::{Unit, UnitKind, epub, lang, pdf, tagged};
use crate::llm::{Image, Request, estimate_tokens};
use crate::project::*;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Longer side of the page pictures recognition reads, px (about 250 dpi for a usual book page).
pub const LONG_SIDE: u32 = 2200;

// ---------------------------------------------------------------- what the model read

#[derive(Clone, Debug)]
struct Read {
  kind: BlockKind,
  /// Page pixels; None when the model gave no position.
  bbox: Option<Rect>,
  /// As the model wrote it (Markdown-ish).
  raw: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Style {
  /// General vision models: JSON blocks with boxes.
  Json,
  /// OCR specialists: Markdown of the page.
  Markdown,
  /// DeepSeek-OCR: Markdown with <|ref|>kind<|/ref|><|det|>[[box]]<|/det|> before each block.
  Grounding,
}

fn style_of(model: &str) -> Style {
  let m = model.to_lowercase();
  if m.contains("deepseek-ocr") || m.contains("deepseek_ocr") {
    return Style::Grounding;
  }
  const SPECIALISTS: &[&str] = &[
    "glm-ocr", "glm_ocr", "glmocr", "paddleocr", "paddle-ocr", "olmocr", "dots.ocr", "dots-ocr", "dotsocr", "nanonets",
    "mineru", "chandra", "got-ocr", "got_ocr", "monkeyocr", "ocrflux", "docling", "lighton", "-ocr",
  ];
  if SPECIALISTS.iter().any(|k| m.contains(k)) { Style::Markdown } else { Style::Json }
}

const JSON_SYSTEM: &str = "You are a meticulous OCR engine for printed book pages. You transcribe exactly what is printed, character by character, in the page's own language and spelling. You never translate, correct, modernise, summarise or invent text, and you never skip any.";

fn json_user() -> String {
  r#"Read this book page and answer with JSON only:
{"blocks":[{"type":"heading|paragraph|verse|note|caption|header|page_number|picture|table|contents","bbox":[x0,y0,x1,y1],"text":"..."}]}
- One block per heading, paragraph, stanza of verse, footnote, caption, table, running head (header or footer), page number and picture, in reading order (columns left to right, footnotes last).
- On a page of the book's table of contents, its heading and each of its entries (a title with its page number) are blocks of type "contents".
- bbox: the block's box, coordinates from 0 to 1000 relative to the image (x from the left edge, y from the top edge).
- text: exactly as printed. Join words hyphenated at line ends; join the lines of a paragraph with spaces; in verse keep each line on its own line ("\n"). Mark italics as *…*, bold as **…**, superscript note marks as ^1^. A picture has empty text."#
    .to_string()
}

fn markdown_user(style: Style, model: &str) -> String {
  let m = model.to_lowercase();
  match style {
    Style::Grounding => "<|grounding|>Convert the document to markdown.".into(),
    // GLM-OCR knows only its task prompts and answers a free instruction poorly.
    _ if ["glm-ocr", "glm_ocr", "glmocr"].iter().any(|k| m.contains(k)) => "Text Recognition:".into(),
    _ => "Convert this book page to Markdown: every word exactly as printed, in reading order, headings with #, italics with *…*, footnotes at the end. Text only, no comments.".into(),
  }
}

fn kind_of(s: &str) -> BlockKind {
  match s.trim().to_lowercase().replace([' ', '-'], "_").as_str() {
    "heading" | "title" | "sub_title" | "subtitle" | "section_header" | "section_title" | "chapter" => BlockKind::Heading,
    "paragraph" | "text" | "plain_text" | "list" | "list_item" | "quote" | "abstract" | "epigraph" => BlockKind::Paragraph,
    "verse" | "poem" | "poetry" => BlockKind::Verse,
    "note" | "footnote" | "page_footnote" | "endnote" => BlockKind::Note,
    "caption" | "image_caption" | "figure_caption" | "table_caption" => BlockKind::Caption,
    "header" | "footer" | "page_header" | "page_footer" | "running_head" | "running_header" => BlockKind::Header,
    "page_number" | "pagenumber" | "number" => BlockKind::PageNumber,
    "picture" | "image" | "figure" | "illustration" | "photo" => BlockKind::Picture,
    "table" => BlockKind::Table,
    "contents" | "toc" | "table_of_contents" | "contents_entry" | "toc_entry" => BlockKind::Contents,
    _ => BlockKind::Other,
  }
}

/// A box in 0..1000 coordinates (or pixels, if the model gave those) as page pixels; None if it makes no sense.
fn to_pixels(b: &[f64], w: u32, h: u32) -> Option<Rect> {
  if b.len() != 4 || b.iter().any(|v| !v.is_finite() || *v < 0.0) {
    return None;
  }
  let (w, h) = (w as f64, h as f64);
  let max = b.iter().cloned().fold(0.0, f64::max);
  let (sx, sy) = if max <= 1000.5 {
    (w / 1000.0, h / 1000.0)
  } else if b[2] <= w * 1.02 && b[3] <= h * 1.02 {
    (1.0, 1.0)
  } else {
    return None;
  };
  let r = [(b[0] * sx) as f32, (b[1] * sy) as f32, ((b[2] * sx).min(w)) as f32, ((b[3] * sy).min(h)) as f32];
  (r[2] > r[0] + 2.0 && r[3] > r[1] + 2.0).then_some(r)
}

fn parse_json_reads(v: &Value, w: u32, h: u32) -> Option<Vec<Read>> {
  let blocks = v.get("blocks").or_else(|| v.get("elements")).and_then(Value::as_array)?;
  Some(
    blocks
      .iter()
      .map(|b| {
        let bbox = b.get("bbox").or_else(|| b.get("bbox_2d")).and_then(Value::as_array).and_then(|a| {
          let nums: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
          to_pixels(&nums, w, h)
        });
        Read { kind: kind_of(&json_str(b, "type")), bbox, raw: json_str(b, "text") }
      })
      .collect(),
  )
}

fn markdown_kind(block: &str) -> (BlockKind, String) {
  let t = block.trim();
  if let Some(rest) = t.strip_prefix('#') {
    return (BlockKind::Heading, rest.trim_start_matches('#').trim().to_string());
  }
  if t.starts_with("![") {
    return (BlockKind::Picture, String::new());
  }
  if t.starts_with('|') {
    return (BlockKind::Table, t.to_string());
  }
  if let Some(rest) = t.strip_prefix("[^") {
    // "[^1]: note text"
    let text = rest.split_once("]:").map(|(n, x)| format!("^{n}^ {}", x.trim())).unwrap_or_else(|| t.to_string());
    return (BlockKind::Note, text);
  }
  let quoted: Vec<&str> = t.lines().map(|l| l.trim_start_matches('>').trim()).collect();
  (BlockKind::Paragraph, quoted.join("\n"))
}

fn parse_markdown_reads(text: &str) -> Vec<Read> {
  let text = text.trim().trim_start_matches("```markdown").trim_start_matches("```").trim_end_matches("```");
  text
    .split("\n\n")
    .map(str::trim)
    .filter(|p| !p.is_empty())
    .map(|p| {
      let (kind, raw) = markdown_kind(p);
      Read { kind, bbox: None, raw }
    })
    .collect()
}

/// DeepSeek-OCR's grounding output: "<|ref|>text<|/ref|><|det|>[[x0, y0, x1, y1]]<|/det|>\nThe text…".
fn parse_grounding_reads(text: &str, w: u32, h: u32) -> Option<Vec<Read>> {
  if !text.contains("<|det|>") {
    return None;
  }
  let re = regex::Regex::new(r"<\|ref\|>(.*?)<\|/ref\|>\s*<\|det\|>\s*\[\[([\d.\s,]+)\]\]\s*<\|/det\|>").ok()?;
  let marks: Vec<(usize, usize, String, Option<Rect>)> = re
    .captures_iter(text)
    .map(|c| {
      let m = c.get(0).unwrap();
      let nums: Vec<f64> = c[2].split(',').filter_map(|x| x.trim().parse().ok()).collect();
      (m.start(), m.end(), c[1].to_string(), to_pixels(&nums, w, h))
    })
    .collect();
  let mut out = Vec::new();
  for (i, (_, end, kind, bbox)) in marks.iter().enumerate() {
    let next = marks.get(i + 1).map(|m| m.0).unwrap_or(text.len());
    let body = text[*end..next].trim();
    let (md_kind, raw) = markdown_kind(body);
    let mut kind = kind_of(kind);
    if kind == BlockKind::Other || (kind == BlockKind::Paragraph && md_kind != BlockKind::Paragraph) {
      kind = md_kind;
    }
    out.push(Read { kind, bbox: *bbox, raw });
  }
  Some(out)
}

fn parse_reads(answer: &str, style: Style, w: u32, h: u32) -> Vec<Read> {
  if style == Style::Json
    && let Some(v) = parse_json(answer)
    && let Some(r) = parse_json_reads(&v, w, h)
  {
    return r;
  }
  if let Some(r) = parse_grounding_reads(answer, w, h) {
    return r;
  }
  // A model asked for JSON that answered with prose, or an OCR specialist: Markdown.
  parse_markdown_reads(&super::super::llm::strip_thinking(answer))
}

/// Markdown-ish inline marks and the few HTML tags OCR models use → tagged text.
/// `*italic*`, `_italic_`, `**bold**`, `^1^`, <i>, <em>, <b>, <strong>, <sup>, <sub>, <br>; verse line ends → <br/>.
pub fn md_to_tagged(raw: &str, verse: bool) -> String {
  let mut b = tagged::Builder::new();
  let chars: Vec<char> = raw.chars().collect();
  let mut open: Vec<(&'static str, u32)> = Vec::new();
  let mut text = String::new();
  let flush = |b: &mut tagged::Builder, text: &mut String| {
    if !text.is_empty() {
      b.text(text);
      text.clear();
    }
  };
  let toggle = |b: &mut tagged::Builder, text: &mut String, open: &mut Vec<(&'static str, u32)>, name: &'static str| {
    flush(b, text);
    if let Some(pos) = open.iter().rposition(|(n, _)| *n == name) {
      // Close what was opened inside it first (keeps nesting valid).
      while open.len() > pos {
        let (n, id) = open.pop().unwrap();
        b.close(n, id);
      }
    } else {
      let id = b.open(name);
      open.push((name, id));
    }
  };
  let mut i = 0;
  while i < chars.len() {
    let c = chars[i];
    let rest: String = chars[i..chars.len().min(i + 9)].iter().collect::<String>().to_lowercase();
    // HTML tags some models use.
    let html = [
      ("<i>", "i", true), ("</i>", "i", false), ("<em>", "i", true), ("</em>", "i", false), ("<b>", "b", true),
      ("</b>", "b", false), ("<strong>", "b", true), ("</strong>", "b", false), ("<sup>", "sup", true),
      ("</sup>", "sup", false), ("<sub>", "sub", true), ("</sub>", "sub", false),
    ];
    if let Some((tag, name, _)) = html.iter().find(|(t, _, _)| rest.starts_with(t)) {
      toggle(&mut b, &mut text, &mut open, name);
      i += tag.chars().count();
      continue;
    }
    if rest.starts_with("<br>") || rest.starts_with("<br/>") || rest.starts_with("<br />") {
      flush(&mut b, &mut text);
      b.empty("br");
      i += if rest.starts_with("<br>") { 4 } else if rest.starts_with("<br/>") { 5 } else { 6 };
      continue;
    }
    let prev = if i > 0 { chars[i - 1] } else { ' ' };
    let next = chars.get(i + 1).copied().unwrap_or(' ');
    if c == '*' && next == '*' {
      let after = chars.get(i + 2).copied().unwrap_or(' ');
      let opening = !after.is_whitespace() && !open.iter().any(|(n, _)| *n == "b");
      let closing = !prev.is_whitespace() && open.iter().any(|(n, _)| *n == "b");
      if opening || closing {
        toggle(&mut b, &mut text, &mut open, "b");
        i += 2;
        continue;
      }
    } else if c == '*' || (c == '_' && !prev.is_alphanumeric()) || (c == '_' && open.iter().any(|(n, _)| *n == "i")) {
      let opening = !next.is_whitespace() && !open.iter().any(|(n, _)| *n == "i");
      let closing = !prev.is_whitespace() && open.iter().any(|(n, _)| *n == "i");
      if opening || closing {
        toggle(&mut b, &mut text, &mut open, "i");
        i += 1;
        continue;
      }
    } else if c == '^' {
      let in_sup = open.iter().any(|(n, _)| *n == "sup");
      if in_sup || chars[i + 1..].iter().take(6).any(|x| *x == '^') {
        toggle(&mut b, &mut text, &mut open, "sup");
        i += 1;
        continue;
      }
    } else if c == '\n' {
      if verse {
        flush(&mut b, &mut text);
        b.empty("br");
      } else {
        text.push(' ');
      }
      i += 1;
      continue;
    }
    text.push(c);
    i += 1;
  }
  flush(&mut b, &mut text);
  while let Some((n, id)) = open.pop() {
    b.close(n, id);
  }
  let s = tagged::collapse_space(b.finish().trim());
  // Marks that framed nothing ("* * *") are not formatting: the plain reading then.
  if tagged::plain(&s).chars().any(char::is_alphanumeric) || !raw.chars().any(char::is_alphanumeric) {
    if tagged::plain(&s).trim().is_empty() && !raw.trim().is_empty() {
      return tagged::escape(raw.trim());
    }
    s
  } else {
    tagged::escape(&tagged::collapse_space(raw.trim()))
  }
}

// ---------------------------------------------------------------- comparing readings

/// For comparing readings: letters and digits only, lower case, Latin look-alikes as Cyrillic.
fn fold(s: &str) -> Vec<char> {
  tagged::plain(s)
    .chars()
    .filter(|c| c.is_alphanumeric())
    .flat_map(char::to_lowercase)
    .map(|c| match c {
      'a' => 'а',
      'e' => 'е',
      'o' => 'о',
      'p' => 'р',
      'c' => 'с',
      'x' => 'х',
      'y' => 'у',
      'k' => 'к',
      'm' => 'м',
      't' => 'т',
      'b' => 'в',
      'h' => 'н',
      other => other,
    })
    .collect()
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
  if a.is_empty() {
    return b.len();
  }
  let mut prev: Vec<usize> = (0..=b.len()).collect();
  let mut cur = vec![0; b.len() + 1];
  for (i, ca) in a.iter().enumerate() {
    cur[0] = i + 1;
    for (j, cb) in b.iter().enumerate() {
      cur[j + 1] = (prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
    }
    std::mem::swap(&mut prev, &mut cur);
  }
  prev[b.len()]
}

/// 0..1: how alike two readings are (1 — the same letters).
pub fn similarity(a: &str, b: &str) -> f32 {
  let (x, y) = (fold(a), fold(b));
  if x.is_empty() && y.is_empty() {
    return 1.0;
  }
  if x.len() * y.len() > 9_000_000 {
    // Very long blocks: letter pairs instead of the full alignment.
    let pairs = |v: &[char]| -> HashMap<(char, char), i32> {
      let mut m = HashMap::new();
      for w in v.windows(2) {
        *m.entry((w[0], w[1])).or_insert(0) += 1;
      }
      m
    };
    let (px, py) = (pairs(&x), pairs(&y));
    let common: i32 = px.iter().map(|(k, n)| (*n).min(*py.get(k).unwrap_or(&0))).sum();
    return (2 * common) as f32 / (x.len() + y.len()).max(2) as f32;
  }
  1.0 - levenshtein(&x, &y) as f32 / x.len().max(y.len()) as f32
}

/// Share of the text a correction changed (plain text, case kept, spaces collapsed).
fn change_ratio(a: &str, b: &str) -> f32 {
  let x: Vec<char> = tagged::collapse_space(&tagged::plain(a)).chars().collect();
  let y: Vec<char> = tagged::collapse_space(&tagged::plain(b)).chars().collect();
  if x.len() * y.len() > 9_000_000 {
    return 1.0 - similarity(a, b);
  }
  levenshtein(&x, &y) as f32 / x.len().max(y.len()).max(1) as f32
}

fn center(r: &Rect) -> (f32, f32) {
  ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
}

fn inside(r: &Rect, p: (f32, f32), pad: f32) -> bool {
  p.0 >= r[0] - pad && p.0 <= r[2] + pad && p.1 >= r[1] - pad && p.1 <= r[3] + pad
}

fn median(mut v: Vec<f32>) -> Option<f32> {
  if v.is_empty() {
    return None;
  }
  v.sort_by(f32::total_cmp);
  Some(v[v.len() / 2])
}

/// Line pitch and alignment of a block from the control lines inside it.
fn geometry(lines: &[&ControlLine], bbox: &Rect) -> (Option<f32>, Option<String>) {
  if lines.is_empty() {
    return (None, None);
  }
  let pitch = if lines.len() >= 2 {
    let mut ys: Vec<f32> = lines.iter().map(|l| l.bbox[1]).collect();
    ys.sort_by(f32::total_cmp);
    median(ys.windows(2).map(|w| w[1] - w[0]).filter(|d| *d > 2.0).collect())
  } else {
    None
  }
  .or_else(|| median(lines.iter().map(|l| (l.bbox[3] - l.bbox[1]) * 1.25).collect()));
  let width = (bbox[2] - bbox[0]).max(1.0);
  let tol = width * 0.03;
  let body = &lines[..lines.len().saturating_sub(1).max(1)];
  let flush_left = lines.iter().filter(|l| (l.bbox[0] - bbox[0]).abs() <= tol * 2.0).count() * 2 >= lines.len();
  let flush_right = body.iter().filter(|l| (bbox[2] - l.bbox[2]).abs() <= tol).count() * 3 >= body.len() * 2;
  let centred = lines.iter().all(|l| ((l.bbox[0] + l.bbox[2]) / 2.0 - (bbox[0] + bbox[2]) / 2.0).abs() <= tol * 2.0);
  let align = if lines.len() >= 2 && flush_left && flush_right {
    "justify"
  } else if centred && !flush_left {
    "center"
  } else if flush_right && !flush_left {
    "right"
  } else {
    "left"
  };
  (pitch, Some(align.to_string()))
}

/// The control's paragraphs: lines grouped by Tesseract's own paragraph numbers.
fn control_paragraphs(lines: &[ControlLine]) -> Vec<(Rect, String, f32, Vec<usize>)> {
  let mut out: Vec<(Rect, String, f32, Vec<usize>)> = Vec::new();
  let mut last: Option<u32> = None;
  for (i, l) in lines.iter().enumerate() {
    if l.text.trim().is_empty() {
      continue;
    }
    if last == Some(l.paragraph)
      && let Some(p) = out.last_mut()
    {
      p.0 = [p.0[0].min(l.bbox[0]), p.0[1].min(l.bbox[1]), p.0[2].max(l.bbox[2]), p.0[3].max(l.bbox[3])];
      let joined = scan::join_tagged(&p.1, &tagged::escape(l.text.trim()));
      p.1 = joined;
      p.2 = p.2.min(l.confidence);
      p.3.push(i);
    } else {
      out.push((l.bbox, tagged::escape(l.text.trim()), l.confidence, vec![i]));
    }
    last = Some(l.paragraph);
  }
  out
}

fn block(id: u32, kind: BlockKind, bbox: Rect, raw: &str, text: String) -> ScanBlock {
  ScanBlock {
    id,
    kind,
    bbox,
    text,
    raw: raw.to_string(),
    control: None,
    confidence: 0.85,
    flags: Vec::new(),
    edited: false,
    line_height: None,
    align: None,
  }
}

const FLAG_DIFFERS: &str = "Расходится с контрольным распознаванием";
const FLAG_CONTROL_ONLY: &str = "Этот текст нашло только контрольное распознавание";
const FLAG_NO_BOX: &str = "Неизвестно место блока на странице";

/// The page from the model's reading and the control's: blocks with positions, confidence and flags.
fn fuse(index: u32, img: &PageImage, reads: Option<Vec<Read>>, control: Option<ControlResult>, engine: &str) -> ScanPage {
  let (w, h) = (img.width, img.height);
  let mut warnings = Vec::new();
  let control_read = control.is_some();
  // The control's lines in page pixels.
  let lines: Vec<ControlLine> = control
    .map(|c| {
      let (sx, sy) = (w as f32 / c.width.max(1) as f32, h as f32 / c.height.max(1) as f32);
      c.lines
        .into_iter()
        .map(|mut l| {
          l.bbox = [l.bbox[0] * sx, l.bbox[1] * sy, l.bbox[2] * sx, l.bbox[3] * sy];
          l
        })
        .collect()
    })
    .unwrap_or_default();
  let have_control = !lines.is_empty();
  let pad = w.max(h) as f32 * 0.008;
  let reads: Vec<Read> = reads.unwrap_or_default().into_iter().filter(|r| r.kind == BlockKind::Picture || !r.raw.trim().is_empty()).collect();
  // A page read without finding text (a picture, a blank) is fine; a page nobody could read is not.
  if reads.is_empty() && !have_control && !control_read {
    warnings.push("Страницу не удалось распознать".into());
  }
  let boxed = reads.iter().filter(|r| r.bbox.is_some()).count();
  // Boxes are trusted when most of the control's confident lines fall inside them.
  let sure: Vec<&ControlLine> = lines.iter().filter(|l| l.confidence >= 60.0 && l.text.chars().filter(|c| c.is_alphabetic()).count() >= 3).collect();
  let covered = sure.iter().filter(|l| reads.iter().any(|r| r.bbox.is_some_and(|b| inside(&b, center(&l.bbox), pad)))).count();
  let boxes_ok = boxed * 2 >= reads.len().max(1) && (sure.len() < 5 || covered * 2 >= sure.len());
  if boxed > 0 && !boxes_ok {
    warnings.push("Координаты блоков от модели не совпали со страницей — расположение взято у контрольного распознавания".into());
  }
  let mut blocks: Vec<ScanBlock> = Vec::new();
  let mut next_id = 1u32;
  let mut take_id = || {
    let id = next_id;
    next_id += 1;
    id
  };

  if boxes_ok && !reads.is_empty() {
    let mut used = vec![false; lines.len()];
    for r in &reads {
      let bbox = r.bbox.unwrap_or([0.0, 0.0, 0.0, 0.0]);
      let text = md_to_tagged(&r.raw, r.kind == BlockKind::Verse);
      let mut b = block(take_id(), r.kind, bbox, &r.raw, text);
      if r.bbox.is_none() {
        b.flags.push(FLAG_NO_BOX.into());
      }
      let inner: Vec<usize> = (0..lines.len()).filter(|&i| r.bbox.is_some_and(|bb| inside(&bb, center(&lines[i].bbox), pad))).collect();
      for &i in &inner {
        used[i] = true;
      }
      let inner_lines: Vec<&ControlLine> = inner.iter().map(|&i| &lines[i]).collect();
      (b.line_height, b.align) = geometry(&inner_lines, &bbox);
      if r.kind != BlockKind::Picture && have_control {
        let control_text = inner_lines.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ");
        if fold(&control_text).len() >= 8 {
          let sim = similarity(&r.raw, &control_text);
          b.confidence = sim;
          if sim < 0.75 {
            b.flags.push(FLAG_DIFFERS.into());
            b.control = Some(control_text);
          }
        } else if fold(&r.raw).len() >= 20 {
          b.confidence = 0.5;
          b.flags.push(FLAG_DIFFERS.into());
          b.control = Some(String::new());
        }
      }
      blocks.push(b);
    }
    // Lines the model did not read.
    let left: Vec<ControlLine> = lines.iter().enumerate().filter(|(i, _)| !used[*i]).map(|(_, l)| l.clone()).collect();
    for (bbox, text, conf, _) in control_paragraphs(&left) {
      if conf < 70.0 || tagged::plain(&text).chars().filter(|c| c.is_alphabetic()).count() < 4 {
        continue;
      }
      let mut b = block(take_id(), BlockKind::Paragraph, bbox, &tagged::plain(&text), text);
      b.confidence = conf / 100.0;
      b.flags.push(FLAG_CONTROL_ONLY.into());
      // In reading order: before the first block below it that shares its column.
      let at = blocks
        .iter()
        .position(|x| x.bbox[1] > bbox[1] && x.bbox[0] < bbox[2] && bbox[0] < x.bbox[2])
        .unwrap_or(blocks.len());
      blocks.insert(at, b);
    }
  } else if have_control {
    // The control's paragraphs give the layout; the model's text goes into them where it matches.
    let paragraphs = control_paragraphs(&lines);
    let mut cursor = 0usize;
    for (bbox, ctext, conf, members) in paragraphs {
      let member_lines: Vec<&ControlLine> = members.iter().map(|&i| &lines[i]).collect();
      let mut best: Option<(usize, f32)> = None;
      for (k, r) in reads.iter().enumerate().skip(cursor).take(4) {
        if r.kind == BlockKind::Picture {
          continue;
        }
        let s = similarity(&r.raw, &ctext);
        if best.is_none_or(|(_, bs)| s > bs) {
          best = Some((k, s));
        }
      }
      let mut b = match best {
        Some((k, s)) if s >= 0.5 => {
          // Reads skipped on the way are kept, without a place.
          for skipped in &reads[cursor..k] {
            if skipped.kind != BlockKind::Picture {
              let mut x = block(take_id(), skipped.kind, [0.0, 0.0, 0.0, 0.0], &skipped.raw, md_to_tagged(&skipped.raw, skipped.kind == BlockKind::Verse));
              x.flags.push(FLAG_NO_BOX.into());
              blocks.push(x);
            }
          }
          cursor = k + 1;
          let r = &reads[k];
          let mut x = block(take_id(), r.kind, bbox, &r.raw, md_to_tagged(&r.raw, r.kind == BlockKind::Verse));
          x.confidence = s;
          if s < 0.75 {
            x.flags.push(FLAG_DIFFERS.into());
            x.control = Some(tagged::plain(&ctext));
          }
          x
        }
        _ => {
          let mut x = block(take_id(), BlockKind::Paragraph, bbox, &tagged::plain(&ctext), ctext);
          x.confidence = conf / 100.0;
          if !reads.is_empty() {
            x.flags.push(FLAG_CONTROL_ONLY.into());
          }
          x
        }
      };
      (b.line_height, b.align) = geometry(&member_lines, &bbox);
      blocks.push(b);
    }
    for r in &reads[cursor.min(reads.len())..] {
      if r.kind != BlockKind::Picture {
        let mut x = block(take_id(), r.kind, [0.0, 0.0, 0.0, 0.0], &r.raw, md_to_tagged(&r.raw, r.kind == BlockKind::Verse));
        x.flags.push(FLAG_NO_BOX.into());
        blocks.push(x);
      }
    }
  } else {
    // The model alone, without places when it gave none.
    for r in &reads {
      let mut b = block(take_id(), r.kind, r.bbox.unwrap_or([0.0, 0.0, 0.0, 0.0]), &r.raw, md_to_tagged(&r.raw, r.kind == BlockKind::Verse));
      if r.bbox.is_none() && r.kind != BlockKind::Picture {
        b.flags.push(FLAG_NO_BOX.into());
      }
      blocks.push(b);
    }
  }
  if blocks.iter().any(|b| b.flags.iter().any(|f| f == FLAG_NO_BOX)) {
    warnings.push("У части текста нет места на странице: в PDF такие фрагменты останутся в оригинале".into());
  }
  ScanPage { index, width: w, height: h, status: PageStatus::Recognized, engine: engine.to_string(), blocks, warnings, marked: Vec::new() }
}

// ---------------------------------------------------------------- the stage

/// The size of an encoded picture.
fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
  image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()
}

/// A picture the recognizer and the control can read: JPEG or PNG, not huge.
fn normalized(img: PageImage) -> Result<PageImage, String> {
  let fine = (img.mime == "image/jpeg" || img.mime == "image/png") && img.width.max(img.height) <= LONG_SIDE * 6 / 5;
  if fine {
    return Ok(img);
  }
  let decoded = image::load_from_memory(&img.bytes).map_err(|e| format!("картинка страницы не читается: {e}"))?;
  let scale = (LONG_SIDE as f32 / decoded.width().max(decoded.height()) as f32).min(1.0);
  let resized = if scale < 1.0 {
    decoded.resize((decoded.width() as f32 * scale) as u32, (decoded.height() as f32 * scale) as u32, image::imageops::FilterType::Lanczos3)
  } else {
    decoded
  };
  let rgb = resized.to_rgb8();
  let mut out = Vec::new();
  image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&rgb).map_err(|e| e.to_string())?;
  Ok(PageImage { bytes: out, mime: "image/jpeg".into(), width: rgb.width(), height: rgb.height() })
}

/// The page's picture: from the project's cache, else rendered (PDF) or taken from the book (EPUB) and cached.
pub fn page_image(store: &crate::store::Store, id: &str, kind: ScanKind, source: &[u8], env: &crate::book::Env, index: u32) -> Result<PageImage, String> {
  if let Some((bytes, mime)) = store.page_image(id, index)
    && let Some((width, height)) = dimensions(&bytes)
  {
    return Ok(PageImage { bytes, mime, width, height });
  }
  let img = match kind {
    ScanKind::PdfImages | ScanKind::PdfOcrLayer => normalized(pdf::render_page(source, env, index, LONG_SIDE)?)?,
    ScanKind::EpubImages => {
      // Reading the book's pictures means opening the whole archive: all of them go to the cache at once.
      let all = epub::page_images(source)?;
      if (index as usize) >= all.len() {
        return Err(format!("в книге нет страницы {}", index + 1));
      }
      let mut wanted = None;
      for (i, picture) in all.into_iter().enumerate() {
        let i = i as u32;
        if i != index && store.page_image(id, i).is_some() {
          continue;
        }
        let picture = normalized(picture)?;
        if i == index {
          wanted = Some(picture);
        } else {
          store.save_page_image(id, i, &picture.bytes, &picture.mime)?;
        }
      }
      wanted.ok_or_else(|| format!("в книге нет страницы {}", index + 1))?
    }
  };
  store.save_page_image(id, index, &img.bytes, &img.mime)?;
  Ok(img)
}

async fn read_with_model(ctx: &Arc<Ctx>, img: &PageImage) -> Res<Option<Vec<Read>>> {
  let Some(ep) = ctx.endpoint_opt(Role::Recognizer).cloned() else { return Ok(None) };
  let style = style_of(&ep.model);
  let (system, user) = match style {
    Style::Json => (JSON_SYSTEM.to_string(), json_user()),
    _ => (String::new(), markdown_user(style, &ep.model)),
  };
  let req = Request {
    system,
    user,
    temperature: 0.0,
    max_tokens: 6000 + if ep.thinking { 4000 } else { 0 },
    json: style == Style::Json,
    max_bytes: 120_000,
  };
  let images = [Image { bytes: &img.bytes, mime: &img.mime }];
  match ctx.ask_images(Role::Recognizer, &req, &images).await {
    Ok(reply) => Ok(Some(parse_reads(&reply.text, style, img.width, img.height))),
    Err(AskError::Stop(s)) => Err(s),
    Err(AskError::Runaway(why)) => {
      ctx.log("warn", format!("Распознавание страницы: {why}"));
      Ok(None)
    }
  }
}

/// The book's own text (an EPUB of pictures with some real text pages) as blocks of a page: in place, already
/// right, never recognized or corrected.
fn native_blocks(units: &[Unit], first_id: u32) -> Vec<ScanBlock> {
  units
    .iter()
    .enumerate()
    .map(|(k, u)| ScanBlock {
      id: first_id + k as u32,
      kind: match u.kind {
        UnitKind::Heading => BlockKind::Heading,
        UnitKind::Verse => BlockKind::Verse,
        UnitKind::Note => BlockKind::Note,
        UnitKind::Caption => BlockKind::Caption,
        _ => BlockKind::Paragraph,
      },
      bbox: [0.0, 0.0, 0.0, 0.0],
      text: u.text.clone(),
      raw: tagged::plain(&u.text),
      control: None,
      confidence: 1.0,
      flags: vec!["Текст из самой книги, не распознавание".into()],
      edited: true,
      line_height: None,
      align: None,
    })
    .collect()
}

async fn recognize_page(ctx: &Arc<Ctx>, kind: ScanKind, source: Arc<Vec<u8>>, index: u32, langs: Option<String>) -> Res<ScanPage> {
  let (store, id, env) = (ctx.store.clone(), ctx.id.clone(), ctx.env.clone());
  let img = tauri::async_runtime::spawn_blocking(move || page_image(&store, &id, kind, &source, &env, index))
    .await
    .map_err(|e| Stop::Fatal(e.to_string()))?
    .map_err(|e| Stop::Fatal(format!("Страница {}: {e}", index + 1)))?;
  let control = async {
    match &langs {
      Some(l) => ctx.control.read(&ctx.emit, &img.bytes, &img.mime, l, &ctx.stop).await,
      None => None,
    }
  };
  let (reads, control) = tokio::join!(read_with_model(ctx, &img), control);
  let reads = reads?;
  let engine = ctx.endpoint_opt(Role::Recognizer).map(|e| e.model.clone()).unwrap_or_else(|| "Tesseract".into());
  Ok(fuse(index, &img, reads, control, &engine))
}

const CORRECT_SYSTEM: &str = "You proofread the OCR of a printed book. The text was read from scanned pages by OCR software and contains recognition errors. Fix ONLY recognition errors:
- misread characters (rn/m, cl/d, li/h, 0/O, 1/l/I, 5/S and the like; Latin letters inside words of a Cyrillic language that look like Cyrillic ones, and the other way round), wrong or lost diacritics;
- words broken by stray spaces or by hyphens left from line ends, words run together;
- stray symbols, specks read as punctuation, wrong spaces around punctuation;
- when a block has a control reading from a second OCR engine, decide word by word which reading is right.
Never rephrase, modernise or correct the author's spelling, grammar, archaic or pre-reform orthography, punctuation style or capitalisation; never translate, complete, shorten or summarise; keep footnote marks. Keep formatting tags such as <i1>…</i1> exactly, each once. A block that is already right is returned unchanged.
Answer: for every block [[N]] write a line [[N]] and then its corrected text, nothing else.";

/// Fixes recognition errors of a page with the text model. Returns the blocks' new texts and flags.
async fn correct_page(ctx: &Arc<Ctx>, page: &ScanPage, before: &str, book: &str, language: &str) -> Res<Vec<(u32, String, Option<String>)>> {
  let blocks: Vec<&ScanBlock> = page
    .blocks
    .iter()
    .filter(|b| !b.edited && !matches!(b.kind, BlockKind::Picture | BlockKind::PageNumber) && tagged::plain(&b.text).chars().any(char::is_alphabetic))
    .collect();
  if blocks.is_empty() {
    return Ok(Vec::new());
  }
  let mut user = format!("# Book\n{book}\nLanguage: {language}\n");
  if !before.trim().is_empty() {
    user.push_str(&format!("\n# End of the previous page (context only)\n{}\n", super::text::cut(before, 150)));
  }
  user.push_str("\n# Blocks of this page\n");
  for (n, b) in blocks.iter().enumerate() {
    let kind = format!("{:?}", b.kind).to_lowercase();
    user.push_str(&format!("[[{}]] ({kind})\n{}\n", n + 1, b.text));
    if let Some(c) = b.control.as_ref().filter(|c| !c.trim().is_empty()) {
      user.push_str(&format!("Control reading: {}\n", c.trim()));
    }
    user.push('\n');
  }
  let tokens: u32 = blocks.iter().map(|b| estimate_tokens(&b.text)).sum();
  let ep = ctx.endpoint(Role::Translator);
  let req = Request {
    system: CORRECT_SYSTEM.into(),
    user,
    temperature: 0.0,
    max_tokens: tokens * 3 / 2 + 300 + if ep.thinking { 4000 } else { 0 },
    json: false,
    max_bytes: blocks.iter().map(|b| b.text.len()).sum::<usize>() * 3 + 2000,
  };
  let answer = match ctx.ask(Role::Translator, &req).await {
    Ok(r) => parse_blocks(&r.text),
    Err(AskError::Stop(s)) => return Err(s),
    Err(AskError::Runaway(why)) => {
      ctx.log("warn", format!("Страница {}: исправление пропущено — {why}", page.index + 1));
      return Ok(Vec::new());
    }
  };
  // Models echo the block's kind label now and then ("(paragraph) The text…").
  let label = regex::Regex::new(r"^\s*\((heading|paragraph|verse|note|caption|header|table|other|contents)\)\s*").unwrap();
  let mut out = Vec::new();
  for (n, b) in blocks.iter().enumerate() {
    let Some(new) = answer.get(&(n + 1)) else { continue };
    let new = label.replace(new, "");
    let new = tagged::repair(&b.text, &new);
    if new == b.text || tagged::plain(&new).trim().is_empty() {
      continue;
    }
    // A correction, not a rewrite: small changes, larger only where two readings had to be reconciled.
    let limit = if b.control.is_some() { 0.5 } else { 0.15 };
    if change_ratio(&b.text, &new) <= limit {
      out.push((b.id, new, Some("Исправлено моделью".to_string())));
    } else {
      out.push((b.id, b.text.clone(), Some("Исправление моделью отклонено: слишком большие изменения".to_string())));
    }
  }
  Ok(out)
}

fn save_pages(ctx: &Ctx, pages: &[ScanPage]) {
  if let Err(e) = ctx.store.save_ocr(&ctx.id, pages) {
    ctx.log("error", format!("Не удалось сохранить распознанные страницы: {e}"));
  }
}

/// The recognition stage: pages not read yet are read, pages read are corrected. Pages the user edited or
/// confirmed are left alone.
pub async fn recognize(ctx: &Arc<Ctx>) -> Res<()> {
  let (kind, pages_total, src_lang, title, declared) = {
    let st = ctx.state.lock().unwrap();
    let m = &st.meta;
    (m.scan, m.pages, m.options.source_lang.clone(), m.title.clone(), m.declared_lang.clone())
  };
  let Some(kind) = kind else { return Ok(()) };
  let source = Arc::new(ctx.store.source(&ctx.id).map_err(Stop::Fatal)?);
  let mut pages = ctx.store.ocr(&ctx.id);
  if pages.len() != pages_total as usize {
    ctx.message("Готовлю страницы к распознаванию");
    pages = if kind == ScanKind::PdfOcrLayer {
      let (src, env) = (source.clone(), ctx.env.clone());
      let mut layer = tauri::async_runtime::spawn_blocking(move || pdf::ocr_layer(&src, &env, LONG_SIDE))
        .await
        .map_err(|e| Stop::Fatal(e.to_string()))?
        .map_err(Stop::Fatal)?;
      for p in layer.iter_mut() {
        // A page the layer has nothing on is read by the model.
        if p.blocks.is_empty() {
          p.status = PageStatus::Pending;
        }
      }
      layer.resize_with(pages_total as usize, Default::default);
      for (i, p) in layer.iter_mut().enumerate() {
        p.index = i as u32;
      }
      layer
    } else {
      (0..pages_total).map(|index| ScanPage { index, ..Default::default() }).collect()
    };
    save_pages(ctx, &pages);
  }
  let count = |pages: &[ScanPage]| -> u32 {
    pages.iter().map(|p| match p.status {
      PageStatus::Pending => 0,
      PageStatus::Recognized => 1,
      PageStatus::Corrected | PageStatus::Checked => 2,
    }).sum()
  };
  ctx.stage_begin(StageKey::Ocr, pages_total * 2, count(&pages));

  // 1. Reading.
  let pending: Vec<u32> = pages.iter().filter(|p| p.status == PageStatus::Pending).map(|p| p.index).collect();
  if !pending.is_empty() {
    if ctx.endpoint_opt(Role::Recognizer).is_none() && !ctx.control_enabled {
      return Err(Stop::Fatal(
        "Для распознавания сканов выберите в «Настройках» модель-распознаватель (vision-модель, например glm-ocr или qwen3-vl) или включите контрольное распознавание.".into(),
      ));
    }
    let langs = if ctx.control_enabled { tesseract_langs(&src_lang, &ctx.control.languages()) } else { None };
    if ctx.control_enabled && langs.is_none() {
      ctx.log("warn", format!("Контрольное распознавание недоступно для языка «{}» или окно приложения не готово — страницы читает только модель", lang::name_ru(&src_lang)));
    }
    if ctx.endpoint_opt(Role::Recognizer).is_none() {
      ctx.log("warn", "Модель-распознаватель не выбрана: страницы читает только встроенный Tesseract, качество будет ниже");
    }
    let parallel = ctx.endpoint_opt(Role::Recognizer).map(|e| e.parallel.clamp(1, 8) as usize).unwrap_or(1);
    ctx.log("info", format!("Распознавание: {} стр.", pending.len()));
    // Real text between the page pictures of an EPUB: grouped by the picture it comes before.
    let native: Arc<HashMap<u32, Vec<Unit>>> = if kind == ScanKind::EpubImages {
      let src = source.clone();
      let groups = tauri::async_runtime::spawn_blocking(move || epub::scan_text(&src)).await.map_err(|e| Stop::Fatal(e.to_string()))?;
      let mut map: HashMap<u32, Vec<Unit>> = HashMap::new();
      match groups {
        Ok(groups) => {
          for (before, units) in groups {
            map.entry(before).or_default().extend(units);
          }
        }
        Err(e) => ctx.log("warn", format!("Текст между страницами-картинками не прочитан: {e}")),
      }
      Arc::new(map)
    } else {
      Arc::new(HashMap::new())
    };
    let shared = Arc::new(Mutex::new(pages));
    let total = pending.len();
    let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    {
      let shared = shared.clone();
      let source = source.clone();
      ctx
        .parallel(pending, parallel, move |ctx, index| {
          let (shared, source, langs, done, native) = (shared.clone(), source.clone(), langs.clone(), done.clone(), native.clone());
          async move {
            let mut page = recognize_page(&ctx, kind, source, index, langs).await?;
            // The book's own text before this picture opens the page; text after the last picture closes it.
            if let Some(before) = native.get(&index) {
              let mut blocks = native_blocks(before, 10_000);
              blocks.append(&mut page.blocks);
              page.blocks = blocks;
            }
            if index + 1 == pages_total
              && let Some(after) = native.get(&pages_total)
            {
              page.blocks.extend(native_blocks(after, 20_000));
            }
            let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            ctx.message(format!("Распознавание: страница {} ({n} из {total})", index + 1));
            let snapshot = {
              let mut all = shared.lock().unwrap();
              all[index as usize] = page;
              all.clone()
            };
            save_pages(&ctx, &snapshot);
            ctx.stage_advance(StageKey::Ocr, 1);
            Ok(())
          }
        })
        .await?;
    }
    pages = shared.lock().unwrap().clone();
    scan::mark_running_heads(&mut pages);
    save_pages(ctx, &pages);
  }

  // 2. Correction by the text model.
  let to_fix: Vec<u32> = pages.iter().filter(|p| p.status == PageStatus::Recognized).map(|p| p.index).collect();
  if !to_fix.is_empty() {
    ctx.log("info", format!("Исправление ошибок распознавания: {} стр.", to_fix.len()));
    let language = lang::name(&src_lang);
    let book = title.clone();
    let parallel = ctx.endpoint(Role::Translator).parallel.clamp(1, 8) as usize;
    let shared = Arc::new(Mutex::new(pages));
    {
      let shared = shared.clone();
      ctx
        .parallel(to_fix, parallel, move |ctx, index| {
          let (shared, language, book) = (shared.clone(), language.clone(), book.clone());
          async move {
            let (page, before) = {
              let all = shared.lock().unwrap();
              let before = index
                .checked_sub(1)
                .and_then(|i| all.get(i as usize))
                .and_then(|p| p.blocks.iter().rev().find(|b| b.kind == BlockKind::Paragraph))
                .map(|b| tagged::plain(&b.text))
                .unwrap_or_default();
              (all[index as usize].clone(), before)
            };
            ctx.message(format!("Исправление ошибок распознавания: страница {}", index + 1));
            let fixes = correct_page(&ctx, &page, &before, &book, &language).await?;
            let snapshot = {
              let mut all = shared.lock().unwrap();
              let p = &mut all[index as usize];
              for (id, text, flag) in fixes {
                if let Some(b) = p.blocks.iter_mut().find(|b| b.id == id && !b.edited) {
                  b.text = text;
                  if let Some(f) = flag {
                    b.flags.retain(|x| !x.starts_with("Исправлен"));
                    b.flags.push(f);
                  }
                }
              }
              if p.status == PageStatus::Recognized {
                p.status = PageStatus::Corrected;
              }
              all.clone()
            };
            save_pages(&ctx, &snapshot);
            ctx.stage_advance(StageKey::Ocr, 1);
            Ok(())
          }
        })
        .await?;
    }
    pages = shared.lock().unwrap().clone();
    save_pages(ctx, &pages);
  }

  // The language the pages are really in.
  let sample: String = pages
    .iter()
    .flat_map(|p| &p.blocks)
    .filter(|b| b.kind == BlockKind::Paragraph)
    .map(|b| tagged::plain(&b.text))
    .take(300)
    .collect::<Vec<_>>()
    .join(" ");
  if let Some(found) = lang::detect(&sample) {
    let mut st = ctx.state.lock().unwrap();
    st.meta.detected_lang = Some(found.clone());
    if found != lang::normalize(&st.meta.options.source_lang) {
      let was = st.meta.options.source_lang.clone();
      if declared.is_none() && found != lang::normalize(&st.meta.options.target_lang) {
        st.meta.options.source_lang = found.clone();
        drop(st);
        ctx.log("info", format!("Язык книги по распознанному тексту — {}", lang::name_ru(&found)));
      } else {
        drop(st);
        ctx.log("warn", format!("По распознанному тексту язык книги — {}, а указан {}. Проверьте язык оригинала.", lang::name_ru(&found), lang::name_ru(&was)));
      }
    }
  }
  let flagged = pages.iter().flat_map(|p| &p.blocks).filter(|b| !b.edited && b.flags.iter().any(|f| !f.starts_with("Исправлено"))).count();
  ctx.log("info", format!("Распознавание готово: {} стр., блоков с замечаниями — {flagged}", pages.len()));
  Ok(())
}

// ---------------------------------------------------------------- pages → units

/// Fingerprint of the pages' text and structure: the units are rebuilt when it changes.
pub fn fingerprint(pages: &[ScanPage]) -> u64 {
  use std::hash::{Hash, Hasher};
  let mut h = std::collections::hash_map::DefaultHasher::new();
  for p in pages {
    p.index.hash(&mut h);
    for b in &p.blocks {
      b.id.hash(&mut h);
      b.kind.hash(&mut h);
      b.text.hash(&mut h);
    }
  }
  h.finish()
}

pub struct Rebuilt {
  pub book: BookUnits,
  pub work: Work,
  /// Units whose text is new or changed (their translation starts over).
  pub changed: usize,
  pub chapters_changed: bool,
}

/// Units from the pages, keeping the work done on units whose text did not change. The book's title is the last
/// unit (Meta), so a text EPUB gets a translated title.
pub fn rebuild(pages: &[ScanPage], title: &str, old: &BookUnits, old_work: &Work) -> Rebuilt {
  let (chapters, mut units, _) = scan::build_units(pages);
  if !title.trim().is_empty() {
    let chapter = chapters.len().saturating_sub(1) as u32;
    units.push(Unit { id: units.len() as u32, chapter, kind: UnitKind::Meta, text: tagged::escape(title.trim()) });
  }
  let mut work = Work { units: Vec::with_capacity(units.len()) };
  let mut changed = 0;
  for u in &units {
    match old.units.get(u.id as usize) {
      Some(o) if o.text == u.text && o.kind == u.kind => work.units.push(old_work.units.get(u.id as usize).cloned().unwrap_or_default()),
      _ => {
        changed += 1;
        work.units.push(UnitWork::default());
      }
    }
  }
  let chapters_changed = chapters.len() != old.chapters.len() || chapters.iter().zip(&old.chapters).any(|(a, b)| a.title != b.title);
  Rebuilt { book: BookUnits { chapters, units }, work, changed, chapters_changed }
}

/// After recognition: builds the units if the pages changed since. Returns whether the job must reload them.
pub fn refresh_units(ctx: &Arc<Ctx>) -> Res<bool> {
  let pages = ctx.store.ocr(&ctx.id);
  let hash = fingerprint(&pages);
  let (same, title) = {
    let st = ctx.state.lock().unwrap();
    (st.meta.scan_hash == Some(hash) && !ctx.book.is_empty(), st.meta.title.clone())
  };
  if same {
    return Ok(false);
  }
  let old = ctx.store.book(&ctx.id).map_err(Stop::Fatal)?;
  let old_work = ctx.state.lock().unwrap().work.clone();
  let r = rebuild(&pages, &title, &old, &old_work);
  ctx.store.save_book(&ctx.id, &r.book).map_err(Stop::Fatal)?;
  let words: u64 = r.book.units.iter().map(|u| tagged::plain(&u.text).split_whitespace().count() as u64).sum();
  {
    let mut st = ctx.state.lock().unwrap();
    st.meta.units = r.book.units.len() as u32;
    st.meta.words = words;
    st.meta.scan_hash = Some(hash);
    if r.changed > 0 {
      for s in st.meta.stages.iter_mut() {
        if s.key != StageKey::Ocr && s.state == StageState::Done {
          s.state = StageState::Pending;
        }
      }
    }
  }
  ctx.with_work(|w| *w = r.work.clone());
  if r.chapters_changed {
    ctx.with_bible(|b| b.chapter_summaries.clear());
  }
  ctx.save(true);
  ctx.log("info", format!("Из распознанных страниц собрано фрагментов: {} (новых или изменённых — {})", r.book.units.len(), r.changed));
  Ok(true)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn model_styles() {
    assert_eq!(style_of("qwen3-vl:8b"), Style::Json);
    assert_eq!(style_of("gemma3:27b"), Style::Json);
    assert_eq!(style_of("glm-ocr:latest"), Style::Markdown);
    assert_eq!(style_of("deepseek-ocr:3b"), Style::Grounding);
    // The models the settings offer to download (src/lib/ocrModels.ts).
    assert_eq!(style_of("qwen3-vl:8b-instruct"), Style::Json);
    assert_eq!(style_of("qwen3.5:9b"), Style::Json);
    assert_eq!(style_of("gemma4:12b"), Style::Json);
    assert_eq!(markdown_user(Style::Markdown, "glm-ocr"), "Text Recognition:");
    assert!(markdown_user(Style::Markdown, "hf.co/x/olmocr-7b").starts_with("Convert this book page"));
  }

  #[test]
  fn markdown_marks_become_tags() {
    assert_eq!(md_to_tagged("He said *nothing* at **all**^1^.", false), "He said <i1>nothing</i1> at <b2>all</b2><sup3>1</sup3>.");
    assert_eq!(md_to_tagged("The <i>old</i> man<br>slept", false), "The <i1>old</i1> man<br2/>slept");
    assert_eq!(md_to_tagged("Grey stone\nGreen moss", true), "Grey stone<br1/>Green moss");
    assert_eq!(md_to_tagged("* * *", false), "* * *");
    assert_eq!(md_to_tagged("2 * 3 = 6 and snake_case_name", false), "2 * 3 = 6 and snake_case_name");
  }

  #[test]
  fn json_blocks_with_normalised_boxes() {
    let v: Value = serde_json::from_str(r#"{"blocks":[{"type":"heading","bbox":[100,50,900,100],"text":"Chapter One"},{"type":"paragraph","bbox":[100,120,900,400],"text":"Body."}]}"#).unwrap();
    let r = parse_json_reads(&v, 2000, 3000).unwrap();
    assert_eq!(r[0].kind, BlockKind::Heading);
    assert_eq!(r[0].bbox, Some([200.0, 150.0, 1800.0, 300.0]));
    assert_eq!(r[1].raw, "Body.");
  }

  #[test]
  fn grounding_and_markdown() {
    let g = "<|ref|>title<|/ref|><|det|>[[100, 50, 900, 100]]<|/det|>\n# Chapter One\n\n<|ref|>text<|/ref|><|det|>[[100, 120, 900, 400]]<|/det|>\nThe tide came in.";
    let r = parse_grounding_reads(g, 1000, 1000).unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].kind, BlockKind::Heading);
    assert_eq!(r[0].raw, "Chapter One");
    assert_eq!(r[1].raw, "The tide came in.");
    let m = parse_markdown_reads("# Title\n\nFirst paragraph\ngoes on.\n\n[^1]: A note.");
    assert_eq!(m.len(), 3);
    assert_eq!(m[1].raw, "First paragraph\ngoes on.");
    assert_eq!(m[2].kind, BlockKind::Note);
  }

  fn line(y: f32, text: &str, paragraph: u32) -> ControlLine {
    ControlLine { bbox: [100.0, y, 900.0, y + 30.0], text: text.into(), confidence: 92.0, paragraph }
  }

  fn img() -> PageImage {
    PageImage { bytes: vec![], mime: "image/jpeg".into(), width: 1000, height: 1400 }
  }

  #[test]
  fn fusion_flags_disagreement_and_adds_skipped_lines() {
    let reads = vec![
      Read { kind: BlockKind::Paragraph, bbox: Some([90.0, 90.0, 910.0, 200.0]), raw: "The keeper climbed the stairs every evening.".into() },
      Read { kind: BlockKind::Paragraph, bbox: Some([90.0, 290.0, 910.0, 340.0]), raw: "Something the model made up entirely here.".into() },
    ];
    let control = ControlResult {
      width: 1000,
      height: 1400,
      lines: vec![
        line(100.0, "The keeper climbed the", 0),
        line(140.0, "stairs every evening.", 0),
        line(300.0, "Nobody remembered the night the light failed.", 1),
        line(600.0, "A whole line the model never read at all.", 2),
      ],
    };
    let page = fuse(0, &img(), Some(reads), Some(control), "test");
    assert_eq!(page.blocks.len(), 3);
    assert!(page.blocks[0].flags.is_empty(), "{:?}", page.blocks[0].flags);
    assert_eq!(page.blocks[0].line_height, Some(40.0));
    assert!(page.blocks[1].flags.iter().any(|f| f == FLAG_DIFFERS));
    assert_eq!(page.blocks[1].control.as_deref(), Some("Nobody remembered the night the light failed."));
    assert!(page.blocks[2].flags.iter().any(|f| f == FLAG_CONTROL_ONLY));
    assert!(page.blocks[2].text.contains("never read"));
  }

  #[test]
  fn without_boxes_the_control_gives_the_layout() {
    let reads = vec![
      Read { kind: BlockKind::Heading, bbox: None, raw: "Chapter One".into() },
      Read { kind: BlockKind::Paragraph, bbox: None, raw: "The keeper climbed the stairs every *evening*.".into() },
    ];
    let control = ControlResult {
      width: 500,
      height: 700,
      lines: vec![
        ControlLine { bbox: [200.0, 50.0, 300.0, 70.0], text: "Chapter Onc".into(), confidence: 80.0, paragraph: 0 },
        ControlLine { bbox: [50.0, 100.0, 450.0, 115.0], text: "The keeper climbed the".into(), confidence: 90.0, paragraph: 1 },
        ControlLine { bbox: [50.0, 120.0, 450.0, 135.0], text: "stairs every evening.".into(), confidence: 90.0, paragraph: 1 },
      ],
    };
    let page = fuse(0, &img(), Some(reads), Some(control), "test");
    assert_eq!(page.blocks.len(), 2);
    assert_eq!(page.blocks[0].kind, BlockKind::Heading);
    assert_eq!(page.blocks[0].text, "Chapter One");
    // Control coordinates scaled to the page picture (500 → 1000).
    assert_eq!(page.blocks[1].bbox, [100.0, 200.0, 900.0, 270.0]);
    assert_eq!(page.blocks[1].text, "The keeper climbed the stairs every <i1>evening</i1>.");
  }

  #[test]
  fn similarity_ignores_case_marks_and_look_alikes() {
    assert!(similarity("Привет, мир!", "привeт мир") > 0.99);
    assert!(similarity("The keeper", "The kceper") > 0.85);
    assert!(similarity("completely different", "nothing alike here") < 0.5);
    assert!(change_ratio("Hello world", "Hello world.") < 0.15);
  }

  #[test]
  fn rebuild_keeps_work_of_unchanged_units() {
    let b = |id: u32, text: &str| ScanBlock {
      id,
      kind: BlockKind::Paragraph,
      bbox: [0.0, id as f32 * 100.0, 100.0, id as f32 * 100.0 + 50.0],
      text: text.into(),
      raw: text.into(),
      control: None,
      confidence: 1.0,
      flags: vec![],
      edited: false,
      line_height: None,
      align: None,
    };
    let pages = vec![ScanPage { index: 0, width: 100, height: 1000, blocks: vec![b(1, "One."), b(2, "Two.")], ..Default::default() }];
    let first = rebuild(&pages, "Title", &BookUnits { chapters: vec![], units: vec![] }, &Work::default());
    assert_eq!(first.book.units.len(), 3);
    assert_eq!(first.book.units[2].kind, UnitKind::Meta);
    let mut work = first.work.clone();
    work.units[0].text = Some("Один.".into());
    work.units[1].text = Some("Два.".into());
    let mut edited = pages.clone();
    edited[0].blocks[1].text = "Two!".into();
    let second = rebuild(&edited, "Title", &first.book, &work);
    assert_eq!(second.changed, 1);
    assert_eq!(second.work.units[0].text.as_deref(), Some("Один."));
    assert!(second.work.units[1].text.is_none());
    assert_ne!(fingerprint(&pages), fingerprint(&edited));
  }
}

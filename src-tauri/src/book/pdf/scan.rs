//! PDF scans: pages that are pictures, with or without an invisible OCR text layer.
//!
//! * `scan_info` tells a scan from a PDF with real text by what covers its pages.
//! * `render_page` renders a whole page (crop box, /Rotate applied) for the recognizer; recognized blocks are in
//!   that picture's pixels, origin top left.
//! * `ocr_layer` reads the OCR layer (invisible text, or text drawn under the page picture) into such blocks.
//! * `write_scan` paints each translated block over in the colour of the paper around it and sets the translation
//!   on top; pictures, page numbers and untranslated blocks stay as they were.

use super::super::scan::{BlockKind, PageImage, PageStatus, ScanBlock, ScanKind, ScanPage, ScanSource, UnitBlocks};
use super::super::{Env, Unit, UnitKind, WriteOptions, Written, tagged};
use super::extract::{self, Layer};
use super::fonts::{Class, FontReq, FontSet, StyleFonts};
use super::layout::{self, Align};
use super::{JobMeasure, bind, kind_word, metadata, typeset};
use image::RgbImage;
use pdfium_render::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

// ---------------------------------------------------------------------------------------------------------------
// Detection.

/// A page whose pictures cover this share of it, with next to no visible text, is a scanned page.
const SCAN_COVER: f32 = 0.35;

/// What a page is made of.
struct Survey {
  /// Share of the page covered by pictures.
  pictures: f32,
  /// Visible letters and digits (counted up to a few hundred).
  text: usize,
  /// Invisible text, or text under the picture: an OCR layer.
  ocr: bool,
  empty: bool,
}

/// The crop box in page space: x0, y0, x1, y1.
fn page_box(page: &PdfPage) -> [f32; 4] {
  let b = page.boundaries().crop().or_else(|_| page.boundaries().media()).map(|b| b.bounds);
  match b {
    Ok(r) => [r.left().value, r.bottom().value, r.right().value, r.top().value],
    Err(_) => [0.0, 0.0, page.width().value, page.height().value],
  }
}

/// An image, or a form XObject with an image in it (some scanners wrap the page picture in a form).
fn holds_picture(object: &PdfPageObject) -> bool {
  match object {
    PdfPageObject::Image(_) => true,
    PdfPageObject::XObjectForm(f) => (0..f.len()).any(|i| f.get(i).is_ok_and(|c| c.object_type() == PdfPageObjectType::Image)),
    _ => false,
  }
}

fn survey(page: &PdfPage) -> Survey {
  let bx = page_box(page);
  let area = ((bx[2] - bx[0]) * (bx[3] - bx[1])).max(1.0);
  let hidden = extract::hidden_text(page);
  let mut cover = 0.0f32;
  let mut visible: Vec<usize> = Vec::new();
  let (mut ocr, mut empty) = (false, true);
  for (i, o) in page.objects().iter().enumerate() {
    empty = false;
    if let Some(t) = o.as_text_object() {
      if !t.is_visible() || hidden.contains(&i) {
        ocr = true;
      } else {
        visible.push(i);
      }
    } else if holds_picture(&o)
      && let Ok(b) = o.bounds()
    {
      let r = b.to_rect();
      let w = (r.right().value.min(bx[2]) - r.left().value.max(bx[0])).max(0.0);
      let h = (r.top().value.min(bx[3]) - r.bottom().value.max(bx[1])).max(0.0);
      cover += w * h;
    }
  }
  // Letters are counted only where pictures cover enough of the page to make it a scan candidate.
  let mut text = 0;
  if cover / area >= SCAN_COVER
    && !visible.is_empty()
    && let Ok(tp) = page.text()
  {
    for i in visible {
      if let Ok(o) = page.objects().get(i)
        && let Some(t) = o.as_text_object()
      {
        text += tp.for_object(t).chars().filter(|c| c.is_alphanumeric()).count();
        if text > 300 {
          break;
        }
      }
    }
  }
  Survey { pictures: (cover / area).min(1.0), text, ocr, empty }
}

/// A scan when most pages (empty ones aside) are pictures without visible text; an OCR layer when most of those
/// pages carry invisible text (or text hidden under the picture). Reads only the page objects, so a long scan is
/// checked quickly.
pub fn scan_info(bytes: &[u8], env: &Env) -> Option<ScanSource> {
  let _only_one = bind::exclusive();
  let pdfium = bind::pdfium(env).ok()?;
  let doc = bind::open(pdfium, bytes).ok()?;
  let (mut considered, mut scans, mut layered) = (0usize, 0usize, 0usize);
  for page in doc.pages().iter() {
    let s = survey(&page);
    if s.empty {
      continue;
    }
    considered += 1;
    if s.pictures >= SCAN_COVER && s.text < 50 {
      scans += 1;
      if s.ocr {
        layered += 1;
      }
    }
  }
  if considered == 0 || scans * 2 <= considered {
    return None;
  }
  let kind = if layered * 2 >= scans { ScanKind::PdfOcrLayer } else { ScanKind::PdfImages };
  let (title, authors, language) = metadata(&doc);
  Some(ScanSource { kind, pages: doc.pages().len() as u32, title, authors, language })
}

// ---------------------------------------------------------------------------------------------------------------
// Page pictures and their coordinates.

/// Size of a picture of the whole page whose longer side is `long_side` px.
fn render_size(page: &PdfPage, long_side: u32) -> (u32, u32) {
  let (w, h) = (page.width().value.max(1.0), page.height().value.max(1.0));
  let long = long_side.max(16) as f32;
  if w >= h {
    (long as u32, ((long * h / w).round() as u32).max(1))
  } else {
    (((long * w / h).round() as u32).max(1), long as u32)
  }
}

/// The page (its crop box as shown, /Rotate applied) scaled to exactly `w`×`h` px.
fn render_rgb(page: &PdfPage, w: u32, h: u32) -> Result<RgbImage, String> {
  let config = PdfRenderConfig::new().set_fixed_size(w as Pixels, h as Pixels);
  let bitmap = page.render_with_config(&config).map_err(|e| format!("Не удалось отрисовать страницу PDF: {e}"))?;
  let rgba = bitmap.as_rgba_bytes();
  if rgba.len() < (w * h * 4) as usize {
    return Err("Не удалось отрисовать страницу PDF.".into());
  }
  let mut rgb = Vec::with_capacity((w * h * 3) as usize);
  for px in rgba.as_chunks::<4>().0.iter().take((w * h) as usize) {
    rgb.extend_from_slice(&px[..3]);
  }
  RgbImage::from_raw(w, h, rgb).ok_or_else(|| "Не удалось отрисовать страницу PDF.".into())
}

pub fn render_page(bytes: &[u8], env: &Env, page: u32, long_side: u32) -> Result<PageImage, String> {
  let _only_one = bind::exclusive();
  let pdfium = bind::pdfium(env)?;
  let doc = bind::open(pdfium, bytes)?;
  let p = doc.pages().get(page as PdfPageIndex).map_err(|_| format!("В PDF нет страницы {}.", page + 1))?;
  let (w, h) = render_size(&p, long_side);
  let img = render_rgb(&p, w, h)?;
  let mut out = Vec::new();
  img
    .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90))
    .map_err(|e| format!("Не удалось сохранить картинку страницы: {e}"))?;
  Ok(PageImage { bytes: out, mime: "image/jpeg".into(), width: w, height: h })
}

/// Pixels of a picture of the whole page (origin top left) ↔ page space. Built from PDFium's own device mapping,
/// so the crop box offset and /Rotate are taken into account.
struct Geo {
  h: f32,
  u00: [f32; 2],
  ux: [f32; 2],
  uy: [f32; 2],
  /// Points per pixel across and down the page as shown.
  sx: f32,
  sy: f32,
}

impl Geo {
  fn new(page: &PdfPage, w: u32, h: u32) -> Result<Geo, String> {
    let cfg = PdfRenderConfig::new().set_fixed_size(w as Pixels, h as Pixels);
    let at = |x: u32, y: u32| -> Result<[f32; 2], String> {
      page.pixels_to_points(x as Pixels, y as Pixels, &cfg).map(|(a, b)| [a.value, b.value]).map_err(|e| e.to_string())
    };
    let (u00, u10, u01) = (at(0, 0)?, at(w, 0)?, at(0, h)?);
    let (wf, hf) = (w.max(1) as f32, h.max(1) as f32);
    Ok(Geo {
      h: hf,
      u00,
      ux: [(u10[0] - u00[0]) / wf, (u10[1] - u00[1]) / wf],
      uy: [(u01[0] - u00[0]) / hf, (u01[1] - u00[1]) / hf],
      sx: page.width().value / wf,
      sy: page.height().value / hf,
    })
  }

  fn user(&self, x: f32, y: f32) -> [f32; 2] {
    [self.u00[0] + x * self.ux[0] + y * self.uy[0], self.u00[1] + x * self.ux[1] + y * self.uy[1]]
  }

  fn pixel(&self, ux: f32, uy: f32) -> [f32; 2] {
    let (dx, dy) = (ux - self.u00[0], uy - self.u00[1]);
    let det = self.ux[0] * self.uy[1] - self.ux[1] * self.uy[0];
    [(dx * self.uy[1] - dy * self.uy[0]) / det, (self.ux[0] * dy - self.ux[1] * dx) / det]
  }

  /// Bounding box in page space of a pixel rectangle.
  fn user_rect(&self, r: [f32; 4]) -> [f32; 4] {
    let c = [self.user(r[0], r[1]), self.user(r[2], r[1]), self.user(r[0], r[3]), self.user(r[2], r[3])];
    bounds(&c)
  }

  /// Bounding box in pixels of a page-space rectangle.
  fn pixel_rect(&self, r: [f32; 4]) -> [f32; 4] {
    let c = [self.pixel(r[0], r[1]), self.pixel(r[2], r[1]), self.pixel(r[0], r[3]), self.pixel(r[2], r[3])];
    bounds(&c)
  }

  /// Pixels → points of the page as shown, origin bottom left, y up: where the typesetter works.
  fn shown_y(&self, y: f32) -> f32 {
    (self.h - y) * self.sy
  }

  /// The matrix from points of the page as shown to page space.
  fn matrix(&self) -> [f32; 6] {
    [
      self.ux[0] / self.sx,
      self.ux[1] / self.sx,
      -self.uy[0] / self.sy,
      -self.uy[1] / self.sy,
      self.u00[0] + self.h * self.uy[0],
      self.u00[1] + self.h * self.uy[1],
    ]
  }
}

fn bounds(c: &[[f32; 2]]) -> [f32; 4] {
  let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
  for p in c {
    r[0] = r[0].min(p[0]);
    r[1] = r[1].min(p[1]);
    r[2] = r[2].max(p[0]);
    r[3] = r[3].max(p[1]);
  }
  r
}

fn apply(m: &[f32; 6], x: f32, y: f32) -> [f32; 2] {
  [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

// ---------------------------------------------------------------------------------------------------------------
// The OCR layer.

fn align_name(a: Align) -> &'static str {
  match a {
    Align::Left => "left",
    Align::Justify => "justify",
    Align::Center => "center",
    Align::Right => "right",
  }
}

/// A paragraph set wholly in italics (or bold) says so with a tag around it: on a scan there is no original font
/// to keep the look, only the tags. Headings are set bold anyway.
fn whole_style(p: &layout::PagePara) -> String {
  let wrap: Vec<&str> = [(p.italic, "i"), (p.bold && p.kind != UnitKind::Heading, "b")].iter().filter(|w| w.0).map(|w| w.1).collect();
  if wrap.is_empty() || p.number || !tagged::plain(&p.text).chars().any(char::is_alphabetic) {
    return p.text.clone();
  }
  let shift = wrap.len() as u32;
  let mut toks: Vec<tagged::Token> = wrap.iter().enumerate().map(|(i, name)| tagged::Token::Open(name.to_string(), i as u32 + 1)).collect();
  for t in tagged::tokenize(&p.text) {
    toks.push(match t {
      tagged::Token::Open(name, n) => tagged::Token::Open(name, n + shift),
      tagged::Token::Close(name, n) => tagged::Token::Close(name, n + shift),
      tagged::Token::Empty(name, n) => tagged::Token::Empty(name, n + shift),
      text => text,
    });
  }
  for (i, name) in wrap.iter().enumerate().rev() {
    toks.push(tagged::Token::Close(name.to_string(), i as u32 + 1));
  }
  tagged::render(&toks)
}

fn block_kind(p: &layout::PagePara) -> BlockKind {
  if p.number {
    return BlockKind::PageNumber;
  }
  if !tagged::plain(&p.text).chars().any(char::is_alphabetic) {
    return BlockKind::Other;
  }
  match p.kind {
    UnitKind::Heading => BlockKind::Heading,
    UnitKind::Note => BlockKind::Note,
    UnitKind::Caption => BlockKind::Caption,
    UnitKind::Header => BlockKind::Header,
    _ => BlockKind::Paragraph,
  }
}

pub fn ocr_layer(bytes: &[u8], env: &Env, long_side: u32) -> Result<Vec<ScanPage>, String> {
  let _only_one = bind::exclusive();
  let pdfium = bind::pdfium(env)?;
  let doc = bind::open(pdfium, bytes)?;
  let ex = extract::extract_layer(&doc, Layer::Ocr);
  let paras = layout::page_paras(&ex);
  let mut out = Vec::new();
  for (i, page) in doc.pages().iter().enumerate() {
    let (w, h) = render_size(&page, long_side);
    let geo = Geo::new(&page, w, h)?;
    let px_per_pt = 2.0 / (geo.sx + geo.sy);
    let blocks = paras
      .get(i)
      .map(|ps| ps.as_slice())
      .unwrap_or_default()
      .iter()
      .enumerate()
      .map(|(k, pp)| {
        let r = geo.pixel_rect([pp.x0, pp.bottom, pp.x1, pp.top]);
        let bbox = [r[0].clamp(0.0, w as f32), r[1].clamp(0.0, h as f32), r[2].clamp(0.0, w as f32), r[3].clamp(0.0, h as f32)];
        let text = whole_style(pp);
        ScanBlock {
          id: k as u32 + 1,
          kind: block_kind(pp),
          bbox,
          raw: text.clone(),
          text,
          control: None,
          confidence: 0.9,
          flags: Vec::new(),
          edited: false,
          line_height: Some(pp.leading * px_per_pt),
          align: Some(align_name(pp.align).into()),
        }
      })
      .collect();
    out.push(ScanPage {
      index: i as u32,
      width: w,
      height: h,
      status: PageStatus::Recognized,
      engine: "OCR-слой PDF".into(),
      blocks,
      warnings: Vec::new(),
      marked: Vec::new(),
    });
  }
  Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// Writing over the pictures.

/// The look of a piece of a translation on a scan: there is no original font, only what the tags say.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
struct Style {
  bold: bool,
  italic: bool,
  /// 1 superscript, -1 subscript.
  script: i8,
  under: bool,
  strike: bool,
}

fn runs_of(source: &str, translation: &str) -> (Vec<Style>, Vec<typeset::Run>) {
  let fixed = tagged::repair(source, translation);
  let mut styles = vec![Style::default()];
  let mut stack: Vec<(String, u32)> = Vec::new();
  let mut runs = Vec::new();
  for t in tagged::tokenize(&fixed) {
    match t {
      tagged::Token::Text(s) => {
        let mut st = Style::default();
        for (name, _) in &stack {
          match name.as_str() {
            "i" | "em" => st.italic = true,
            "b" | "strong" => st.bold = true,
            "sup" => st.script = 1,
            "sub" => st.script = -1,
            "u" => st.under = true,
            "s" => st.strike = true,
            _ => {}
          }
        }
        let look = match styles.iter().position(|x| *x == st) {
          Some(l) => l,
          None => {
            styles.push(st);
            styles.len() - 1
          }
        };
        runs.push(typeset::Run { text: tagged::collapse_space(&s), look });
      }
      tagged::Token::Open(name, n) => stack.push((name, n)),
      tagged::Token::Close(_, n) => {
        if let Some(p) = stack.iter().rposition(|x| x.1 == n) {
          stack.remove(p);
        }
      }
      tagged::Token::Empty(..) => runs.push(typeset::Run { text: " ".into(), look: 0 }),
    }
  }
  (styles, runs)
}

/// A translated unit and where it goes.
struct Job<'a> {
  unit: &'a Unit,
  heading: bool,
  /// Its blocks in reading order: page index and block.
  blocks: Vec<(u32, &'a ScanBlock)>,
  styles: Vec<Style>,
  runs: Vec<typeset::Run>,
}

impl Job<'_> {
  fn req(&self, st: &Style) -> FontReq {
    FontReq { class: Class::Serif, bold: self.heading || st.bold, italic: st.italic, hint: String::new() }
  }
}

/// What the page picture shows around a block.
#[derive(Clone, Debug)]
struct Seen {
  ink: [u8; 3],
  /// The block grown over ink its box cut off, then padded (px of the recognized page).
  patch: [f32; 4],
  /// The patch as cells, each in the colour of the paper at its place (paper is rarely even on a scan).
  cells: Vec<([f32; 4], [u8; 3])>,
  /// First-line indent, px.
  indent: f32,
  /// Where ink starts again below the block (a rule, a picture, text no block covers), px.
  clear_to: f32,
}

fn lum(p: [u8; 3]) -> u32 {
  (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000
}

/// Paper and ink inside a rectangle of the picture: the light half of the pixels (not the very lightest, which
/// is noise) is the paper, the darkest few are the ink.
fn colours(img: &RgbImage, r: [u32; 4]) -> Option<([u8; 3], [u8; 3])> {
  let (x1, y1) = (r[2].min(img.width()), r[3].min(img.height()));
  let (w, h) = (x1.saturating_sub(r[0]), y1.saturating_sub(r[1]));
  if w == 0 || h == 0 {
    return None;
  }
  let step = (((w * h) as f32 / 40_000.0).sqrt() as u32).max(1) as usize;
  let mut px: Vec<(u32, [u8; 3])> = Vec::new();
  for y in (r[1]..y1).step_by(step) {
    for x in (r[0]..x1).step_by(step) {
      let p = img.get_pixel(x, y).0;
      px.push((lum(p), p));
    }
  }
  px.sort_by_key(|p| p.0);
  let n = px.len();
  let mean = |a: usize, b: usize| -> [u8; 3] {
    let b = b.clamp(a + 1, n);
    let mut s = [0u32; 3];
    for (_, p) in &px[a..b] {
      for c in 0..3 {
        s[c] += p[c] as u32;
      }
    }
    let k = (b - a) as u32;
    [(s[0] / k) as u8, (s[1] / k) as u8, (s[2] / k) as u8]
  };
  Some((mean(n * 55 / 100, n * 92 / 100), mean(0, (n * 3 / 100).max(1))))
}

/// The patch (in picture pixels `s`, `k` picture px per page px) as a grid of cells about 80×120 page px, each in
/// the paper colour of its place: estimates kept near the block's own paper colour and smoothed with their
/// neighbours so no cell stands out; cells overlap a little so no seam shows between them.
fn paper_cells(img: &RgbImage, s: [f32; 4], k: f32, paper: [u8; 3]) -> Vec<([f32; 4], [u8; 3])> {
  let (w, h) = (s[2] - s[0], s[3] - s[1]);
  if w <= 0.0 || h <= 0.0 {
    return Vec::new();
  }
  let cols = ((w / (80.0 * k)).round() as usize).clamp(1, 24);
  let rows = ((h / (120.0 * k)).round() as usize).clamp(1, 24);
  let edge = |a: f32, len: f32, i: usize, n: usize| a + len * i as f32 / n as f32;
  let mut grid = vec![[0f32; 3]; cols * rows];
  for r in 0..rows {
    for c in 0..cols {
      let cell = [edge(s[0], w, c, cols), edge(s[1], h, r, rows), edge(s[0], w, c + 1, cols), edge(s[1], h, r + 1, rows)];
      let est = colours(img, [cell[0].max(0.0) as u32, cell[1].max(0.0) as u32, cell[2].ceil() as u32, cell[3].ceil() as u32])
        .map(|(p, _)| p)
        .unwrap_or(paper);
      for ch in 0..3 {
        grid[r * cols + c][ch] = (est[ch] as f32).clamp(paper[ch] as f32 - 8.0, paper[ch] as f32 + 8.0);
      }
    }
  }
  let mut out = Vec::with_capacity(cols * rows);
  for r in 0..rows {
    for c in 0..cols {
      let mut sum = grid[r * cols + c];
      let mut n = 1.0;
      for (dr, dc) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
        let (rr, cc) = (r as i32 + dr, c as i32 + dc);
        if rr >= 0 && cc >= 0 && (rr as usize) < rows && (cc as usize) < cols {
          let g = grid[rr as usize * cols + cc as usize];
          for ch in 0..3 {
            sum[ch] += g[ch];
          }
          n += 1.0;
        }
      }
      let colour = [(sum[0] / n).round() as u8, (sum[1] / n).round() as u8, (sum[2] / n).round() as u8];
      let cell = [edge(s[0], w, c, cols), edge(s[1], h, r, rows), edge(s[0], w, c + 1, cols), edge(s[1], h, r + 1, rows)];
      let grow = |v: f32, last: bool| if last { v } else { v + 0.5 * k };
      out.push(([cell[0] / k, cell[1] / k, grow(cell[2], c + 1 == cols) / k, grow(cell[3], r + 1 == rows) / k], colour));
    }
  }
  out
}

/// Whether a strip of the picture has ink in it.
fn inked(img: &RgbImage, x0: u32, y0: u32, x1: u32, y1: u32, thr: u32) -> bool {
  (y0..y1.min(img.height())).any(|y| (x0..x1.min(img.width())).any(|x| lum(img.get_pixel(x, y).0) < thr))
}

fn intersects(a: [f32; 4], b: [f32; 4]) -> bool {
  a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
  [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The block grown over ink its box cut off (each side moves out while the strip just outside has ink and stays
/// clear of other blocks), in picture pixels.
fn grow_over_ink(img: &RgbImage, r: [f32; 4], others: &[[f32; 4]], max: f32, thr: u32) -> [f32; 4] {
  let (w, h) = (img.width() as f32, img.height() as f32);
  let mut r = [r[0].max(0.0), r[1].max(0.0), r[2].min(w), r[3].min(h)];
  let steps = max.ceil() as u32;
  for side in 0..4 {
    for _ in 0..steps {
      let s = match side {
        0 => [r[0] - 1.0, r[1], r[0], r[3]],
        1 => [r[0], r[1] - 1.0, r[2], r[1]],
        2 => [r[2], r[1], r[2] + 1.0, r[3]],
        _ => [r[0], r[3], r[2], r[3] + 1.0],
      };
      if s[0] < 0.0 || s[1] < 0.0 || s[2] > w || s[3] > h || others.iter().any(|o| intersects(s, *o)) {
        break;
      }
      if !inked(img, s[0] as u32, s[1] as u32, s[2].ceil() as u32, s[3].ceil() as u32, thr) {
        break;
      }
      match side {
        0 => r[0] -= 1.0,
        1 => r[1] -= 1.0,
        2 => r[2] += 1.0,
        _ => r[3] += 1.0,
      }
    }
  }
  r
}

/// How much further right than the second line the first line starts, px (0 when it does not).
fn first_indent(img: &RgbImage, r: [f32; 4], pitch: f32, thr: u32) -> f32 {
  if r[3] - r[1] < 1.8 * pitch || pitch < 2.0 {
    return 0.0;
  }
  let left = |ya: f32, yb: f32| -> Option<f32> {
    let (ya, yb) = (ya.max(0.0) as u32, (yb as u32).min(img.height()));
    (r[0].max(0.0) as u32..(r[2] as u32).min(img.width())).find(|&x| (ya..yb).any(|y| lum(img.get_pixel(x, y).0) < thr)).map(|x| x as f32)
  };
  let em = pitch / 1.2;
  match (left(r[1], r[1] + 0.85 * pitch), left(r[1] + pitch, r[1] + 1.85 * pitch)) {
    (Some(a), Some(b)) if a - b > 0.5 * em && a - b < 8.0 * em => a - b,
    _ => 0.0,
  }
}

/// Baseline-to-baseline distance of a block's lines, px: as recognized, else from neighbours of its kind, else
/// from how much text fills the box.
fn pitch_of(page: &ScanPage, b: &ScanBlock) -> f32 {
  if let Some(lh) = b.line_height.filter(|v| *v > 2.0) {
    return lh;
  }
  let mut same: Vec<f32> = page.blocks.iter().filter(|x| x.kind == b.kind).filter_map(|x| x.line_height).filter(|v| *v > 2.0).collect();
  if !same.is_empty() {
    same.sort_by(|a, b| a.total_cmp(b));
    return same[same.len() / 2];
  }
  let n = tagged::plain(&b.text).chars().count().max(1) as f32;
  let (w, h) = ((b.bbox[2] - b.bbox[0]).max(1.0), (b.bbox[3] - b.bbox[1]).max(1.0));
  // n chars of about half an em, lines 1.2 em apart, filling w × h.
  let size = (w * h / (0.6 * n)).sqrt();
  (1.2 * size).clamp(page.height as f32 * 0.008, page.height as f32 * 0.08).min(h)
}

fn parse_align(s: Option<&str>) -> Option<Align> {
  match s?.trim().to_ascii_lowercase().as_str() {
    "left" | "start" => Some(Align::Left),
    "justify" | "justified" | "both" => Some(Align::Justify),
    "center" | "centre" | "centered" => Some(Align::Center),
    "right" | "end" => Some(Align::Right),
    _ => None,
  }
}

/// A text object to create on a page, in points of the page as shown.
struct Draw {
  x: f32,
  y: f32,
  size: f32,
  color: [u8; 3],
  face: usize,
  text: String,
  fake_bold: bool,
  fake_italic: bool,
}

/// A rule under or through text, in points of the page as shown.
struct Rule {
  x0: f32,
  x1: f32,
  y: f32,
  width: f32,
  color: [u8; 3],
}

#[derive(Default)]
struct PageWork {
  /// Whole patches (for the OCR text under them) and their cells.
  patches: Vec<[f32; 4]>,
  cells: Vec<([f32; 4], [u8; 3])>,
  draws: Vec<Draw>,
  rules: Vec<Rule>,
}

/// Consecutive translated paragraph blocks of one column on one page.
struct Region {
  page: u32,
  rect: [f32; 4],
  pitch: f32,
  /// (job, block index) in reading order.
  members: Vec<(usize, usize)>,
}

/// How a translated unit is set.
struct Setting {
  align: Align,
  indent: f32,
  size: f32,
  leading: f32,
  gap: f32,
  ink: [u8; 3],
}

/// Units typeset together: a story flowing through regions, or one unit through its own blocks.
struct Task {
  jobs: Vec<usize>,
  areas: Vec<typeset::Area>,
}

pub fn write_scan(
  bytes: &[u8],
  pages: &[ScanPage],
  units: &[Unit],
  unit_blocks: &UnitBlocks,
  opts: &WriteOptions,
  env: &Env,
) -> Result<Written, String> {
  let _only_one = bind::exclusive();
  let pdfium = bind::pdfium(env)?;
  let mut doc = bind::open(pdfium, bytes)?;
  let n_pages = doc.pages().len() as u32;
  let mut warnings: Vec<String> = Vec::new();
  let by_index: HashMap<u32, &ScanPage> = pages.iter().map(|p| (p.index, p)).collect();

  // Translated units and their blocks.
  let mut jobs: Vec<Job> = Vec::new();
  let mut lost = 0usize;
  for u in units {
    let Some(tr) = opts.translations.get(&u.id) else { continue };
    let blocks: Vec<(u32, &ScanBlock)> = unit_blocks
      .get(u.id as usize)
      .map(|v| v.as_slice())
      .unwrap_or_default()
      .iter()
      .filter(|(p, _)| *p < n_pages)
      .filter_map(|(p, b)| by_index.get(p).and_then(|pg| pg.blocks.iter().find(|x| x.id == *b)).map(|blk| (*p, blk)))
      .filter(|(_, b)| b.bbox[2] > b.bbox[0] && b.bbox[3] > b.bbox[1])
      .collect();
    if blocks.is_empty() {
      lost += 1;
      continue;
    }
    let (styles, runs) = runs_of(&u.text, tr);
    if !runs.iter().any(|r| r.text.chars().any(|c| !c.is_whitespace())) {
      continue;
    }
    jobs.push(Job { unit: u, heading: u.kind == UnitKind::Heading, blocks, styles, runs });
  }
  if lost > 0 {
    warnings.push(format!("Для {lost} фрагм. не нашлось их места на страницах — они оставлены как в оригинале."));
  }
  if jobs.is_empty() {
    return Ok(Written { bytes: bytes.to_vec(), warnings });
  }

  // Fonts: a serif face with every character of the translations; headings bold.
  let mut needs: BTreeMap<FontReq, BTreeSet<char>> = BTreeMap::new();
  for j in &jobs {
    for r in &j.runs {
      let e = needs.entry(j.req(&j.styles[r.look])).or_default();
      e.extend(r.text.chars());
      e.insert('-');
    }
  }
  let mut set = FontSet::resolve(&needs, &env.font_dirs)?;
  warnings.append(&mut set.warnings);

  // What the pictures show around every translated block: ink, the patch to paint, the first-line indent.
  let mut owner: HashMap<(u32, u32), (usize, usize)> = HashMap::new(); // (page, block id) → (job, block index)
  let mut on_page: BTreeMap<u32, Vec<(usize, usize)>> = BTreeMap::new();
  for (ji, j) in jobs.iter().enumerate() {
    for (bi, (p, b)) in j.blocks.iter().enumerate() {
      owner.insert((*p, b.id), (ji, bi));
      on_page.entry(*p).or_default().push((ji, bi));
    }
  }
  let mut seen: HashMap<(usize, usize), Seen> = HashMap::new();
  let mut geos: HashMap<u32, Geo> = HashMap::new();
  for (&p, list) in &on_page {
    let sp = by_index[&p];
    let page = doc.pages().get(p as PdfPageIndex).map_err(|e| format!("Не удалось открыть страницу {}: {e}", p + 1))?;
    geos.insert(p, Geo::new(&page, sp.width, sp.height)?);
    // A smaller picture is enough to see colours and indents.
    let k = (1400.0 / sp.width.max(sp.height) as f32).min(1.0);
    let (sw, sh) = (((sp.width as f32 * k).round() as u32).max(1), ((sp.height as f32 * k).round() as u32).max(1));
    let img = render_rgb(&page, sw, sh)?;
    for &(ji, bi) in list {
      let b = jobs[ji].blocks[bi].1;
      let scaled = |r: [f32; 4]| [r[0] * k, r[1] * k, r[2] * k, r[3] * k];
      // Every other block of the page, except the unit's own ones.
      let others: Vec<[f32; 4]> =
        sp.blocks.iter().filter(|o| !jobs[ji].blocks.iter().any(|(q, x)| *q == p && x.id == o.id)).map(|o| scaled(o.bbox)).collect();
      let r = scaled(b.bbox);
      let ri = [r[0].max(0.0) as u32, r[1].max(0.0) as u32, (r[2].ceil() as u32).min(sw), (r[3].ceil() as u32).min(sh)];
      let (paper, ink) = colours(&img, ri).unwrap_or(([255, 255, 255], [0, 0, 0]));
      let contrast = lum(paper) as i32 - lum(ink) as i32;
      let thr = ((lum(paper) + lum(ink)) / 2).max(1);
      let pitch = pitch_of(sp, b) * k;
      let grown = if contrast > 40 { grow_over_ink(&img, r, &others, 0.5 * pitch, thr) } else { r };
      // Padding, but not into a neighbouring block.
      let pad = (0.2 * pitch).clamp(2.0 * k, 10.0 * k);
      let mut patch = [grown[0] - pad, grown[1] - pad, grown[2] + pad, grown[3] + pad];
      for o in &others {
        if !intersects(patch, *o) {
          continue;
        }
        if o[3] <= grown[1] {
          patch[1] = patch[1].max(o[3]);
        } else if o[1] >= grown[3] {
          patch[3] = patch[3].min(o[1]);
        } else if o[2] <= grown[0] {
          patch[0] = patch[0].max(o[2]);
        } else if o[0] >= grown[2] {
          patch[2] = patch[2].min(o[0]);
        }
      }
      let patch = [patch[0].max(0.0), patch[1].max(0.0), patch[2].min(sw as f32), patch[3].min(sh as f32)];
      let cells = paper_cells(&img, patch, k, paper);
      let indent = if contrast > 40 { first_indent(&img, grown, pitch, thr) / k } else { 0.0 };
      let (x0, x1) = (grown[0].max(0.0) as u32, (grown[2] as u32).min(sw));
      let clear_to = if contrast > 40 {
        (patch[3].ceil() as u32..sh).find(|&y| inked(&img, x0, y, x1, y + 1, thr)).unwrap_or(sh) as f32 / k
      } else {
        sp.height as f32
      };
      // Ink a little darker than the blurred darkest pixels; a page with no clear ink gets near-black.
      let ink = if contrast > 60 { [(ink[0] as f32 * 0.85) as u8, (ink[1] as f32 * 0.85) as u8, (ink[2] as f32 * 0.85) as u8] } else { [30, 30, 30] };
      seen.insert((ji, bi), Seen { ink, patch: [patch[0] / k, patch[1] / k, patch[2] / k, patch[3] / k], cells, indent, clear_to });
    }
  }

  // Regions: consecutive translated paragraph blocks of one column. Units that go on from one region to the next
  // join them into a story, which flows through its regions as the original text did (paragraphs may move
  // between them); other units are set alone in their own blocks.
  let mut regions: Vec<Region> = Vec::new();
  let mut region_of: HashMap<(usize, usize), usize> = HashMap::new();
  for &p in on_page.keys() {
    let sp = by_index[&p];
    let mut cur: Option<usize> = None;
    let mut last: Option<(usize, usize)> = None; // region, job of the previous block
    for b in &sp.blocks {
      let Some(&(ji, bi)) = owner.get(&(p, b.id)) else {
        (cur, last) = (None, None);
        continue;
      };
      // Boxes of one unit that overlap (a recognizer's split) are one place to set it in.
      if let Some((r, lj)) = last
        && lj == ji
        && intersects(regions[r].rect, b.bbox)
      {
        regions[r].rect = union(regions[r].rect, b.bbox);
        regions[r].members.push((ji, bi));
        region_of.insert((ji, bi), r);
        continue;
      }
      let body = jobs[ji].unit.kind == UnitKind::Paragraph && b.kind == BlockKind::Paragraph;
      let pitch = pitch_of(sp, b);
      if body && let Some(r) = cur {
        let g = &regions[r];
        let over = g.rect[2].min(b.bbox[2]) - g.rect[0].max(b.bbox[0]);
        let below = b.bbox[1] - g.rect[3];
        if over > 0.6 * (g.rect[2] - g.rect[0]).min(b.bbox[2] - b.bbox[0])
          && below > -0.5 * g.pitch
          && below < 1.6 * g.pitch
          && (pitch - g.pitch).abs() <= 0.15 * g.pitch
        {
          let g = &mut regions[r];
          g.rect = union(g.rect, b.bbox);
          g.members.push((ji, bi));
          region_of.insert((ji, bi), r);
          last = Some((r, ji));
          continue;
        }
      }
      regions.push(Region { page: p, rect: b.bbox, pitch, members: vec![(ji, bi)] });
      region_of.insert((ji, bi), regions.len() - 1);
      cur = body.then_some(regions.len() - 1);
      last = Some((regions.len() - 1, ji));
    }
  }
  let mut stories: Vec<(Vec<usize>, Vec<usize>)> = Vec::new(); // jobs, regions
  let mut open: HashMap<usize, usize> = HashMap::new(); // a story's last region → story
  for (ji, j) in jobs.iter().enumerate() {
    let mut regs: Vec<usize> = Vec::new();
    for bi in 0..j.blocks.len() {
      let r = region_of[&(ji, bi)];
      if regs.last() != Some(&r) {
        regs.push(r);
      }
    }
    let si = match open.remove(&regs[0]) {
      Some(si) if jobs[stories[si].0[0]].unit.kind == UnitKind::Paragraph && j.unit.kind == UnitKind::Paragraph => {
        stories[si].0.push(ji);
        stories[si].1.extend(regs.iter().skip(1));
        si
      }
      _ => {
        stories.push((vec![ji], regs));
        stories.len() - 1
      }
    };
    open.insert(*stories[si].1.last().unwrap(), si);
  }

  // Areas: a region's box (headings and running heads may take the width of the text column), the last box of a
  // story on a page growing down into free paper up to the next block.
  let mut tasks: Vec<Task> = Vec::new();
  for (js, regs) in &stories {
    let kind = jobs[js[0]].unit.kind;
    let last_on: BTreeMap<u32, usize> = regs.iter().enumerate().map(|(i, &r)| (regions[r].page, i)).collect();
    let mut areas = Vec::new();
    for (i, &ri) in regs.iter().enumerate() {
      let g = &regions[ri];
      let (p, r) = (g.page, g.rect);
      let sp = by_index[&p];
      let geo = &geos[&p];
      let page_w = sp.width as f32;
      let centred = ((r[0] + r[2]) / 2.0 - page_w / 2.0).abs() < 0.06 * page_w;
      let text_blocks: Vec<&ScanBlock> = sp.blocks.iter().filter(|b| !matches!(b.kind, BlockKind::Picture | BlockKind::PageNumber)).collect();
      let frame = text_blocks.iter().fold((r[0], r[2]), |f, b| (f.0.min(b.bbox[0]), f.1.max(b.bbox[2])));
      let (x0, x1) = match kind {
        UnitKind::Heading | UnitKind::Caption if centred => {
          let half = ((r[0] + r[2]) / 2.0 - frame.0).min(frame.1 - (r[0] + r[2]) / 2.0).max((r[2] - r[0]) / 2.0);
          ((r[0] + r[2]) / 2.0 - half, (r[0] + r[2]) / 2.0 + half)
        }
        UnitKind::Heading => (r[0], frame.1.max(r[2])),
        UnitKind::Header => {
          let grow = 0.15 * (r[2] - r[0]);
          ((r[0] - grow).max(frame.0.min(r[0])), (r[2] + grow).min(frame.1.max(r[2])))
        }
        _ => (r[0], r[2]),
      };
      let mut bottom = r[3];
      if last_on.get(&p) == Some(&i) && kind != UnitKind::Header {
        let mine: Vec<u32> = g.members.iter().map(|&(ji, bi)| jobs[ji].blocks[bi].1.id).collect();
        let below = sp
          .blocks
          .iter()
          .filter(|b| !mine.contains(&b.id) && b.bbox[1] >= r[3] - 2.0 && b.bbox[0] < x1 && b.bbox[2] > x0)
          .map(|b| b.bbox[1])
          .fold(f32::MAX, f32::min);
        let text_bottom = text_blocks.iter().map(|b| b.bbox[3]).fold(r[3], f32::max);
        let clear = g.members.last().and_then(|m| seen.get(m)).map(|s| s.clear_to).unwrap_or(f32::MAX);
        let free = if below < f32::MAX { below } else { text_bottom + 0.4 * g.pitch };
        bottom = bottom.max(free.min(clear) - 0.4 * g.pitch);
      }
      let size = g.pitch * geo.sy / 1.2;
      areas.push(typeset::Area {
        page: p,
        left: x0 * geo.sx,
        right: x1 * geo.sx,
        first_base: geo.shown_y(r[1]) - 0.75 * size,
        limit: geo.shown_y(bottom),
      });
    }
    tasks.push(Task { jobs: js.clone(), areas });
  }

  // How each unit is set: the type from its line pitch, its alignment, indent, the space above it, its ink.
  let settings: Vec<Setting> = jobs
    .iter()
    .enumerate()
    .map(|(ji, j)| {
      let (p0, b0) = j.blocks[0];
      let sp0 = by_index[&p0];
      let geo0 = &geos[&p0];
      let pitch = pitch_of(sp0, b0);
      let page_w = sp0.width as f32;
      let centred = ((b0.bbox[0] + b0.bbox[2]) / 2.0 - page_w / 2.0).abs() < 0.06 * page_w;
      let align = parse_align(b0.align.as_deref()).unwrap_or(match j.unit.kind {
        UnitKind::Paragraph | UnitKind::Note => Align::Justify,
        UnitKind::Verse => Align::Left,
        _ if centred => Align::Center,
        // A running head in the outer corner of a right-hand page.
        _ if b0.bbox[0] > page_w / 2.0 => Align::Right,
        _ => Align::Left,
      });
      let indent = if matches!(align, Align::Justify | Align::Left) && j.unit.kind == UnitKind::Paragraph {
        seen.get(&(ji, 0)).map(|s| s.indent * geo0.sx).unwrap_or(0.0)
      } else {
        0.0
      };
      // Extra space above a paragraph that follows another in its region.
      let r = &regions[region_of[&(ji, 0)]];
      let gap = match r.members.iter().position(|m| *m == (ji, 0)) {
        Some(i) if i > 0 => {
          let (pj, pb) = r.members[i - 1];
          let prev = jobs[pj].blocks[pb].1;
          (b0.bbox[1] - prev.bbox[3] - pitch / 6.0).max(0.0) * geo0.sy
        }
        _ => 0.0,
      };
      let ink = seen.get(&(ji, 0)).map(|s| s.ink).unwrap_or([30, 30, 30]);
      Setting { align, indent, size: pitch * geo0.sy / 1.2, leading: pitch * geo0.sy, gap, ink }
    })
    .collect();

  let looks_of = |j: &Job| -> Vec<typeset::LookM> {
    j.styles
      .iter()
      .map(|s| match s.script {
        1 => typeset::LookM { ratio: 0.65, rise: 0.35 },
        -1 => typeset::LookM { ratio: 0.65, rise: -0.12 },
        _ => typeset::LookM { ratio: 1.0, rise: 0.0 },
      })
      .collect()
  };
  let job_looks: Vec<Vec<typeset::LookM>> = jobs.iter().map(looks_of).collect();
  let styles_of = |j: &Job| -> Vec<&StyleFonts> { j.styles.iter().map(|s| set.style(&j.req(s)).expect("resolved")).collect() };
  let measures: Vec<JobMeasure> = jobs.iter().map(|j| JobMeasure { set: &set, styles: styles_of(j) }).collect();
  let run_task = |t: &Task, max_scale: f32| -> typeset::Flow {
    let paras: Vec<typeset::Para> = t
      .jobs
      .iter()
      .map(|&ji| {
        let s = &settings[ji];
        typeset::Para {
          runs: &jobs[ji].runs,
          looks: &job_looks[ji],
          m: &measures[ji],
          align: s.align,
          indent: s.indent,
          size: s.size,
          leading: s.leading,
          gap: s.gap,
        }
      })
      .collect();
    typeset::flow(&t.areas, &paras, max_scale)
  };
  let mut flows: Vec<typeset::Flow> = tasks.iter().map(|t| run_task(t, 1.0)).collect();
  // Body text on one page shrinks alike, and across the book as most of it could.
  let class_of = |t: &Task| match jobs[t.jobs[0]].unit.kind {
    UnitKind::Paragraph => Some(false),
    UnitKind::Note => Some(true),
    _ => None,
  };
  let mut caps: HashMap<(u32, bool), f32> = HashMap::new();
  let mut by_class: HashMap<bool, Vec<(f32, usize)>> = HashMap::new();
  for (t, fl) in tasks.iter().zip(&flows) {
    if let (Some(note), false) = (class_of(t), fl.overflow) {
      for a in &t.areas {
        let c = caps.entry((a.page, note)).or_insert(1.0);
        *c = c.min(fl.scale);
      }
      let chars = t.jobs.iter().map(|&ji| jobs[ji].runs.iter().map(|r| r.text.len()).sum::<usize>()).sum();
      by_class.entry(note).or_default().push((fl.scale, chars));
    }
  }
  let book_cap: HashMap<bool, f32> = by_class
    .into_iter()
    .map(|(k, mut v)| {
      v.sort_by(|a, b| a.0.total_cmp(&b.0));
      let total: usize = v.iter().map(|x| x.1).sum();
      let mut acc = 0;
      let p10 = v.iter().find(|x| {
        acc += x.1;
        acc * 10 >= total
      });
      (k, p10.map(|x| x.0).unwrap_or(1.0))
    })
    .collect();
  for (t, fl) in tasks.iter().zip(flows.iter_mut()) {
    let Some(note) = class_of(t) else { continue };
    let page_cap = t.areas.iter().map(|a| caps.get(&(a.page, note)).copied().unwrap_or(1.0)).fold(1.0f32, f32::min);
    let cap = page_cap.min(book_cap.get(&note).copied().unwrap_or(1.0));
    if cap < fl.scale - 1e-3 {
      *fl = run_task(t, cap);
    }
  }

  // What each page gets: patches over the translated blocks, the text, rules under or through words.
  let mut work: BTreeMap<u32, PageWork> = BTreeMap::new();
  let mut keys: Vec<&(usize, usize)> = seen.keys().collect();
  keys.sort();
  for key in keys {
    let s = &seen[key];
    let w = work.entry(jobs[key.0].blocks[key.1].0).or_default();
    w.patches.push(s.patch);
    w.cells.extend(s.cells.iter().copied());
  }
  let (mut shrunk, mut min_scale, mut small) = (0usize, 1.0f32, Vec::new());
  for (t, fl) in tasks.iter().zip(flows) {
    let first = &jobs[t.jobs[0]];
    let page_no = first.blocks[0].0 + 1;
    if fl.scale < 0.999 {
      shrunk += t.jobs.len();
      min_scale = min_scale.min(fl.scale);
    }
    if fl.overflow {
      small.push(format!("{} на стр. {page_no} не поместился даже мелким шрифтом и выходит за свои границы", kind_word(first.unit.kind)));
    } else if fl.scale < 0.695 {
      small.push(format!("{} на стр. {page_no} не поместился и набран заметно мельче ({:.0}%)", kind_word(first.unit.kind), fl.scale * 100.0));
    }
    for (k, ops) in fl.ops.into_iter().enumerate() {
      let ji = t.jobs[k];
      let (j, ink) = (&jobs[ji], settings[ji].ink);
      let styles = &measures[ji].styles;
      for op in ops {
        let st = styles[op.look];
        let style = j.styles[op.look];
        let w = work.entry(op.page).or_default();
        let mut x = op.x;
        for (face, text, adv) in set.split_by_face(st, &op.text) {
          w.draws.push(Draw { x, y: op.y, size: op.size, color: ink, face, text, fake_bold: st.fake_bold, fake_italic: st.fake_italic });
          x += adv * op.size;
        }
        if (style.under || style.strike) && !op.text.trim().is_empty() {
          let y = if style.under { op.y - 0.12 * op.size } else { op.y + 0.28 * op.size };
          w.rules.push(Rule { x0: op.x, x1: x, y, width: (0.06 * op.size).max(0.3), color: ink });
        }
      }
    }
  }
  if shrunk > 0 {
    warnings.push(format!("Перевод длиннее оригинала: {shrunk} фрагм. набраны мельче, чем в скане (до {:.0}%).", min_scale * 100.0));
  }
  if small.len() > 20 {
    let rest = small.len() - 20;
    small.truncate(20);
    small.push(format!("…и ещё {rest} таких фрагментов"));
  }
  warnings.extend(small);
  for w in work.values() {
    for d in &w.draws {
      set.mark_used(d.face, &d.text);
    }
  }
  set.embed(&mut doc)?;

  // The pages: OCR text under the patches goes (it would stay searchable in the old language), then the patches,
  // then the translation on top.
  for (&p, w) in &work {
    let geo = &geos[&p];
    let mut page = doc.pages().get(p as PdfPageIndex).map_err(|e| format!("Не удалось открыть страницу {}: {e}", p + 1))?;
    page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    let patches: Vec<[f32; 4]> = w.patches.iter().map(|r| geo.user_rect(*r)).collect();
    let hidden = extract::hidden_text(&page);
    let mut gone: Vec<usize> = Vec::new();
    for (i, o) in page.objects().iter().enumerate() {
      if let Some(t) = o.as_text_object()
        && (!t.is_visible() || hidden.contains(&i))
        && let Ok(b) = o.bounds()
      {
        let r = b.to_rect();
        let (cx, cy) = ((r.left().value + r.right().value) / 2.0, (r.bottom().value + r.top().value) / 2.0);
        if patches.iter().any(|q| cx >= q[0] - 1.0 && cx <= q[2] + 1.0 && cy >= q[1] - 1.0 && cy <= q[3] + 1.0) {
          gone.push(i);
        }
      }
    }
    for &i in gone.iter().rev() {
      page.objects_mut().remove_object_at_index(i).map_err(|e| format!("Не удалось убрать слой OCR на стр. {}: {e}", p + 1))?;
    }
    for (cell, paper) in &w.cells {
      let q = geo.user_rect(*cell);
      page
        .objects_mut()
        .create_path_object_rect(PdfRect::new_from_values(q[1], q[0], q[3], q[2]), None, None, Some(PdfColor::new(paper[0], paper[1], paper[2], 255)))
        .map_err(|e| format!("Не удалось закрасить текст на стр. {}: {e}", p + 1))?;
    }
    let m = geo.matrix();
    for d in &w.draws {
      if d.text.is_empty() {
        continue;
      }
      let Some(token) = set.faces[d.face].token else { continue };
      let mut obj = PdfPageTextObject::new(&doc, &d.text, token, PdfPoints::new(d.size)).map_err(|e| e.to_string())?;
      if d.fake_italic {
        obj.transform(1.0, 0.0, 0.2, 1.0, 0.0, 0.0).map_err(|e| e.to_string())?;
      }
      obj.translate(PdfPoints::new(d.x), PdfPoints::new(d.y)).map_err(|e| e.to_string())?;
      obj.transform(m[0], m[1], m[2], m[3], m[4], m[5]).map_err(|e| e.to_string())?;
      let color = PdfColor::new(d.color[0], d.color[1], d.color[2], 255);
      obj.set_fill_color(color).map_err(|e| e.to_string())?;
      if d.fake_bold {
        obj.set_render_mode(PdfPageTextRenderMode::FilledThenStroked).map_err(|e| e.to_string())?;
        obj.set_stroke_color(color).map_err(|e| e.to_string())?;
        obj.set_stroke_width(PdfPoints::new(d.size * 0.03)).map_err(|e| e.to_string())?;
      }
      page.objects_mut().add_text_object(obj).map_err(|e| e.to_string())?;
    }
    for r in &w.rules {
      let (a, b) = (apply(&m, r.x0, r.y), apply(&m, r.x1, r.y));
      page
        .objects_mut()
        .create_path_object_line(
          PdfPoints::new(a[0]),
          PdfPoints::new(a[1]),
          PdfPoints::new(b[0]),
          PdfPoints::new(b[1]),
          PdfColor::new(r.color[0], r.color[1], r.color[2], 255),
          PdfPoints::new(r.width),
        )
        .map_err(|e| e.to_string())?;
    }
    page.regenerate_content().map_err(|e| format!("Не удалось пересобрать стр. {}: {e}", p + 1))?;
  }
  if !opts.target_lang.is_empty() {
    let _ = doc.catalog_mut().set_language(opts.target_lang);
  }
  let out = doc.save_to_bytes().map_err(|e| format!("Не удалось сохранить PDF: {e}"))?;
  Ok(Written { bytes: out, warnings })
}

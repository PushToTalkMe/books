//! Page by page: the text objects, the characters PDFium reads from them (with positions), and where the other
//! objects are. Only horizontal text of page-level objects is taken — the visible text, or for a scan its OCR
//! layer (invisible text, or text an opaque picture is drawn over); text inside form XObjects is counted but left
//! alone (removing it could change other pages that share the form).

use super::fonts::{Class, classify_font};
use pdfium_render::prelude::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
  pub x0: f32,
  pub y0: f32,
  pub x1: f32,
  pub y1: f32,
}

impl Rect {
  pub fn width(&self) -> f32 {
    self.x1 - self.x0
  }

  pub fn height(&self) -> f32 {
    self.y1 - self.y0
  }

  /// Length of the common part of the x ranges (negative: the gap between them).
  pub fn overlap_x(&self, x0: f32, x1: f32) -> f32 {
    self.x1.min(x1) - self.x0.max(x0)
  }
}

/// A font as the original document uses it.
#[derive(Clone, Debug)]
pub struct FontInfo {
  /// Base name without the subset prefix ("TimesNewRomanPS-ItalicMT").
  pub name: String,
  pub class: Class,
  pub bold: bool,
  pub italic: bool,
}

/// A page-level text object that has visible horizontal text.
#[derive(Clone, Debug)]
pub struct Obj {
  /// Index in the page's object list (the order is stable between loads of an unchanged page).
  pub index: u32,
  pub font: u32,
  /// Font size with the object's scaling.
  pub size: f32,
  pub color: [u8; 4],
  pub rect: Rect,
}

#[derive(Clone, Debug)]
pub struct Glyph {
  pub ch: char,
  /// Origin and the end of the advance.
  pub x0: f32,
  pub x1: f32,
  pub base: f32,
  pub size: f32,
  pub obj: u32,
  /// A space (real or one PDFium inferred from a gap) came right before it in the content.
  pub space_before: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Page {
  pub width: f32,
  pub height: f32,
  pub objs: Vec<Obj>,
  pub glyphs: Vec<Glyph>,
  /// Non-text objects: images, paths, shadings, forms.
  pub graphics: Vec<Rect>,
  pub images: Vec<Rect>,
  /// Text objects without characters of their own (exact duplicates PDFium merged, white space only):
  /// object index and bounds, removed together with an original they cover.
  pub shadows: Vec<(u32, Rect)>,
  pub invisible: usize,
  pub foreign: usize,
  pub rotated: usize,
}

pub struct Doc {
  pub pages: Vec<Page>,
  pub fonts: Vec<FontInfo>,
}

#[derive(Clone, Copy)]
enum Skip {
  Invisible,
  Rotated,
  /// Visible text while the OCR layer is read.
  Other,
}

/// Which text to read: what is seen on the page, or the OCR layer of a scan (invisible text, or text drawn under
/// the page picture).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer {
  Visible,
  Ocr,
}

/// Whether an object is (or holds) an opaque picture.
fn opaque_picture(object: &PdfPageObject) -> bool {
  match object {
    PdfPageObject::Image(i) => !i.has_transparency(),
    PdfPageObject::XObjectForm(f) => {
      !f.has_transparency() && (0..f.len()).any(|i| f.get(i).is_ok_and(|c| c.object_type() == PdfPageObjectType::Image))
    }
    _ => false,
  }
}

/// Indices of text objects that a later opaque picture covers: the "text under the image" kind of OCR layer.
pub fn hidden_text(page: &PdfPage) -> HashSet<usize> {
  let mut texts: Vec<(usize, Rect)> = Vec::new();
  let mut hidden = HashSet::new();
  for (i, o) in page.objects().iter().enumerate() {
    let Ok(b) = o.bounds() else { continue };
    let r = rect(b.to_rect());
    if o.object_type() == PdfPageObjectType::Text {
      texts.push((i, r));
    } else if opaque_picture(&o) {
      for (ti, tr) in &texts {
        let inter = (tr.x1.min(r.x1) - tr.x0.max(r.x0)).max(0.0) * (tr.y1.min(r.y1) - tr.y0.max(r.y0)).max(0.0);
        if inter >= 0.9 * (tr.width() * tr.height()).max(0.01) {
          hidden.insert(*ti);
        }
      }
    }
  }
  hidden
}

fn key(r: &Rect) -> [u32; 4] {
  [r.x0.to_bits(), r.y0.to_bits(), r.x1.to_bits(), r.y1.to_bits()]
}

fn rect(r: PdfRect) -> Rect {
  Rect { x0: r.left().value, y0: r.bottom().value, x1: r.right().value, y1: r.top().value }
}

#[derive(Default)]
struct FontTable {
  fonts: Vec<FontInfo>,
  ids: HashMap<String, u32>,
}

impl FontTable {
  fn intern(&mut self, font: &PdfFont) -> u32 {
    let raw = font.name();
    let name = match raw.split_once('+') {
      Some((prefix, rest)) if prefix.len() == 6 && prefix.chars().all(|c| c.is_ascii_uppercase()) => rest.to_string(),
      _ => raw,
    };
    let weight = match font.weight() {
      Ok(PdfFontWeight::Weight100) => 100,
      Ok(PdfFontWeight::Weight200) => 200,
      Ok(PdfFontWeight::Weight300) => 300,
      Ok(PdfFontWeight::Weight400Normal) => 400,
      Ok(PdfFontWeight::Weight500) => 500,
      Ok(PdfFontWeight::Weight600) => 600,
      Ok(PdfFontWeight::Weight700Bold) => 700,
      Ok(PdfFontWeight::Weight800) => 800,
      Ok(PdfFontWeight::Weight900) => 900,
      Ok(PdfFontWeight::Custom(w)) => w,
      Err(_) => 0,
    };
    let italic_flag = font.is_italic() || font.italic_angle().map(|a| a != 0).unwrap_or(false);
    let fixed = font.is_fixed_pitch();
    let force_bold = font.is_bold_reenforced();
    let k = format!("{name}|{weight}|{italic_flag}|{fixed}|{force_bold}");
    if let Some(&id) = self.ids.get(&k) {
      return id;
    }
    let (class, bold, italic) = classify_font(&name, weight, italic_flag, fixed, force_bold);
    let id = self.fonts.len() as u32;
    self.fonts.push(FontInfo { name, class, bold, italic });
    self.ids.insert(k, id);
    id
  }
}

pub fn extract(doc: &PdfDocument) -> Doc {
  extract_layer(doc, Layer::Visible)
}

pub fn extract_layer(doc: &PdfDocument, layer: Layer) -> Doc {
  let mut fonts = FontTable::default();
  let mut pages = Vec::new();
  for page in doc.pages().iter() {
    pages.push(extract_page(&page, &mut fonts, layer));
  }
  Doc { pages, fonts: fonts.fonts }
}

fn extract_page(page: &PdfPage, fonts: &mut FontTable, layer: Layer) -> Page {
  let (mut width, mut height) = (page.width().value, page.height().value);
  if matches!(page.rotation(), Ok(PdfPageRenderRotation::Degrees90) | Ok(PdfPageRenderRotation::Degrees270)) {
    std::mem::swap(&mut width, &mut height);
  }
  let mut out = Page { width, height, ..Default::default() };
  let mut by_key: HashMap<[u32; 4], u32> = HashMap::new();
  let mut skipped: HashMap<[u32; 4], Skip> = HashMap::new();
  let mut dups: Vec<(u32, Rect)> = Vec::new();
  let hidden = hidden_text(page);

  for (index, object) in page.objects().iter().enumerate() {
    let Ok(bounds) = object.bounds() else { continue };
    let r = rect(bounds.to_rect());
    match &object {
      PdfPageObject::Text(t) => {
        let k = key(&r);
        let ocr = !t.is_visible() || hidden.contains(&index);
        if ocr != (layer == Layer::Ocr) {
          skipped.insert(k, if ocr { Skip::Invisible } else { Skip::Other });
          continue;
        }
        let Ok(m) = t.matrix() else { continue };
        // Horizontal, not mirrored; a slant (c) is fine — that is how some PDFs fake italics.
        if !(m.a() > 0.0 && m.d() > 0.0 && m.b().abs() <= 0.05 * m.a()) {
          skipped.insert(k, Skip::Rotated);
          continue;
        }
        let size = t.unscaled_font_size().value * m.d();
        if !(size > 0.5 && size < 500.0) {
          continue;
        }
        if by_key.contains_key(&k) {
          dups.push((index as u32, r));
          continue;
        }
        let font = fonts.intern(&t.font());
        let color = t.fill_color().map(|c| [c.red(), c.green(), c.blue(), c.alpha()]).unwrap_or([0, 0, 0, 255]);
        by_key.insert(k, out.objs.len() as u32);
        out.objs.push(Obj { index: index as u32, font, size, color, rect: r });
      }
      PdfPageObject::Image(_) => {
        out.images.push(r);
        out.graphics.push(r);
      }
      _ => out.graphics.push(r),
    }
  }

  let mut used = vec![false; out.objs.len()];
  if let Ok(text) = page.text() {
    let chars = text.chars();
    let mut pending_space = false;
    for ci in 0..chars.len() {
      let Ok(c) = chars.get(ci) else { continue };
      let u = c.unicode_value();
      let generated = c.is_generated().unwrap_or(false);
      // PDFium reports a hyphen at the end of a line as U+0002.
      let ch = match u {
        0x02 | 0xAD => '-',
        _ => char::from_u32(u).unwrap_or('\u{FFFD}'),
      };
      if generated {
        if ch == ' ' {
          pending_space = true;
        }
        continue;
      }
      if ch.is_whitespace() {
        pending_space = true;
        continue;
      }
      if ch.is_control() || ch == '\u{FFFD}' || ch == '\u{FFFE}' || ch == '\u{FEFF}' {
        continue;
      }
      let k = match c.text_object() {
        Ok(t) => t.bounds().ok().map(|q| key(&rect(q.to_rect()))),
        Err(_) => None,
      };
      let oi = match k.and_then(|k| by_key.get(&k).copied()) {
        Some(oi) => oi,
        None => {
          match k.and_then(|k| skipped.get(&k).copied()) {
            Some(Skip::Invisible) => out.invisible += 1,
            Some(Skip::Rotated) => out.rotated += 1,
            Some(Skip::Other) => {}
            None => out.foreign += 1,
          }
          continue;
        }
      };
      let Ok((ox, oy)) = c.origin() else { continue };
      let (ox, oy) = (ox.value, oy.value);
      let right = c.loose_bounds().map(|b| b.right().value).unwrap_or(ox);
      let obj = &out.objs[oi as usize];
      used[oi as usize] = true;
      out.glyphs.push(Glyph {
        ch,
        x0: ox,
        x1: right.max(ox),
        base: oy,
        size: obj.size,
        obj: oi,
        space_before: pending_space,
      });
      pending_space = false;
    }
  }
  out.shadows = dups;
  for (oi, o) in out.objs.iter().enumerate() {
    if !used[oi] {
      out.shadows.push((o.index, o.rect));
    }
  }
  out
}

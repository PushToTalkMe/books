//! Test PDFs made with PDFium: a small book with chapters, running headers, page numbers, justified paragraphs
//! with first-line indents and hyphenation, an italic run, a footnote, a figure, a two-column page; and hand-written
//! PDFs (TeX-like kerning instead of spaces, an outline, a scan, invisible OCR text).
#![allow(dead_code)]

use crate::book::Env;
use pdfium_render::prelude::*;
use std::collections::HashMap;
use std::sync::OnceLock;

/// PDFium for the tests: `FOLIO_PDFIUM` when set (a test crate outside the app), else the app's own copy.
pub fn dll() -> std::path::PathBuf {
  std::env::var_os("FOLIO_PDFIUM")
    .map(std::path::PathBuf::from)
    .unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/pdfium/windows-x64/pdfium.dll").into())
}

pub fn pdfium() -> &'static Pdfium {
  static P: OnceLock<&'static Pdfium> = OnceLock::new();
  P.get_or_init(|| {
    let p = match Pdfium::bind_to_library(dll()) {
      Ok(b) => Pdfium::new(b),
      Err(_) => Pdfium::default(),
    };
    Box::leak(Box::new(p))
  })
}

/// The generator uses PDFium too: tests run one at a time.
pub fn serial() -> std::sync::MutexGuard<'static, ()> {
  static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
  LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn env() -> Env {
  Env { pdfium: Some(dll()), font_dirs: vec![] }
}

pub fn out_dir() -> std::path::PathBuf {
  let d = std::env::temp_dir().join("folio-pdf-tests");
  std::fs::create_dir_all(&d).unwrap();
  d
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum St {
  R,
  I,
  B,
  Sup,
}

struct Metrics {
  adv: HashMap<char, f32>,
}

impl Metrics {
  fn new(data: &[u8]) -> Metrics {
    let face = ttf_parser::Face::parse(data, 0).unwrap();
    let upem = face.units_per_em() as f32;
    let mut adv = HashMap::new();
    for c in (32u8..127).map(|b| b as char).chain("’“”—–…".chars()) {
      if let Some(g) = face.glyph_index(c) {
        adv.insert(c, face.glyph_hor_advance(g).unwrap_or(0) as f32 / upem);
      }
    }
    Metrics { adv }
  }
  fn width(&self, text: &str, size: f32) -> f32 {
    text.chars().filter(|&c| c != '\u{ad}').map(|c| self.adv.get(&c).copied().unwrap_or(0.5)).sum::<f32>() * size
  }
}

pub struct Font {
  token: PdfFontToken,
  m: Metrics,
}

/// A paragraph: words with styles; a `Sup` word sticks to the previous one. '\u{ad}' marks a possible break.
pub struct ParaSpec {
  pub words: Vec<(String, St)>,
  pub indent: bool,
  pub center: bool,
}

pub fn para(text: &str, indent: bool) -> ParaSpec {
  // *italic words* and ^sup^ marks.
  let mut words = Vec::new();
  let mut italic = false;
  for w in text.split_whitespace() {
    let mut w = w.to_string();
    let start = w.starts_with('*');
    if start {
      w.remove(0);
      italic = true;
    }
    let end = w.ends_with('*') || w.ends_with("*,") || w.ends_with("*.");
    let st = if italic { St::I } else { St::R };
    if end {
      w = w.replace('*', "");
    }
    if let Some((a, b)) = w.split_once('^') {
      let b = b.trim_end_matches('^').to_string();
      words.push((a.to_string(), st));
      words.push((b, St::Sup));
    } else {
      words.push((w, st));
    }
    if end {
      italic = false;
    }
  }
  ParaSpec { words, indent, center: false }
}

pub struct Frame {
  pub page: usize,
  pub x0: f32,
  pub x1: f32,
  pub top: f32,
  pub bottom: f32,
}

/// What the generator put where: plain text of each paragraph, the pages it covers, broken words.
#[derive(Default, Debug)]
pub struct Report {
  pub paragraphs: Vec<(String, Vec<usize>)>,
  pub hyphenated: Vec<String>,
  pub sup_page: Option<usize>,
}

pub struct Gen<'a> {
  pub doc: PdfDocument<'a>,
  fonts: HashMap<&'static str, Font>,
  pub report: Report,
}

pub const W: f32 = 360.0;
pub const H: f32 = 540.0;
const SIZE: f32 = 11.0;
const LEAD: f32 = 14.0;

impl<'a> Gen<'a> {
  pub fn new(pages: usize) -> Gen<'static> {
    let mut doc = pdfium().create_new_pdf().unwrap();
    let mut fonts = HashMap::new();
    for (name, file, cid) in [("times", "times.ttf", false), ("timesi", "timesi.ttf", true), ("timesbd", "timesbd.ttf", false), ("arialbd", "arialbd.ttf", true)] {
      let data = std::fs::read(format!("C:/Windows/Fonts/{file}")).unwrap();
      let token = doc.fonts_mut().load_true_type_from_bytes(&data, cid).unwrap();
      fonts.insert(name, Font { token, m: Metrics::new(&data) });
    }
    for _ in 0..pages {
      doc.pages_mut().create_page_at_end(PdfPagePaperSize::from_points(PdfPoints::new(W), PdfPoints::new(H))).unwrap();
    }
    Gen { doc, fonts, report: Report::default() }
  }

  fn font_of(st: St) -> &'static str {
    match st {
      St::R | St::Sup => "times",
      St::I => "timesi",
      St::B => "timesbd",
    }
  }

  pub fn width(&self, font: &str, text: &str, size: f32) -> f32 {
    self.fonts[font].m.width(text, size)
  }

  pub fn text(&self, page: &mut PdfPage, font: &str, size: f32, x: f32, y: f32, text: &str) {
    let t = self.fonts[font].token;
    page.objects_mut().create_text_object(PdfPoints::new(x), PdfPoints::new(y), text, t, PdfPoints::new(size)).unwrap();
  }

  pub fn with_page(&self, i: usize, f: impl FnOnce(&Self, &mut PdfPage)) {
    let mut page = self.doc.pages().get(i as PdfPageIndex).unwrap();
    page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    f(self, &mut page);
    page.regenerate_content().unwrap();
  }

  pub fn centered(&self, page: usize, font: &'static str, size: f32, y: f32, text: &str) {
    let w = self.width(font, text, size);
    self.with_page(page, |g, p| g.text(p, font, size, (W - w) / 2.0, y, text));
  }

  fn word_w(&self, w: &(String, St)) -> f32 {
    let size = if w.1 == St::Sup { SIZE * 0.6 } else { SIZE };
    self.width(Self::font_of(w.1), &w.0, size)
  }

  /// Flows paragraphs through frames: justified, first-line indents, soft-hyphen breaks.
  pub fn flow(&mut self, paras: &[ParaSpec], frames: &[Frame]) {
    let space = self.width("times", " ", SIZE);
    let (mut fi, mut y) = (0usize, frames[0].top);
    // frame, y, x0, x1, words, justify, center
    type GenLine = (usize, f32, f32, f32, Vec<(String, St)>, bool, bool);
    let mut lines: Vec<GenLine> = Vec::new();
    for p in paras {
      let mut pages = Vec::new();
      let mut queue: std::collections::VecDeque<(String, St)> = p.words.iter().cloned().collect();
      let mut first = true;
      let mut plain = String::new();
      for (k, w) in p.words.iter().enumerate() {
        if k > 0 && w.1 != St::Sup {
          plain.push(' ');
        }
        plain.push_str(&w.0.replace('\u{ad}', ""));
      }
      while !queue.is_empty() {
        if y < frames[fi].bottom {
          fi += 1;
          assert!(fi < frames.len(), "text does not fit the frames");
          y = frames[fi].top;
        }
        let f = &frames[fi];
        if !pages.contains(&f.page) {
          pages.push(f.page);
        }
        let indent = if first && p.indent { 18.0 } else { 0.0 };
        let avail = f.x1 - f.x0 - indent;
        let mut cur: Vec<(String, St)> = Vec::new();
        let mut used = 0.0;
        while let Some(w) = queue.pop_front() {
          let sp = if cur.is_empty() || w.1 == St::Sup { 0.0 } else { space };
          let ww = self.word_w(&w);
          if used + sp + ww <= avail {
            used += sp + ww;
            cur.push(w);
            continue;
          }
          // A soft hyphen that fits.
          if let Some(pos) = w.0.rfind('\u{ad}') {
            let head = format!("{}-", w.0[..pos].replace('\u{ad}', ""));
            let hw = self.width(Self::font_of(w.1), &head, SIZE);
            if used + sp + hw <= avail {
              self.report.hyphenated.push(w.0.replace('\u{ad}', ""));
              cur.push((head, w.1));
              queue.push_front((w.0[pos + '\u{ad}'.len_utf8()..].to_string(), w.1));
              break;
            }
          }
          queue.push_front(w);
          break;
        }
        let last = queue.is_empty();
        lines.push((fi, y, f.x0 + indent, f.x1, cur, !last && !p.center, p.center));
        first = false;
        y -= LEAD;
      }
      self.report.paragraphs.push((plain, pages));
      y -= 0.0;
    }
    // Draw.
    let mut by_page: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, l) in lines.iter().enumerate() {
      by_page.entry(frames[l.0].page).or_default().push(i);
    }
    let mut pages: Vec<usize> = by_page.keys().copied().collect();
    pages.sort();
    for pg in pages {
      let idx = by_page[&pg].clone();
      let mut sup_page = None;
      self.with_page(pg, |g, page| {
        for &i in &idx {
          let (_, y, x0, x1, words, justify, center) = &lines[i];
          let words: Vec<(String, St)> = words.iter().map(|(w, s)| (w.replace('\u{ad}', ""), *s)).collect();
          let natural: f32 = words.iter().enumerate().map(|(k, w)| g.word_w(w) + if k > 0 && w.1 != St::Sup { space } else { 0.0 }).sum();
          let gaps = words.iter().skip(1).filter(|w| w.1 != St::Sup).count();
          if *justify && gaps > 0 {
            let extra = (x1 - x0 - natural) / gaps as f32;
            let mut x = *x0;
            for (k, w) in words.iter().enumerate() {
              if k > 0 && w.1 != St::Sup {
                x += space + extra;
              }
              if w.1 == St::Sup {
                g.text(page, "times", SIZE * 0.6, x, y + SIZE * 0.35, &w.0);
                sup_page = Some(pg);
              } else {
                g.text(page, Gen::font_of(w.1), SIZE, x, *y, &w.0);
              }
              x += g.word_w(w);
            }
          } else {
            // Runs of one style as one object with real spaces.
            let mut x = if *center { (W - natural) / 2.0 } else { *x0 };
            let mut k = 0;
            while k < words.len() {
              let st = words[k].1;
              let mut s = String::new();
              let mut j = k;
              while j < words.len() && words[j].1 == st {
                if j > k {
                  s.push(' ');
                }
                s.push_str(&words[j].0);
                j += 1;
              }
              if k > 0 && st != St::Sup {
                x += space;
              }
              if st == St::Sup {
                g.text(page, "times", SIZE * 0.6, x, y + SIZE * 0.35, &s);
                sup_page = Some(pg);
              } else {
                g.text(page, Gen::font_of(st), SIZE, x, *y, &s);
              }
              x += g.width(Gen::font_of(st), &s, if st == St::Sup { SIZE * 0.6 } else { SIZE });
              k = j;
            }
          }
        }
      });
      if sup_page.is_some() {
        self.report.sup_page = sup_page;
      }
    }
  }

  pub fn save(&self) -> Vec<u8> {
    self.doc.save_to_bytes().unwrap()
  }
}

pub const CH1: &[&str] = &[
  "The ferry reached the island an hour after sunset, when the last light had already drained out of the sky and the water looked like poured slate. Mara stood at the rail with her single suitcase and watched the harbor take shape: a crooked pier, three fishing boats tied nose to tail, and a row of houses whose windows were dark except for one.",
  "Nobody came to meet her. She had expected that, and still the emptiness of the landing surprised her, as if the whole village had agreed to look the other way at the same moment. A dog barked twice some\u{ad}where behind the ware\u{ad}houses and then thought better of it.",
  "The letter in her coat pocket said only that the keeper's cottage would be unlocked and that the lamp oil was in the shed. It was signed *with sincere regret* by a man she had never met, and she had read it so many times that the paper had gone soft along the folds.",
  "She found the cottage at the top of a steep path lined with stones that some\u{ad}one had once painted white. Inside, the air smelled of salt and old paper. A ledger lay open on the table^1^ with its last entry dated eleven years earlier, written in a care\u{ad}ful, slanting hand that re\u{ad}corded the wind, the tide and the names of passing ships.",
  "In the morning the fog lifted slowly, like a curtain that had forgotten its cue. From the window she could see the whole curve of the bay, the light\u{ad}house on its black rock, and the narrow cause\u{ad}way that appeared only at low tide. She made coffee on the iron stove and tried to decide whether she was a guest, an heir or simply a tres\u{ad}passer with a key.",
  "By noon she had walked down to the village shop, where a woman with flour on her sleeves sold her bread, candles and a tin of sardines without asking a single question. Only when Mara turned to leave did the woman speak. You will want to see the light before the weather turns, she said, and went back to counting coins.",
  "Mara spent the after\u{ad}noon walking the shore. She collected a blue bottle, a length of green rope and a smooth stone with a hole worn through its middle, the kind her grand\u{ad}mother used to call a witch stone. Looking through it at the tower made the old building seem closer and some\u{ad}how kinder, as if a trans\u{ad}lation of its stern face into a gentler language had been found.",
  "That night the wind changed direction. The cottage creaked like a ship at anchor, and twice she woke certain that someone had knocked at the door. Both times there was nobody, only the wet dark and the steady pulse of the sea against the rocks below.",
];

pub const CH2: &[&str] = &[
  "The ledger turned out to be more than a record of the weather. Between the columns of numbers the old keeper had written small notes in pencil: a seal asleep on the slipway, a child who rowed out alone to fetch a lost oar, a winter so cold that the spray froze on the glass of the lamp room.",
  "Mara read it in the evenings by the light of a candle, one month at a time, as if the book might run out of patience if she hurried. The hand\u{ad}writing changed over the years. It grew larger, then shakier, and in the final pages whole lines were crossed out and written again with great care.",
  "On the last page there was no entry about the wind. There was only a sentence, underlined twice, asking whoever came next to keep the lamp burning on the night of the first autumn storm. It did not explain why. It did not need to, because by then she had already decided to stay.",
  "The storm arrived three weeks later, heavier than the forecast had promised. Rain came sideways across the bay, and the boats in the harbor pulled at their ropes like restless horses. Mara climbed the spiral stairs with a lantern in one hand and the oil can in the other, counting the steps aloud.",
  "At the top she found the great lens dusty but whole. It took her an hour to clean it and another to coax the wick into a steady flame. When the beam finally swept out over the water, she saw a small boat far beyond the reef, turning slowly toward the light as though it had been waiting for permission.",
  "In the morning the village came up the path, one family at a time, carrying bread, dry wood and questions they were too polite to ask. Mara answered the ones she could. The rest she wrote down in the ledger, on a fresh page, in a hand that was not yet careful but would learn to be.",
  "Weeks later a letter arrived from the mainland, asking politely whether the new keeper intended to stay through the winter. Mara read it on the doorstep, folded it into the ledger, and went back to painting the railings before the light failed.",
  "The boat from the storm came back in the spring. Its owner, an old fisherman with a voice like gravel, climbed the path with a basket of smoked fish and stood in the doorway for a long time before he said anything at all.",
  "He told her that the keeper before her had once kept the lamp burning for three nights without sleep, waiting for a son who never came home. Then he left the basket on the table and walked back down to the harbor without looking round.",
];

pub const FOOTNOTE: &str = "The harbor master kept a ledger of every arrival, though nobody had opened it in years.";
pub const CAPTION: &str = "Figure 1. The old lighthouse at dawn, seen from the causeway.";
pub const HEADER: &str = "THE SILENT HARBOR";

/// The small book: pages 0–2 chapter one (figure on page 2), 3–4 chapter two (page 4 in two columns).
pub fn make_book() -> (Vec<u8>, Report) {
  let mut g = Gen::new(5);
  g.centered(0, "arialbd", 20.0, 450.0, "Chapter One");
  g.centered(3, "arialbd", 20.0, 450.0, "Chapter Two");
  for p in [1usize, 2, 4] {
    g.centered(p, "times", 9.0, 510.0, HEADER);
  }
  for p in 0..5 {
    g.centered(p, "times", 9.0, 28.0, &format!("{}", p + 1));
  }
  let ch1: Vec<ParaSpec> = CH1.iter().enumerate().map(|(i, t)| para(t, i > 0)).collect();
  let x0 = 48.0;
  let x1 = W - 48.0;
  g.flow(&ch1, &[
    Frame { page: 0, x0, x1, top: 405.0, bottom: 100.0 },
    Frame { page: 1, x0, x1, top: 480.0, bottom: 100.0 },
    Frame { page: 2, x0, x1, top: 480.0, bottom: 260.0 },
  ]);
  let mut ch2: Vec<ParaSpec> = CH2.iter().enumerate().map(|(i, t)| para(t, i > 0)).collect();
  ch2.insert(3, ParaSpec { words: vec![("*".into(), St::R), ("*".into(), St::R), ("*".into(), St::R)], indent: false, center: true });
  let mid = W / 2.0;
  g.flow(&ch2, &[
    Frame { page: 3, x0, x1, top: 405.0, bottom: 70.0 },
    Frame { page: 4, x0, x1: mid - 8.0, top: 480.0, bottom: 70.0 },
    Frame { page: 4, x0: mid + 8.0, x1, top: 480.0, bottom: 70.0 },
  ]);
  // Footnote on the page with the mark.
  let fp = g.report.sup_page.expect("footnote mark placed");
  g.with_page(fp, |g, p| {
    p.objects_mut()
      .create_path_object_line(PdfPoints::new(x0), PdfPoints::new(92.0), PdfPoints::new(x0 + 90.0), PdfPoints::new(92.0), PdfColor::BLACK, PdfPoints::new(0.5))
      .unwrap();
    g.text(p, "times", 5.0, x0, 84.0, "1");
    let words: Vec<&str> = FOOTNOTE.split(' ').collect();
    let (a, b) = words.split_at(9);
    g.text(p, "times", 8.0, x0 + 4.0, 81.0, &a.join(" "));
    g.text(p, "times", 8.0, x0, 71.0, &b.join(" "));
  });
  // A figure: framed image with a caption.
  g.with_page(2, |g, p| {
    p.objects_mut()
      .create_path_object_rect(
        PdfRect::new_from_values(100.0, 80.0, 240.0, W - 80.0),
        Some(PdfColor::new(40, 40, 120, 255)),
        Some(PdfPoints::new(1.5)),
        Some(PdfColor::new(220, 230, 250, 255)),
      )
      .unwrap();
    let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(60, 40, |x, y| image::Rgb([(x * 4) as u8, (y * 6) as u8, 160])));
    p.objects_mut()
      .create_image_object(PdfPoints::new(110.0), PdfPoints::new(110.0), &img, Some(PdfPoints::new(W - 220.0)), Some(PdfPoints::new(120.0)))
      .unwrap();
    let w = g.width("timesi", CAPTION, 9.0);
    g.text(p, "timesi", 9.0, (W - w) / 2.0, 86.0, CAPTION);
  });
  let bytes = g.save();
  (bytes, g.report)
}

// ---------------------------------------------------------------------------------------------------------------
// Hand-written PDFs.

pub fn raw_pdf(pages: &[Vec<u8>], outline: &[(&str, usize)], fonts: &str) -> Vec<u8> {
  let mut objs: Vec<Vec<u8>> = Vec::new();
  // 1 catalog, 2 pages, 3 fonts F1, 4 F2, then per page: page, content; then outline.
  let n = pages.len();
  let first_page = 5;
  let outline_root = first_page + 2 * n;
  let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", first_page + 2 * i)).collect();
  let cat = if outline.is_empty() {
    "<< /Type /Catalog /Pages 2 0 R /Lang (en-GB) >>".to_string()
  } else {
    format!("<< /Type /Catalog /Pages 2 0 R /Outlines {outline_root} 0 R /Lang (en-GB) >>")
  };
  objs.push(cat.into_bytes());
  objs.push(format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")).into_bytes());
  objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>".to_vec());
  objs.push(format!("<< /Type /Font /Subtype /Type1 /BaseFont /{fonts} /Encoding /WinAnsiEncoding >>").into_bytes());
  for (i, c) in pages.iter().enumerate() {
    objs.push(
      format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>",
        first_page + 2 * i + 1
      )
      .into_bytes(),
    );
    objs.push([format!("<< /Length {} >>\nstream\n", c.len()).as_bytes(), c, b"\nendstream"].concat());
  }
  if !outline.is_empty() {
    let m = outline.len();
    objs.push(format!("<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {m} >>", outline_root + 1, outline_root + m).into_bytes());
    for (k, (title, page)) in outline.iter().enumerate() {
      let me = outline_root + 1 + k;
      let mut s = format!("<< /Title ({title}) /Parent {outline_root} 0 R /Dest [{} 0 R /XYZ 0 792 0]", first_page + 2 * page);
      if k > 0 {
        s += &format!(" /Prev {} 0 R", me - 1);
      }
      if k + 1 < m {
        s += &format!(" /Next {} 0 R", me + 1);
      }
      s += " >>";
      objs.push(s.into_bytes());
    }
  }
  objs.push(b"<< /Title (Kerned Pages) /Author (A. Writer; B. Editor) >>".to_vec());
  let mut out = b"%PDF-1.4\n".to_vec();
  let mut offs = Vec::new();
  for (i, o) in objs.iter().enumerate() {
    offs.push(out.len());
    out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
    out.extend_from_slice(o);
    out.extend_from_slice(b"\nendobj\n");
  }
  let xref = out.len();
  out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
  for o in offs {
    out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
  }
  out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R /Info {} 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1, objs.len()).as_bytes());
  out
}

/// TeX-style lines: words in one TJ with kerning for the gaps, no space characters.
pub fn tex_lines(lines: &[&str], x: f32, y: f32, lead: f32, size: f32) -> Vec<u8> {
  let mut s = String::new();
  for (i, l) in lines.iter().enumerate() {
    let words: Vec<String> = l.split(' ').map(|w| format!("({})", w.replace('(', "\\(").replace(')', "\\)"))).collect();
    s += &format!("BT /F1 {size} Tf {x} {} Td [{}] TJ ET\n", y - i as f32 * lead, words.join("-333"));
  }
  s.into_bytes()
}

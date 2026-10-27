//! PDF reading and writing on generated books (original text, Windows system fonts), with renders of the pages
//! in the temp folder (folio-pdf-tests) to look at.

mod common;
mod scan;

use common::*;
use crate::book::{Parsed, UnitKind, WriteOptions, pdf, tagged};
use pdfium_render::prelude::*;
use std::collections::HashMap;

fn norm(s: &str) -> String {
  s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

fn plain(s: &str) -> String {
  tagged::plain(s)
}

/// Pseudo-Russian: Latin letters to Cyrillic, about 15% longer, tags kept.
fn translit(s: &str) -> String {
  let mut out = String::new();
  let mut n = 0;
  for c in s.chars() {
    let r = match c.to_ascii_lowercase() {
      'a' => "а",
      'b' => "б",
      'c' => "ц",
      'd' => "д",
      'e' => "е",
      'f' => "ф",
      'g' => "г",
      'h' => "х",
      'i' => "и",
      'j' => "ж",
      'k' => "к",
      'l' => "л",
      'm' => "м",
      'n' => "н",
      'o' => "о",
      'p' => "п",
      'q' => "к",
      'r' => "р",
      's' => "с",
      't' => "т",
      'u' => "у",
      'v' => "в",
      'w' => "в",
      'x' => "кс",
      'y' => "ы",
      'z' => "з",
      _ => {
        out.push(c);
        continue;
      }
    };
    out.push_str(&if c.is_uppercase() { r.to_uppercase() } else { r.to_string() });
    n += 1;
    if n % 7 == 0 {
      out.push('о');
    }
  }
  out
}

fn fake(text: &str) -> String {
  let toks: Vec<tagged::Token> = tagged::tokenize(text)
    .into_iter()
    .map(|t| match t {
      tagged::Token::Text(s) => tagged::Token::Text(translit(&s)),
      other => other,
    })
    .collect();
  tagged::render(&toks)
}

fn dump(p: &Parsed) {
  for c in &p.chapters {
    println!("chapter: {}", c.title);
  }
  for u in &p.units {
    println!("{:>3} ch{} {:?}: {}", u.id, u.chapter, u.kind, u.text);
  }
  for w in &p.warnings {
    println!("warning: {w}");
  }
}

fn check_contract(p: &Parsed) {
  for (i, u) in p.units.iter().enumerate() {
    assert_eq!(u.id as usize, i);
    assert!(u.text.chars().any(char::is_alphabetic));
    assert!((u.chapter as usize) < p.chapters.len());
    if i > 0 {
      assert!(u.chapter >= p.units[i - 1].chapter);
    }
    assert!(tagged::check(&u.text, &u.text).is_ok());
    assert_eq!(u.text, tagged::collapse_space(&u.text));
  }
}

/// Non-text objects of every page: type and rounded bounds.
fn graphics(bytes: &[u8]) -> Vec<Vec<(String, [i32; 4])>> {
  let doc = pdfium().load_pdf_from_byte_slice(bytes, None).unwrap();
  let mut out = Vec::new();
  for page in doc.pages().iter() {
    let mut v = Vec::new();
    for o in page.objects().iter() {
      if o.object_type() != PdfPageObjectType::Text {
        let r = o.bounds().unwrap().to_rect();
        v.push((format!("{:?}", o.object_type()), [r.left().value.round() as i32, r.bottom().value.round() as i32, r.right().value.round() as i32, r.top().value.round() as i32]));
      }
    }
    out.push(v);
  }
  out
}

fn render(bytes: &[u8], name: &str, pages: &[usize]) {
  let doc = pdfium().load_pdf_from_byte_slice(bytes, None).unwrap();
  for &p in pages {
    let page = doc.pages().get(p as PdfPageIndex).unwrap();
    let img = page.render_with_config(&PdfRenderConfig::new().set_target_width(900)).unwrap().as_image().unwrap();
    img.into_rgb8().save(out_dir().join(format!("{name}-p{}.png", p + 1))).unwrap();
  }
}

/// The translation's letters in reading order, running headers apart: when a translation flows, text may move
/// to the previous or next page, so a running head can come before or after a different stretch of text.
fn letters(p: &Parsed, text: impl Fn(&crate::book::Unit) -> String) -> (String, Vec<String>) {
  let body = p.units.iter().filter(|u| u.kind != UnitKind::Header).map(|u| norm(&plain(&text(u)))).collect();
  let heads = p.units.iter().filter(|u| u.kind == UnitKind::Header).map(|u| norm(&plain(&text(u)))).collect();
  (body, heads)
}

fn unit_with<'a>(p: &'a Parsed, needle: &str) -> &'a crate::book::Unit {
  let n = norm(needle);
  p.units.iter().find(|u| norm(&plain(&u.text)).contains(&n)).unwrap_or_else(|| panic!("no unit with {needle:?}"))
}

#[test]
fn book_parse() {
  let _s = serial();
  let (bytes, rep) = make_book();
  std::fs::write(out_dir().join("book.pdf"), &bytes).unwrap();
  let parsed = pdf::parse(&bytes, &env()).unwrap();
  dump(&parsed);
  check_contract(&parsed);

  let heads: Vec<String> = parsed.units.iter().filter(|u| u.kind == UnitKind::Heading).map(|u| plain(&u.text)).collect();
  assert_eq!(heads, ["Chapter One", "Chapter Two"]);
  assert_eq!(parsed.units[0].kind, UnitKind::Heading);
  let headers: Vec<String> = parsed.units.iter().filter(|u| u.kind == UnitKind::Header).map(|u| plain(&u.text)).collect();
  assert_eq!(headers, [HEADER, HEADER, HEADER]);
  let titles: Vec<&str> = parsed.chapters.iter().map(|c| c.title.as_str()).collect();
  assert_eq!(titles, ["Chapter One", "Chapter Two"]);

  // Every generated paragraph is exactly one unit, including those cut by a page or column end.
  assert!(rep.paragraphs.iter().any(|p| p.1.len() > 1), "the book should have a paragraph across pages");
  for (text, pages) in &rep.paragraphs {
    let n = norm(text);
    if n.is_empty() {
      assert!(parsed.units.iter().all(|u| !plain(&u.text).contains('*')), "'* * *' is not a unit");
      continue;
    }
    let u = parsed.units.iter().find(|u| norm(&plain(&u.text)) == n).unwrap_or_else(|| panic!("paragraph on pages {pages:?} not found as one unit: {text}"));
    assert_eq!(u.kind, UnitKind::Paragraph, "{text}");
  }
  // Hyphenated line ends are joined.
  assert!(!rep.hyphenated.is_empty());
  for w in &rep.hyphenated {
    assert!(parsed.units.iter().any(|u| plain(&u.text).contains(w.as_str())), "{w} not joined");
  }
  // Inline styles.
  let letter = unit_with(&parsed, "sincere regret");
  assert!(letter.text.contains("<i1>with sincere regret</i1>"), "{}", letter.text);
  let ledger = unit_with(&parsed, "A ledger lay open");
  assert!(ledger.text.contains("table<sup1>1</sup1> with"), "{}", ledger.text);
  let note = unit_with(&parsed, FOOTNOTE);
  assert_eq!(note.kind, UnitKind::Note);
  assert!(note.text.starts_with("<sup1>1</sup1>"), "{}", note.text);
  assert_eq!(unit_with(&parsed, CAPTION).kind, UnitKind::Caption);
  // Determinism.
  let again = pdf::parse(&bytes, &env()).unwrap();
  assert_eq!(again.units, parsed.units);
}

#[test]
fn book_write_all() {
  let _s = serial();
  let (bytes, _) = make_book();
  let parsed = pdf::parse(&bytes, &env()).unwrap();
  let translations: HashMap<u32, String> = parsed.units.iter().map(|u| (u.id, fake(&u.text))).collect();
  let t0 = std::time::Instant::now();
  let written =
    pdf::write(&bytes, &WriteOptions { translations: &translations, source_lang: "en", target_lang: "ru" }, &env()).unwrap();
  println!("write: {:?}, {} -> {} bytes", t0.elapsed(), bytes.len(), written.bytes.len());
  for w in &written.warnings {
    println!("warning: {w}");
  }
  std::fs::write(out_dir().join("book-ru.pdf"), &written.bytes).unwrap();
  render(&bytes, "book", &[0, 1, 2, 3, 4]);
  render(&written.bytes, "book-ru", &[0, 1, 2, 3, 4]);

  let again = pdf::parse(&written.bytes, &env()).unwrap();
  dump(&again);
  check_contract(&again);
  assert_eq!(again.language.as_deref(), Some("ru"));
  let doc_pages = |b: &[u8]| pdfium().load_pdf_from_byte_slice(b, None).unwrap().pages().len();
  assert_eq!(doc_pages(&bytes), doc_pages(&written.bytes));
  // The original text is gone, the translation is there in the same order.
  for u in &again.units {
    assert!(!plain(&u.text).chars().any(|c| c.is_ascii_alphabetic()), "English left: {}", u.text);
  }
  assert_eq!(letters(&again, |u| u.text.clone()), letters(&parsed, |u| translations[&u.id].clone()));
  // Unit by unit: same kinds, same text, same tags (the italic run, the note marks).
  assert_eq!(again.units.len(), parsed.units.len());
  let body = |p: &Parsed| p.units.iter().filter(|u| u.kind != UnitKind::Header).cloned().collect::<Vec<_>>();
  for (a, b) in body(&parsed).iter().zip(&body(&again)) {
    let t = &translations[&a.id];
    assert_eq!(norm(&plain(&b.text)), norm(&plain(t)), "{}", b.text);
    assert_eq!(a.kind, b.kind, "{}", b.text);
    let tags = |s: &str| tagged::tokenize(s).into_iter().filter(|x| !matches!(x, tagged::Token::Text(_))).collect::<Vec<_>>();
    assert_eq!(tags(&b.text), tags(t), "{}", b.text);
  }
  let letter = parsed.units.iter().find(|u| u.text.contains("sincere regret")).unwrap();
  let inner = |s: &str| norm(s.split("<i1>").nth(1).unwrap().split("</i1>").next().unwrap());
  assert!(again.units.iter().any(|u| u.text.contains("<i1>") && inner(&u.text) == inner(&translations[&letter.id])));
  // Images, the rule and the frame are untouched.
  assert_eq!(graphics(&bytes), graphics(&written.bytes));
}

#[test]
fn book_write_some() {
  let _s = serial();
  let (bytes, _) = make_book();
  let parsed = pdf::parse(&bytes, &env()).unwrap();
  let translations: HashMap<u32, String> =
    parsed.units.iter().filter(|u| u.id % 2 == 0).map(|u| (u.id, fake(&u.text))).collect();
  let written =
    pdf::write(&bytes, &WriteOptions { translations: &translations, source_lang: "en", target_lang: "ru" }, &env()).unwrap();
  std::fs::write(out_dir().join("book-some.pdf"), &written.bytes).unwrap();
  let again = pdf::parse(&written.bytes, &env()).unwrap();
  dump(&again);
  let all: String = again.units.iter().map(|u| norm(&plain(&u.text))).collect::<Vec<_>>().join("|");
  for u in &parsed.units {
    let want = if u.id % 2 == 0 { norm(&plain(&translations[&u.id])) } else { norm(&plain(&u.text)) };
    assert!(all.contains(&want), "unit {} missing: {}", u.id, u.text);
  }
}

#[test]
fn tex_like_kerning_and_outline() {
  let _s = serial();
  let p1 = [
    tex_lines(
      &[
        "The quick brown fox rested under a hedge while the farmer",
        "counted his sheep for the third time that morning and found",
        "that one of them was still missing from the lower field.",
      ],
      72.0,
      700.0,
      14.0,
      12.0,
    ),
    b"BT /F1 12 Tf 72 640 Td (A) Tj ET\nBT /F1 7 Tf 79 645 Td (2) Tj ET\n".to_vec(),
    tex_lines(&["second paragraph begins here after a mark and goes on"], 82.0, 640.0, 14.0, 12.0),
    // A running head and the page number in one text object.
    b"BT /F1 9 Tf 72 760 Td [(KERNED PAGES)-30000(17)] TJ ET\n".to_vec(),
  ]
  .concat();
  let p2 = [
    tex_lines(&["Another part starts on this page with its own words."], 72.0, 700.0, 14.0, 12.0),
    b"BT /F1 9 Tf 72 760 Td [(KERNED PAGES)-30000(18)] TJ ET\n".to_vec(),
  ]
  .concat();
  let bytes = raw_pdf(&[p1, p2], &[("Part One", 0), ("Part Two", 1)], "Times-Italic");
  std::fs::write(out_dir().join("tex.pdf"), &bytes).unwrap();
  let parsed = pdf::parse(&bytes, &env()).unwrap();
  dump(&parsed);
  check_contract(&parsed);
  assert_eq!(parsed.title.as_deref(), Some("Kerned Pages"));
  assert_eq!(parsed.authors, ["A. Writer", "B. Editor"]);
  assert_eq!(parsed.language.as_deref(), Some("en-GB"));
  let titles: Vec<&str> = parsed.chapters.iter().map(|c| c.title.as_str()).collect();
  assert_eq!(titles, ["Part One", "Part Two"]);
  let first = parsed.units.iter().find(|u| u.kind == UnitKind::Paragraph).unwrap();
  assert!(first.text.starts_with("The quick brown fox rested under a hedge"), "{}", first.text);
  assert!(first.text.ends_with("from the lower field."));

  let translations: HashMap<u32, String> = parsed.units.iter().map(|u| (u.id, fake(&u.text))).collect();
  let written =
    pdf::write(&bytes, &WriteOptions { translations: &translations, source_lang: "en", target_lang: "ru" }, &env()).unwrap();
  std::fs::write(out_dir().join("tex-ru.pdf"), &written.bytes).unwrap();
  render(&written.bytes, "tex-ru", &[0, 1]);
  let again = pdf::parse(&written.bytes, &env()).unwrap();
  dump(&again);
  assert_eq!(letters(&again, |u| u.text.clone()), letters(&parsed, |u| translations[&u.id].clone()));
  // The page numbers that shared an object with the translated running head are still there.
  assert_eq!(parsed.units.iter().filter(|u| u.kind == UnitKind::Header).count(), 2);
  let doc = pdfium().load_pdf_from_byte_slice(&written.bytes, None).unwrap();
  for (i, n) in ["17", "18"].iter().enumerate() {
    let page = doc.pages().get(i as PdfPageIndex).unwrap();
    let text = page.text().unwrap().all();
    assert!(text.contains(n), "page {} lost its number: {text}", i + 1);
    assert!(!text.contains("KERNED"), "{text}");
  }
}

#[test]
fn long_book_performance() {
  let _s = serial();
  let pages = 120;
  let mut g = Gen::new(pages);
  for p in 0..pages {
    g.centered(p, "times", 9.0, 510.0, HEADER);
    g.centered(p, "times", 9.0, 28.0, &format!("{}", p + 1));
  }
  let all: Vec<&str> = CH1.iter().chain(CH2).copied().collect();
  let paras: Vec<ParaSpec> = (0..pages * 3).map(|i| para(&format!("Part {i}. {}", all[i % all.len()]), true)).collect();
  let frames: Vec<Frame> = (0..pages).map(|p| Frame { page: p, x0: 48.0, x1: W - 48.0, top: 480.0, bottom: 60.0 }).collect();
  g.flow(&paras, &frames);
  let bytes = g.save();
  let t0 = std::time::Instant::now();
  let parsed = pdf::parse(&bytes, &env()).unwrap();
  let t_parse = t0.elapsed();
  check_contract(&parsed);
  let translations: HashMap<u32, String> = parsed.units.iter().map(|u| (u.id, fake(&u.text))).collect();
  let t1 = std::time::Instant::now();
  let written =
    pdf::write(&bytes, &WriteOptions { translations: &translations, source_lang: "en", target_lang: "ru" }, &env()).unwrap();
  let t_write = t1.elapsed();
  println!(
    "{pages} pages, {} units: parse {t_parse:?}, write {t_write:?}, {} -> {} bytes; warnings: {:?}",
    parsed.units.len(),
    bytes.len(),
    written.bytes.len(),
    written.warnings
  );
  std::fs::write(out_dir().join("long.pdf"), &bytes).unwrap();
  std::fs::write(out_dir().join("long-ru.pdf"), &written.bytes).unwrap();
  let again = pdf::parse(&written.bytes, &env()).unwrap();
  let (got, got_heads) = letters(&again, |u| u.text.clone());
  let (want, want_heads) = letters(&parsed, |u| translations[&u.id].clone());
  assert_eq!(got_heads, want_heads);
  assert_eq!(got.len(), want.len());
  if got != want {
    let at = got.chars().zip(want.chars()).take_while(|(a, b)| a == b).count();
    let around = |s: &str| s.chars().skip(at.saturating_sub(40)).take(80).collect::<String>();
    println!("got:  {}\nwant: {}", around(&got), around(&want));
    let unit = again.units.iter().scan(0, |n, u| {
      *n += norm(&plain(&u.text)).chars().count();
      Some((*n, u))
    });
    let u = unit.into_iter().find(|(n, _)| *n > at).map(|(_, u)| u).unwrap();
    for x in &again.units[(u.id as usize).saturating_sub(3)..(u.id as usize + 4).min(again.units.len())] {
      println!("{} {:?}: {}", x.id, x.kind, x.text);
    }
    panic!("differs at char {at}, in unit {} ({:?}): {}", u.id, u.kind, u.text);
  }
}

/// The original's family is found even inside a font collection (Cambria is cambria.ttc on Windows), and the
/// translation is set with a subset of that face; Chinese takes another installed face as a fallback.
#[test]
fn collection_fonts() {
  let _s = serial();
  let lines = ["A short page set in a font that lives in a collection file.", "It has two lines of plain text in it."];
  let mut content = tex_lines(&lines, 72.0, 700.0, 15.0, 12.0);
  content = String::from_utf8(content).unwrap().replace("/F1", "/F2").into_bytes();
  let bytes = raw_pdf(&[content], &[], "Cambria");
  let parsed = pdf::parse(&bytes, &env()).unwrap();
  assert_eq!(parsed.units.len(), 1);
  let mut translations = HashMap::new();
  translations.insert(0, format!("{} 中文", fake(&parsed.units[0].text)));
  let written =
    pdf::write(&bytes, &WriteOptions { translations: &translations, source_lang: "en", target_lang: "ru" }, &env()).unwrap();
  println!("warnings: {:?}, {} bytes", written.warnings, written.bytes.len());
  std::fs::write(out_dir().join("cambria-ru.pdf"), &written.bytes).unwrap();
  render(&written.bytes, "cambria-ru", &[0]);
  let doc = pdfium().load_pdf_from_byte_slice(&written.bytes, None).unwrap();
  let page = doc.pages().get(0).unwrap();
  let names: Vec<String> = page.objects().iter().filter_map(|o| o.as_text_object().map(|t| t.font().name())).collect();
  assert!(names.iter().any(|n| n.contains("Cambria")), "{names:?}");
  assert!(names.iter().any(|n| !n.contains("Cambria")), "the Chinese characters need another face: {names:?}");
  let again = pdf::parse(&written.bytes, &env()).unwrap();
  assert!(again.units[0].text.contains("中文"), "{}", again.units[0].text);
  assert!(written.bytes.len() < 400_000, "subset fonts: {} bytes", written.bytes.len());
}

#[test]
fn scans_are_refused() {
  let _s = serial();
  // A page with only an image.
  let mut doc = pdfium().create_new_pdf().unwrap();
  {
    let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::a4()).unwrap();
    let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(50, 70, |x, y| image::Rgb([x as u8, y as u8, 200])));
    page.objects_mut().create_image_object(PdfPoints::new(0.0), PdfPoints::new(0.0), &img, Some(PdfPoints::new(595.0)), Some(PdfPoints::new(842.0))).unwrap();
  }
  let scan = doc.save_to_bytes().unwrap();
  let err = pdf::parse(&scan, &env()).unwrap_err();
  assert!(err.contains("скан") && err.contains("OCR"), "{err}");
  // Invisible OCR text over it.
  let ocr = raw_pdf(&[b"BT 3 Tr /F1 12 Tf 72 700 Td (Recognised text under the picture) Tj ET".to_vec()], &[], "Times-Roman");
  let err = pdf::parse(&ocr, &env()).unwrap_err();
  assert!(err.contains("OCR"), "{err}");
  // Not a PDF at all.
  assert!(pdf::parse(b"%PDF-1.4 garbage", &env()).is_err());
}

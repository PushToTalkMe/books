//! Scans made from the generated book: its pages rendered to pictures (yellowish paper, a little noise, JPEG), put
//! into an image-only PDF and into PDFs with an OCR layer (invisible text, or text drawn under the picture).
//! Detection, page pictures, the OCR layer as blocks, and translations written over the pictures.

use super::common::*;
use super::{fake, norm, plain};
use crate::book::scan::{BlockKind, PageStatus, ScanBlock, ScanKind, ScanPage, build_units};
use crate::book::{UnitKind, WriteOptions, pdf};
use pdfium_render::prelude::*;
use std::collections::HashMap;
use std::io::Cursor;

/// The longer side of the page pictures the "recognizer" saw.
const LONG: u32 = 1500;

/// A page picture as a scanner gives it: tinted paper, grey ink, noise, a darker band towards the spine; JPEG.
fn scanned(pic: &[u8]) -> Vec<u8> {
  let img = image::load_from_memory(pic).unwrap().to_rgb8();
  let (w, h) = img.dimensions();
  let mut out = image::RgbImage::new(w, h);
  let mut seed: u32 = 0x1234_5678;
  for (x, y, p) in img.enumerate_pixels() {
    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    let noise = ((seed >> 24) % 11) as f32 - 5.0;
    let shade = 1.0 - 0.05 * (1.0 - x as f32 / w as f32).powi(3) - 0.02 * (y as f32 / h as f32);
    let paper = [236.0, 228.0, 205.0];
    let mut q = [0u8; 3];
    for c in 0..3 {
      let v = 34.0 + p[c] as f32 / 255.0 * (paper[c] - 34.0);
      q[c] = (v * shade + noise).clamp(0.0, 255.0) as u8;
    }
    out.put_pixel(x, y, image::Rgb(q));
  }
  let mut jpeg = Vec::new();
  out.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)).unwrap();
  jpeg
}

fn pictures(book: &[u8]) -> Vec<Vec<u8>> {
  (0..5).map(|i| scanned(&pdf::render_page(book, &env(), i, LONG).unwrap().bytes)).collect()
}

fn picture_object<'a>(doc: &PdfDocument<'a>, jpeg: &[u8]) -> PdfPageImageObject<'a> {
  let mut obj = PdfPageImageObject::new_from_jpeg_reader(doc, Cursor::new(jpeg.to_vec())).unwrap();
  obj.scale(W, H).unwrap();
  obj
}

fn image_pdf(pics: &[Vec<u8>]) -> Vec<u8> {
  let mut doc = pdfium().create_new_pdf().unwrap();
  for jpeg in pics {
    let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::from_points(PdfPoints::new(W), PdfPoints::new(H))).unwrap();
    let obj = picture_object(&doc, jpeg);
    page.objects_mut().add_image_object(obj).unwrap();
  }
  doc.save_to_bytes().unwrap()
}

/// The book with its pictures and rules replaced by the page picture: its text becomes invisible over it, or
/// (`under`) stays visible but drawn under it.
fn ocr_pdf(book: &[u8], pics: &[Vec<u8>], under: bool) -> Vec<u8> {
  let doc = pdfium().load_pdf_from_byte_slice(book, None).unwrap();
  for (i, jpeg) in pics.iter().enumerate() {
    let mut page = doc.pages().get(i as PdfPageIndex).unwrap();
    page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    for k in (0..page.objects().len()).rev() {
      if page.objects().get(k).unwrap().object_type() != PdfPageObjectType::Text {
        page.objects_mut().remove_object_at_index(k).unwrap();
      }
    }
    if !under {
      for k in 0..page.objects().len() {
        let mut o = page.objects().get(k).unwrap();
        o.as_text_object_mut().unwrap().set_render_mode(PdfPageTextRenderMode::Invisible).unwrap();
      }
    }
    let obj = picture_object(&doc, jpeg);
    if under {
      page.objects_mut().add_image_object(obj).unwrap();
    } else {
      page.objects_mut().insert_object_at_index(0, PdfPageObject::Image(obj)).unwrap();
    }
    page.regenerate_content().unwrap();
  }
  doc.save_to_bytes().unwrap()
}

fn render_scan(bytes: &[u8], name: &str) {
  for p in 0..5u32 {
    let img = pdf::render_page(bytes, &env(), p, 1200).unwrap();
    std::fs::write(out_dir().join(format!("{name}-p{}.jpg", p + 1)), &img.bytes).unwrap();
  }
}

/// Points of the generated pages → pixels of the LONG pictures.
fn px(pt: f32) -> f32 {
  pt * LONG as f32 / H
}

#[test]
fn scans_are_detected_and_rendered() {
  let _s = serial();
  let (book, _) = make_book();
  let pics = pictures(&book);
  let images = image_pdf(&pics);
  assert_eq!(pdf::scan_info(&book, &env()), None, "a PDF with text is not a scan");
  let s = pdf::scan_info(&images, &env()).expect("an image-only PDF is a scan");
  assert_eq!((s.kind, s.pages), (ScanKind::PdfImages, 5));
  assert_eq!(pdf::scan_info(&ocr_pdf(&book, &pics, false), &env()).map(|s| s.kind), Some(ScanKind::PdfOcrLayer));
  assert_eq!(pdf::scan_info(&ocr_pdf(&book, &pics, true), &env()).map(|s| s.kind), Some(ScanKind::PdfOcrLayer));
  // Text drawn under the page picture is not text to translate in place.
  assert!(pdf::parse(&ocr_pdf(&book, &pics, true), &env()).is_err());
  let r = pdf::render_page(&images, &env(), 0, 1200).unwrap();
  assert_eq!((r.width, r.height, r.mime.as_str()), (800, 1200, "image/jpeg"));
  let decoded = image::load_from_memory(&r.bytes).unwrap();
  assert_eq!((decoded.width(), decoded.height()), (800, 1200));
  assert!(pdf::render_page(&images, &env(), 7, 1200).is_err());
}

fn dump(pages: &[ScanPage]) {
  for p in pages {
    for b in &p.blocks {
      let r = b.bbox;
      println!("p{} #{} {:?} [{:.0} {:.0} {:.0} {:.0}] lh {:?} {:?}: {}", p.index, b.id, b.kind, r[0], r[1], r[2], r[3], b.line_height.map(|v| v.round()), b.align, b.text);
    }
  }
}

#[test]
fn ocr_layer_gives_blocks_where_the_text_is() {
  let _s = serial();
  let (book, rep) = make_book();
  let pics = pictures(&book);
  for under in [false, true] {
    let pages = pdf::ocr_layer(&ocr_pdf(&book, &pics, under), &env(), LONG).unwrap();
    dump(&pages);
    assert_eq!(pages.len(), 5);
    for (i, p) in pages.iter().enumerate() {
      assert_eq!((p.index, p.width, p.height), (i as u32, 1000, 1500));
      assert_eq!((p.status, p.engine.as_str()), (PageStatus::Recognized, "OCR-слой PDF"));
      assert!(p.blocks.iter().all(|b| b.bbox[0] >= 0.0 && b.bbox[2] <= 1000.0 && b.bbox[1] >= 0.0 && b.bbox[3] <= 1500.0 && b.bbox[0] < b.bbox[2]));
      // Page numbers at the foot, running heads at the top of pages 2, 3 and 5.
      let number = p.blocks.iter().find(|b| b.kind == BlockKind::PageNumber).expect("page number");
      assert_eq!(plain(&number.text), format!("{}", i + 1));
      assert!(number.bbox[1] > px(H - 40.0));
      if [1, 2, 4].contains(&i) {
        let head = p.blocks.iter().find(|b| b.kind == BlockKind::Header).expect("running head");
        assert_eq!(plain(&head.text), HEADER);
        assert!(head.bbox[3] < px(H - 500.0) && head.bbox[1] > px(H - 525.0), "{:?}", head.bbox);
      }
    }
    // The chapter heading: centred, around its baseline at 450 pt.
    let heading = pages[0].blocks.iter().find(|b| b.kind == BlockKind::Heading).expect("heading");
    assert_eq!(plain(&heading.text), "Chapter One");
    assert!(((heading.bbox[0] + heading.bbox[2]) / 2.0 - 500.0).abs() < 10.0, "{:?}", heading.bbox);
    assert!(heading.bbox[1] < px(H - 462.0) && heading.bbox[3] > px(H - 446.0), "{:?}", heading.bbox);
    // Body text inside the text frame (48–312 pt; one generated line sticks out by 6 pt), leading 14 pt.
    for b in pages[0].blocks.iter().filter(|b| b.kind == BlockKind::Paragraph) {
      assert!(b.bbox[0] > px(44.0) && b.bbox[2] < px(320.0), "{:?}", b.bbox);
      assert!((b.line_height.unwrap() - px(14.0)).abs() < 2.0, "{:?}", b.line_height);
      assert_eq!(b.align.as_deref(), Some("justify"));
    }
    let note = pages[0].blocks.iter().find(|b| b.kind == BlockKind::Note).expect("footnote");
    assert!(note.text.starts_with("<sup1>1</sup1>") && note.bbox[1] > px(H - 92.0), "{:?} {}", note.bbox, note.text);
    let italic = pages[0].blocks.iter().find(|b| b.text.contains("sincere regret")).unwrap();
    assert!(italic.text.contains("<i1>with sincere regret</i1>"), "{}", italic.text);
    // Units made of the blocks are the book's paragraphs, a paragraph cut by a page or column end included.
    let (chapters, units, map) = build_units(&pages);
    let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Chapter One", "Chapter Two"]);
    for (text, at) in &rep.paragraphs {
      if norm(text).is_empty() {
        continue;
      }
      let u = units.iter().find(|u| norm(&plain(&u.text)) == norm(text)).unwrap_or_else(|| panic!("{at:?}: {text}"));
      assert!(map[u.id as usize].len() >= at.len(), "{text}");
    }
    assert_eq!(units.iter().filter(|u| u.kind == UnitKind::Header).count(), 3);
  }
}

/// Mean colour of the pixels in the rectangles whose luminance is above the given share of them (the paper, not
/// the letters).
fn light_mean(img: &image::RgbImage, rects: &[[f32; 4]], above: f32) -> [f32; 3] {
  let mut px: Vec<(u32, [u8; 3])> = Vec::new();
  for o in rects {
    for y in o[1].max(0.0) as u32..(o[3] as u32).min(img.height()) {
      for x in o[0].max(0.0) as u32..(o[2] as u32).min(img.width()) {
        let p = img.get_pixel(x, y).0;
        px.push(((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000, p));
      }
    }
  }
  px.sort_by_key(|p| p.0);
  let from = (px.len() as f32 * above) as usize;
  let part = &px[from..];
  let mut s = [0f32; 3];
  for (_, p) in part {
    for c in 0..3 {
      s[c] += p[c] as f32;
    }
  }
  s.map(|v| v / part.len().max(1) as f32)
}

#[test]
fn translations_are_written_over_scans() {
  let _s = serial();
  let (book, _) = make_book();
  let pics = pictures(&book);
  let with_layer = ocr_pdf(&book, &pics, false);
  let pages = pdf::ocr_layer(&with_layer, &env(), LONG).unwrap();
  let (_, units, map) = build_units(&pages);
  let translations: HashMap<u32, String> = units.iter().map(|u| (u.id, fake(&u.text))).collect();
  let opts = WriteOptions { translations: &translations, source_lang: "en", target_lang: "ru" };
  let images = image_pdf(&pics);
  render_scan(&images, "scan");
  for (name, src) in [("scan-layer-ru", &with_layer), ("scan-images-ru", &images)] {
    let t0 = std::time::Instant::now();
    let written = pdf::write_scan(src, &pages, &units, &map, &opts, &env()).unwrap();
    println!("{name}: {:?}, {} -> {} bytes, warnings {:?}", t0.elapsed(), src.len(), written.bytes.len(), written.warnings);
    std::fs::write(out_dir().join(format!("{name}.pdf")), &written.bytes).unwrap();
    render_scan(&written.bytes, name);
    // The translation is real text now, in reading order; nothing of the original is left as text.
    let again = pdf::parse(&written.bytes, &env()).unwrap();
    assert_eq!(again.language.as_deref(), Some("ru"));
    let body: String = again.units.iter().filter(|u| u.kind != UnitKind::Header).map(|u| norm(&plain(&u.text))).collect();
    for u in units.iter().filter(|u| u.kind != UnitKind::Header) {
      assert!(body.contains(&norm(&plain(&translations[&u.id]))), "missing: {}", translations[&u.id]);
    }
    let doc = pdfium().load_pdf_from_byte_slice(&written.bytes, None).unwrap();
    assert_eq!(doc.pages().len(), 5);
    for page in doc.pages().iter() {
      let text = page.text().unwrap().all();
      assert!(!text.chars().any(|c| c.is_ascii_alphabetic()), "old text left: {text}");
      assert_eq!(page.objects().iter().filter(|o| o.object_type() == PdfPageObjectType::Image).count(), 1);
    }
    // The patches take the colour of the paper around them.
    let shown = image::load_from_memory(&pdf::render_page(&written.bytes, &env(), 0, LONG).unwrap().bytes).unwrap().to_rgb8();
    for b in pages[0].blocks.iter().filter(|b| matches!(b.kind, BlockKind::Paragraph | BlockKind::Heading)) {
      let r = b.bbox;
      let inside = light_mean(&shown, &[[r[0] + 2.0, r[1] + 2.0, r[2] - 2.0, r[3] - 2.0]], 0.8);
      // The paper beside the block, in the margins on both sides of the text column.
      let sides = [[px(48.0) - 30.0, r[1], px(48.0) - 16.0, r[3]], [px(312.0) + 16.0, r[1], px(312.0) + 30.0, r[3]]];
      let around = light_mean(&shown, &sides, 0.5);
      let diff = (0..3).map(|c| (inside[c] - around[c]).abs()).fold(0.0, f32::max);
      assert!(diff < 9.0, "{name}: block {} patch {inside:?} vs paper {around:?}", b.id);
    }
  }
}

/// A page shown turned (/Rotate 90): blocks are in the picture as shown, and the translation is set upright in it.
#[test]
fn rotated_scan_page() {
  let _s = serial();
  let paper = image::RgbImage::from_pixel(600, 400, image::Rgb([230, 224, 205]));
  let mut jpeg = Vec::new();
  paper.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)).unwrap();
  let mut doc = pdfium().create_new_pdf().unwrap();
  {
    // Landscape picture on a portrait page turned a quarter: shown landscape.
    let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::from_points(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
    let mut obj = PdfPageImageObject::new_from_jpeg_reader(&doc, Cursor::new(jpeg)).unwrap();
    obj.scale(400.0, 600.0).unwrap();
    page.objects_mut().add_image_object(obj).unwrap();
    page.set_rotation(PdfPageRenderRotation::Degrees90);
  }
  let bytes = doc.save_to_bytes().unwrap();
  let shown = pdf::render_page(&bytes, &env(), 0, 900).unwrap();
  assert_eq!((shown.width, shown.height), (900, 600));
  let block = ScanBlock {
    id: 1,
    kind: BlockKind::Paragraph,
    bbox: [150.0, 200.0, 750.0, 320.0],
    text: "A line of text across the turned page, long enough to need two lines here.".into(),
    raw: String::new(),
    control: None,
    confidence: 1.0,
    flags: vec![],
    edited: false,
    line_height: Some(36.0),
    align: Some("left".into()),
  };
  let pages = vec![ScanPage { index: 0, width: 900, height: 600, status: PageStatus::Corrected, engine: "test".into(), blocks: vec![block], ..Default::default() }];
  let (_, units, map) = build_units(&pages);
  let translations: HashMap<u32, String> = units.iter().map(|u| (u.id, fake(&u.text))).collect();
  let opts = WriteOptions { translations: &translations, source_lang: "en", target_lang: "ru" };
  let written = pdf::write_scan(&bytes, &pages, &units, &map, &opts, &env()).unwrap();
  let after = pdf::render_page(&written.bytes, &env(), 0, 900).unwrap();
  std::fs::write(out_dir().join("rotated-ru.jpg"), &after.bytes).unwrap();
  let img = image::load_from_memory(&after.bytes).unwrap().to_rgb8();
  // Ink inside the block (as shown), none outside it.
  let dark = |x0: u32, y0: u32, x1: u32, y1: u32| (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| img.get_pixel(x, y).0[0] < 120).count();
  assert!(dark(150, 200, 750, 330) > 2000, "no text in the block");
  assert_eq!(dark(0, 0, 900, 190) + dark(0, 340, 900, 600), 0, "text outside the block");
  // Upright: the first line is above the second, both left aligned at the block's left edge.
  let rows: Vec<u32> = (200..330).filter(|&y| (150..750).any(|x| img.get_pixel(x, y).0[0] < 120)).collect();
  assert!(rows.first().is_some_and(|&y| y < 245), "{rows:?}");
  let cols: Vec<u32> = (150..750).filter(|&x| (200..330).any(|y| img.get_pixel(x, y).0[0] < 120)).collect();
  assert!(cols.first().is_some_and(|&x| x < 165), "{:?}", cols.first());
  let doc = pdfium().load_pdf_from_byte_slice(&written.bytes, None).unwrap();
  let text = doc.pages().get(0).unwrap().text().unwrap().all();
  assert!(norm(&text).contains(&norm(&plain(&translations[&0])).chars().take(20).collect::<String>()), "{text}");
}

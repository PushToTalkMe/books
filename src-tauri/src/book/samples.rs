//! Real books through the format modules, on demand:
//!   FOLIO_SAMPLES=<folder> cargo test --lib book::samples -- --ignored --nocapture
//! Every book in the folder is parsed, "translated" (Latin letters → Cyrillic, tags kept), written back, written
//! next to the original as "<name>.out.<ext>" for a look in a reader, parsed again and compared unit by unit.

use super::{Env, WriteOptions, parse, tagged, write};
use std::collections::HashMap;
use std::path::PathBuf;

fn cyr(s: &str) -> String {
  let mut out = String::new();
  let mut chars = s.chars();
  while let Some(c) = chars.next() {
    if c == '<' || c == '&' {
      let end = if c == '<' { '>' } else { ';' };
      out.push(c);
      for d in chars.by_ref() {
        out.push(d);
        if d == end {
          break;
        }
      }
      continue;
    }
    let t = match c.to_ascii_lowercase() {
      'a' => "а", 'b' => "б", 'c' => "к", 'd' => "д", 'e' => "е", 'f' => "ф", 'g' => "г", 'h' => "х", 'i' => "и",
      'j' => "ж", 'k' => "к", 'l' => "л", 'm' => "м", 'n' => "н", 'o' => "о", 'p' => "п", 'q' => "к", 'r' => "р",
      's' => "с", 't' => "т", 'u' => "у", 'v' => "в", 'w' => "в", 'x' => "кс", 'y' => "й", 'z' => "з",
      _ => {
        out.push(c);
        continue;
      }
    };
    out.push_str(&if c.is_ascii_uppercase() { t.to_uppercase() } else { t.to_string() });
  }
  out
}

fn norm(s: &str) -> String {
  tagged::collapse_space(s).trim().to_string()
}

#[test]
#[ignore]
fn real_books_round_trip() {
  let Ok(dir) = std::env::var("FOLIO_SAMPLES") else {
    println!("FOLIO_SAMPLES is not set");
    return;
  };
  let pdfium = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pdfium/windows-x64/pdfium.dll");
  let env = Env { pdfium: pdfium.is_file().then_some(pdfium), font_dirs: Vec::new() };
  let mut failures = 0;
  for entry in std::fs::read_dir(&dir).unwrap().flatten() {
    let path = entry.path();
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    let book_like = [".epub", ".fb2", ".zip", ".pdf"].iter().any(|e| name.to_lowercase().ends_with(e));
    if name.contains(".out.") || !path.is_file() || !book_like {
      continue;
    }
    let bytes = std::fs::read(&path).unwrap();
    let t = std::time::Instant::now();
    let parsed = match parse(&bytes, &env) {
      Ok(p) => p,
      Err(e) => {
        println!("{name}: parse error: {e}");
        failures += 1;
        continue;
      }
    };
    let parse_ms = t.elapsed().as_millis();
    let words: usize = parsed.units.iter().map(|u| tagged::plain(&u.text).split_whitespace().count()).sum();
    let tagged_units = parsed.units.iter().filter(|u| u.text.contains('<')).count();
    println!(
      "{name}: {:?}, «{}» by {:?}, lang {:?}: {} units ({} with tags), {} chapters, {words} words, parsed in {parse_ms} ms",
      parsed.format,
      parsed.title.clone().unwrap_or_default(),
      parsed.authors,
      parsed.language,
      parsed.units.len(),
      tagged_units,
      parsed.chapters.len()
    );
    for w in &parsed.warnings {
      println!("  warning: {w}");
    }
    let mut kinds: HashMap<String, usize> = HashMap::new();
    for u in &parsed.units {
      *kinds.entry(format!("{:?}", u.kind)).or_default() += 1;
    }
    println!("  kinds: {kinds:?}");
    for (i, c) in parsed.chapters.iter().enumerate().take(8) {
      let n = parsed.units.iter().filter(|u| u.chapter == i as u32).count();
      println!("  chapter {i}: «{}» ({n} units)", c.title);
    }
    // Ids and chapters as the contract says.
    assert!(parsed.units.iter().enumerate().all(|(i, u)| u.id == i as u32), "{name}: ids not 0..n");
    assert!(parsed.units.windows(2).all(|w| w[0].chapter <= w[1].chapter), "{name}: chapters go back");
    assert!(parsed.units.iter().all(|u| u.text.chars().any(char::is_alphabetic)), "{name}: a unit without letters");

    let translations: HashMap<u32, String> = parsed.units.iter().map(|u| (u.id, cyr(&u.text))).collect();
    let opts = WriteOptions { translations: &translations, source_lang: "en", target_lang: "ru" };
    let t = std::time::Instant::now();
    let written = write(&bytes, &opts, &env).unwrap_or_else(|e| panic!("{name}: write error: {e}"));
    println!("  written in {} ms, {} bytes ({} warnings)", t.elapsed().as_millis(), written.bytes.len(), written.warnings.len());
    for w in written.warnings.iter().take(5) {
      println!("  write warning: {w}");
    }
    let ext = name.rsplit_once('.').map(|x| x.1).unwrap_or("bin");
    let stem = name.rsplit_once('.').map(|x| x.0).unwrap_or(&name);
    std::fs::write(PathBuf::from(&dir).join(format!("{stem}.out.{ext}")), &written.bytes).unwrap();
    // FOLIO_RENDER=0,5,20 — these pages of a PDF, before and after, as PNG next to it.
    if let (Ok(pages), Some(lib)) = (std::env::var("FOLIO_RENDER"), env.pdfium.as_ref())
      && ext == "pdf"
    {
      use pdfium_render::prelude::*;
      // The PDF module has bound the library already: reuse its bindings.
      let pdfium = Pdfium::bind_to_library(lib).map(Pdfium::new).unwrap_or_default();
      for (tag, data) in [("before", &bytes), ("after", &written.bytes)] {
        let doc = pdfium.load_pdf_from_byte_slice(data, None).unwrap();
        for p in pages.split(',').filter_map(|p| p.trim().parse::<usize>().ok()) {
          let Ok(page) = doc.pages().get(p as PdfPageIndex) else { continue };
          let img = page.render_with_config(&PdfRenderConfig::new().set_target_width(1000)).unwrap().as_image().unwrap();
          img.into_rgb8().save(PathBuf::from(&dir).join(format!("{stem}-p{}-{tag}.png", p + 1))).unwrap();
        }
      }
    }

    let again = parse(&written.bytes, &env).unwrap_or_else(|e| panic!("{name}: the written file does not parse: {e}"));
    if parsed.format == super::Format::Pdf {
      // Typesetting may split or join paragraphs differently, so PDF is compared as the letters of the whole
      // text in reading order (running heads apart, since a flowing story can move past them).
      let letters = |units: &mut dyn Iterator<Item = String>| -> String {
        units.flat_map(|t| tagged::plain(&t).chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<Vec<_>>()).collect()
      };
      let want = letters(&mut parsed.units.iter().filter(|u| u.kind != super::UnitKind::Header).map(|u| translations[&u.id].clone()));
      let got = letters(&mut again.units.iter().filter(|u| u.kind != super::UnitKind::Header).map(|u| u.text.clone()));
      let (w, g): (Vec<char>, Vec<char>) = (want.chars().collect(), got.chars().collect());
      let same = w.iter().zip(&g).take_while(|(a, b)| a == b).count();
      // Lost and extra characters, whatever the order.
      let mut counts: HashMap<char, i64> = HashMap::new();
      for c in &w {
        *counts.entry(*c).or_default() += 1;
      }
      for c in &g {
        *counts.entry(*c).or_default() -= 1;
      }
      let lost: i64 = counts.values().filter(|n| **n > 0).sum();
      let extra: i64 = -counts.values().filter(|n| **n < 0).sum::<i64>();
      println!(
        "  text after writing: {} letters expected, {} found; lost {lost}, extra {extra}; same order for the first {:.1}%",
        w.len(),
        g.len(),
        same as f64 * 100.0 / w.len().max(1) as f64
      );
      if same < w.len() {
        let around = |v: &[char]| v.iter().skip(same.saturating_sub(30)).take(70).collect::<String>();
        println!("    first difference: want …{}…\n                      got  …{}…", around(&w), around(&g));
      }
      if lost * 200 > w.len() as i64 {
        failures += 1;
      }
      continue;
    }
    let mut differ = 0;
    for u in &parsed.units {
      let want = norm(&tagged::plain(&translations[&u.id]));
      match again.units.iter().find(|x| x.id == u.id) {
        Some(x) if norm(&tagged::plain(&x.text)) == want => {}
        Some(x) => {
          differ += 1;
          if differ <= 5 {
            println!("  unit {} differs:\n    want {want}\n    got  {}", u.id, norm(&tagged::plain(&x.text)));
          }
        }
        None => {
          differ += 1;
          if differ <= 5 {
            println!("  unit {} missing after writing", u.id);
          }
        }
      }
    }
    println!("  round trip: {} of {} units match, {} units after writing", parsed.units.len() - differ, parsed.units.len(), again.units.len());
    if differ * 100 > parsed.units.len() {
      failures += 1;
    }
  }
  assert_eq!(failures, 0, "some books failed");
}

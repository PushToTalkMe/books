//! FB2 (FictionBook 2) and FB2 packed in a zip. Units: the book title and annotation from the description, then
//! the bodies in order (the main text, then the notes). Written back as UTF-8: the original text with the
//! translated units replaced, the language fields set and the XML declaration saying "utf-8"; nothing else moves.

use super::tagged;
use super::xml::{self, Decoded, Doc, Piece, Role};
use super::{Chapter, Format, Parsed, Unit, UnitKind, WriteOptions, Written};
use std::io::{Cursor, Read, Write};
use zip::{CompressionMethod, ZipArchive, ZipWriter};

struct Book {
  dec: Decoded,
  doc: Doc,
  pieces: Vec<(u32, Piece)>,
  units: Vec<Unit>,
  chapters: Vec<Chapter>,
  title: Option<String>,
  authors: Vec<String>,
  language: Option<String>,
  warnings: Vec<String>,
}

pub fn parse(bytes: &[u8]) -> Result<Parsed, String> {
  let b = load(bytes)?;
  Ok(Parsed {
    format: Format::Fb2,
    title: b.title,
    authors: b.authors,
    language: b.language,
    chapters: b.chapters,
    units: b.units,
    warnings: b.warnings,
  })
}

pub fn parse_zip(bytes: &[u8]) -> Result<Parsed, String> {
  let mut zip = open_zip(bytes)?;
  let (i, _) = fb2_entry(&zip)?;
  let mut p = parse(&read_index(&mut zip, i)?)?;
  p.format = Format::Fb2Zip;
  Ok(p)
}

pub fn write(bytes: &[u8], opts: &WriteOptions) -> Result<Written, String> {
  let b = load(bytes)?;
  let doc = &b.doc;
  let mut edits: Vec<(usize, usize, String)> = Vec::new();
  let mut lost = Vec::new();
  for (id, p) in &b.pieces {
    if let Some(t) = xml::translation(opts.translations, *id) {
      if xml::loses_formatting(&p.text, t) {
        lost.push(*id);
      }
      edits.push((p.start, p.end, p.render(&doc.src, t)));
    }
  }
  if edits.is_empty() {
    // Nothing translated: the file as it was.
    return Ok(Written { bytes: bytes.to_vec(), warnings: Vec::new() });
  }
  lang_edits(doc, opts, &mut edits);
  // Always UTF-8, and the declaration says so.
  match doc.nodes[0].children.iter().copied().find(|&c| doc.nodes[c].kind == xml::Kind::Decl) {
    Some(d) => {
      if b.dec.redeclare() {
        edits.push((doc.nodes[d].start, doc.nodes[d].end, xml::set_decl_encoding(doc.raw(d), "utf-8")));
      }
    }
    None => edits.push((0, 0, "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n".into())),
  }
  let text = xml::apply(&doc.src, edits);
  Ok(Written { bytes: xml::encode(&text, &b.dec), warnings: xml::formatting_warnings(&lost) })
}

pub fn write_zip(bytes: &[u8], opts: &WriteOptions) -> Result<Written, String> {
  let err = |e: zip::result::ZipError| format!("Не удалось записать архив FB2: {e}");
  let io = |e: std::io::Error| format!("Не удалось записать архив FB2: {e}");
  let mut zip = open_zip(bytes)?;
  let (idx, mut name) = fb2_entry(&zip)?;
  // A name not in UTF-8 comes from an old archiver; for Russian books that is CP866, not zip's CP437 guess.
  let raw = zip.by_index_raw(idx).map_err(err)?.name_raw().to_vec();
  if std::str::from_utf8(&raw).is_err() {
    name = encoding_rs::IBM866.decode_without_bom_handling(&raw).0.into_owned();
  }
  let data = read_index(&mut zip, idx)?;
  let out = write(&data, opts)?;
  let mut w = ZipWriter::new(Cursor::new(Vec::with_capacity(bytes.len() + bytes.len() / 4)));
  for i in 0..zip.len() {
    let file = zip.by_index_raw(i).map_err(err)?;
    if i == idx && out.bytes != data {
      let opts = file.options().compression_method(CompressionMethod::Deflated);
      drop(file);
      w.start_file(name.as_str(), opts).map_err(err)?;
      w.write_all(&out.bytes).map_err(io)?;
    } else {
      w.raw_copy_file(file).map_err(err)?;
    }
  }
  if !zip.comment().is_empty() {
    let _ = w.set_raw_comment(zip.comment().into());
  }
  Ok(Written { bytes: w.finish().map_err(err)?.into_inner(), warnings: out.warnings })
}

fn open_zip(bytes: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, String> {
  ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Архив FB2 повреждён: {e}"))
}

/// The first .fb2 entry: its index and name.
fn fb2_entry(zip: &ZipArchive<Cursor<&[u8]>>) -> Result<(usize, String), String> {
  (0..zip.len())
    .find_map(|i| {
      let n = zip.name_for_index(i)?.ok()?;
      n.to_lowercase().ends_with(".fb2").then(|| (i, n.into_owned()))
    })
    .ok_or_else(|| "В архиве нет файла .fb2".to_string())
}

fn read_index(zip: &mut ZipArchive<Cursor<&[u8]>>, i: usize) -> Result<Vec<u8>, String> {
  let mut f = zip.by_index(i).map_err(|e| format!("Не удалось распаковать книгу FB2: {e}"))?;
  let mut data = Vec::with_capacity((f.size() as usize).min(256 << 20));
  f.read_to_end(&mut data).map_err(|e| format!("Не удалось распаковать книгу FB2: {e}"))?;
  Ok(data)
}

// ---------------------------------------------------------------------------------------------------------------
// Reading

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zone {
  /// The description: book title and annotation.
  About,
  Main,
  Notes,
}

/// A chapter being built.
struct Acc {
  zone: Zone,
  title: Option<String>,
  /// Used when nothing better is known (the body's own title for text before the first section).
  fallback: Option<String>,
  heading: Option<String>,
  count: usize,
  paragraphs: bool,
}

impl Acc {
  fn new(zone: Zone, title: Option<String>) -> Acc {
    Acc { zone, title, fallback: None, heading: None, count: 0, paragraphs: false }
  }
}

fn load(bytes: &[u8]) -> Result<Book, String> {
  let mut dec = xml::decode(bytes);
  let doc = Doc::parse(std::mem::take(&mut dec.text));
  let fb = doc.find(0, "FictionBook").ok_or("Это не книга FB2: нет элемента FictionBook")?;
  let title_info = doc.child(fb, "description").and_then(|d| doc.child(d, "title-info"));
  let title = title_info.and_then(|t| doc.child(t, "book-title")).map(|t| doc.text(t)).filter(|t| !t.is_empty());
  let language = title_info.and_then(|t| doc.child(t, "lang")).map(|l| doc.text(l)).filter(|l| !l.is_empty());
  let authors = title_info
    .map(|t| doc.child_elements(t).filter(|&a| doc.is(a, "author")).collect::<Vec<_>>())
    .unwrap_or_default()
    .into_iter()
    .filter_map(|a| {
      let part = |n: &str| doc.child(a, n).map(|e| doc.text(e)).unwrap_or_default();
      let full: Vec<String> =
        ["first-name", "middle-name", "last-name"].iter().map(|&n| part(n)).filter(|s| !s.is_empty()).collect();
      let name = if full.is_empty() { part("nickname") } else { full.join(" ") };
      (!name.is_empty()).then_some(name)
    })
    .collect();

  let mut units: Vec<Unit> = Vec::new();
  let mut pieces = Vec::new();
  let mut chapters: Vec<Acc> = Vec::new();
  let mut last_section: Option<usize> = None;
  let mut last_start = 0;
  for p in xml::segment(&doc, &fb2_role) {
    let chain: Vec<usize> = std::iter::once(p.container).chain(doc.ancestors(p.container)).filter(|&e| e != 0).collect();
    let body = chain.iter().copied().find(|&e| doc.is(e, "body"));
    let zone = if chain.iter().any(|&e| doc.is(e, "description")) {
      Zone::About
    } else if body.is_some_and(|b| is_notes(&doc, b)) {
      Zone::Notes
    } else {
      Zone::Main
    };
    let kind = fb2_kind(&doc, &chain, zone);
    let section = chain.iter().copied().find(|&e| doc.is(e, "section"));
    let entered = section.is_some_and(|s| Some(s) != last_section && doc.nodes[s].start > last_start);
    let current = chapters.last().map(|c| c.zone);
    match zone {
      Zone::About if current != Some(Zone::About) => chapters.push(Acc::new(zone, Some("О книге".into()))),
      Zone::Notes if current != Some(Zone::Notes) => chapters.push(Acc::new(zone, Some("Примечания".into()))),
      Zone::Main if current != Some(Zone::Main) => {
        let mut acc = Acc::new(zone, section.and_then(|s| section_title(&doc, s)));
        if section.is_none() {
          acc.fallback = body.and_then(|b| section_title(&doc, b));
        }
        chapters.push(acc);
      }
      Zone::Main if entered => {
        let title = section.and_then(|s| section_title(&doc, s));
        let cur = chapters.last_mut().unwrap();
        if cur.count < 3 && !cur.paragraphs {
          // A part title and the like: one chapter with the section it leads into.
          if let Some(t) = title {
            cur.title = Some(match cur.title.take() {
              Some(prev) => format!("{prev} · {t}"),
              None => t,
            });
          }
        } else {
          chapters.push(Acc::new(zone, title));
        }
      }
      _ => {}
    }
    let ch = chapters.len() - 1;
    let acc = &mut chapters[ch];
    if kind == UnitKind::Heading && acc.heading.is_none() {
      acc.heading = Some(tagged::plain(&p.text).trim().to_string()).filter(|h| !h.is_empty());
    }
    acc.paragraphs |= kind == UnitKind::Paragraph;
    acc.count += 1;
    last_section = section;
    last_start = p.start;
    let id = units.len() as u32;
    units.push(Unit { id, chapter: ch as u32, kind, text: p.text.clone() });
    pieces.push((id, p));
  }
  let chapters = chapters
    .into_iter()
    .enumerate()
    .map(|(k, c)| Chapter {
      title: shorten(&c.title.or(c.fallback).or(c.heading).unwrap_or_else(|| format!("Раздел {}", k + 1))),
    })
    .collect();
  let mut warnings = Vec::new();
  if units.is_empty() {
    warnings.push("В книге не найден текст для перевода".into());
  }
  Ok(Book { dec, doc, pieces, units, chapters, title, authors, language, warnings })
}

fn is_notes(doc: &Doc, body: usize) -> bool {
  doc.attr(body, "name").is_some_and(|n| matches!(n.trim().to_lowercase().as_str(), "notes" | "comments" | "footnotes"))
}

/// A section's (or body's) title as plain text, its lines joined into one.
fn section_title(doc: &Doc, el: usize) -> Option<String> {
  let t = doc.child(el, "title")?;
  let lines: Vec<String> = doc.child_elements(t).map(|c| doc.text(c)).filter(|s| !s.is_empty()).collect();
  if lines.is_empty() {
    return Some(doc.text(t)).filter(|s| !s.is_empty());
  }
  let mut out = String::new();
  for line in lines {
    if !out.is_empty() {
      if !out.ends_with(['.', '!', '?', ':', ';', '…']) {
        out.push('.');
      }
      out.push(' ');
    }
    out.push_str(&line);
  }
  Some(out)
}

fn shorten(s: &str) -> String {
  const MAX: usize = 120;
  if s.chars().count() <= MAX {
    return s.to_string();
  }
  let mut t: String = s.chars().take(MAX).collect();
  t.push('…');
  t
}

fn fb2_role(doc: &Doc, i: usize) -> Role {
  let name = doc.local(i).to_ascii_lowercase();
  match name.as_str() {
    "emphasis" => Role::Inline("i"),
    "strong" => Role::Inline("b"),
    "a" => Role::Inline("a"),
    "strikethrough" => Role::Inline("s"),
    "sub" => Role::Inline("sub"),
    "sup" => Role::Inline("sup"),
    "style" => Role::Inline("f"),
    "code" | "image" => Role::Empty("x"),
    "binary" | "stylesheet" | "document-info" | "publish-info" | "custom-info" | "src-title-info" | "output" => Role::Skip,
    _ => {
      // Of the description only title-info's book-title and annotation are translated.
      let parent = doc.nodes[i].parent;
      let skipped = (doc.is(parent, "title-info") && !matches!(name.as_str(), "book-title" | "annotation"))
        || (doc.is(parent, "description") && name != "title-info");
      if skipped { Role::Skip } else { Role::Block }
    }
  }
}

/// `chain`: the unit's container and its ancestors.
fn fb2_kind(doc: &Doc, chain: &[usize], zone: Zone) -> UnitKind {
  let has = |names: &[&str]| chain.iter().any(|&e| names.iter().any(|n| doc.is(e, n)));
  if zone == Zone::About {
    UnitKind::Meta
  } else if has(&["title", "subtitle"]) {
    UnitKind::Heading
  } else if zone == Zone::Notes {
    UnitKind::Note
  } else if has(&["v"]) {
    UnitKind::Verse
  } else if has(&["td", "th"]) {
    UnitKind::Caption
  } else {
    UnitKind::Paragraph
  }
}

// ---------------------------------------------------------------------------------------------------------------
// Writing

/// title-info: lang becomes the target; src-lang (the original's language) is added after it when missing.
fn lang_edits(doc: &Doc, opts: &WriteOptions, edits: &mut Vec<(usize, usize, String)>) {
  let Some(ti) = doc.find(0, "description").and_then(|d| doc.child(d, "title-info")) else { return };
  let prefix = doc.name(ti).split_once(':').map_or(String::new(), |(p, _)| format!("{p}:"));
  let target = xml::escape_text(opts.target_lang, &[]);
  let after = match doc.child(ti, "lang") {
    Some(l) => {
      let n = &doc.nodes[l];
      if n.end > n.open_end {
        edits.push((n.open_end, n.close_start, target));
      } else {
        edits.push((n.start, n.end, format!("<{0}>{target}</{0}>", doc.name(l))));
      }
      n.end
    }
    None => {
      let at = ["src-lang", "translator", "sequence"]
        .iter()
        .filter_map(|n| doc.child(ti, n))
        .map(|e| doc.nodes[e].start)
        .min()
        .unwrap_or(doc.nodes[ti].close_start);
      edits.push((at, at, format!("<{prefix}lang>{target}</{prefix}lang>")));
      at
    }
  };
  let source = opts.source_lang.trim();
  if doc.child(ti, "src-lang").is_none() && !source.is_empty() {
    let source = xml::escape_text(source, &[]);
    edits.push((after, after, format!("<{prefix}src-lang>{source}</{prefix}src-lang>")));
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashMap;
  use zip::write::SimpleFileOptions;

  const BOOK: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<stylesheet type="text/css">p { text-indent: 1em }</stylesheet>
<description>
  <title-info>
    <genre>sf</genre>
    <author><first-name>Lena</first-name><middle-name>K.</middle-name><last-name>Dorn</last-name></author>
    <book-title>Glass Orchard</book-title>
    <annotation><p>A short story about <emphasis>fruit</emphasis> that rings like bells.</p></annotation>
    <keywords>glass, orchard</keywords>
    <date>2021</date>
    <coverpage><image l:href="#cover.jpg"/></coverpage>
    <lang>en</lang>
    <sequence name="Orchards" number="1"/>
  </title-info>
  <document-info><author><nickname>maker</nickname></author><program-used>Hand</program-used><id>x1</id></document-info>
  <publish-info><publisher>Nobody Press</publisher></publish-info>
</description>
<body>
  <title><p>Lena Dorn</p><p>Glass Orchard</p></title>
  <epigraph><p>Every tree remembers its gardener.</p><text-author>Old saying</text-author></epigraph>
  <section>
    <title><p>Part One</p></title>
    <section>
      <title><p>Chapter 1</p><p>The Gate</p></title>
      <p>The gate <strong>creaked</strong> open<a l:href="#n1" type="note">[1]</a>.</p>
      <p>Inside, the trees chimed softly.<image l:href="#pic.png"/></p>
      <empty-line/>
      <subtitle>* * *</subtitle>
      <poem><title><p>Song of Glass</p></title><stanza><v>Ring, ring, the branches sing,</v><v>clear as winter, bright as spring.</v></stanza><text-author>The gardener</text-author></poem>
      <cite><p>Quoted words &amp; more.</p></cite>
      <table><tr><th>Tree</th><td>Pear</td></tr></table>
    </section>
    <section>
      <title><p>Chapter 2</p></title>
      <p>Night fell over the <emphasis>orchard</emphasis>.</p>
    </section>
  </section>
</body>
<body name="notes">
  <title><p>Notes</p></title>
  <section id="n1"><title><p>1</p></title><p>The gate was older than the wall.</p></section>
</body>
<binary id="cover.jpg" content-type="image/jpeg">QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=</binary>
</FictionBook>
"##;

  fn fake(text: &str) -> String {
    let toks: Vec<tagged::Token> = tagged::tokenize(text)
      .into_iter()
      .map(|t| match t {
        tagged::Token::Text(s) => tagged::Token::Text(s.to_uppercase()),
        t => t,
      })
      .collect();
    format!("Ж{}", tagged::render(&toks))
  }

  fn opts<'a>(tr: &'a HashMap<u32, String>, from: &'a str, to: &'a str) -> WriteOptions<'a> {
    WriteOptions { translations: tr, source_lang: from, target_lang: to }
  }

  fn assert_translated(before: &Parsed, after: &Parsed, tr: &HashMap<u32, String>) {
    assert_eq!(before.units.len(), after.units.len());
    for (a, b) in before.units.iter().zip(&after.units) {
      assert_eq!((a.id, a.kind, a.chapter), (b.id, b.kind, b.chapter));
      let want = tr.get(&a.id).map_or(a.text.clone(), |t| tagged::collapse_space(t));
      assert_eq!(b.text, want, "unit {}", a.id);
    }
  }

  #[test]
  fn units_kinds_and_chapters() {
    let p = parse(BOOK.as_bytes()).unwrap();
    assert_eq!(p.format, Format::Fb2);
    assert_eq!(p.title.as_deref(), Some("Glass Orchard"));
    assert_eq!(p.authors, vec!["Lena K. Dorn"]);
    assert_eq!(p.language.as_deref(), Some("en"));
    let titles: Vec<&str> = p.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, vec!["О книге", "Lena Dorn. Glass Orchard", "Part One · Chapter 1. The Gate", "Chapter 2", "Примечания"]);
    let got: Vec<(u32, UnitKind, &str)> = p.units.iter().map(|u| (u.chapter, u.kind, u.text.as_str())).collect();
    use UnitKind::*;
    assert_eq!(
      got,
      vec![
        (0, Meta, "Glass Orchard"),
        (0, Meta, "A short story about <i1>fruit</i1> that rings like bells."),
        (1, Heading, "Lena Dorn"),
        (1, Heading, "Glass Orchard"),
        (1, Paragraph, "Every tree remembers its gardener."),
        (1, Paragraph, "Old saying"),
        (2, Heading, "Part One"),
        (2, Heading, "Chapter 1"),
        (2, Heading, "The Gate"),
        (2, Paragraph, "The gate <b1>creaked</b1> open<a2>[1]</a2>."),
        (2, Paragraph, "Inside, the trees chimed softly.<x1/>"),
        (2, Heading, "Song of Glass"),
        (2, Verse, "Ring, ring, the branches sing,"),
        (2, Verse, "clear as winter, bright as spring."),
        (2, Paragraph, "The gardener"),
        (2, Paragraph, "Quoted words & more."),
        (2, Caption, "Tree"),
        (2, Caption, "Pear"),
        (3, Heading, "Chapter 2"),
        (3, Paragraph, "Night fell over the <i1>orchard</i1>."),
        (4, Heading, "Notes"),
        (4, Note, "The gate was older than the wall."),
      ]
    );
  }

  #[test]
  fn write_then_parse_gives_the_translations() {
    let p = parse(BOOK.as_bytes()).unwrap();
    let tr: HashMap<u32, String> = p.units.iter().map(|u| (u.id, fake(&u.text))).collect();
    let out = write(BOOK.as_bytes(), &opts(&tr, "en", "ru")).unwrap();
    let q = parse(&out.bytes).unwrap();
    assert_translated(&p, &q, &tr);
    let s = String::from_utf8(out.bytes).unwrap();
    assert!(s.contains("<lang>ru</lang><src-lang>en</src-lang>"));
    assert!(s.contains("<p>ЖTHE GATE <strong>CREAKED</strong> OPEN<a l:href=\"#n1\" type=\"note\">[1]</a>.</p>"));
    // What is not text stays as it was.
    let tail = BOOK.split("</body>\n<body name=\"notes\">").nth(1).unwrap().split("<p>The gate was").nth(1).unwrap();
    assert!(s.ends_with(tail.split("</p>").nth(1).unwrap()));
    assert!(s.contains("<binary id=\"cover.jpg\" content-type=\"image/jpeg\">QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=</binary>"));
    assert!(s.contains("<document-info><author><nickname>maker</nickname>"));
  }

  #[test]
  fn nothing_translated_gives_the_same_bytes() {
    let tr = HashMap::new();
    assert_eq!(write(BOOK.as_bytes(), &opts(&tr, "en", "ru")).unwrap().bytes, BOOK.as_bytes());
  }

  #[test]
  fn broken_tags_still_give_well_formed_xml() {
    let p = parse(BOOK.as_bytes()).unwrap();
    let tr: HashMap<u32, String> =
      p.units.iter().map(|u| (u.id, "<b1>Сломано <a2>& </i1></b1> <x5/> <x1/>".to_string())).collect();
    let out = write(BOOK.as_bytes(), &opts(&tr, "en", "ru")).unwrap();
    let s = String::from_utf8(out.bytes.clone()).unwrap();
    let doc = Doc::parse(s.clone());
    for (i, n) in doc.nodes.iter().enumerate() {
      match n.kind {
        xml::Kind::Stray => panic!("stray end tag"),
        xml::Kind::Element => assert!(doc.start_tag(i).ends_with("/>") || doc.src[n.close_start..n.end].starts_with("</")),
        xml::Kind::Text => assert!(!doc.raw(i).contains('<') && !doc.raw(i).replace("&amp;", "").contains('&')),
        _ => {}
      }
    }
    // The note reference and the image survive.
    assert!(s.contains("<a l:href=\"#n1\" type=\"note\">[1]</a>") && s.contains("<image l:href=\"#pic.png\"/>"));
    assert_eq!(parse(&out.bytes).unwrap().units.len(), p.units.len());
    // Units whose formatting was lost are reported (numbered from 1).
    assert_eq!(out.warnings, vec!["В фрагменте 2 потеряно выделение", "В фрагменте 20 потеряно выделение"]);
  }

  #[test]
  fn blank_translations_keep_the_original() {
    let tr = HashMap::from([(9, "  ".to_string()), (10, String::new())]);
    assert_eq!(write(BOOK.as_bytes(), &opts(&tr, "en", "ru")).unwrap().bytes, BOOK.as_bytes());
  }

  #[test]
  fn windows_1251_round_trip() {
    let src = "<?xml version=\"1.0\" encoding=\"windows-1251\"?>\n<FictionBook xmlns=\"http://www.gribuser.ru/xml/fictionbook/2.0\">\n<description><title-info><author><nickname>Тихон</nickname></author><book-title>Медный ключ</book-title><lang>ru</lang><src-lang>ru</src-lang></title-info></description>\n<body><section><title><p>Глава первая</p></title><p>Ключ лежал под <emphasis>камнем</emphasis> у реки.</p><p>Вода была холодной&#160;— и тихой.</p></section></body>\n</FictionBook>\n";
    let (cp, _, bad) = encoding_rs::WINDOWS_1251.encode(src);
    assert!(!bad);
    let p = parse(&cp).unwrap();
    assert_eq!(p.title.as_deref(), Some("Медный ключ"));
    assert_eq!(p.authors, vec!["Тихон"]);
    assert_eq!(p.chapters[1].title, "Глава первая");
    assert_eq!(p.units[2].text, "Ключ лежал под <i1>камнем</i1> у реки.");
    let tr: HashMap<u32, String> =
      HashMap::from([(1, "Chapter One".to_string()), (2, "The key lay under a <i1>stone</i1> by the river — «ёж».".to_string())]);
    let out = write(&cp, &opts(&tr, "ru", "en")).unwrap();
    let s = String::from_utf8(out.bytes.clone()).expect("written as UTF-8");
    assert!(s.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"));
    assert!(s.contains("<lang>en</lang><src-lang>ru</src-lang>"), "an existing src-lang is kept");
    assert!(s.contains("Вода была холодной&#160;— и тихой."), "untranslated text keeps its entities");
    let q = parse(&out.bytes).unwrap();
    assert_eq!(q.language.as_deref(), Some("en"));
    assert_translated(&p, &q, &tr);
  }

  #[test]
  fn missing_lang_is_added_and_declaration_too() {
    let src = "<FictionBook><description><title-info><book-title>Thin Ice</book-title><translator><nickname>t</nickname></translator></title-info></description><body><p>Cold words here.</p></body></FictionBook>";
    let tr = HashMap::from([(1, "Холодные слова.".to_string())]);
    let out = String::from_utf8(write(src.as_bytes(), &opts(&tr, "en", "ru")).unwrap().bytes).unwrap();
    assert_eq!(
      out,
      "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<FictionBook><description><title-info><book-title>Thin Ice</book-title><lang>ru</lang><src-lang>en</src-lang><translator><nickname>t</nickname></translator></title-info></description><body><p>Холодные слова.</p></body></FictionBook>"
    );
  }

  fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
      w.start_file(*name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
      w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
  }

  #[test]
  fn cp866_entry_name_is_read_as_cyrillic() {
    // An old archiver's entry name: CP866 bytes without the UTF-8 flag. Patch "x.fb2" into "Кот.fb2" in place.
    let mut zipped = make_zip(&[("xxxxxx.fb2", BOOK.as_bytes())]);
    let (cp866, _, _) = encoding_rs::IBM866.encode("Кот");
    assert_eq!(cp866.len(), 3);
    let mut patched = 0;
    for k in 0..zipped.len().saturating_sub(10) {
      if &zipped[k..k + 10] == b"xxxxxx.fb2" {
        zipped[k..k + 6].copy_from_slice(&[cp866[0], cp866[1], cp866[2], b'_', b'_', b'_']);
        patched += 1;
      }
    }
    assert_eq!(patched, 2, "local header and central directory");
    let p = parse_zip(&zipped).unwrap();
    let tr: HashMap<u32, String> = HashMap::from([(0, "Стеклянный сад".to_string())]);
    let out = write_zip(&zipped, &opts(&tr, "en", "ru")).unwrap();
    let names = unzip(&out.bytes).into_iter().map(|e| e.0).collect::<Vec<_>>();
    assert_eq!(names, vec!["Кот___.fb2"]);
    assert_eq!(parse_zip(&out.bytes).unwrap().units[0].text, "Стеклянный сад");
    assert_eq!(p.units.len(), 22);
  }

  fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut z = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..z.len())
      .map(|i| {
        let mut f = z.by_index(i).unwrap();
        let mut d = Vec::new();
        f.read_to_end(&mut d).unwrap();
        (f.name().unwrap().to_string(), d)
      })
      .collect()
  }

  #[test]
  fn fb2_zip_round_trip() {
    let zipped = make_zip(&[("readme.txt", b"hello"), ("Glass Orchard.fb2", BOOK.as_bytes()), ("extra.fb2", b"<x/>")]);
    let p = parse_zip(&zipped).unwrap();
    assert_eq!(p.format, Format::Fb2Zip);
    assert_eq!(p.units.len(), 22);
    let tr: HashMap<u32, String> = p.units.iter().map(|u| (u.id, fake(&u.text))).collect();
    let out = write_zip(&zipped, &opts(&tr, "en", "ru")).unwrap();
    let (a, b) = (unzip(&zipped), unzip(&out.bytes));
    assert_eq!(a.iter().map(|e| &e.0).collect::<Vec<_>>(), b.iter().map(|e| &e.0).collect::<Vec<_>>());
    assert_eq!(a[0], b[0]);
    assert_eq!(a[2], b[2]);
    assert_ne!(a[1], b[1]);
    assert_translated(&p, &parse_zip(&out.bytes).unwrap(), &tr);
    // Nothing translated: every entry as it was.
    let none = HashMap::new();
    assert_eq!(unzip(&write_zip(&zipped, &opts(&none, "en", "ru")).unwrap().bytes), a);
  }

  #[test]
  fn binary_is_cheap_and_never_a_unit() {
    let big = "QUJD".repeat(500_000);
    let src = BOOK.replace("QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=", &big);
    let p = parse(src.as_bytes()).unwrap();
    assert_eq!(p.units.len(), 22);
    assert!(p.units.iter().all(|u| !u.text.contains("QUJD")));
  }
}

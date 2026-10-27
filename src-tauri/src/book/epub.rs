//! EPUB 2 and 3. Units come from the spine's content documents in spine order, then from the navigation document,
//! the NCX labels and the OPF title (those three in a last chapter, "Оглавление").
//!
//! Writing rebuilds the archive in the original entry order: "mimetype" first and stored, untouched entries copied
//! raw (the same compressed bytes), changed documents deflated. A changed document is the original text with the
//! translated units replaced and its language attributes set; nothing else in it moves.

use super::tagged;
use super::xml::{self, Decoded, Doc, Piece, Role};
use super::{Chapter, Format, Parsed, Unit, UnitKind, WriteOptions, Written};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};
use zip::{CompressionMethod, ZipArchive, ZipWriter};

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

/// A document with this many units in the current chapter starts a new chapter at its next h1/h2.
const SPLIT_AT: usize = 40;

/// Font obfuscation, not DRM.
const OBFUSCATION: &[&str] = &["http://www.idpf.org/2008/embedding", "http://ns.adobe.com/pdf/enc#RC"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
  Content,
  Nav,
  Ncx,
  Opf,
}

/// An XML entry of the archive that units come from (or whose language is set).
struct File {
  name: String,
  part: Part,
  /// How the entry was stored (its text is in `doc`).
  dec: Decoded,
  doc: Doc,
  /// Unit id and its place in `doc`.
  pieces: Vec<(u32, Piece)>,
}

struct Book {
  files: Vec<File>,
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
    format: Format::Epub,
    title: b.title,
    authors: b.authors,
    language: b.language,
    chapters: b.chapters,
    units: b.units,
    warnings: b.warnings,
  })
}

pub fn write(bytes: &[u8], opts: &WriteOptions) -> Result<Written, String> {
  let book = load(bytes)?;
  let tr = opts.translations;
  let lang = opts.target_lang;
  let any = book.files.iter().any(|f| f.pieces.iter().any(|(id, _)| xml::translation(tr, *id).is_some()));
  let mut changed: HashMap<String, Vec<u8>> = HashMap::new();
  let mut lost = Vec::new();
  for f in &book.files {
    let doc = &f.doc;
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for (id, p) in &f.pieces {
      if let Some(t) = xml::translation(tr, *id) {
        if xml::loses_formatting(&p.text, t) {
          lost.push(*id);
        }
        edits.push((p.start, p.end, p.render(&doc.src, t)));
      }
    }
    let touched = !edits.is_empty();
    match f.part {
      Part::Content | Part::Nav if touched => html_lang(doc, lang, &mut edits),
      Part::Ncx if touched => {
        if let Some(root) = doc.root_element().filter(|&r| doc.has_attr(r, "xml:lang")) {
          edits.push(start_tag_edit(doc, root, &[("xml:lang", lang)]));
        }
      }
      Part::Opf if any => opf_lang(doc, lang, &mut edits),
      _ => {}
    }
    if edits.is_empty() {
      continue;
    }
    if f.dec.redeclare() {
      utf8_declarations(doc, &mut edits);
    }
    let text = xml::apply(&doc.src, edits);
    changed.insert(f.name.clone(), xml::encode(&text, &f.dec));
  }
  Ok(Written { bytes: rebuild(bytes, &changed)?, warnings: xml::formatting_warnings(&lost) })
}

// ---------------------------------------------------------------------------------------------------------------
// Reading

/// Entry names of the archive, found exactly or, failing that, ignoring case (books made on Windows).
struct Names {
  exact: HashSet<String>,
  lower: HashMap<String, String>,
}

impl Names {
  fn new(zip: &Archive) -> Names {
    let mut exact = HashSet::new();
    let mut lower = HashMap::new();
    for i in 0..zip.len() {
      if let Some(Ok(n)) = zip.name_for_index(i) {
        lower.entry(n.to_lowercase()).or_insert_with(|| n.to_string());
        exact.insert(n.into_owned());
      }
    }
    Names { exact, lower }
  }

  fn find(&self, path: &str) -> Option<String> {
    if self.exact.contains(path) {
      return Some(path.to_string());
    }
    self.lower.get(&path.to_lowercase()).cloned()
  }
}

fn read_entry(zip: &mut Archive, name: &str) -> Result<Vec<u8>, String> {
  // By position: a name zip decoded from a legacy code page is not found by `by_name`.
  let idx = (0..zip.len()).find(|&i| zip.name_for_index(i).and_then(|n| n.ok()).is_some_and(|n| n == name));
  let idx = idx.ok_or_else(|| format!("В EPUB нет файла «{name}»"))?;
  let mut f = zip.by_index(idx).map_err(|e| format!("Не удалось прочитать «{name}» из EPUB: {e}"))?;
  let mut buf = Vec::with_capacity((f.size() as usize).min(64 << 20));
  f.read_to_end(&mut buf).map_err(|e| format!("Не удалось прочитать «{name}» из EPUB: {e}"))?;
  Ok(buf)
}

fn load_file(zip: &mut Archive, name: &str, part: Part) -> Result<File, String> {
  let bytes = read_entry(zip, name)?;
  let mut dec = xml::decode(&bytes);
  let text = std::mem::take(&mut dec.text);
  let doc = if matches!(part, Part::Content | Part::Nav) { Doc::parse_html(text) } else { Doc::parse(text) };
  Ok(File { name: name.to_string(), part, dec, doc, pieces: Vec::new() })
}

fn dir_of(path: &str) -> &str {
  path.rfind('/').map_or("", |k| &path[..k])
}

fn percent_decode(s: &str) -> String {
  if !s.contains('%') {
    return s.to_string();
  }
  let b = s.as_bytes();
  let mut out = Vec::with_capacity(b.len());
  let mut i = 0;
  while i < b.len() {
    if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
      let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
      out.push(hex(b[i + 1]) * 16 + hex(b[i + 2]));
      i += 3;
      continue;
    }
    out.push(b[i]);
    i += 1;
  }
  String::from_utf8_lossy(&out).into_owned()
}

/// A link target as an archive path: fragment dropped, percent-decoded, resolved against `base` (a folder).
fn resolve(base: &str, href: &str) -> String {
  let href = href.trim();
  let href = percent_decode(&href[..href.find(['#', '?']).unwrap_or(href.len())]);
  let mut parts: Vec<&str> = if href.starts_with('/') { Vec::new() } else { base.split('/').filter(|s| !s.is_empty()).collect() };
  for seg in href.split('/') {
    match seg {
      "" | "." => {}
      ".." => {
        parts.pop();
      }
      s => parts.push(s),
    }
  }
  parts.join("/")
}

struct Item {
  id: String,
  path: String,
  media: String,
  props: String,
}

fn load(bytes: &[u8]) -> Result<Book, String> {
  let mut zip =
    ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Файл EPUB повреждён: не удалось открыть архив ({e})"))?;
  let names = Names::new(&zip);
  let mut warnings = Vec::new();

  // META-INF/container.xml → the package document.
  let mut opf_path = None;
  if let Some(c) = names.find("META-INF/container.xml") {
    let cont = load_file(&mut zip, &c, Part::Opf)?;
    let d = &cont.doc;
    let roots = d.find_all(0, "rootfile");
    let pick = roots
      .iter()
      .find(|&&r| d.attr(r, "media-type").is_some_and(|m| m.trim() == "application/oebps-package+xml"))
      .or(roots.first());
    opf_path = pick.and_then(|&r| d.attr(r, "full-path")).map(|p| resolve("", &p));
  }
  let opf_name = opf_path
    .and_then(|p| names.find(&p))
    .or_else(|| {
      let mut all: Vec<&String> = names.exact.iter().filter(|n| n.to_lowercase().ends_with(".opf")).collect();
      all.sort();
      all.first().map(|s| s.to_string())
    })
    .ok_or("В EPUB нет описания книги (файла .opf)")?;
  let opf_dir = dir_of(&opf_name).to_string();
  let opf = load_file(&mut zip, &opf_name, Part::Opf)?;
  let od = &opf.doc;

  // Manifest and spine.
  let manifest: Vec<Item> = od
    .find(0, "manifest")
    .map(|m| od.find_all(m, "item"))
    .unwrap_or_default()
    .into_iter()
    .filter_map(|it| {
      let href = od.attr(it, "href")?;
      Some(Item {
        id: od.attr(it, "id").unwrap_or_default(),
        path: names.find(&resolve(&opf_dir, &href)).unwrap_or_else(|| resolve(&opf_dir, &href)),
        media: od.attr(it, "media-type").unwrap_or_default().trim().to_ascii_lowercase(),
        props: od.attr(it, "properties").unwrap_or_default(),
      })
    })
    .collect();
  let by_id: HashMap<&str, &Item> = manifest.iter().map(|it| (it.id.as_str(), it)).collect();
  let spine = od.find(0, "spine");
  let nav_item = manifest.iter().find(|it| it.props.split_whitespace().any(|p| p == "nav"));
  let ncx_item = spine
    .and_then(|s| od.attr(s, "toc"))
    .and_then(|id| by_id.get(id.trim()).copied())
    .or_else(|| manifest.iter().find(|it| it.media == "application/x-dtbncx+xml"));
  let is_html = |it: &Item| {
    let p = it.path.to_lowercase();
    matches!(it.media.as_str(), "application/xhtml+xml" | "text/html")
      || p.ends_with(".xhtml")
      || p.ends_with(".html")
      || p.ends_with(".htm")
  };
  let mut content: Vec<String> = Vec::new();
  let mut seen = HashSet::new();
  for r in spine.map(|s| od.find_all(s, "itemref")).unwrap_or_default() {
    let Some(it) = od.attr(r, "idref").and_then(|id| by_id.get(id.trim()).copied()) else { continue };
    if !is_html(it) || nav_item.is_some_and(|n| n.path == it.path) || !seen.insert(it.path.clone()) {
      continue;
    }
    if names.exact.contains(&it.path) {
      content.push(it.path.clone());
    } else {
      warnings.push(format!("Файл «{}» из списка чтения не найден в архиве — пропущен", it.path));
    }
  }

  check_drm(&mut zip, &names, &content)?;

  // Metadata.
  let meta = od.find(0, "metadata").unwrap_or(0);
  let title = od.find(meta, "title").map(|t| od.text(t)).filter(|t| !t.is_empty());
  let language = od.find(meta, "language").map(|l| od.text(l)).filter(|l| !l.is_empty());
  let metas = od.find_all(meta, "meta");
  let mut authors = Vec::new();
  for c in od.find_all(meta, "creator") {
    let role = od.attr(c, "role").or_else(|| {
      let id = od.attr(c, "id")?;
      let refines = format!("#{}", id.trim());
      metas
        .iter()
        .find(|&&m| {
          od.attr(m, "refines").is_some_and(|r| r.trim() == refines) && od.attr(m, "property").is_some_and(|p| p.trim() == "role")
        })
        .map(|&m| od.text(m))
    });
    let name = od.text(c);
    if !name.is_empty() && role.as_deref().is_none_or(|r| r.trim().eq_ignore_ascii_case("aut")) {
      authors.push(name);
    }
  }
  if metas
    .iter()
    .any(|&m| od.attr(m, "property").is_some_and(|p| p.trim() == "rendition:layout") && od.text(m) == "pre-paginated")
  {
    warnings.push("Книга с фиксированной вёрсткой: перевод длиннее оригинала может не поместиться на страницах".into());
  }

  // Navigation documents and the chapter titles they give.
  let nav = match nav_item.filter(|n| names.exact.contains(&n.path)) {
    Some(n) => Some(load_file(&mut zip, &n.path, Part::Nav)?),
    None => None,
  };
  let ncx = match ncx_item.filter(|n| names.exact.contains(&n.path)) {
    Some(n) => Some(load_file(&mut zip, &n.path, Part::Ncx)?),
    None => None,
  };
  let mut labels: HashMap<String, String> = HashMap::new();
  if let Some(f) = &nav {
    nav_labels(&f.doc, dir_of(&f.name), &names, &mut labels);
  }
  if let Some(f) = &ncx {
    ncx_labels(&f.doc, dir_of(&f.name), &names, &mut labels);
  }

  // Content documents, in spine order.
  let mut files = Vec::new();
  let mut units: Vec<Unit> = Vec::new();
  let mut chapters: Vec<Acc> = Vec::new();
  let mut pictures = 0;
  for path in &content {
    let mut f = load_file(&mut zip, path, Part::Content)?;
    pictures += f.doc.find_all(0, "img").len() + f.doc.find_all(0, "image").len();
    let mut first = true;
    for p in xml::segment(&f.doc, &xhtml_role) {
      let kind = xhtml_kind(&f.doc, p.container);
      let h12 = std::iter::once(p.container).chain(f.doc.ancestors(p.container)).any(|e| f.doc.is(e, "h1") || f.doc.is(e, "h2"));
      if first || (h12 && chapters.last().is_some_and(|c| c.count >= SPLIT_AT)) {
        chapters.push(Acc { title: if first { labels.get(path).cloned() } else { None }, heading: None, count: 0 });
        first = false;
      }
      push_unit(&mut units, &mut chapters, &mut f, p, kind);
    }
    files.push(f);
  }
  // The navigation document, the NCX and the title: one last chapter.
  let toc_chapter = chapters.len();
  let before = units.len();
  let mut toc = Acc { title: Some("Оглавление".into()), heading: None, count: 0 };
  for (f, role, kind) in [
    (nav, xhtml_role as fn(&Doc, usize) -> Role, UnitKind::Toc),
    (ncx, ncx_role, UnitKind::Toc),
    (Some(opf), opf_role, UnitKind::Meta),
  ] {
    let Some(mut f) = f else { continue };
    for p in xml::segment(&f.doc, &role) {
      let id = units.len() as u32;
      units.push(Unit { id, chapter: toc_chapter as u32, kind, text: p.text.clone() });
      f.pieces.push((id, p));
      toc.count += 1;
    }
    files.push(f);
  }
  if units.len() > before {
    chapters.push(toc);
  }
  if units.is_empty() {
    warnings.push("В книге не найден текст для перевода".into());
  }
  // A scan packed into EPUB (pages as pictures, next to no text): only text is translated, so it needs OCR first.
  let words: usize = units
    .iter()
    .filter(|u| !matches!(u.kind, UnitKind::Toc | UnitKind::Meta))
    .map(|u| tagged::plain(&u.text).split_whitespace().count())
    .sum();
  if pictures >= 20 && words < pictures * 15 {
    warnings.push(format!(
      "Похоже, это скан: страницы книги — картинки (картинок: {pictures}, слов текста: {words}). Переводится только текст — \
       сначала распознайте страницы (OCR), например в ABBYY FineReader, и добавьте получившуюся книгу"
    ));
  }
  let chapters = chapters
    .into_iter()
    .enumerate()
    .map(|(k, c)| Chapter {
      title: c.title.filter(|t| !t.is_empty()).or(c.heading).unwrap_or_else(|| format!("Раздел {}", k + 1)),
    })
    .map(|mut c| {
      c.title = shorten(&c.title);
      c
    })
    .collect();
  Ok(Book { files, units, chapters, title, authors, language, warnings })
}

/// A chapter being built.
struct Acc {
  title: Option<String>,
  /// The plain text of its first heading.
  heading: Option<String>,
  count: usize,
}

fn push_unit(units: &mut Vec<Unit>, chapters: &mut [Acc], f: &mut File, p: Piece, kind: UnitKind) {
  let ch = chapters.len() - 1;
  let acc = &mut chapters[ch];
  if kind == UnitKind::Heading && acc.heading.is_none() {
    acc.heading = Some(tagged::plain(&p.text).trim().to_string()).filter(|h| !h.is_empty());
  }
  acc.count += 1;
  let id = units.len() as u32;
  units.push(Unit { id, chapter: ch as u32, kind, text: p.text.clone() });
  f.pieces.push((id, p));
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

fn nav_labels(doc: &Doc, dir: &str, names: &Names, out: &mut HashMap<String, String>) {
  let navs = doc.find_all(0, "nav");
  let toc = navs
    .iter()
    .copied()
    .find(|&n| doc.attr(n, "type").is_some_and(|t| t.split_whitespace().any(|x| x == "toc")))
    .or(navs.first().copied());
  let Some(toc) = toc else { return };
  for a in doc.find_all(toc, "a") {
    let Some(path) = doc.attr(a, "href").and_then(|h| names.find(&resolve(dir, &h))) else { continue };
    let label = doc.text(a);
    if !label.is_empty() {
      out.entry(path).or_insert(label);
    }
  }
}

fn ncx_labels(doc: &Doc, dir: &str, names: &Names, out: &mut HashMap<String, String>) {
  for np in doc.find_all(0, "navPoint") {
    let label = doc.child(np, "navLabel").map(|l| doc.text(l)).unwrap_or_default();
    let target = doc.child(np, "content").and_then(|c| doc.attr(c, "src")).and_then(|s| names.find(&resolve(dir, &s)));
    if let (Some(path), false) = (target, label.is_empty()) {
      out.entry(path).or_insert(label);
    }
  }
}

fn check_drm(zip: &mut Archive, names: &Names, content: &[String]) -> Result<(), String> {
  let Some(enc) = names.find("META-INF/encryption.xml") else { return Ok(()) };
  let f = load_file(zip, &enc, Part::Opf)?;
  let d = &f.doc;
  let mut locked = 0;
  for ed in d.find_all(0, "EncryptedData") {
    let alg = d.find(ed, "EncryptionMethod").and_then(|m| d.attr(m, "Algorithm")).unwrap_or_default();
    if OBFUSCATION.contains(&alg.trim()) {
      continue;
    }
    let path = d.find(ed, "CipherReference").and_then(|c| d.attr(c, "URI")).map(|u| resolve("", &u)).unwrap_or_default();
    let lower = path.to_lowercase();
    if content.iter().any(|c| c.eq_ignore_ascii_case(&path))
      || [".xhtml", ".html", ".htm", ".xml", ".ncx", ".opf"].iter().any(|e| lower.ends_with(e))
    {
      locked += 1;
    }
  }
  if locked == 0 {
    return Ok(());
  }
  let scheme = if names.find("META-INF/license.lcpl").is_some() {
    " (Readium LCP)"
  } else if names.find("META-INF/rights.xml").is_some() {
    " (Adobe ADEPT)"
  } else if names.find("META-INF/sinf.xml").is_some() {
    " (Apple FairPlay)"
  } else {
    ""
  };
  Err(format!(
    "Книга защищена DRM: текст зашифрован{scheme}. Перевести можно только книгу без защиты — откройте её копию без DRM."
  ))
}

// ---------------------------------------------------------------------------------------------------------------
// Segmentation rules

fn xhtml_role(doc: &Doc, i: usize) -> Role {
  match doc.local(i).to_ascii_lowercase().as_str() {
    "i" | "em" | "cite" | "dfn" | "var" => Role::Inline("i"),
    "b" | "strong" => Role::Inline("b"),
    "a" => Role::Inline("a"),
    "u" | "ins" => Role::Inline("u"),
    "s" | "strike" | "del" => Role::Inline("s"),
    "sup" => Role::Inline("sup"),
    "sub" => Role::Inline("sub"),
    "span" | "small" | "big" | "font" | "q" | "abbr" | "acronym" | "tt" | "mark" | "label" | "time" | "ruby" | "rb" | "rt"
    | "rp" | "rtc" | "bdi" | "bdo" | "data" | "nobr" => Role::Inline("f"),
    "br" => Role::Empty("br"),
    "img" | "image" | "svg" | "math" | "wbr" | "object" | "video" | "audio" | "iframe" | "input" | "code" | "kbd" | "samp"
    | "embed" | "canvas" => Role::Empty("x"),
    "head" | "script" | "style" | "pre" | "template" => Role::Skip,
    _ => Role::Block,
  }
}

fn ncx_role(doc: &Doc, i: usize) -> Role {
  match doc.local(i).to_ascii_lowercase().as_str() {
    "head" | "doctitle" | "docauthor" | "content" | "pagelist" => Role::Skip,
    _ => Role::Block,
  }
}

/// Only the title (and whatever holds it) of the package document.
fn opf_role(doc: &Doc, i: usize) -> Role {
  match doc.local(i).to_ascii_lowercase().as_str() {
    "package" | "metadata" | "dc-metadata" | "title" => Role::Block,
    _ => Role::Skip,
  }
}

/// Words of class, epub:type and role attributes ("footnote", "poem"), lowercased.
fn markers(doc: &Doc, e: usize) -> Vec<String> {
  let mut s = String::new();
  for a in ["class", "type", "role"] {
    if let Some(v) = doc.attr(e, a) {
      s.push_str(&v.to_lowercase());
      s.push(' ');
    }
  }
  s.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).map(String::from).collect()
}

fn xhtml_kind(doc: &Doc, container: usize) -> UnitKind {
  let chain: Vec<usize> = std::iter::once(container).chain(doc.ancestors(container)).filter(|&e| e != 0).collect();
  let named = |names: &[&str]| chain.iter().any(|&e| names.iter().any(|n| doc.is(e, n)));
  if named(&["h1", "h2", "h3", "h4", "h5", "h6"]) {
    return UnitKind::Heading;
  }
  let marked =
    |prefixes: &[&str]| chain.iter().any(|&e| markers(doc, e).iter().any(|w| prefixes.iter().any(|p| w.starts_with(p))));
  if marked(&["footnote", "endnote", "rearnote"]) {
    UnitKind::Note
  } else if marked(&["poem", "verse", "stanza", "poetry"]) {
    UnitKind::Verse
  } else if named(&["figcaption", "caption", "td", "th", "dt"]) {
    UnitKind::Caption
  } else {
    UnitKind::Paragraph
  }
}

// ---------------------------------------------------------------------------------------------------------------
// Writing

fn start_tag_edit(doc: &Doc, el: usize, attrs: &[(&str, &str)]) -> (usize, usize, String) {
  let mut tag = doc.start_tag(el).to_string();
  for (name, value) in attrs {
    tag = xml::set_attr(&tag, name, value);
  }
  (doc.nodes[el].start, doc.nodes[el].open_end, tag)
}

/// The root html element gets xml:lang and lang; body keeps its own only if it has them (set too).
fn html_lang(doc: &Doc, lang: &str, edits: &mut Vec<(usize, usize, String)>) {
  let Some(html) = doc.root_element().filter(|&r| doc.is(r, "html")) else { return };
  edits.push(start_tag_edit(doc, html, &[("xml:lang", lang), ("lang", lang)]));
  if let Some(body) = doc.child(html, "body") {
    let present: Vec<(&str, &str)> =
      ["xml:lang", "lang"].into_iter().filter(|a| doc.has_attr(body, a)).map(|a| (a, lang)).collect();
    if !present.is_empty() {
      edits.push(start_tag_edit(doc, body, &present));
    }
  }
}

/// The first dc:language becomes the target language (added to the metadata when there is none).
fn opf_lang(doc: &Doc, lang: &str, edits: &mut Vec<(usize, usize, String)>) {
  let Some(meta) = doc.find(0, "metadata") else { return };
  let value = xml::escape_text(lang, &[]);
  match doc.find(meta, "language") {
    Some(l) => {
      let n = &doc.nodes[l];
      if n.close_start > n.open_end || n.end > n.open_end {
        edits.push((n.open_end, n.close_start, value));
      } else {
        // <dc:language/>
        let name = doc.name(l);
        edits.push((n.start, n.end, format!("<{name}>{value}</{name}>")));
      }
    }
    None => {
      let prefix = doc.find(meta, "title").map(|t| doc.name(t)).and_then(|n| n.split_once(':')).map_or("dc", |p| p.0);
      let at = doc.nodes[meta].close_start;
      edits.push((at, at, format!("<{prefix}:language>{value}</{prefix}:language>")));
    }
  }
}

/// A document read in another encoding is written as UTF-8: its declaration and meta charset say so.
fn utf8_declarations(doc: &Doc, edits: &mut Vec<(usize, usize, String)>) {
  if let Some(&d) = doc.nodes[0].children.iter().find(|&&c| doc.nodes[c].kind == xml::Kind::Decl) {
    edits.push((doc.nodes[d].start, doc.nodes[d].end, xml::set_decl_encoding(doc.raw(d), "utf-8")));
  }
  let re = regex::Regex::new(r"(?i)charset\s*=\s*[A-Za-z0-9._:-]+").unwrap();
  for m in doc.find_all(0, "meta") {
    if doc.has_attr(m, "charset") {
      edits.push(start_tag_edit(doc, m, &[("charset", "utf-8")]));
    } else if let Some(c) = doc.attr(m, "content").filter(|c| re.is_match(c)) {
      let fixed = re.replace(&c, "charset=utf-8").into_owned();
      edits.push(start_tag_edit(doc, m, &[("content", &fixed)]));
    }
  }
}

/// The same archive with `changed` entries replaced: entry order kept, "mimetype" first and stored, everything
/// else copied without recompression.
fn rebuild(bytes: &[u8], changed: &HashMap<String, Vec<u8>>) -> Result<Vec<u8>, String> {
  let err = |e: zip::result::ZipError| format!("Не удалось записать EPUB: {e}");
  let io = |e: std::io::Error| format!("Не удалось записать EPUB: {e}");
  let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(err)?;
  let mut w = ZipWriter::new(Cursor::new(Vec::with_capacity(bytes.len() + bytes.len() / 4)));
  let names: Vec<Option<String>> =
    (0..zip.len()).map(|i| zip.name_for_index(i).and_then(|n| n.ok()).map(|n| n.into_owned())).collect();
  let mime = names.iter().position(|n| n.as_deref() == Some("mimetype"));
  match mime {
    Some(0) if zip.by_index_raw(0).map_err(err)?.compression() == CompressionMethod::Stored => {
      w.raw_copy_file(zip.by_index_raw(0).map_err(err)?).map_err(err)?;
    }
    Some(k) => {
      let mut data = Vec::new();
      let mut f = zip.by_index(k).map_err(err)?;
      f.read_to_end(&mut data).map_err(io)?;
      let opts = f.options().compression_method(CompressionMethod::Stored);
      drop(f);
      w.start_file("mimetype", opts).map_err(err)?;
      w.write_all(&data).map_err(io)?;
    }
    None => {
      let opts = zip::write::SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
      w.start_file("mimetype", opts).map_err(err)?;
      w.write_all(b"application/epub+zip").map_err(io)?;
    }
  }
  for (i, name) in names.iter().enumerate() {
    if Some(i) == mime {
      continue;
    }
    let file = zip.by_index_raw(i).map_err(err)?;
    match name.as_ref().and_then(|n| changed.get(n).map(|d| (n, d))) {
      Some((n, data)) => {
        let opts = file.options().compression_method(CompressionMethod::Deflated);
        drop(file);
        w.start_file(n, opts).map_err(err)?;
        w.write_all(data).map_err(io)?;
      }
      None => w.raw_copy_file(file).map_err(err)?,
    }
  }
  if !zip.comment().is_empty() {
    let _ = w.set_raw_comment(zip.comment().into());
  }
  Ok(w.finish().map_err(err)?.into_inner())
}

#[cfg(test)]
mod tests {
  use super::*;
  use zip::write::SimpleFileOptions;

  const CONTAINER: &str = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

  const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot really an image, just bytes \x00\x01\x02\x03";

  /// A zip as EPUBs are made: mimetype first and stored; images stored, the rest deflated.
  pub(super) fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
      let stored = *name == "mimetype" || name.ends_with(".png");
      let method = if stored { CompressionMethod::Stored } else { CompressionMethod::Deflated };
      if name.ends_with('/') {
        w.add_directory(*name, SimpleFileOptions::default()).unwrap();
        continue;
      }
      w.start_file(*name, SimpleFileOptions::default().compression_method(method)).unwrap();
      w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
  }

  fn xhtml(title: &str, body: &str) -> String {
    format!(
      "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"en\" xml:lang=\"en\">\n<head><title>{title}</title><link rel=\"stylesheet\" href=\"../css/style.css\"/></head>\n<body>\n{body}\n</body>\n</html>\n"
    )
  }

  fn epub3() -> Vec<u8> {
    let opf = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:0000-test</dc:identifier>
    <dc:title>The Lantern Keeper</dc:title>
    <dc:creator id="c1">Mira Holt</dc:creator>
    <dc:creator id="c2">Ivo Pask</dc:creator>
    <meta refines="#c2" property="role" scheme="marc:relators">ill</meta>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="text/chapter%201.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="notes" href="text/notes.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="css/style.css" media-type="text/css"/>
    <item id="img" href="images/pic.png" media-type="image/png"/>
  </manifest>
  <spine>
    <itemref idref="nav" linear="no"/>
    <itemref idref="c1"/>
    <itemref idref="c2"/>
    <itemref idref="notes" linear="no"/>
  </spine>
</package>"##;
    let nav = xhtml(
      "Contents",
      r#"<nav epub:type="toc" id="toc"><h1>Contents</h1><ol>
  <li><a href="text/chapter%201.xhtml">Chapter One: The Hill</a></li>
  <li><a href="text/ch2.xhtml#start">The Long Night</a></li>
  <li><a href="text/notes.xhtml">Notes</a></li>
</ol></nav>
<nav epub:type="landmarks" hidden=""><ol><li><a epub:type="bodymatter" href="text/chapter%201.xhtml">Start</a></li></ol></nav>"#,
    );
    let ch1 = xhtml(
      "One",
      r#"<section epub:type="chapter">
<h1 class="title">Chapter <em>One</em></h1>
<p class="first">The lamp was <i>old</i>, the wick <b>older</b>, and the keeper<a epub:type="noteref" href="notes.xhtml#n1"><sup>1</sup></a> older still.</p>
<p>She climbed<br/>
   the hill <img src="../images/pic.png" alt="hill"/> at dusk.<a id="page7"></a></p>
<p>Fish &amp; chips&nbsp;&mdash; &#8220;cheap&#8221; &lt;tasty&gt; and won&shy;der&shy;ful.<span epub:type="pagebreak" id="p8" title="8"/></p>
<blockquote><p>A quoted line of wisdom.</p></blockquote>
<ul><li><p>First item in a list</p></li><li>Second item</li></ul>
<div class="aside">Loose words before <p>a nested paragraph</p> and loose words after</div>
<div class="poem"><p class="line">Grey stone, green moss,</p><p class="line">the lantern burns across.</p></div>
<table><tr><td>Cell text</td><td>42</td></tr></table>
<figure><img src="../images/pic.png" alt=""/><figcaption>A small drawing</figcaption></figure>
<p>   <!-- editor note -->Comment <i>inside</i><!-- second --> the run.  </p>
<p>2024</p>
<p>* * *</p>
<pre>code stays untouched</pre>
</section>"#,
    );
    let mut long = String::from("<h1 id=\"start\">The Long Night</h1>\n");
    for k in 0..45 {
      long.push_str(&format!("<p>Paragraph number {k} of the night.</p>\n"));
    }
    long.push_str("<h2>Morning</h2>\n<p>The sun rose at last.</p>\n");
    let ch2 = xhtml("Two", &long);
    let notes = xhtml(
      "Notes",
      r#"<section epub:type="endnotes"><h2>Notes</h2>
<aside epub:type="footnote" id="n1"><p><a href="chapter%201.xhtml">1</a> The keeper was never named.</p></aside>
</section>"#,
    );
    make_zip(&[
      ("mimetype", b"application/epub+zip"),
      ("META-INF/", b""),
      ("META-INF/container.xml", CONTAINER.as_bytes()),
      ("OEBPS/content.opf", opf.as_bytes()),
      ("OEBPS/nav.xhtml", nav.as_bytes()),
      ("OEBPS/text/chapter 1.xhtml", ch1.as_bytes()),
      ("OEBPS/text/ch2.xhtml", ch2.as_bytes()),
      ("OEBPS/text/notes.xhtml", notes.as_bytes()),
      ("OEBPS/css/style.css", b"p { margin: 0 }"),
      ("OEBPS/images/pic.png", PNG),
    ])
  }

  #[test]
  fn scans_packed_into_epub_are_reported() {
    let opf = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">scan</dc:identifier><dc:title>Pages</dc:title></metadata>
  <manifest><item id="p" href="pages.html" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="p"/></spine>
</package>"#;
    let body: String = (1..=25).map(|n| format!("<p><img src=\"page-{n}.png\" alt=\"\"/></p>\n")).collect::<String>() + "<p>Printed in a small town.</p>";
    let scan = make_zip(&[
      ("mimetype", b"application/epub+zip"),
      ("META-INF/container.xml", CONTAINER.as_bytes()),
      ("OEBPS/content.opf", opf.as_bytes()),
      ("OEBPS/pages.html", xhtml("Pages", &body).as_bytes()),
    ]);
    let p = parse(&scan).unwrap();
    assert!(p.warnings.iter().any(|w| w.contains("скан") && w.contains("картинок: 25")), "{:?}", p.warnings);
    // An ordinary book with a picture or two is not a scan.
    assert!(!parse(&epub3()).unwrap().warnings.iter().any(|w| w.contains("скан")));
  }

  fn epub2() -> Vec<u8> {
    let opf = r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="bookid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>Salt Roads</dc:title>
    <dc:creator opf:role="aut">Tamsin Vey</dc:creator>
    <dc:creator opf:role="trl">Someone Else</dc:creator>
    <dc:language>en-GB</dc:language>
    <dc:identifier id="bookid">isbn-test</dc:identifier>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="a" href="a.html" media-type="application/xhtml+xml"/>
    <item id="b" href="b.html" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx"><itemref idref="a"/><itemref idref="b"/></spine>
</package>"#;
    let ncx = r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1" xml:lang="en">
  <head><meta name="dtb:uid" content="isbn-test"/></head>
  <docTitle><text>Salt Roads</text></docTitle>
  <navMap>
    <navPoint id="p1" playOrder="1"><navLabel><text>The Harbour</text></navLabel><content src="a.html"/>
      <navPoint id="p1a" playOrder="2"><navLabel><text>Low Tide</text></navLabel><content src="a.html#tide"/></navPoint>
    </navPoint>
    <navPoint id="p2" playOrder="3"><navLabel><text>Inland</text></navLabel><content src="b.html"/></navPoint>
  </navMap>
</ncx>"#;
    let a = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>a</title></head><body>\n<h2>The Harbour</h2>\n<p>Boats knock together in the dark.</p>\n<p id=\"tide\">The tide goes out.</p>\n</body></html>";
    let b = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>b</title></head><body>\n<p>Roads of salt lead away from the sea.</p>\n</body></html>";
    make_zip(&[
      ("mimetype", b"application/epub+zip"),
      ("META-INF/container.xml", CONTAINER.replace("OEBPS/content.opf", "OPS/book.opf").as_bytes()),
      ("OPS/book.opf", opf.as_bytes()),
      ("OPS/toc.ncx", ncx.as_bytes()),
      ("OPS/a.html", a.as_bytes()),
      ("OPS/b.html", b.as_bytes()),
    ])
  }

  fn entries(bytes: &[u8]) -> Vec<(String, CompressionMethod, Vec<u8>)> {
    let mut z = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..z.len())
      .map(|i| {
        let mut f = z.by_index(i).unwrap();
        let mut d = Vec::new();
        f.read_to_end(&mut d).unwrap();
        (f.name().unwrap().to_string(), f.compression(), d)
      })
      .collect()
  }

  fn entry(bytes: &[u8], name: &str) -> String {
    let e = entries(bytes).into_iter().find(|e| e.0 == name).unwrap();
    String::from_utf8(e.2).unwrap()
  }

  /// A stand-in translation that keeps every tag: letters upper-cased, a Cyrillic letter added.
  pub(super) fn fake(text: &str) -> String {
    let toks: Vec<tagged::Token> = tagged::tokenize(text)
      .into_iter()
      .map(|t| match t {
        tagged::Token::Text(s) => tagged::Token::Text(s.to_uppercase()),
        t => t,
      })
      .collect();
    format!("Ж{}", tagged::render(&toks))
  }

  pub(super) fn translate_all(units: &[Unit]) -> HashMap<u32, String> {
    units.iter().map(|u| (u.id, fake(&u.text))).collect()
  }

  pub(super) fn opts(tr: &HashMap<u32, String>) -> WriteOptions<'_> {
    WriteOptions { translations: tr, source_lang: "en", target_lang: "ru" }
  }

  /// Strict enough for tests: every element closed in order, no stray "<" or bare "&" in text.
  pub(super) fn well_formed(s: &str) -> bool {
    let doc = Doc::parse(s.to_string());
    let amp = regex::Regex::new(r"&(?:[A-Za-z][A-Za-z0-9]*|#[0-9]+|#x[0-9A-Fa-f]+);").unwrap();
    doc.nodes.iter().enumerate().all(|(i, n)| match n.kind {
      xml::Kind::Stray => false,
      xml::Kind::Element => {
        let closed = doc.start_tag(i).ends_with("/>") || doc.src[n.close_start..n.end].starts_with("</");
        closed && doc.start_tag(i).ends_with('>')
      }
      xml::Kind::Text => {
        let t = doc.raw(i);
        !t.contains('<') && !t.contains('>') && amp.replace_all(t, "").find('&').is_none()
      }
      _ => true,
    })
  }

  #[test]
  fn epub3_units_kinds_and_chapters() {
    let p = parse(&epub3()).unwrap();
    assert_eq!(p.format, Format::Epub);
    assert_eq!(p.title.as_deref(), Some("The Lantern Keeper"));
    assert_eq!(p.authors, vec!["Mira Holt"]);
    assert_eq!(p.language.as_deref(), Some("en"));
    let titles: Vec<&str> = p.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, vec!["Chapter One: The Hill", "The Long Night", "Morning", "Notes", "Оглавление"]);
    let find = |s: &str| p.units.iter().find(|u| u.text.contains(s)).unwrap_or_else(|| panic!("no unit with {s:?}"));
    assert_eq!(find("Chapter").text, "Chapter <i1>One</i1>");
    assert_eq!(find("Chapter").kind, UnitKind::Heading);
    assert_eq!(
      find("The lamp").text,
      "The lamp was <i1>old</i1>, the wick <b2>older</b2>, and the keeper<a3><sup4>1</sup4></a3> older still."
    );
    assert_eq!(find("She climbed").text, "She climbed<br1/> the hill <x2/> at dusk.<x3/>");
    assert_eq!(find("Fish").text, "Fish & chips\u{a0}— \u{201c}cheap\u{201d} &lt;tasty&gt; and wonderful.<x1/>");
    assert_eq!(find("Comment").text, "Comment <i1>inside</i1> the run.");
    for s in ["A quoted line", "First item", "Second item", "Loose words before", "a nested paragraph", "loose words after"] {
      assert_eq!(find(s).kind, UnitKind::Paragraph, "{s}");
    }
    assert_eq!(find("Grey stone").kind, UnitKind::Verse);
    assert_eq!(find("Cell text").kind, UnitKind::Caption);
    assert_eq!(find("A small drawing").kind, UnitKind::Caption);
    assert_eq!(find("never named").kind, UnitKind::Note);
    assert!(!p.units.iter().any(|u| u.text.contains("code stays") || u.text == "2024" || u.text.contains("* *")));
    // The long document is split at its h2 once the chapter has 40 units.
    let morning = find("Morning");
    assert_eq!(morning.kind, UnitKind::Heading);
    assert_eq!(p.chapters[morning.chapter as usize].title, "Morning");
    // Navigation and the title come last, in their own chapter.
    let toc: Vec<(&str, UnitKind)> = p.units.iter().filter(|u| u.chapter == 4).map(|u| (u.text.as_str(), u.kind)).collect();
    assert_eq!(
      toc,
      vec![
        ("Contents", UnitKind::Toc),
        ("Chapter One: The Hill", UnitKind::Toc),
        ("The Long Night", UnitKind::Toc),
        ("Notes", UnitKind::Toc),
        ("Start", UnitKind::Toc),
        ("The Lantern Keeper", UnitKind::Meta),
      ]
    );
    // Ids in order, chapters never go back.
    for (k, u) in p.units.iter().enumerate() {
      assert_eq!(u.id, k as u32);
      assert!(k == 0 || p.units[k - 1].chapter <= u.chapter);
    }
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
  }

  #[test]
  fn epub2_with_ncx() {
    let p = parse(&epub2()).unwrap();
    assert_eq!(p.authors, vec!["Tamsin Vey"]);
    assert_eq!(p.language.as_deref(), Some("en-GB"));
    let titles: Vec<&str> = p.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, vec!["The Harbour", "Inland", "Оглавление"]);
    let toc: Vec<&str> = p.units.iter().filter(|u| u.kind == UnitKind::Toc).map(|u| u.text.as_str()).collect();
    assert_eq!(toc, vec!["The Harbour", "Low Tide", "Inland"]);
    assert_eq!(p.units.last().unwrap().text, "Salt Roads");
    assert_eq!(p.units.last().unwrap().kind, UnitKind::Meta);
  }

  #[test]
  fn write_then_parse_gives_the_translations() {
    for book in [epub3(), epub2()] {
      let p = parse(&book).unwrap();
      let tr = translate_all(&p.units);
      let out = write(&book, &opts(&tr)).unwrap();
      let q = parse(&out.bytes).unwrap();
      assert_eq!(q.units.len(), p.units.len());
      for (a, b) in p.units.iter().zip(&q.units) {
        assert_eq!((a.id, a.kind, a.chapter), (b.id, b.kind, b.chapter));
        assert_eq!(b.text, tagged::collapse_space(&tr[&a.id]), "unit {}", a.id);
      }
      assert_eq!(q.language.as_deref(), Some("ru"));
      for (name, _, data) in entries(&out.bytes) {
        if name.ends_with("html") || name.ends_with(".opf") || name.ends_with(".ncx") {
          assert!(well_formed(std::str::from_utf8(&data).unwrap()), "{name}");
        }
      }
    }
  }

  #[test]
  fn no_translations_leave_every_entry_identical() {
    let book = epub3();
    let tr = HashMap::new();
    let out = write(&book, &opts(&tr)).unwrap();
    let (a, b) = (entries(&book), entries(&out.bytes));
    assert_eq!(a, b);
    // Raw copies: the same compressed bytes.
    let mut za = ZipArchive::new(Cursor::new(&book[..])).unwrap();
    let mut zb = ZipArchive::new(Cursor::new(&out.bytes[..])).unwrap();
    for i in 0..za.len() {
      let (fa, fb) = (za.by_index_raw(i).unwrap(), zb.by_index_raw(i).unwrap());
      assert_eq!((fa.crc32(), fa.compressed_size()), (fb.crc32(), fb.compressed_size()));
    }
  }

  #[test]
  fn partial_translation_changes_only_its_documents() {
    let book = epub3();
    let p = parse(&book).unwrap();
    let id = p.units.iter().find(|u| u.text.starts_with("The lamp")).unwrap().id;
    let tr = HashMap::from([(
      id,
      "Лампа была <i1>старой</i1>, фитиль <b2>старее</b2>, а смотритель<a3><sup4>1</sup4></a3> ещё старше.".to_string(),
    )]);
    let out = write(&book, &opts(&tr)).unwrap();
    let (a, b) = (entries(&book), entries(&out.bytes));
    assert_eq!(b[0].0, "mimetype");
    assert_eq!(b[0].1, CompressionMethod::Stored);
    let names_a: Vec<&String> = a.iter().map(|e| &e.0).collect();
    let names_b: Vec<&String> = b.iter().map(|e| &e.0).collect();
    assert_eq!(names_a, names_b);
    for (ea, eb) in a.iter().zip(&b) {
      let changes = ea.0 == "OEBPS/text/chapter 1.xhtml" || ea.0 == "OEBPS/content.opf";
      assert_eq!(ea.2 != eb.2, changes, "{}", ea.0);
      if !changes {
        assert_eq!(ea.1, eb.1, "{} keeps its compression", ea.0);
      }
    }
    let ch1 = entry(&out.bytes, "OEBPS/text/chapter 1.xhtml");
    assert!(ch1.contains(
      r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="ru" xml:lang="ru">"#
    ));
    assert!(ch1.contains(r#"<p class="first">Лампа была <i>старой</i>, фитиль <b>старее</b>, а смотритель<a epub:type="noteref" href="notes.xhtml#n1"><sup>1</sup></a> ещё старше.</p>"#));
    // Everything else in the document is as it was.
    let orig = entry(&book, "OEBPS/text/chapter 1.xhtml");
    let tail = orig.split("older still.</p>").nth(1).unwrap();
    assert!(ch1.ends_with(tail));
    let opf = entry(&out.bytes, "OEBPS/content.opf");
    assert!(opf.contains("<dc:language>ru</dc:language>") && opf.contains("urn:uuid:0000-test"));
  }

  #[test]
  fn broken_tags_still_give_well_formed_documents() {
    let book = epub3();
    let p = parse(&book).unwrap();
    let tr: HashMap<u32, String> =
      p.units.iter().map(|u| (u.id, "<i1>Сломано</b2> <x9/> & <br1/> </i1></i1> <a3>".to_string())).collect();
    let out = write(&book, &opts(&tr)).unwrap();
    for (name, _, data) in entries(&out.bytes) {
      if name.ends_with(".xhtml") || name.ends_with(".opf") {
        assert!(well_formed(std::str::from_utf8(&data).unwrap()), "{name}");
      }
    }
    // Images and note references the model lost come back.
    let ch1 = entry(&out.bytes, "OEBPS/text/chapter 1.xhtml");
    assert!(ch1.contains("<img src=\"../images/pic.png\" alt=\"hill\"/>"));
    assert!(ch1.contains("<sup>1</sup></a>"));
    assert_eq!(parse(&out.bytes).unwrap().units.len(), p.units.len());
  }

  #[test]
  fn drm_is_detected() {
    let enc = |alg: &str, uri: &str| {
      format!(
        r#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
  <enc:EncryptedData><enc:EncryptionMethod Algorithm="{alg}"/><enc:CipherData><enc:CipherReference URI="{uri}"/></enc:CipherData></enc:EncryptedData>
</encryption>"#
      )
    };
    let with = |xml: String, extra: Option<&str>| {
      let mut z = ZipArchive::new(Cursor::new(epub3())).unwrap();
      let mut w = ZipWriter::new(Cursor::new(Vec::new()));
      for i in 0..z.len() {
        w.raw_copy_file(z.by_index_raw(i).unwrap()).unwrap();
      }
      w.start_file("META-INF/encryption.xml", SimpleFileOptions::default()).unwrap();
      w.write_all(xml.as_bytes()).unwrap();
      if let Some(n) = extra {
        w.start_file(n, SimpleFileOptions::default()).unwrap();
        w.write_all(b"<rights/>").unwrap();
      }
      w.finish().unwrap().into_inner()
    };
    let locked =
      with(enc("http://www.w3.org/2001/04/xmlenc#aes128-cbc", "OEBPS/text/chapter%201.xhtml"), Some("META-INF/rights.xml"));
    let e = parse(&locked).unwrap_err();
    assert!(e.starts_with("Книга защищена DRM") && e.contains("Adobe"), "{e}");
    assert!(write(&locked, &opts(&HashMap::new())).is_err());
    let fonts = with(enc("http://www.idpf.org/2008/embedding", "OEBPS/fonts/a.otf"), None);
    assert!(parse(&fonts).is_ok());
  }

  #[test]
  fn legacy_encoding_is_written_as_utf8() {
    let page = "<?xml version=\"1.0\" encoding=\"windows-1251\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1251\"/></head><body><p>Старый текст книги.</p></body></html>";
    let (cp, _, _) = encoding_rs::WINDOWS_1251.encode(page);
    let opf = r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Т</dc:title><dc:language>ru</dc:language></metadata>
<manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    let book = make_zip(&[
      ("mimetype", b"application/epub+zip"),
      ("META-INF/container.xml", CONTAINER.as_bytes()),
      ("OEBPS/content.opf", opf.as_bytes()),
      ("OEBPS/a.xhtml", &cp),
    ]);
    let p = parse(&book).unwrap();
    assert_eq!(p.units[0].text, "Старый текст книги.");
    let tr = HashMap::from([(0, "Old text of the book.".to_string())]);
    let out = write(&book, &opts(&tr)).unwrap();
    let a = entry(&out.bytes, "OEBPS/a.xhtml");
    assert!(a.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"));
    assert!(a.contains("charset=utf-8") && a.contains("<p>Old text of the book.</p>"));
    assert_eq!(parse(&out.bytes).unwrap().units[0].text, "Old text of the book.");
  }

  #[test]
  fn paths_resolve() {
    assert_eq!(resolve("OEBPS/text", "../images/a%20b.png#x"), "OEBPS/images/a b.png");
    assert_eq!(resolve("", "/OPS/x.html"), "OPS/x.html");
    assert_eq!(resolve("a/b", "./c.html"), "a/b/c.html");
    assert_eq!(resolve("", "%é%4"), "%é%4");
    assert_eq!(resolve("", "%D0%9A%D0%BE%D1%82.xhtml"), "Кот.xhtml");
  }
}

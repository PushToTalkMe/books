//! EPUB 2 and 3. Units come from the spine's content documents in spine order, then from the navigation document,
//! the NCX labels and the OPF title (those three in a last chapter, "Оглавление").
//!
//! Writing rebuilds the archive in the original entry order: "mimetype" first and stored, untouched entries copied
//! raw (the same compressed bytes), changed documents deflated. A changed document is the original text with the
//! translated units replaced and its language attributes set; nothing else in it moves.
//!
//! Scans packed into EPUB (pages as pictures, next to no text) are recognized by `scan_info`; `page_images` gives
//! their page pictures for recognition, and `write_text_book` makes a new reflowable text EPUB from the result.

use super::scan::{PageImage, ScanKind, ScanSource, TextBook};
use super::tagged::{self, Token};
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
  /// Pages are pictures with next to no text (see `scan_info`).
  scanned: bool,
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

/// What every reader of an EPUB starts with: the archive, the package document, its manifest and reading order.
struct Package<'a> {
  zip: Archive<'a>,
  names: Names,
  opf: File,
  manifest: Vec<Item>,
  /// The spine's content documents in reading order (the navigation document left out), all in the archive.
  content: Vec<String>,
  /// Paths of the navigation document and the NCX, when the archive has them.
  nav: Option<String>,
  ncx: Option<String>,
  warnings: Vec<String>,
}

fn open(bytes: &[u8]) -> Result<Package<'_>, String> {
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
  let (content, nav, ncx) = {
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
    let present = |it: Option<&Item>| it.filter(|n| names.exact.contains(&n.path)).map(|n| n.path.clone());
    (content, present(nav_item), present(ncx_item))
  };

  check_drm(&mut zip, &names, &content)?;
  Ok(Package { zip, names, opf, manifest, content, nav, ncx, warnings })
}

fn load(bytes: &[u8]) -> Result<Book, String> {
  let Package { mut zip, names, opf, content, nav, ncx, mut warnings, .. } = open(bytes)?;
  let od = &opf.doc;

  // Metadata ("und" is the code for "language not known").
  let meta = od.find(0, "metadata").unwrap_or(0);
  let title = od.find(meta, "title").map(|t| od.text(t)).filter(|t| !t.is_empty());
  let language = od.find(meta, "language").map(|l| od.text(l)).filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("und"));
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
  let nav = match nav {
    Some(path) => Some(load_file(&mut zip, &path, Part::Nav)?),
    None => None,
  };
  let ncx = match ncx {
    Some(path) => Some(load_file(&mut zip, &path, Part::Ncx)?),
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
  // A scan packed into EPUB (pages as pictures, next to no text): its pages are recognized before translation.
  let words: usize = units
    .iter()
    .filter(|u| !matches!(u.kind, UnitKind::Toc | UnitKind::Meta))
    .map(|u| tagged::plain(&u.text).split_whitespace().count())
    .sum();
  let scanned = pictures >= 20 && words < pictures * 15;
  if scanned {
    warnings.push("Эта книга — скан: страницы в ней — картинки. Перед переводом их текст будет распознан".into());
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
  Ok(Book { files, units, chapters, title, authors, language, warnings, scanned })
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
  } else if named(&["figcaption", "caption", "td", "th", "dt"]) || marked(&["caption"]) {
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

// ---------------------------------------------------------------------------------------------------------------
// Scans: EPUBs whose pages are pictures

/// A picture whose shorter side is under this many pixels is a decoration (an ornament, a rule), not a page.
const MIN_PAGE_SIDE: u32 = 200;

/// An EPUB whose pages are pictures with next to no text (the rule behind `load`'s warning); `None` for a book with
/// real text, or when no picture is big enough to be a page.
pub fn scan_info(bytes: &[u8]) -> Option<ScanSource> {
  let b = load(bytes).ok()?;
  if !b.scanned {
    return None;
  }
  let pages = page_images(bytes).ok()?.len() as u32;
  (pages > 0).then_some(ScanSource {
    kind: ScanKind::EpubImages,
    pages,
    title: b.title,
    authors: b.authors,
    language: b.language,
  })
}

/// The page pictures in reading order: `<img>` and SVG `<image>` of the spine's documents in document order, each
/// picture once; decorations (shorter side under 200 px) and pictures that cannot be read are left out. Bytes as
/// stored (PNG, JPEG, GIF, WebP, TIFF, BMP).
pub fn page_images(bytes: &[u8]) -> Result<Vec<PageImage>, String> {
  Ok(walk_pages(bytes, false)?.pages)
}

/// The book's own text in a picture EPUB — what a reader sees besides the page pictures (a page set as text, a
/// notice) — as units (kinds and tagged text as `parse` gives them; ids 0, 1, 2…, chapter 0), grouped by where it
/// stands: before the page picture with this index in `page_images` order (its length: after the last one).
/// Left out: the navigation document, the NCX and the metadata, cover pages, hidden text, and labels and captions
/// of the page pictures themselves.
pub fn scan_text(bytes: &[u8]) -> Result<Vec<(u32, Vec<Unit>)>, String> {
  let mut out: Vec<(u32, Vec<Unit>)> = Vec::new();
  for (at, unit) in walk_pages(bytes, true)?.text {
    match out.last_mut() {
      Some((k, units)) if *k == at => units.push(unit),
      _ => out.push((at, vec![unit])),
    }
  }
  Ok(out)
}

/// A cover page with more words than this is a page of the book after all: its text is kept.
const COVER_PAGE_WORDS: usize = 40;

/// What `walk_pages` finds: the page pictures, and units of text, each with the number of page pictures before it.
struct Walk {
  pages: Vec<PageImage>,
  text: Vec<(u32, Unit)>,
}

/// The page pictures of an EPUB and (with `with_text`) the text a reader sees around them. One walk for both, so the
/// numbers always match `page_images`.
fn walk_pages(bytes: &[u8], with_text: bool) -> Result<Walk, String> {
  let mut pkg = open(bytes)?;
  let cover = cover_item(&pkg).map(|it| it.path.clone());
  let guide_covers: HashSet<String> = {
    let od = &pkg.opf.doc;
    let dir = dir_of(&pkg.opf.name);
    od.find_all(0, "reference")
      .into_iter()
      .filter(|&r| od.attr(r, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("cover")))
      .filter_map(|r| od.attr(r, "href").and_then(|h| pkg.names.find(&resolve(dir, &h))))
      .collect()
  };
  let mut seen = HashSet::new();
  let mut pages = Vec::new();
  let mut text = Vec::new();
  for path in &pkg.content {
    let f = load_file(&mut pkg.zip, path, Part::Content)?;
    let doc = &f.doc;
    let links = picture_refs(doc, dir_of(path), &pkg.names);
    let first_page = pages.len();
    // This document's page pictures (their nodes, in document order).
    let mut here: Vec<usize> = Vec::new();
    for (node, name) in &links {
      if !seen.insert(name.clone()) {
        continue;
      }
      let Ok(data) = read_entry(&mut pkg.zip, name) else { continue };
      let Some((format, width, height)) = image_header(&data) else { continue };
      if width.min(height) >= MIN_PAGE_SIDE {
        pages.push(PageImage { bytes: data, mime: format.to_mime_type().to_string(), width, height });
        here.push(*node);
      }
    }
    if !with_text {
      continue;
    }
    let mut units: Vec<(u32, Unit)> = Vec::new();
    for p in xml::segment(doc, &xhtml_role) {
      if hidden(doc, p.container) || labels_page(doc, &p, &here) {
        continue;
      }
      let at = first_text(doc, &p);
      let before = here.partition_point(|&n| doc.nodes[n].start < at);
      let unit = Unit { id: 0, chapter: 0, kind: xhtml_kind(doc, p.container), text: p.text };
      units.push(((first_page + before) as u32, unit));
    }
    // A page that only presents the cover: its few words ("Cover", the title again) are not the book.
    let cover_page = guide_covers.contains(path)
      || cover.as_deref() == Some(path.as_str())
      || (0..doc.nodes.len()).any(|i| {
        (doc.is(i, "body") || doc.is(i, "section"))
          && doc.attr(i, "type").is_some_and(|t| t.split_whitespace().any(|w| w == "cover"))
      })
      || (!links.is_empty() && links.iter().all(|(_, n)| cover.as_ref() == Some(n)));
    let words: usize = units.iter().map(|(_, u)| tagged::plain(&u.text).split_whitespace().count()).sum();
    if !(cover_page && words <= COVER_PAGE_WORDS) {
      text.extend(units);
    }
  }
  for (k, (_, u)) in text.iter_mut().enumerate() {
    u.id = k as u32;
  }
  Ok(Walk { pages, text })
}

/// Where a unit's text begins (its start, or the first text after the markup it starts with).
fn first_text(doc: &Doc, p: &Piece) -> usize {
  if !doc.src[p.start..].starts_with('<') {
    return p.start;
  }
  let from = doc.nodes.partition_point(|n| n.start < p.start);
  (from..doc.nodes.len())
    .take_while(|&i| doc.nodes[i].start < p.end)
    .find(|&i| doc.nodes[i].kind == xml::Kind::Text && !doc.raw(i).trim().is_empty())
    .map_or(p.start, |i| doc.nodes[i].start)
}

/// Whether an element (or one around it) is not shown: `hidden`, `aria-hidden`, `display: none`, the usual classes.
fn hidden(doc: &Doc, el: usize) -> bool {
  std::iter::once(el).chain(doc.ancestors(el)).filter(|&e| e != 0).any(|e| {
    let style: String = doc.attr(e, "style").unwrap_or_default().to_ascii_lowercase().split_whitespace().collect();
    doc.has_attr(e, "hidden")
      || doc.attr(e, "aria-hidden").is_some_and(|v| v.trim() == "true")
      || style.contains("display:none")
      || style.contains("visibility:hidden")
      || doc.attr(e, "class").is_some_and(|c| {
        c.split_whitespace().any(|w| {
          matches!(w.to_ascii_lowercase().as_str(), "hidden" | "invisible" | "sr-only" | "visually-hidden" | "visuallyhidden")
        })
      })
  })
}

/// Text that only labels page pictures (`pages`: their nodes): a short run around a page picture ("Page 12"), a
/// caption of a figure (or block) holding one, a short text marked as a page number.
fn labels_page(doc: &Doc, p: &Piece, pages: &[usize]) -> bool {
  let holds = |a: usize, b: usize| pages.iter().any(|&n| (a..b).contains(&doc.nodes[n].start));
  let short = tagged::plain(&p.text).split_whitespace().count() <= 4;
  if short && holds(p.start, p.end) {
    return true;
  }
  let chain: Vec<usize> = std::iter::once(p.container).chain(doc.ancestors(p.container)).filter(|&e| e != 0).collect();
  if short && chain.iter().any(|&e| page_number_marked(doc, e)) {
    return true;
  }
  if !pages.is_empty() && xhtml_kind(doc, p.container) == UnitKind::Caption {
    let figure = chain.iter().copied().find(|&e| doc.is(e, "figure")).or_else(|| chain.get(1).copied());
    if let Some(f) = figure {
      return holds(doc.nodes[f].start, doc.nodes[f].end);
    }
  }
  false
}

/// Whether an element is marked (class, epub:type, role) as a page number or page break — not a mere page wrapper.
fn page_number_marked(doc: &Doc, e: usize) -> bool {
  ["class", "type", "role"].iter().filter_map(|a| doc.attr(e, a)).any(|v| {
    v.split_whitespace().any(|t| {
      let t: String = t.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
      t.starts_with("pagenum") || matches!(t.as_str(), "pageno" | "pagebreak" | "pagelabel" | "folio" | "docpagebreak")
    })
  })
}

/// Archive paths of the pictures a document shows (`<img src>`, SVG `<image href>`) with their nodes, in document
/// order.
fn picture_refs(doc: &Doc, dir: &str, names: &Names) -> Vec<(usize, String)> {
  (0..doc.nodes.len())
    .filter_map(|i| {
      let link = if doc.is(i, "img") {
        doc.attr(i, "src")
      } else if doc.is(i, "image") {
        doc.attr(i, "href")
      } else {
        None
      };
      link.and_then(|l| names.find(&resolve(dir, &l))).map(|path| (i, path))
    })
    .collect()
}

/// The manifest item of the cover: marked "cover-image" (EPUB 3), or named by `<meta name="cover">` (EPUB 2; by id or,
/// in some books, by path — sometimes a page that shows the picture).
fn cover_item<'p>(pkg: &'p Package<'_>) -> Option<&'p Item> {
  let od = &pkg.opf.doc;
  let named = od
    .find_all(0, "meta")
    .into_iter()
    .find(|&m| od.attr(m, "name").is_some_and(|n| n.trim().eq_ignore_ascii_case("cover")))
    .and_then(|m| od.attr(m, "content"))
    .map(|c| c.trim().to_string())
    .filter(|c| !c.is_empty());
  pkg.manifest.iter().find(|it| it.props.split_whitespace().any(|p| p == "cover-image")).or_else(|| {
    let id = named.as_deref()?;
    pkg.manifest.iter().find(|it| it.id == id).or_else(|| pkg.manifest.iter().find(|it| it.path.ends_with(id)))
  })
}

/// The format and size of a picture, from its header (PNG, JPEG, GIF, WebP, TIFF, BMP).
fn image_header(data: &[u8]) -> Option<(image::ImageFormat, u32, u32)> {
  let reader = image::ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?;
  let format = reader.format()?;
  let (w, h) = reader.into_dimensions().ok()?;
  Some((format, w, h))
}

/// The media type of picture bytes: by their signature, else as declared.
fn picture_mime(data: &[u8], declared: &str) -> String {
  match image::guess_format(data) {
    Ok(f) => f.to_mime_type().to_string(),
    Err(_) => match declared.trim().to_ascii_lowercase().as_str() {
      "image/jpg" => "image/jpeg".to_string(),
      d => d.to_string(),
    },
  }
}

/// File extension of the picture types an EPUB may hold (its core media types); `None` for the others.
fn picture_ext(mime: &str) -> Option<&'static str> {
  match mime {
    "image/jpeg" => Some("jpg"),
    "image/png" => Some("png"),
    "image/gif" => Some("gif"),
    "image/webp" => Some("webp"),
    "image/svg+xml" => Some("svg"),
    _ => None,
  }
}

/// A picture file of the new book.
struct Media {
  /// Path under OEBPS/.
  href: String,
  mime: String,
  data: Vec<u8>,
  /// Width and height, when the header could be read.
  size: Option<(u32, u32)>,
}

/// What a chapter of the new book is made of, in reading order.
enum Block {
  Heading(u8, String),
  Para(String),
  Verse(String),
  Caption(String),
  /// A picture (index into the media) and the caption right after it.
  Figure(usize, Option<String>),
  /// Where the printed table of contents was: the book's own contents with links to its chapters.
  Contents,
}

/// The source EPUB's cover picture: the manifest item marked "cover-image" (EPUB 3) or the one `<meta name="cover">`
/// names (EPUB 2; when that is a page, the picture on it). `Ok(None)` when the source declares no cover, `Err` (a
/// warning for the user) when the declared one cannot be used.
fn source_cover(source: &[u8]) -> Result<Option<Media>, String> {
  let fail = |why: &str| format!("Обложку исходной книги взять не удалось ({why}) — у новой книги её нет");
  let mut pkg = open(source).map_err(|e| fail(&e))?;
  let Some((mut path, declared)) = cover_item(&pkg).map(|it| (it.path.clone(), it.media.clone())) else { return Ok(None) };
  let page = declared.contains("html");
  if page {
    // The cover is a page: its first picture.
    let f = load_file(&mut pkg.zip, &path, Part::Content).map_err(|e| fail(&e))?;
    path = picture_refs(&f.doc, dir_of(&path), &pkg.names)
      .into_iter()
      .next()
      .map(|(_, p)| p)
      .ok_or_else(|| fail("на странице обложки нет картинки"))?;
  }
  let data = read_entry(&mut pkg.zip, &path).map_err(|e| fail(&e))?;
  let (data, mime, ext) = epub_picture(data, if page { "" } else { &declared }).map_err(|e| fail(&e))?;
  let size = image_header(&data).map(|(_, w, h)| (w, h));
  Ok(Some(Media { href: format!("images/cover.{ext}"), mime, data, size }))
}

/// Picture bytes as an EPUB may hold them: as they are when their type is one of its core media types, else converted
/// to PNG (TIFF, BMP) when they can be read. `Err`: why not, for a warning.
fn epub_picture(data: Vec<u8>, declared: &str) -> Result<(Vec<u8>, String, &'static str), String> {
  if data.is_empty() {
    return Err("нет данных".into());
  }
  let mime = picture_mime(&data, declared);
  if let Some(ext) = picture_ext(&mime) {
    return Ok((data, mime, ext));
  }
  let unsupported = || format!("формат «{mime}» не поддерживается в EPUB");
  let img = image::load_from_memory(&data).map_err(|_| unsupported())?;
  let mut png = Cursor::new(Vec::new());
  img.write_to(&mut png, image::ImageFormat::Png).map_err(|_| unsupported())?;
  Ok((png.into_inner(), "image/png".into(), "png"))
}

/// Tagged text as XHTML: formatting tags become elements (`f` a span), line breaks `<br/>`; links lose their tag
/// (their targets are gone) and kept-whole elements (`x`) are dropped. Everything else is escaped text.
fn inline_html(text: &str) -> String {
  let mut out = String::with_capacity(text.len() + 16);
  let mut open: Vec<(u32, &'static str)> = Vec::new();
  for t in tagged::tokenize(text) {
    match t {
      Token::Text(s) => out.push_str(&xml::escape_text(&xml::decode_entities(&s, &mut Vec::new()), &[])),
      Token::Open(name, n) => {
        let el = match name.as_str() {
          "i" => Some("i"),
          "b" => Some("b"),
          "u" => Some("u"),
          "s" => Some("s"),
          "sup" => Some("sup"),
          "sub" => Some("sub"),
          "f" => Some("span"),
          _ => None,
        };
        if let Some(el) = el {
          out.push_str(&format!("<{el}>"));
          open.push((n, el));
        }
      }
      Token::Close(_, n) => {
        // Only the innermost open element closes; anything else was never opened here (or is a stray).
        if open.last().is_some_and(|o| o.0 == n) {
          let (_, el) = open.pop().unwrap_or((0, "span"));
          out.push_str(&format!("</{el}>"));
        }
      }
      Token::Empty(name, _) => {
        if name == "br" {
          out.push_str("<br/>");
        }
      }
    }
  }
  while let Some((_, el)) = open.pop() {
    out.push_str(&format!("</{el}>"));
  }
  out
}

/// Text for XML content and double-quoted attribute values.
fn esc(s: &str) -> String {
  xml::escape_text(s, &[]).replace('"', "&quot;")
}

/// The heading of a chapter's notes, in the book's language (none for languages not listed).
fn notes_title(lang: &str) -> Option<&'static str> {
  let primary = lang.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
  Some(match primary.as_str() {
    "ru" => "Примечания",
    "uk" => "Примітки",
    "be" => "Заўвагі",
    "bg" => "Бележки",
    "sr" => "Напомене",
    "en" | "fr" => "Notes",
    "de" => "Anmerkungen",
    "es" | "pt" => "Notas",
    "it" => "Note",
    "pl" => "Przypisy",
    "cs" | "sk" => "Poznámky",
    "nl" => "Noten",
    "sv" | "da" | "nb" | "nn" | "no" => "Noter",
    "fi" => "Huomautukset",
    "hu" => "Jegyzetek",
    "tr" => "Notlar",
    "zh" => "注释",
    "ja" => "注",
    _ => return None,
  })
}

/// An XHTML page of the new book.
fn xhtml_page(lang: &str, title: &str, body_attrs: &str, body: &str) -> String {
  format!(
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" \
     xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{l}\" lang=\"{l}\">\n<head>\n<meta charset=\"utf-8\"/>\n\
     <title>{t}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n<body{body_attrs}>\n{body}</body>\n</html>\n",
    l = esc(lang),
    t = esc(title)
  )
}

/// The heading of a contents page in the book's language.
fn contents_default(lang: &str) -> &'static str {
  match lang.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase().as_str() {
    "ru" => "Содержание",
    "uk" => "Зміст",
    "be" => "Змест",
    "bg" => "Съдържание",
    "sr" => "Садржај",
    "de" => "Inhalt",
    "fr" => "Table des matières",
    "es" => "Índice",
    "pt" => "Sumário",
    "it" => "Indice",
    "pl" => "Spis treści",
    "cs" | "sk" => "Obsah",
    "nl" => "Inhoud",
    "sv" => "Innehåll",
    "da" => "Indhold",
    "nb" | "nn" | "no" => "Innhold",
    "fi" => "Sisällys",
    "hu" => "Tartalom",
    "tr" => "İçindekiler",
    "zh" => "目录",
    "ja" => "目次",
    _ => "Contents",
  }
}

fn chapter_body(blocks: &[Block], notes: &[String], media: &[Media], lang: &str, contents: &str) -> String {
  let mut out = String::new();
  let mut poem = false;
  for b in blocks {
    let verse = matches!(b, Block::Verse(_));
    if verse != poem {
      out.push_str(if verse { "<div class=\"poem\">\n" } else { "</div>\n" });
      poem = verse;
    }
    match b {
      Block::Heading(level, h) => out.push_str(&format!("<h{level}>{h}</h{level}>\n")),
      Block::Para(h) => out.push_str(&format!("<p>{h}</p>\n")),
      Block::Verse(h) => out.push_str(&format!("<p class=\"verse\">{h}</p>\n")),
      Block::Caption(h) => out.push_str(&format!("<p class=\"caption\">{h}</p>\n")),
      Block::Figure(m, caption) => {
        out.push_str(&format!("<div class=\"figure\"><img src=\"{}\" alt=\"\"/>", esc(&media[*m].href)));
        if let Some(c) = caption {
          out.push_str(&format!("<p class=\"caption\">{c}</p>"));
        }
        out.push_str("</div>\n");
      }
      Block::Contents => out.push_str(contents),
    }
  }
  if poem {
    out.push_str("</div>\n");
  }
  if !notes.is_empty() {
    out.push_str("<section class=\"notes\" epub:type=\"endnotes\" role=\"doc-endnotes\">\n");
    if let Some(t) = notes_title(lang) {
      out.push_str(&format!("<h2>{t}</h2>\n"));
    }
    for n in notes {
      out.push_str(&format!("<p class=\"note\">{n}</p>\n"));
    }
    out.push_str("</section>\n");
  }
  out
}

/// A chapter's name in the table of contents. A title that was made from the chapter's opening headings (as
/// `scan::build_units` makes them) is made again from those headings as written in the new book, so it is
/// translated too; any other title is used as given.
fn chapter_label(given: &str, units: &[&Unit], written: &dyn Fn(&Unit) -> String) -> String {
  let norm = |s: &str| tagged::collapse_space(&tagged::plain(s)).trim().to_string();
  let join = |a: &str, b: &str| format!("{}. {}", a.trim_end_matches('.'), b);
  let heads: Vec<&Unit> = units
    .iter()
    .copied()
    .filter(|u| !matches!(u.kind, UnitKind::Header | UnitKind::Toc | UnitKind::Meta | UnitKind::Note))
    .take_while(|u| u.kind == UnitKind::Heading)
    .take(2)
    .collect();
  let orig: Vec<String> = heads.iter().map(|u| norm(&u.text)).collect();
  let new: Vec<String> = heads.iter().map(|u| norm(&written(u))).collect();
  let given = tagged::collapse_space(given).trim().to_string();
  if heads.len() == 2 && given == join(&orig[0], &orig[1]) {
    join(&new[0], &new[1])
  } else if !heads.is_empty() && given == orig[0] {
    new[0].clone()
  } else if given.is_empty() {
    new.first().cloned().unwrap_or_default()
  } else {
    given
  }
}

const BOOK_CSS: &str = r#"@charset "utf-8";

body {
  font-family: serif;
  line-height: 1.45;
  margin: 0 4%;
  text-align: justify;
  -webkit-hyphens: auto;
  -epub-hyphens: auto;
  hyphens: auto;
  orphans: 2;
  widows: 2;
}

p {
  margin: 0;
  text-indent: 1.5em;
}

h1, h2 {
  font-weight: bold;
  line-height: 1.25;
  text-align: center;
  text-indent: 0;
  -webkit-hyphens: none;
  -epub-hyphens: none;
  hyphens: none;
  page-break-after: avoid;
  break-after: avoid;
}

h1 { font-size: 1.6em; margin: 2em 0 1.2em; }
h2 { font-size: 1.25em; margin: 1.5em 0 0.8em; }

h1 + p, h2 + p, div.figure + p, div.poem + p, p.caption + p { text-indent: 0; }

div.poem { margin: 1em 0 1em 2em; text-align: left; }
p.verse { text-align: left; text-indent: -1em; padding-left: 1em; }

div.figure {
  margin: 1em 0;
  text-align: center;
  text-indent: 0;
  page-break-inside: avoid;
  break-inside: avoid;
}
img { max-width: 100%; height: auto; }
p.caption { margin: 0.4em 0 1em; text-align: center; text-indent: 0; font-size: 0.9em; font-style: italic; }

section.notes {
  margin-top: 2.5em;
  padding-top: 0.6em;
  border-top: 1px solid #999;
  font-size: 0.88em;
  line-height: 1.35;
}
section.notes h2 { font-size: 1em; text-align: left; margin: 0 0 0.6em; }
p.note { text-align: left; text-indent: 0; margin: 0 0 0.5em; }

body.cover, div.cover { margin: 0; padding: 0; text-align: center; }
div.cover svg, div.cover img { max-width: 100%; max-height: 100%; }

div.contents { margin: 1em 0 2em; }
p.toc-entry { text-align: left; text-indent: -1em; padding-left: 1em; margin: 0 0 0.45em; }
p.toc-entry a { text-decoration: none; color: inherit; }
"#;

/// A random (version 4) UUID.
fn new_uuid() -> String {
  use std::hash::{BuildHasher, Hasher};
  let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
  let mut b = [0u8; 16];
  for (k, chunk) in b.chunks_mut(8).enumerate() {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(nanos);
    h.write_usize(k);
    chunk.copy_from_slice(&h.finish().to_le_bytes());
  }
  b[6] = (b[6] & 0x0f) | 0x40;
  b[8] = (b[8] & 0x3f) | 0x80;
  let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
  format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

/// Year, month, day of a day counted from 1970-01-01 (H. Hinnant's civil_from_days).
fn civil(days: i64) -> (i64, u32, u32) {
  let z = days + 719_468;
  let era = z.div_euclid(146_097);
  let doe = z.rem_euclid(146_097);
  let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
  let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
  let mp = (5 * doy + 2) / 153;
  let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
  let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
  (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Now, UTC, as dcterms:modified wants it: "2026-10-27T09:41:00Z".
fn utc_now() -> String {
  let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
  let (y, m, d) = civil((secs / 86_400) as i64);
  let t = secs % 86_400;
  format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", t / 3600, t % 3600 / 60, t % 60)
}

/// A new, reflowable text EPUB 3 (with an NCX for EPUB 2 readers) from a recognized scan: the units (translated
/// where there is a translation) in chapters, the kept illustrations, the source EPUB's cover.
pub fn write_text_book(source: &[u8], book: &TextBook) -> Result<Written, String> {
  use std::hash::{Hash, Hasher};
  let mut warnings = Vec::new();
  let lang = Some(book.language.trim()).filter(|l| !l.is_empty()).unwrap_or("und").to_string();
  let title = Some(book.title.trim()).filter(|t| !t.is_empty()).unwrap_or("Без названия").to_string();
  let cover = source_cover(source).unwrap_or_else(|w| {
    warnings.push(w);
    None
  });

  // Pictures: each distinct one stored once (TIFF, BMP as PNG); those the cover already shows are left out.
  let mut media: Vec<Media> = Vec::new();
  // Hash of a picture's bytes → (the picture, its media) for those stored.
  let mut by_hash: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();
  let mut placed: Vec<Option<usize>> = Vec::with_capacity(book.pictures.len());
  for (k, p) in book.pictures.iter().enumerate() {
    if !p.bytes.is_empty() && cover.as_ref().is_some_and(|c| c.data == p.bytes) {
      placed.push(None);
      continue;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.bytes.hash(&mut h);
    let key = h.finish();
    if let Some(&(_, m)) = by_hash.get(&key).and_then(|v| v.iter().find(|&&(k0, _)| book.pictures[k0].bytes == p.bytes)) {
      placed.push(Some(m));
      continue;
    }
    let (data, mime, ext) = match epub_picture(p.bytes.clone(), &p.mime) {
      Ok(x) => x,
      Err(why) => {
        warnings.push(format!("Иллюстрация {} пропущена: {why}", k + 1));
        placed.push(None);
        continue;
      }
    };
    by_hash.entry(key).or_default().push((k, media.len()));
    placed.push(Some(media.len()));
    media.push(Media {
      href: format!("images/picture-{:03}.{ext}", media.len() + 1),
      mime,
      data,
      size: (p.width > 0 && p.height > 0).then_some((p.width, p.height)),
    });
  }

  // Where pictures go: after their unit, at the start of their chapter, or (unit not found) at its end.
  let nch = book.chapters.len().max(1);
  let known: HashSet<u32> = book.units.iter().map(|u| u.id).collect();
  let mut at_start: Vec<Vec<usize>> = vec![Vec::new(); nch];
  let mut at_end: Vec<Vec<usize>> = vec![Vec::new(); nch];
  let mut after: HashMap<u32, Vec<usize>> = HashMap::new();
  for (k, p) in book.pictures.iter().enumerate() {
    let Some(m) = placed[k] else { continue };
    let ch = (p.chapter as usize).min(nch - 1);
    match p.after_unit {
      None => at_start[ch].push(m),
      Some(u) if known.contains(&u) => after.entry(u).or_default().push(m),
      Some(_) => {
        at_end[ch].push(m);
        warnings.push(format!("Иллюстрация {}: её место в тексте не найдено — она поставлена в конец главы", k + 1));
      }
    }
  }
  let mut per_chapter: Vec<Vec<&Unit>> = vec![Vec::new(); nch];
  let mut lost_chapter = 0;
  for u in book.units {
    if u.chapter as usize >= nch {
      lost_chapter += 1;
    }
    per_chapter[(u.chapter as usize).min(nch - 1)].push(u);
  }
  if lost_chapter > 0 {
    warnings.push(format!("Фрагменты без главы ({lost_chapter}) поставлены в последнюю главу"));
  }

  // The chapters' pages.
  let written = |u: &Unit| -> String {
    let chosen = xml::translation(book.translations, u.id).unwrap_or(&u.text);
    tagged::collapse_space(tagged::repair(&u.text, chosen).trim())
  };
  // (label, blocks, notes) of each page; the bodies are made once every page's label is known (a contents page
  // links to all of them).
  let mut drafts: Vec<(String, Vec<Block>, Vec<String>)> = Vec::new();
  // The translated heading of the printed table of contents, when the book had one.
  let mut contents_heading: Option<String> = None;
  for c in 0..nch {
    let mut blocks: Vec<Block> = at_start[c].iter().map(|&m| Block::Figure(m, None)).collect();
    let mut notes = Vec::new();
    let mut headings = 0;
    for u in &per_chapter[c] {
      if u.kind == UnitKind::Toc {
        // The printed contents' entries are not kept (their page numbers mean nothing here): the book's own linked
        // contents stand in their place, under the translated heading.
        if !blocks.iter().any(|b| matches!(b, Block::Contents)) {
          blocks.push(Block::Contents);
        }
        if contents_heading.is_none() && super::scan::contents_title(&u.text) {
          contents_heading = Some(tagged::plain(&written(u)).trim().to_string()).filter(|t| !t.is_empty());
        }
        continue;
      }
      let html = inline_html(&written(u));
      match u.kind {
        UnitKind::Heading => {
          headings += 1;
          blocks.push(Block::Heading(if headings == 1 { 1 } else { 2 }, html));
        }
        UnitKind::Paragraph => blocks.push(Block::Para(html)),
        UnitKind::Verse => blocks.push(Block::Verse(html)),
        UnitKind::Caption => {
          if let Some(Block::Figure(_, caption)) = blocks.last_mut()
            && caption.is_none()
          {
            *caption = Some(html);
          } else {
            blocks.push(Block::Caption(html));
          }
        }
        UnitKind::Note => notes.push(html),
        // Running heads and metadata are not part of the text.
        UnitKind::Header | UnitKind::Toc | UnitKind::Meta => {}
      }
      if let Some(ms) = after.get(&u.id) {
        blocks.extend(ms.iter().map(|&m| Block::Figure(m, None)));
      }
    }
    blocks.extend(at_end[c].iter().map(|&m| Block::Figure(m, None)));
    if blocks.is_empty() && notes.is_empty() {
      continue;
    }
    let only_contents = notes.is_empty() && blocks.iter().all(|b| matches!(b, Block::Contents));
    let given = book.chapters.get(c).map_or("", |ch| ch.title.as_str());
    let mut label = if only_contents { String::new() } else { chapter_label(given, &per_chapter[c], &written) };
    if only_contents {
      label = contents_heading.clone().unwrap_or_else(|| contents_default(&lang).to_string());
    }
    if label.is_empty() {
      label = (drafts.len() + 1).to_string();
    }
    drafts.push((label, blocks, notes));
  }
  let file = |k: usize| format!("chapter-{:03}.xhtml", k + 1);
  let contents_title = contents_heading.unwrap_or_else(|| contents_default(&lang).to_string());
  let is_contents = |blocks: &[Block], notes: &[String]| notes.is_empty() && !blocks.is_empty() && blocks.iter().all(|b| matches!(b, Block::Contents));
  // The page that holds the contents (for Kindle's "Go to → Contents") and the first page of the text.
  let contents_page = drafts.iter().position(|(_, b, _)| b.iter().any(|x| matches!(x, Block::Contents)));
  let body_start = drafts.iter().position(|(_, b, n)| !is_contents(b, n)).unwrap_or(0);
  let contents_html = {
    let entries: String = drafts
      .iter()
      .enumerate()
      .filter(|(_, (_, b, n))| !is_contents(b, n))
      .map(|(k, (label, _, _))| format!("<p class=\"toc-entry\"><a href=\"{}\">{}</a></p>\n", file(k), esc(label)))
      .collect();
    format!("<div class=\"contents\">\n<h2 class=\"contents-title\">{}</h2>\n{entries}</div>\n", esc(&contents_title))
  };
  let mut pages: Vec<(String, String)> =
    drafts.iter().map(|(label, blocks, notes)| (label.clone(), chapter_body(blocks, notes, &media, &lang, &contents_html))).collect();
  if pages.is_empty() {
    pages.push((title.clone(), format!("<h1>{}</h1>\n", esc(&title))));
  }

  // The package.
  let uid = format!("urn:uuid:{}", new_uuid());
  let mut manifest = String::new();
  let mut spine = String::new();
  manifest.push_str("    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n");
  manifest.push_str("    <item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n");
  manifest.push_str("    <item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n");
  let mut cover_page = None;
  if let Some(c) = &cover {
    manifest.push_str(&format!(
      "    <item id=\"cover-image\" href=\"{}\" media-type=\"{}\" properties=\"cover-image\"/>\n",
      esc(&c.href),
      esc(&c.mime)
    ));
    // A page that shows the cover whole: scaled by SVG when its size is known.
    let (props, body) = match c.size {
      Some((w, h)) => (
        " properties=\"svg\"",
        format!(
          "<div class=\"cover\"><svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
           version=\"1.1\" width=\"100%\" height=\"100%\" viewBox=\"0 0 {w} {h}\" preserveAspectRatio=\"xMidYMid meet\">\
           <image width=\"{w}\" height=\"{h}\" xlink:href=\"{}\"/></svg></div>\n",
          esc(&c.href)
        ),
      ),
      None => ("", format!("<div class=\"cover\"><img src=\"{}\" alt=\"{}\"/></div>\n", esc(&c.href), esc(&title))),
    };
    manifest.push_str(&format!("    <item id=\"cover\" href=\"cover.xhtml\" media-type=\"application/xhtml+xml\"{props}/>\n"));
    spine.push_str("    <itemref idref=\"cover\"/>\n");
    cover_page = Some(xhtml_page(&lang, &title, " class=\"cover\" epub:type=\"cover\"", &body));
  }
  for k in 0..pages.len() {
    manifest.push_str(&format!(
      "    <item id=\"chapter-{:03}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>\n",
      k + 1,
      file(k)
    ));
    spine.push_str(&format!("    <itemref idref=\"chapter-{:03}\"/>\n", k + 1));
  }
  for (k, m) in media.iter().enumerate() {
    manifest.push_str(&format!(
      "    <item id=\"picture-{:03}\" href=\"{}\" media-type=\"{}\"/>\n",
      k + 1,
      esc(&m.href),
      esc(&m.mime)
    ));
  }
  let mut meta = format!("    <dc:identifier id=\"bookid\">{uid}</dc:identifier>\n    <dc:title>{}</dc:title>\n", esc(&title));
  for (k, a) in book.authors.iter().map(|a| a.trim()).filter(|a| !a.is_empty()).enumerate() {
    meta.push_str(&format!(
      "    <dc:creator id=\"creator{n}\">{}</dc:creator>\n    <meta refines=\"#creator{n}\" property=\"role\" \
       scheme=\"marc:relators\">aut</meta>\n",
      esc(a),
      n = k + 1
    ));
  }
  meta.push_str(&format!("    <dc:language>{}</dc:language>\n", esc(&lang)));
  meta.push_str(&format!("    <meta property=\"dcterms:modified\">{}</meta>\n", utc_now()));
  if cover.is_some() {
    meta.push_str("    <meta name=\"cover\" content=\"cover-image\"/>\n");
  }
  // Where the cover, the contents and the text begin — readers (Kindle among them) use these to open the book and
  // for "Go to".
  let body_start = body_start.min(pages.len() - 1);
  let mut guide = String::from("  <guide>\n");
  if cover.is_some() {
    guide.push_str(&format!("    <reference type=\"cover\" title=\"{}\" href=\"cover.xhtml\"/>\n", esc(&title)));
  }
  if let Some(k) = contents_page {
    guide.push_str(&format!("    <reference type=\"toc\" title=\"{}\" href=\"{}\"/>\n", esc(&contents_title), file(k)));
  }
  guide.push_str(&format!("    <reference type=\"text\" title=\"{}\" href=\"{}\"/>\n  </guide>\n", esc(&title), file(body_start)));
  let opf = format!(
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" \
     unique-identifier=\"bookid\" xml:lang=\"{l}\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n{meta}  \
     </metadata>\n  <manifest>\n{manifest}  </manifest>\n  <spine toc=\"ncx\">\n{spine}  </spine>\n{guide}</package>\n",
    l = esc(&lang)
  );
  let toc_items: String =
    pages.iter().enumerate().map(|(k, (label, _))| format!("<li><a href=\"{}\">{}</a></li>\n", file(k), esc(label))).collect();
  let mut landmarks = String::new();
  if cover.is_some() {
    landmarks.push_str(&format!("<li><a epub:type=\"cover\" href=\"cover.xhtml\">{}</a></li>\n", esc(&title)));
  }
  if let Some(k) = contents_page {
    landmarks.push_str(&format!("<li><a epub:type=\"toc\" href=\"{}\">{}</a></li>\n", file(k), esc(&contents_title)));
  }
  landmarks.push_str(&format!("<li><a epub:type=\"bodymatter\" href=\"{}\">{}</a></li>\n", file(body_start), esc(&pages[body_start].0)));
  let nav = xhtml_page(
    &lang,
    &title,
    "",
    &format!(
      "<nav epub:type=\"toc\" id=\"toc\">\n<h1>{}</h1>\n<ol>\n{toc_items}</ol>\n</nav>\n<nav epub:type=\"landmarks\" id=\"landmarks\" hidden=\"\">\n<ol>\n{landmarks}</ol>\n</nav>\n",
      esc(&contents_title)
    ),
  );
  let points: String = pages
    .iter()
    .enumerate()
    .map(|(k, (label, _))| {
      format!(
        "    <navPoint id=\"navpoint-{n}\" playOrder=\"{n}\"><navLabel><text>{}</text></navLabel><content src=\"{}\"/></navPoint>\n",
        esc(label),
        file(k),
        n = k + 1
      )
    })
    .collect();
  let authors: String = book
    .authors
    .iter()
    .filter(|a| !a.trim().is_empty())
    .map(|a| format!("  <docAuthor><text>{}</text></docAuthor>\n", esc(a.trim())))
    .collect();
  let ncx = format!(
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\" \
     xml:lang=\"{l}\">\n  <head>\n    <meta name=\"dtb:uid\" content=\"{uid}\"/>\n    <meta name=\"dtb:depth\" content=\"1\"/>\n    \
     <meta name=\"dtb:totalPageCount\" content=\"0\"/>\n    <meta name=\"dtb:maxPageNumber\" content=\"0\"/>\n  </head>\n  \
     <docTitle><text>{t}</text></docTitle>\n{authors}  <navMap>\n{points}  </navMap>\n</ncx>\n",
    l = esc(&lang),
    t = esc(&title)
  );
  let container = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" \
                   xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n  <rootfiles>\n    <rootfile \
                   full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\n  </rootfiles>\n</container>\n";

  // The archive: "mimetype" first and stored; pictures stored (they are compressed already), the rest deflated.
  let err = |e: zip::result::ZipError| format!("Не удалось записать EPUB: {e}");
  let mut w = ZipWriter::new(Cursor::new(Vec::new()));
  let put = |w: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, data: &[u8], stored: bool| -> Result<(), String> {
    let method = if stored { CompressionMethod::Stored } else { CompressionMethod::Deflated };
    w.start_file(name, zip::write::SimpleFileOptions::default().compression_method(method)).map_err(err)?;
    w.write_all(data).map_err(|e| format!("Не удалось записать EPUB: {e}"))
  };
  put(&mut w, "mimetype", b"application/epub+zip", true)?;
  put(&mut w, "META-INF/container.xml", container.as_bytes(), false)?;
  put(&mut w, "OEBPS/content.opf", opf.as_bytes(), false)?;
  put(&mut w, "OEBPS/toc.ncx", ncx.as_bytes(), false)?;
  put(&mut w, "OEBPS/nav.xhtml", nav.as_bytes(), false)?;
  put(&mut w, "OEBPS/style.css", BOOK_CSS.as_bytes(), false)?;
  if let (Some(c), Some(page)) = (&cover, &cover_page) {
    put(&mut w, "OEBPS/cover.xhtml", page.as_bytes(), false)?;
    put(&mut w, &format!("OEBPS/{}", c.href), &c.data, c.mime != "image/svg+xml")?;
  }
  for (k, (label, body)) in pages.iter().enumerate() {
    put(&mut w, &format!("OEBPS/{}", file(k)), xhtml_page(&lang, label, "", body).as_bytes(), false)?;
  }
  for m in &media {
    put(&mut w, &format!("OEBPS/{}", m.href), &m.data, m.mime != "image/svg+xml")?;
  }
  let bytes = w.finish().map_err(err)?.into_inner();
  Ok(Written { bytes, warnings })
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
    let body: String = (1..=25).map(|n| format!("<p><img src=\"page-{n}.png\" alt=\"\"/></p>\n")).collect::<String>()
      + "<p>Printed in a small town.</p>";
    let scan = make_zip(&[
      ("mimetype", b"application/epub+zip"),
      ("META-INF/container.xml", CONTAINER.as_bytes()),
      ("OEBPS/content.opf", opf.as_bytes()),
      ("OEBPS/pages.html", xhtml("Pages", &body).as_bytes()),
    ]);
    let p = parse(&scan).unwrap();
    assert!(p.warnings.iter().any(|w| w.starts_with("Эта книга — скан") && w.contains("будет распознан")), "{:?}", p.warnings);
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

  // --- Scans -----------------------------------------------------------------------------------------------------

  use super::super::scan::Picture;
  use image::ImageFormat;

  /// A real picture of one colour (shades make the bytes differ).
  fn picture(w: u32, h: u32, shade: u8, format: ImageFormat) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([shade, shade.wrapping_mul(3), 255 - shade]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, format).unwrap();
    out.into_inner()
  }

  struct Scan {
    epub: Vec<u8>,
    cover: Vec<u8>,
    /// Page pictures in reading order: (bytes, mime, width, height).
    pages: Vec<(Vec<u8>, &'static str, u32, u32)>,
  }

  /// A scan packed into EPUB: a cover page (SVG, with the title as text), 21 page pictures in the formats scans come
  /// in, an ornament repeated on a few pages, one page shown twice, one link in the wrong case; a little real text
  /// (a contents line, a page set as text, a closing line) and labels of the page pictures that are not the book.
  fn scan_epub() -> Scan {
    let cover = picture(300, 420, 10, ImageFormat::Jpeg);
    let format = |k: usize| match k {
      7 => (ImageFormat::Gif, "image/gif", "gif"),
      8 => (ImageFormat::Bmp, "image/bmp", "bmp"),
      11 => (ImageFormat::Tiff, "image/tiff", "tif"),
      13 => (ImageFormat::WebP, "image/webp", "webp"),
      k if k % 5 == 4 => (ImageFormat::Jpeg, "image/jpeg", "jpg"),
      _ => (ImageFormat::Png, "image/png", "png"),
    };
    let pages: Vec<(Vec<u8>, &'static str, u32, u32)> = (0..21usize)
      .map(|k| {
        let (f, mime, _) = format(k);
        let (w, h) = if f == ImageFormat::Jpeg { (320, 450) } else { (300, 420) };
        (picture(w, h, k as u8 * 9, f), mime, w, h)
      })
      .collect();
    let ext = |k: usize| format(k).2;
    let ornament = picture(120, 30, 200, ImageFormat::Png);
    let mut items = String::new();
    let mut body = String::from("<p class=\"toc\">Contents</p>\n");
    for (k, (_, media, _, _)) in pages.iter().enumerate() {
      items.push_str(&format!("<item id=\"p{k}\" href=\"images/page%20{:02}.{}\" media-type=\"{media}\"/>\n", k + 1, ext(k)));
      // Page 3 is linked in another case; page 2 is shown twice; an ornament ends every fifth page.
      let href = if k == 2 {
        format!("../Images/PAGE%20{:02}.{}", k + 1, ext(k))
      } else {
        format!("../images/page%20{:02}.{}", k + 1, ext(k))
      };
      match k {
        // Labels of page pictures: a figure caption, a short line next to the picture.
        4 => body.push_str(&format!(
          "<figure><img src=\"{href}\" alt=\"\"/><figcaption>Page five of the sketchbook</figcaption></figure>\n"
        )),
        5 => body.push_str(&format!("<p id=\"page_6\"><img src=\"{href}\" alt=\"\"/> Page 6</p>\n")),
        _ => body.push_str(&format!("<p id=\"page_{}\"><img src=\"{href}\" alt=\"\"/></p>\n", k + 1)),
      }
      if k == 2 {
        body.push_str("<p><img src=\"../images/page%2002.png\" alt=\"\"/></p>\n");
        // A page set as text, between the third and the fourth page pictures; hidden text and a page number.
        body.push_str(
          "<div class=\"page\"><h2>Editor's Note</h2>\n<p>This edition keeps the <i>original</i> spelling of every sketch.</p>\n\
           <p style=\"display: none\">Hidden scanner notes</p>\n<p class=\"pagenum\">Page 3</p></div>\n",
        );
      }
      if k % 5 == 0 && k > 0 {
        body.push_str("<p><img src=\"../images/ornament.png\" alt=\"\"/></p>\n");
      }
    }
    body.push_str("<p>The end of the sketches.</p>\n");
    let opf = format!(
      r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>Harbour Sketches</dc:title>
    <dc:creator opf:role="aut">Ada Quill</dc:creator>
    <dc:language>en</dc:language>
    <dc:identifier id="id">urn:uuid:00000000-0000-4000-8000-000000000001</dc:identifier>
    <meta name="cover" content="cover-img"/>
  </metadata>
  <manifest>
    <item id="titlepage" href="titlepage.xhtml" media-type="application/xhtml+xml"/>
    <item id="text" href="text/pages.xhtml" media-type="application/xhtml+xml"/>
    <item id="cover-img" href="images/cover.jpg" media-type="image/jpeg"/>
    <item id="orn" href="images/ornament.png" media-type="image/png"/>
{items}  </manifest>
  <spine><itemref idref="titlepage"/><itemref idref="text"/></spine>
</package>"#
    );
    let titlepage = "<?xml version='1.0' encoding='utf-8'?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Cover</title></head>\
      <body><div><svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 300 420\">\
      <image width=\"300\" height=\"420\" xlink:href=\"images/cover.jpg\"/></svg></div><h1 class=\"title\">Harbour Sketches</h1></body></html>";
    let text = xhtml("Pages", &body);
    let names: Vec<String> = (0..pages.len()).map(|k| format!("OEBPS/images/page {:02}.{}", k + 1, ext(k))).collect();
    let mut files: Vec<(&str, &[u8])> = vec![
      ("mimetype", b"application/epub+zip"),
      ("META-INF/container.xml", CONTAINER.as_bytes()),
      ("OEBPS/content.opf", opf.as_bytes()),
      ("OEBPS/titlepage.xhtml", titlepage.as_bytes()),
      ("OEBPS/text/pages.xhtml", text.as_bytes()),
      ("OEBPS/images/cover.jpg", &cover),
      ("OEBPS/images/ornament.png", &ornament),
    ];
    for (k, n) in names.iter().enumerate() {
      files.push((n, &pages[k].0));
    }
    let epub = make_zip(&files);
    Scan { epub, cover, pages }
  }

  #[test]
  fn scanned_epub_pages_in_reading_order() {
    let s = scan_epub();
    let info = scan_info(&s.epub).expect("a scan");
    assert_eq!(
      info,
      ScanSource {
        kind: ScanKind::EpubImages,
        pages: 22,
        title: Some("Harbour Sketches".into()),
        authors: vec!["Ada Quill".into()],
        language: Some("en".into()),
      }
    );
    let pages = page_images(&s.epub).unwrap();
    assert_eq!(pages.len(), 22, "the cover page, 21 pages; the ornament and the repeated page left out");
    assert_eq!(
      (pages[0].bytes == s.cover, pages[0].mime.as_str(), pages[0].width, pages[0].height),
      (true, "image/jpeg", 300, 420)
    );
    for (k, (bytes, mime, w, h)) in s.pages.iter().enumerate() {
      let p = &pages[k + 1];
      assert!(p.bytes == *bytes, "page {} in order, stored bytes", k + 1);
      assert_eq!((p.mime.as_str(), p.width, p.height), (*mime, *w, *h));
    }
    let warning = parse(&s.epub).unwrap().warnings.into_iter().find(|w| w.contains("скан"));
    assert_eq!(warning.as_deref(), Some("Эта книга — скан: страницы в ней — картинки. Перед переводом их текст будет распознан"));
  }

  #[test]
  fn text_of_a_scan_between_its_pages() {
    let s = scan_epub();
    // The cover page's title, the hidden line, the page number and the labels of page pictures are not the book.
    assert_eq!(
      scan_text(&s.epub).unwrap(),
      vec![
        (1, vec![unit(0, 0, UnitKind::Paragraph, "Contents")]),
        (
          4,
          vec![
            // Short, but in a page wrapper, not a page number: kept.
            unit(1, 0, UnitKind::Heading, "Editor's Note"),
            unit(2, 0, UnitKind::Paragraph, "This edition keeps the <i1>original</i1> spelling of every sketch."),
          ]
        ),
        (22, vec![unit(3, 0, UnitKind::Paragraph, "The end of the sketches.")]),
      ]
    );
    assert_eq!(page_images(&s.epub).unwrap().len(), 22);
    // A book with real text and no page pictures: all of its text, before "page 0", without navigation or metadata.
    let text = scan_text(&epub3()).unwrap();
    assert_eq!(text.len(), 1);
    assert_eq!(text[0].0, 0);
    let content = parse(&epub3()).unwrap().units.iter().filter(|u| !matches!(u.kind, UnitKind::Toc | UnitKind::Meta)).count();
    assert_eq!(text[0].1.len(), content);
  }

  #[test]
  fn ordinary_books_are_not_scans() {
    assert_eq!(scan_info(&epub3()), None);
    assert_eq!(scan_info(&epub2()), None);
    // Pictures, but each page also has its text.
    let mut body = String::new();
    for k in 0..25 {
      body.push_str(&format!(
        "<p><img src=\"../images/page%2001.png\" alt=\"\"/></p><p>Page {k} tells a long story about the sea and the people who \
         lived by it, the boats they built and the storms they saw.</p>\n"
      ));
    }
    let page = picture(300, 420, 1, ImageFormat::Png);
    let opf = r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>T</dc:title></metadata>
<manifest><item id="a" href="text/a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    let book = make_zip(&[
      ("mimetype", b"application/epub+zip"),
      ("META-INF/container.xml", CONTAINER.as_bytes()),
      ("OEBPS/content.opf", opf.as_bytes()),
      ("OEBPS/text/a.xhtml", xhtml("a", &body).as_bytes()),
      ("OEBPS/images/page 01.png", &page),
    ]);
    assert_eq!(scan_info(&book), None);
    assert_eq!(page_images(&book).unwrap().len(), 1);
  }

  fn unit(id: u32, chapter: u32, kind: UnitKind, text: &str) -> Unit {
    Unit { id, chapter, kind, text: text.into() }
  }

  #[test]
  fn printed_contents_become_linked_contents() {
    let s = scan_epub();
    use UnitKind::*;
    let chapters = vec![Chapter { title: "Начало".into() }, Chapter { title: "Chapter One".into() }, Chapter { title: "Chapter Two".into() }];
    let units = vec![
      unit(0, 0, Toc, "Contents"),
      unit(1, 0, Toc, "Chapter One ........ 3"),
      unit(2, 0, Toc, "Chapter Two ........ 9"),
      unit(3, 1, Heading, "Chapter One"),
      unit(4, 1, Paragraph, "The lamp was lit."),
      unit(5, 2, Heading, "Chapter Two"),
      unit(6, 2, Paragraph, "The storm came."),
    ];
    let translations: HashMap<u32, String> =
      [(0, "Содержание"), (1, "Глава первая ........ 3"), (3, "Глава первая"), (5, "Глава вторая")].into_iter().map(|(k, v)| (k, v.to_string())).collect();
    let book = TextBook { title: "Маяк".into(), authors: vec![], language: "ru".into(), chapters: &chapters, units: &units, translations: &translations, pictures: vec![] };
    let out = write_text_book(&s.epub, &book).unwrap();
    // Where the printed contents were: the book's own, linked, without the paper page numbers.
    let first = entry(&out.bytes, "OEBPS/chapter-001.xhtml");
    assert!(first.contains(
      "<div class=\"contents\">\n<h2 class=\"contents-title\">Содержание</h2>\n<p class=\"toc-entry\"><a href=\"chapter-002.xhtml\">Глава первая</a></p>\n\
       <p class=\"toc-entry\"><a href=\"chapter-003.xhtml\">Глава вторая</a></p>\n</div>\n"
    ), "{first}");
    assert!(!first.contains("........"));
    // The navigation knows the contents and where the text begins (Kindle's "Go to").
    let nav = entry(&out.bytes, "OEBPS/nav.xhtml");
    assert!(nav.contains("<a epub:type=\"toc\" href=\"chapter-001.xhtml\">Содержание</a>"), "{nav}");
    assert!(nav.contains("<a epub:type=\"bodymatter\" href=\"chapter-002.xhtml\">Глава первая</a>"));
    assert!(nav.contains("<li><a href=\"chapter-003.xhtml\">Глава вторая</a></li>"));
    let opf = entry(&out.bytes, "OEBPS/content.opf");
    assert!(opf.contains("<reference type=\"toc\" title=\"Содержание\" href=\"chapter-001.xhtml\"/>"));
    assert!(opf.contains("<reference type=\"text\" title=\"Маяк\" href=\"chapter-002.xhtml\"/>"));
    let ncx = entry(&out.bytes, "OEBPS/toc.ncx");
    assert!(ncx.contains("<navLabel><text>Содержание</text></navLabel><content src=\"chapter-001.xhtml\"/>"));
  }

  #[test]
  fn text_book_from_a_scan() {
    let s = scan_epub();
    let chapters = vec![Chapter { title: "Chapter One".into() }, Chapter { title: "Chapter Two. The Return".into() }];
    use UnitKind::*;
    let units = vec![
      unit(0, 0, Header, "HARBOUR SKETCHES"),
      unit(1, 0, Heading, "Chapter One"),
      unit(2, 0, Paragraph, "The <i1>sea</i1> was calm that morning.<sup2>1</sup2>"),
      unit(3, 0, Note, "<sup1>1</sup1> The bay, not the open sea."),
      unit(4, 0, Paragraph, "Gulls cried over the harbour wall."),
      unit(5, 0, Caption, "A gull above the wall."),
      unit(6, 0, Verse, "Wind on the water,"),
      unit(7, 0, Verse, "salt on the stone."),
      unit(8, 0, Paragraph, "Then the <b1>bell</b1> rang."),
      unit(9, 1, Heading, "Chapter Two"),
      unit(10, 1, Heading, "The Return"),
      unit(11, 1, Paragraph, "He came back<br1/>at dawn with <a2>news</a2> and a <f3>letter</f3><x4/>."),
      unit(12, 1, Note, "2 Written in pencil."),
      unit(13, 1, Paragraph, "Nobody spoke of it again."),
    ];
    let translations: HashMap<u32, String> = [
      (0, "МОРСКИЕ ЗАРИСОВКИ"),
      (1, "Глава первая"),
      (2, "<i1>Море</i1> было спокойным в то утро.<sup2>1</sup2>"),
      (4, "Чайки кричали над стеной гавани."),
      (5, "Чайка над стеной."),
      (6, "Ветер на воде,"),
      (8, "Потом зазвонил <b1>колокол</b1> — 1 < 2 & так далее."),
      (9, "Глава вторая"),
      (10, "Возвращение"),
      (11, "Он вернулся<br1/>на рассвете с <a2>вестями</a2> и <f3>письмом</f3><x4/>."),
      (12, "2 Написано карандашом."),
      (13, "   "),
    ]
    .into_iter()
    .map(|(k, v)| (k, v.to_string()))
    .collect();
    let gull = picture(260, 200, 40, ImageFormat::Png);
    let boat = picture(240, 240, 90, ImageFormat::Jpeg);
    let pic = |chapter, after_unit, bytes: &Vec<u8>, mime: &str| Picture {
      chapter,
      after_unit,
      bytes: bytes.clone(),
      mime: mime.into(),
      width: 260,
      height: 200,
    };
    let pictures = vec![
      pic(0, Some(4), &gull, "image/png"),
      pic(1, None, &boat, "image/jpeg"),
      // The cover page recognized as a picture: the cover already shows it.
      pic(0, None, &s.cover, "image/jpeg"),
      // A place that does not exist: the end of its chapter (the same picture is stored once).
      pic(0, Some(99), &gull, "image/png"),
      pic(1, None, &b"II*\x00 not a real tiff".to_vec(), "image/tiff"),
      // A format EPUB does not take: stored as PNG.
      pic(1, Some(13), &picture(200, 150, 120, ImageFormat::Bmp), "image/bmp"),
    ];
    let book = TextBook {
      title: "Морские зарисовки".into(),
      authors: vec!["Ада Квилл".into()],
      language: "ru".into(),
      chapters: &chapters,
      units: &units,
      translations: &translations,
      pictures,
    };
    let out = write_text_book(&s.epub, &book).unwrap();
    assert_eq!(
      out.warnings,
      vec![
        "Иллюстрация 5 пропущена: формат «image/tiff» не поддерживается в EPUB",
        "Иллюстрация 4: её место в тексте не найдено — она поставлена в конец главы",
      ]
    );

    // The archive: mimetype first, stored, readable at its fixed offset.
    let all = entries(&out.bytes);
    assert_eq!((all[0].0.as_str(), all[0].1), ("mimetype", CompressionMethod::Stored));
    assert_eq!((&out.bytes[30..38], &out.bytes[38..58]), (&b"mimetype"[..], &b"application/epub+zip"[..]));
    for (name, _, data) in &all {
      if [".xhtml", ".opf", ".ncx"].iter().any(|e| name.ends_with(e)) {
        assert!(well_formed(std::str::from_utf8(data).unwrap()), "{name}");
      }
    }
    let data = |name: &str| all.iter().find(|e| e.0 == name).map(|e| e.2.clone()).unwrap_or_else(|| panic!("no {name}"));
    let pictures: Vec<&str> = all.iter().map(|e| e.0.as_str()).filter(|n| n.starts_with("OEBPS/images/")).collect();
    assert_eq!(
      pictures,
      vec![
        "OEBPS/images/cover.jpg",
        "OEBPS/images/picture-001.png",
        "OEBPS/images/picture-002.jpg",
        "OEBPS/images/picture-003.png"
      ]
    );
    assert!(data("OEBPS/images/cover.jpg") == s.cover && data("OEBPS/images/picture-001.png") == gull);
    let converted = data("OEBPS/images/picture-003.png");
    assert_eq!(image_header(&converted), Some((ImageFormat::Png, 200, 150)));

    // The cover: the source's, marked for EPUB 3 and EPUB 2, shown first.
    let opf = entry(&out.bytes, "OEBPS/content.opf");
    assert!(opf.contains(r#"<item id="cover-image" href="images/cover.jpg" media-type="image/jpeg" properties="cover-image"/>"#));
    assert!(opf.contains(r#"<meta name="cover" content="cover-image"/>"#));
    assert!(opf.contains("<spine toc=\"ncx\">\n    <itemref idref=\"cover\"/>\n    <itemref idref=\"chapter-001\"/>"));
    assert!(
      regex::Regex::new(
        r"<dc:identifier id=.bookid.>urn:uuid:[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}<"
      )
      .unwrap()
      .is_match(&opf)
    );
    assert!(
      regex::Regex::new(r#"<meta property="dcterms:modified">\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ</meta>"#).unwrap().is_match(&opf)
    );
    let cover = entry(&out.bytes, "OEBPS/cover.xhtml");
    assert!(cover.contains("viewBox=\"0 0 300 420\"") && cover.contains("xlink:href=\"images/cover.jpg\""));

    // The text as written.
    let ch1 = entry(&out.bytes, "OEBPS/chapter-001.xhtml");
    assert!(ch1.contains(
      "<p>Чайки кричали над стеной гавани.</p>\n<div class=\"figure\"><img src=\"images/picture-001.png\" alt=\"\"/>\
       <p class=\"caption\">Чайка над стеной.</p></div>\n<div class=\"poem\">\n<p class=\"verse\">Ветер на воде,</p>\n\
       <p class=\"verse\">salt on the stone.</p>\n</div>\n"
    ));
    assert!(ch1.contains("<p>Потом зазвонил <b>колокол</b> — 1 &lt; 2 &amp; так далее.</p>\n<div class=\"figure\"><img src=\"images/picture-001.png\""));
    assert!(!ch1.contains("ЗАРИСОВКИ") && !ch1.contains("HARBOUR"), "running heads are not text");
    assert!(ch1.ends_with("<section class=\"notes\" epub:type=\"endnotes\" role=\"doc-endnotes\">\n<h2>Примечания</h2>\n<p class=\"note\"><sup>1</sup> The bay, not the open sea.</p>\n</section>\n</body>\n</html>\n"));
    let ch2 = entry(&out.bytes, "OEBPS/chapter-002.xhtml");
    assert!(ch2.contains("<body>\n<div class=\"figure\"><img src=\"images/picture-002.jpg\" alt=\"\"/></div>\n<h1>Глава вторая</h1>\n<h2>Возвращение</h2>\n"));
    assert!(ch2.contains("<p>Он вернулся<br/>на рассвете с вестями и <span>письмом</span>.</p>"));
    assert!(ch2.contains(
      "<p>Nobody spoke of it again.</p>\n<div class=\"figure\"><img src=\"images/picture-003.png\" alt=\"\"/></div>\n"
    ));
    assert!(opf.contains(r#"<item id="picture-003" href="images/picture-003.png" media-type="image/png"/>"#));

    // Read back as an EPUB: the units as written, notes at the ends of their chapters.
    let p = parse(&out.bytes).unwrap();
    assert_eq!(p.title.as_deref(), Some("Морские зарисовки"));
    assert_eq!(p.authors, vec!["Ада Квилл"]);
    assert_eq!(p.language.as_deref(), Some("ru"));
    let titles: Vec<&str> = p.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, vec!["Глава первая", "Глава вторая. Возвращение", "Оглавление"]);
    let got: Vec<(u32, UnitKind, &str)> = p.units.iter().map(|u| (u.chapter, u.kind, u.text.as_str())).collect();
    assert_eq!(
      got,
      vec![
        (0, Heading, "Глава первая"),
        (0, Paragraph, "<i1>Море</i1> было спокойным в то утро.<sup2>1</sup2>"),
        (0, Paragraph, "Чайки кричали над стеной гавани."),
        (0, Caption, "Чайка над стеной."),
        (0, Verse, "Ветер на воде,"),
        (0, Verse, "salt on the stone."),
        (0, Paragraph, "Потом зазвонил <b1>колокол</b1> — 1 &lt; 2 & так далее."),
        (0, Heading, "Примечания"),
        (0, Note, "<sup1>1</sup1> The bay, not the open sea."),
        (1, Heading, "Глава вторая"),
        (1, Heading, "Возвращение"),
        (1, Paragraph, "Он вернулся<br1/>на рассвете с вестями и <f2>письмом</f2>."),
        (1, Paragraph, "Nobody spoke of it again."),
        (1, Heading, "Примечания"),
        (1, Note, "2 Написано карандашом."),
        // nav.xhtml: its heading, the chapters, the landmarks (cover, where the text begins); then the NCX.
        (2, Toc, "Содержание"),
        (2, Toc, "Глава первая"),
        (2, Toc, "Глава вторая. Возвращение"),
        (2, Toc, "Морские зарисовки"),
        (2, Toc, "Глава первая"),
        (2, Toc, "Глава первая"),
        (2, Toc, "Глава вторая. Возвращение"),
        (2, Meta, "Морские зарисовки"),
      ]
    );
  }

  #[test]
  fn tagged_text_to_xhtml() {
    assert_eq!(
      inline_html("a <i1>b <b2>c</b2></i1><a3>d</a3><x4/><br5/> &amp; & <f6>e</f6> <u7>u</u7><s8>s</s8><sub9>2</sub9>"),
      "a <i>b <b>c</b></i>d<br/> &amp; &amp; <span>e</span> <u>u</u><s>s</s><sub>2</sub>"
    );
    // Broken nesting never gives broken XHTML.
    assert_eq!(inline_html("<i1>a <b2>b</i1> c</b2>"), "<i>a <b>b c</b></i>");
  }

  #[test]
  fn dates_for_metadata() {
    assert_eq!(civil(0), (1970, 1, 1));
    assert_eq!(civil(-1), (1969, 12, 31));
    assert_eq!(civil(11_016), (2000, 2, 29));
    assert_eq!(civil(19_000), (2022, 1, 8));
    assert_eq!(utc_now().len(), 20);
  }
}

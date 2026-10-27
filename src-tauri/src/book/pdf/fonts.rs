//! Fonts for the translation: an installed TrueType face that matches the original style (serif / sans / mono,
//! bold, italic) and has every character, with per-character fallback; text measured with the same advances
//! PDFium embeds; faces subset to the used glyphs before embedding (a whole Times New Roman is over 1 MB).

use pdfium_render::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
  Serif,
  Sans,
  Mono,
}

/// Lower case letters and digits only: "Times New Roman" → "timesnewroman".
pub fn norm(s: &str) -> String {
  s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

const MONO_WORDS: &[&str] = &[
  "mono", "courier", "consol", "typewriter", "menlo", "lucidaconsole", "inconsolata", "sourcecode", "cmtt", "lmmono",
  "fixedsys", "terminal", "cousine",
];
const SANS_WORDS: &[&str] = &[
  "sans", "arial", "helvetica", "verdana", "tahoma", "calibri", "segoe", "gill", "futura", "myriad", "frutiger",
  "univers", "roboto", "lato", "franklin", "trebuchet", "avenir", "grotesk", "grotesque", "gothic", "cmss", "ubuntu",
  "montserrat", "raleway", "candara", "corbel", "lucidagrande", "geneva", "optima", "nunito", "poppins", "oswald",
  "pragmatica", "officina", "arimo", "carlito", "akzidenz", "din", "rotis", "syntax", "thesans", "meta",
];
const SERIF_WORDS: &[&str] = &[
  "serif", "times", "roman", "georgia", "garamond", "minion", "palatino", "pala", "book", "cambria", "baskerville",
  "caslon", "bodoni", "cmr", "lmroman", "charter", "century", "goudy", "sabon", "plantin", "utopia", "bembo",
  "janson", "didot", "constantia", "charis", "literata", "merriweather", "tinos", "newton", "petersburg", "academy",
  "schoolbook", "antiqua", "warnock", "mercury", "lora", "crimson", "gentium", "nimbusrom", "texgyre", "kepler",
  "joanna", "perpetua", "cochin", "hoefler", "iowan", "cardo", "spectral", "alegreya",
];

fn class_by_name(n: &str) -> Option<Class> {
  if MONO_WORDS.iter().any(|w| n.contains(w)) {
    Some(Class::Mono)
  } else if SANS_WORDS.iter().any(|w| n.contains(w)) {
    Some(Class::Sans)
  } else if SERIF_WORDS.iter().any(|w| n.contains(w)) {
    Some(Class::Serif)
  } else {
    None
  }
}

/// Style of an original PDF font from its name and descriptor: (class, bold, italic).
pub fn classify_font(name: &str, weight: u32, italic_flag: bool, fixed: bool, force_bold: bool) -> (Class, bool, bool) {
  let n = norm(name);
  // Unknown names count as serif: most books are set in a serif face (and PDF serif flags are rarely right).
  let class = if fixed { Class::Mono } else { class_by_name(&n).unwrap_or(Class::Serif) };
  let lower = name.to_lowercase();
  // The style part: after the last '-' or ',' ("MinionPro-BoldIt", "Arial,BoldItalic").
  let style = lower.rsplit(['-', ',']).next().unwrap_or("");
  let style = if style.len() == lower.len() { "" } else { style };
  let bold = weight >= 600
    || force_bold
    || ["bold", "black", "heavy", "semibold", "demi", "extrabold", "ultrabold"].iter().any(|w| lower.contains(w))
    || n.starts_with("cmbx")
    || n.starts_with("cmb10");
  let italic = italic_flag
    || lower.contains("italic")
    || lower.contains("oblique")
    || lower.contains("kursiv")
    || lower.contains("slant")
    || n.starts_with("cmti")
    || n.starts_with("cmsl")
    || n.starts_with("cmbxti")
    || style.ends_with("it")
    || style.ends_with("obl");
  (class, bold, italic)
}

/// The family part of an original font name, for finding the same font installed: "TimesNewRomanPS-BoldMT" →
/// "timesnewroman", "Arial,Bold" → "arial".
pub fn family_hint(name: &str) -> String {
  let head = name.split(['-', ',']).next().unwrap_or(name);
  let mut n = norm(head);
  for _ in 0..3 {
    for suffix in ["psmt", "mt", "ps", "std", "pro", "lt"] {
      if n.len() > suffix.len() + 3 && n.ends_with(suffix) {
        n.truncate(n.len() - suffix.len());
      }
    }
  }
  for style in ["bolditalic", "italic", "bold", "regular"] {
    if n.len() > style.len() + 3 && n.ends_with(style) {
      n.truncate(n.len() - style.len());
    }
  }
  n
}

// ---------------------------------------------------------------------------------------------------------------
// The catalog of installed fonts.

#[derive(Clone, Debug)]
pub struct Entry {
  pub path: PathBuf,
  /// Face index in a collection.
  pub index: u32,
  /// Normalised family name ("timesnewroman").
  pub key: String,
  pub weight: u16,
  pub width: u16,
  pub italic: bool,
  pub class: Option<Class>,
  pub variable: bool,
  pub user: bool,
}

fn system_font_dirs() -> Vec<PathBuf> {
  let mut dirs = Vec::new();
  if let Ok(w) = std::env::var("WINDIR") {
    dirs.push(Path::new(&w).join("Fonts"));
  }
  if let Ok(l) = std::env::var("LOCALAPPDATA") {
    dirs.push(Path::new(&l).join("Microsoft").join("Windows").join("Fonts"));
  }
  for d in ["/system/fonts", "/product/fonts", "/usr/share/fonts", "/usr/local/share/fonts", "/System/Library/Fonts", "/Library/Fonts"] {
    dirs.push(PathBuf::from(d));
  }
  if let Ok(h) = std::env::var("HOME") {
    dirs.push(Path::new(&h).join(".fonts"));
    dirs.push(Path::new(&h).join(".local").join("share").join("fonts"));
  }
  dirs
}

fn walk(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
  let Ok(rd) = std::fs::read_dir(dir) else { return };
  let mut items: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
  items.sort();
  for p in items {
    if p.is_dir() {
      if depth < 4 {
        walk(&p, depth + 1, out);
      }
    } else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["ttf", "otf", "ttc"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
      out.push(p);
    }
  }
}

fn be16(b: &[u8], at: usize) -> u16 {
  b.get(at..at + 2).map(|x| u16::from_be_bytes([x[0], x[1]])).unwrap_or(0)
}

fn be32(b: &[u8], at: usize) -> u32 {
  b.get(at..at + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]])).unwrap_or(0)
}

/// The faces of a font file (several in a .ttc collection).
fn read_entries(path: &Path, user: bool) -> Vec<Entry> {
  let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
  let mut head = [0u8; 12];
  if f.read_exact(&mut head).is_err() {
    return Vec::new();
  }
  let offsets: Vec<u32> = if &head[0..4] == b"ttcf" {
    let n = be32(&head, 8).min(64) as usize;
    let mut buf = vec![0u8; 4 * n];
    if f.read_exact(&mut buf).is_err() {
      return Vec::new();
    }
    (0..n).map(|i| be32(&buf, 4 * i)).collect()
  } else {
    vec![0]
  };
  offsets.iter().enumerate().filter_map(|(i, &off)| read_entry(&mut f, off, i as u32, path, user)).collect()
}

/// Reads only the table directory and the small tables needed to describe a face.
fn read_entry(f: &mut std::fs::File, at: u32, index: u32, path: &Path, user: bool) -> Option<Entry> {
  let mut head = [0u8; 12];
  f.seek(SeekFrom::Start(at as u64)).ok()?;
  f.read_exact(&mut head).ok()?;
  if be32(&head, 0) != 0x0001_0000 && &head[0..4] != b"true" {
    return None; // CFF outlines: PDFium can't embed them as TrueType
  }
  let n = be16(&head, 4) as usize;
  if n == 0 || n > 200 {
    return None;
  }
  let mut recs = vec![0u8; 16 * n];
  f.read_exact(&mut recs).ok()?;
  let mut tables: HashMap<[u8; 4], (u32, u32)> = HashMap::new();
  for i in 0..n {
    let r = &recs[i * 16..i * 16 + 16];
    tables.insert([r[0], r[1], r[2], r[3]], (be32(r, 8), be32(r, 12)));
  }
  for t in [b"glyf", b"cmap", b"name", b"hmtx", b"loca"] {
    if !tables.contains_key(t) {
      return None;
    }
  }
  let mut read = |tag: &[u8; 4], max: u32| -> Option<Vec<u8>> {
    let (off, len) = *tables.get(tag)?;
    let len = len.min(max) as usize;
    let mut buf = vec![0u8; len];
    f.seek(SeekFrom::Start(off as u64)).ok()?;
    f.read_exact(&mut buf).ok()?;
    Some(buf)
  };
  let name = read(b"name", 1 << 20)?;
  let os2 = read(b"OS/2", 100).unwrap_or_default();
  let post = read(b"post", 32).unwrap_or_default();
  let table = ttf_parser::name::Table::parse(&name)?;
  let mut fam16: Option<(String, bool)> = None;
  let mut fam1: Option<(String, bool)> = None;
  for nm in table.names {
    if !nm.is_unicode() || !(nm.name_id == 16 || nm.name_id == 1) {
      continue;
    }
    let Some(s) = nm.to_string() else { continue };
    let en = nm.language_id == 0x409 || nm.platform_id == ttf_parser::PlatformId::Unicode;
    let slot = if nm.name_id == 16 { &mut fam16 } else { &mut fam1 };
    if slot.is_none() || (en && !slot.as_ref().unwrap().1) {
      *slot = Some((s, en));
    }
  }
  let family = fam16.or(fam1)?.0;
  let key = norm(&family);
  if key.is_empty() {
    return None;
  }
  let (weight, width, selection) =
    if os2.len() >= 64 { (be16(&os2, 4), be16(&os2, 6), be16(&os2, 62)) } else { (400, 5, 0) };
  let panose: &[u8] = if os2.len() >= 42 { &os2[32..42] } else { &[] };
  let fixed = post.len() >= 16 && be32(&post, 12) != 0;
  let class = if fixed || panose.get(3) == Some(&9) {
    Some(Class::Mono)
  } else if panose.first() == Some(&2) && (2..=10).contains(&panose[1]) {
    Some(Class::Serif)
  } else if panose.first() == Some(&2) && (11..=13).contains(&panose[1]) {
    Some(Class::Sans)
  } else {
    class_by_name(&key)
  };
  Some(Entry {
    path: path.to_path_buf(),
    index,
    key,
    weight: if weight == 0 { 400 } else { weight },
    width: if width == 0 { 5 } else { width },
    italic: selection & 1 != 0 || selection & (1 << 9) != 0,
    class,
    variable: tables.contains_key(b"fvar"),
    user,
  })
}

/// The scanned fonts, kept for the process (per set of user folders).
type Cached = Option<(Vec<PathBuf>, Arc<Vec<Entry>>)>;

fn catalog(user_dirs: &[PathBuf]) -> Arc<Vec<Entry>> {
  static CACHE: Mutex<Cached> = Mutex::new(None);
  let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
  if let Some((dirs, cat)) = cache.as_ref()
    && dirs == user_dirs
  {
    return cat.clone();
  }
  let mut entries = Vec::new();
  let mut seen = BTreeSet::new();
  let all: Vec<(PathBuf, bool)> =
    user_dirs.iter().map(|d| (d.clone(), true)).chain(system_font_dirs().into_iter().map(|d| (d, false))).collect();
  for (dir, user) in all {
    let mut files = Vec::new();
    walk(&dir, 0, &mut files);
    for f in files {
      if seen.insert(f.clone()) {
        entries.extend(read_entries(&f, user));
      }
    }
  }
  let cat = Arc::new(entries);
  *cache = Some((user_dirs.to_vec(), cat.clone()));
  cat
}

// ---------------------------------------------------------------------------------------------------------------
// Choosing faces.

/// What a piece of the translation needs: the original's style and family.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontReq {
  pub class: Class,
  pub bold: bool,
  pub italic: bool,
  /// `family_hint` of the original font.
  pub hint: String,
}

pub struct Face {
  pub path: PathBuf,
  index: u32,
  data: Arc<Vec<u8>>,
  /// char → (glyph id, advance in em).
  glyphs: HashMap<char, (u16, f32)>,
  /// Characters drawn with this face (the subset).
  pub used: BTreeSet<char>,
  pub token: Option<PdfFontToken>,
}

#[derive(Clone, Debug)]
pub struct StyleFonts {
  pub primary: usize,
  pub fallbacks: Vec<usize>,
  pub fake_bold: bool,
  pub fake_italic: bool,
}

pub struct FontSet {
  pub faces: Vec<Face>,
  styles: BTreeMap<FontReq, StyleFonts>,
  pub warnings: Vec<String>,
}

const SERIF_PREF: &[&str] = &[
  "timesnewroman", "georgia", "palatinolinotype", "bookantiqua", "constantia", "notoserif", "ptserif", "liberationserif",
  "dejavuserif", "tinos", "droidserif", "sourceserifpro", "sourceserif4", "garamond", "sylfaen",
];
const SANS_PREF: &[&str] = &[
  "arial", "calibri", "segoeui", "notosans", "roboto", "ptsans", "liberationsans", "dejavusans", "arimo", "droidsans",
  "opensans", "verdana", "tahoma", "trebuchetms",
];
const MONO_PREF: &[&str] = &[
  "couriernew", "consolas", "notosansmono", "dejavusansmono", "liberationmono", "cousine", "droidsansmono",
  "robotomono", "lucidaconsole", "cutivemono",
];

fn prefs(c: Class) -> &'static [&'static str] {
  match c {
    Class::Serif => SERIF_PREF,
    Class::Sans => SANS_PREF,
    Class::Mono => MONO_PREF,
  }
}

/// Families to try for a request, best first.
fn family_order(req: &FontReq, families: &BTreeMap<String, Vec<usize>>, cat: &[Entry]) -> Vec<String> {
  let mut order: Vec<String> = Vec::new();
  let push = |k: &str, order: &mut Vec<String>| {
    if families.contains_key(k) && !order.iter().any(|o| o == k) {
      order.push(k.to_string());
    }
  };
  let class_of = |k: &str| families[k].iter().find_map(|&i| cat[i].class);
  if req.hint.len() >= 4 {
    push(&req.hint, &mut order);
    for k in families.keys() {
      if (k.len() >= 5 && req.hint.starts_with(k.as_str())) || (req.hint.len() >= 5 && k.starts_with(req.hint.as_str())) {
        push(k, &mut order);
      }
    }
  }
  for (k, idx) in families {
    if idx.iter().any(|&i| cat[i].user) && class_of(k).is_none_or(|c| c == req.class) {
      push(k, &mut order);
    }
  }
  for k in prefs(req.class) {
    push(k, &mut order);
  }
  for k in families.keys() {
    if class_of(k) == Some(req.class) {
      push(k, &mut order);
    }
  }
  for c in [Class::Serif, Class::Sans, Class::Mono] {
    for k in prefs(c) {
      push(k, &mut order);
    }
  }
  for k in families.keys() {
    push(k, &mut order);
  }
  order
}

/// The face of a family closest to the wanted weight and slant.
fn pick_face(idx: &[usize], cat: &[Entry], bold: bool, italic: bool) -> usize {
  let target: i32 = if bold { 700 } else { 400 };
  *idx
    .iter()
    .min_by_key(|&&i| {
      let e = &cat[i];
      (e.weight as i32 - target).abs() + if e.italic != italic { 10_000 } else { 0 } + (e.width as i32 - 5).abs() * 300
    })
    .unwrap()
}

struct Loader {
  data: HashMap<PathBuf, Option<Arc<Vec<u8>>>>,
}

impl Loader {
  fn get(&mut self, e: &Entry) -> Option<Arc<Vec<u8>>> {
    let data = self.data.entry(e.path.clone()).or_insert_with(|| std::fs::read(&e.path).ok().map(Arc::new)).clone()?;
    ttf_parser::Face::parse(&data, e.index).is_ok().then_some(data)
  }
}

fn covers(data: &[u8], index: u32, chars: &BTreeSet<char>) -> Vec<char> {
  let Ok(face) = ttf_parser::Face::parse(data, index) else { return chars.iter().copied().collect() };
  chars.iter().copied().filter(|&c| !c.is_whitespace() && face.glyph_index(c).is_none_or(|g| g.0 == 0)).collect()
}

impl FontSet {
  pub fn resolve(reqs: &BTreeMap<FontReq, BTreeSet<char>>, font_dirs: &[PathBuf]) -> Result<FontSet, String> {
    let cat = catalog(font_dirs);
    if cat.is_empty() {
      return Err("Не найдено ни одного шрифта TrueType для набора перевода. Укажите папку со шрифтами (.ttf) в настройках.".into());
    }
    let mut families: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, e) in cat.iter().enumerate() {
      families.entry(e.key.clone()).or_default().push(i);
    }
    let mut loader = Loader { data: HashMap::new() };
    let mut set = FontSet { faces: Vec::new(), styles: BTreeMap::new(), warnings: Vec::new() };
    let mut face_ids: HashMap<(PathBuf, u32), usize> = HashMap::new();
    let mut missing_all: BTreeSet<char> = BTreeSet::new();

    for (req, chars) in reqs {
      let order = family_order(req, &families, &cat);
      let mut primary: Option<(usize, Vec<char>)> = None; // catalog index, missing chars
      let mut tried = 0;
      for fam in &order {
        let ci = pick_face(&families[fam], &cat, req.bold, req.italic);
        let Some(data) = loader.get(&cat[ci]) else { continue };
        let miss = covers(&data, cat[ci].index, chars);
        tried += 1;
        let better = primary.as_ref().is_none_or(|(_, m)| miss.len() < m.len());
        if better {
          primary = Some((ci, miss));
        }
        if primary.as_ref().is_some_and(|(_, m)| m.is_empty()) || tried >= 40 {
          break;
        }
      }
      let Some((ci, mut missing)) = primary else {
        return Err("Не удалось загрузить ни один шрифт TrueType для набора перевода.".into());
      };
      let e = &cat[ci];
      let fake_bold = req.bold && (e.weight < 600 || e.variable);
      let fake_italic = req.italic && !e.italic;
      let primary_id = set.face_id(&mut face_ids, &mut loader, e);
      let mut fallbacks = Vec::new();
      // Characters the face lacks: the first other family (same order) that has them.
      let mut tried = 0;
      for fam in &order {
        if missing.is_empty() || tried >= 60 {
          break;
        }
        let fi = pick_face(&families[fam], &cat, req.bold, req.italic);
        if cat[fi].path == e.path && cat[fi].index == e.index {
          continue;
        }
        let Some(data) = loader.get(&cat[fi]) else { continue };
        tried += 1;
        let miss: BTreeSet<char> = missing.iter().copied().collect();
        let still = covers(&data, cat[fi].index, &miss);
        if still.len() < missing.len() {
          if let Some(id) = set.face_id(&mut face_ids, &mut loader, &cat[fi]) {
            fallbacks.push(id);
          }
          missing = still;
        }
      }
      missing_all.extend(missing.iter().copied());
      let Some(primary_id) = primary_id else { continue };
      if fake_bold || fake_italic {
        let family = e.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let what = match (fake_bold, fake_italic) {
          (true, true) => "полужирного курсива",
          (true, false) => "полужирного",
          _ => "курсива",
        };
        let w = format!("У шрифта {family} нет {what} начертания — оно имитируется.");
        if !set.warnings.contains(&w) {
          set.warnings.push(w);
        }
      }
      set.styles.insert(req.clone(), StyleFonts { primary: primary_id, fallbacks, fake_bold, fake_italic });
    }
    if !missing_all.is_empty() {
      let list: String = missing_all.iter().take(20).collect();
      set.warnings.push(format!("Для некоторых символов перевода не нашлось шрифта, они пропущены: {list}"));
    }
    if set.styles.is_empty() && !reqs.is_empty() {
      return Err("Не удалось подобрать шрифт для набора перевода.".into());
    }
    Ok(set)
  }

  fn face_id(&mut self, ids: &mut HashMap<(PathBuf, u32), usize>, loader: &mut Loader, e: &Entry) -> Option<usize> {
    let k = (e.path.clone(), e.index);
    if let Some(&id) = ids.get(&k) {
      return Some(id);
    }
    let data = loader.get(e)?;
    let face = ttf_parser::Face::parse(&data, e.index).ok()?;
    let upem = face.units_per_em() as f32;
    let mut glyphs = HashMap::new();
    // Advances for every character in the font's Unicode cmap subtables (cheap: a few thousand entries).
    if let Some(cmap) = face.tables().cmap {
      for sub in cmap.subtables {
        if !sub.is_unicode() {
          continue;
        }
        sub.codepoints(|cp| {
          if let Some(ch) = char::from_u32(cp)
            && let Some(g) = sub.glyph_index(cp)
            && g.0 != 0
          {
            let adv = face.glyph_hor_advance(g).unwrap_or(0) as f32 / upem;
            glyphs.entry(ch).or_insert((g.0, adv));
          }
        });
      }
    }
    let id = self.faces.len();
    self.faces.push(Face { path: e.path.clone(), index: e.index, data, glyphs, used: BTreeSet::new(), token: None });
    ids.insert(k, id);
    Some(id)
  }

  pub fn style(&self, req: &FontReq) -> Option<&StyleFonts> {
    self.styles.get(req).or_else(|| self.styles.values().next())
  }

  /// The face that draws `ch` in this style, if any.
  pub fn face_of(&self, st: &StyleFonts, ch: char) -> Option<usize> {
    if self.faces[st.primary].glyphs.contains_key(&ch) {
      return Some(st.primary);
    }
    st.fallbacks.iter().copied().find(|&f| self.faces[f].glyphs.contains_key(&ch))
  }

  pub fn advance(&self, face: usize, ch: char) -> f32 {
    self.faces[face].glyphs.get(&ch).map(|g| g.1).unwrap_or(0.0)
  }

  /// Width in em (for font size 1).
  pub fn width(&self, st: &StyleFonts, text: &str) -> f32 {
    text.chars().map(|c| self.face_of(st, c).map(|f| self.advance(f, c)).unwrap_or(0.0)).sum()
  }

  /// Splits text into pieces drawn with one face each (characters without a face are dropped).
  pub fn split_by_face(&self, st: &StyleFonts, text: &str) -> Vec<(usize, String, f32)> {
    let mut out: Vec<(usize, String, f32)> = Vec::new();
    for c in text.chars() {
      let Some(f) = self.face_of(st, c) else { continue };
      let adv = self.advance(f, c);
      match out.last_mut() {
        Some((lf, s, w)) if *lf == f => {
          s.push(c);
          *w += adv;
        }
        _ => out.push((f, c.to_string(), adv)),
      }
    }
    out
  }

  pub fn mark_used(&mut self, face: usize, text: &str) {
    self.faces[face].used.extend(text.chars());
  }

  /// Loads the used faces into the document (subset to the used characters when possible).
  pub fn embed(&mut self, doc: &mut PdfDocument) -> Result<(), String> {
    for f in &mut self.faces {
      if f.used.is_empty() {
        continue;
      }
      let mut chars = f.used.clone();
      chars.insert(' ');
      let glyph_map: BTreeMap<char, u16> = chars.iter().filter_map(|c| f.glyphs.get(c).map(|g| (*c, g.0))).collect();
      let fail = |e: &dyn std::fmt::Display| format!("Не удалось встроить шрифт {}: {e}", f.path.display());
      let token = match subset(&f.data, f.index, &glyph_map) {
        Some(bytes) => match doc.fonts_mut().load_true_type_from_bytes(&bytes, true) {
          Ok(t) => t,
          // A whole single font as it is (not a face of a collection).
          Err(_) if f.data.get(0..4) != Some(b"ttcf") => doc.fonts_mut().load_true_type_from_bytes(&f.data, true).map_err(|e| fail(&e))?,
          Err(e) => return Err(fail(&e)),
        },
        None if f.data.get(0..4) != Some(b"ttcf") => doc.fonts_mut().load_true_type_from_bytes(&f.data, true).map_err(|e| fail(&e))?,
        None => return Err(fail(&"collection")),
      };
      f.token = Some(token);
    }
    Ok(())
  }
}

// ---------------------------------------------------------------------------------------------------------------
// Subsetting: glyph ids stay the same (unused outlines are emptied), the cmap keeps only the used characters,
// layout and bitmap tables go. Widths and metrics are untouched, so measurements stay exact.

fn checksum(data: &[u8]) -> u32 {
  let mut sum: u32 = 0;
  for chunk in data.chunks(4) {
    let mut w = [0u8; 4];
    w[..chunk.len()].copy_from_slice(chunk);
    sum = sum.wrapping_add(u32::from_be_bytes(w));
  }
  sum
}

fn cmap_format4(map: &BTreeMap<char, u16>) -> Vec<u8> {
  let pairs: Vec<(u16, u16)> = map.iter().filter(|(c, _)| (**c as u32) < 0xFFFF).map(|(c, g)| (*c as u32 as u16, *g)).collect();
  // Segments of consecutive codes with a constant glyph delta.
  let mut segs: Vec<(u16, u16, u16)> = Vec::new(); // start, end, delta
  for &(c, g) in &pairs {
    let delta = g.wrapping_sub(c);
    match segs.last_mut() {
      Some((_, end, d)) if *end as u32 + 1 == c as u32 && *d == delta => *end = c,
      _ => segs.push((c, c, delta)),
    }
  }
  segs.push((0xFFFF, 0xFFFF, 1));
  let n = segs.len() as u16;
  let mut search = 1u16;
  let mut selector = 0u16;
  while search * 2 <= n {
    search *= 2;
    selector += 1;
  }
  let search_range = search * 2;
  let range_shift = n * 2 - search_range;
  let len = 16 + 8 * n as usize;
  let mut sub = Vec::with_capacity(len);
  for v in [4u16, len as u16, 0, n * 2, search_range, selector, range_shift] {
    sub.extend_from_slice(&v.to_be_bytes());
  }
  for s in &segs {
    sub.extend_from_slice(&s.1.to_be_bytes());
  }
  sub.extend_from_slice(&0u16.to_be_bytes());
  for s in &segs {
    sub.extend_from_slice(&s.0.to_be_bytes());
  }
  for s in &segs {
    sub.extend_from_slice(&s.2.to_be_bytes());
  }
  for _ in &segs {
    sub.extend_from_slice(&0u16.to_be_bytes());
  }
  let mut out = Vec::new();
  for v in [0u16, 1, 3, 1] {
    out.extend_from_slice(&v.to_be_bytes());
  }
  out.extend_from_slice(&12u32.to_be_bytes());
  out.extend_from_slice(&sub);
  out
}

/// A standalone TrueType font with face `index` of `data` (a font or a collection) and only the glyphs of `map`.
pub fn subset(data: &[u8], index: u32, map: &BTreeMap<char, u16>) -> Option<Vec<u8>> {
  // The face's table directory; table offsets are from the start of the file in collections too.
  let at = if data.get(0..4) == Some(b"ttcf") { be32(data, 12 + 4 * index as usize) as usize } else { 0 };
  if be32(data, at) != 0x0001_0000 && data.get(at..at + 4) != Some(b"true") {
    return None;
  }
  let n = be16(data, at + 4) as usize;
  let mut tables: BTreeMap<[u8; 4], &[u8]> = BTreeMap::new();
  for i in 0..n {
    let r = data.get(at + 12 + i * 16..at + 12 + i * 16 + 16)?;
    let (off, len) = (be32(r, 8) as usize, be32(r, 12) as usize);
    tables.insert([r[0], r[1], r[2], r[3]], data.get(off..off.checked_add(len)?)?);
  }
  let head = *tables.get(b"head")?;
  let maxp = *tables.get(b"maxp")?;
  let loca = *tables.get(b"loca")?;
  let glyf = *tables.get(b"glyf")?;
  if head.len() < 54 {
    return None;
  }
  let num_glyphs = be16(maxp, 4) as usize;
  let long = be16(head, 50) == 1;
  let offset = |g: usize| -> Option<usize> {
    if long { loca.get(g * 4..g * 4 + 4).map(|_| be32(loca, g * 4) as usize) } else { loca.get(g * 2..g * 2 + 2).map(|_| be16(loca, g * 2) as usize * 2) }
  };
  // Glyphs to keep: .notdef, the mapped ones and the components of composite glyphs.
  let mut keep = vec![false; num_glyphs];
  let mut work: Vec<usize> = std::iter::once(0).chain(map.values().map(|&g| g as usize)).collect();
  while let Some(g) = work.pop() {
    if g >= num_glyphs || keep[g] {
      continue;
    }
    keep[g] = true;
    let (a, b) = (offset(g)?, offset(g + 1)?);
    if b <= a || b > glyf.len() {
      continue;
    }
    let gd = &glyf[a..b];
    if gd.len() >= 10 && (be16(gd, 0) as i16) < 0 {
      let mut p = 10;
      loop {
        if p + 4 > gd.len() {
          break;
        }
        let flags = be16(gd, p);
        work.push(be16(gd, p + 2) as usize);
        p += 4 + if flags & 1 != 0 { 4 } else { 2 };
        p += if flags & 8 != 0 {
          2
        } else if flags & 0x40 != 0 {
          4
        } else if flags & 0x80 != 0 {
          8
        } else {
          0
        };
        if flags & 0x20 == 0 {
          break;
        }
      }
    }
  }
  let mut new_glyf = Vec::new();
  let mut new_loca = Vec::with_capacity((num_glyphs + 1) * 4);
  for (g, &k) in keep.iter().enumerate() {
    new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
    if k {
      let (a, b) = (offset(g)?, offset(g + 1)?);
      if b > a && b <= glyf.len() {
        new_glyf.extend_from_slice(&glyf[a..b]);
        while new_glyf.len() % 4 != 0 {
          new_glyf.push(0);
        }
      }
    }
  }
  new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
  let mut new_head = head.to_vec();
  new_head[8..12].copy_from_slice(&[0, 0, 0, 0]);
  new_head[50..52].copy_from_slice(&1u16.to_be_bytes());
  let mut new_post = tables.get(b"post").map(|p| p.get(..32).unwrap_or(p).to_vec()).unwrap_or_default();
  if new_post.len() == 32 {
    new_post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
  }

  let mut out_tables: BTreeMap<[u8; 4], Vec<u8>> = BTreeMap::new();
  for tag in [b"hhea", b"maxp", b"OS/2", b"hmtx", b"name", b"cvt ", b"fpgm", b"prep", b"gasp"] {
    if let Some(t) = tables.get(tag) {
      out_tables.insert(*tag, t.to_vec());
    }
  }
  out_tables.insert(*b"head", new_head);
  out_tables.insert(*b"loca", new_loca);
  out_tables.insert(*b"glyf", new_glyf);
  out_tables.insert(*b"cmap", cmap_format4(map));
  if !new_post.is_empty() {
    out_tables.insert(*b"post", new_post);
  }

  let count = out_tables.len() as u16;
  let mut sr = 1u16;
  let mut es = 0u16;
  while sr * 2 <= count {
    sr *= 2;
    es += 1;
  }
  let mut out = Vec::new();
  out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
  for v in [count, sr * 16, es, count * 16 - sr * 16] {
    out.extend_from_slice(&v.to_be_bytes());
  }
  let mut pos = 12 + 16 * count as usize;
  let mut body = Vec::new();
  let mut head_at = 0;
  for (tag, t) in &out_tables {
    out.extend_from_slice(tag);
    out.extend_from_slice(&checksum(t).to_be_bytes());
    out.extend_from_slice(&(pos as u32).to_be_bytes());
    out.extend_from_slice(&(t.len() as u32).to_be_bytes());
    if tag == b"head" {
      head_at = pos;
    }
    body.extend_from_slice(t);
    while body.len() % 4 != 0 {
      body.push(0);
    }
    pos = 12 + 16 * count as usize + body.len();
  }
  out.extend_from_slice(&body);
  let adj = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
  out[head_at + 8..head_at + 12].copy_from_slice(&adj.to_be_bytes());
  Some(out)
}

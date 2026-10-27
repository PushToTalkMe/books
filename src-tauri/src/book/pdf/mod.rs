//! PDF through PDFium. Parsing reads the characters of every page with their positions and groups them into lines,
//! columns and paragraphs (see `layout`). Writing parses the same bytes again, removes the text objects of each
//! translated unit and typesets the translation into the same areas with matching fonts, size, colour and alignment;
//! images, vector graphics, annotations and untranslated text stay as they were.

mod bind;
mod extract;
mod fonts;
mod hyphen;
mod layout;
mod scan;
#[cfg(all(test, windows))]
mod tests;
mod typeset;

pub use scan::{ocr_layer, render_page, scan_info, write_scan};

use super::{Chapter, Env, Format, Parsed, Unit, UnitKind, WriteOptions, Written, tagged};
use fonts::{FontReq, FontSet};
use layout::{Book, Look, UnitGeo};
use pdfium_render::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub fn parse(bytes: &[u8], env: &Env) -> Result<Parsed, String> {
  let _only_one = bind::exclusive();
  let pdfium = bind::pdfium(env)?;
  let doc = bind::open(pdfium, bytes)?;
  let ex = extract::extract(&doc);
  let outline = outline(&doc);
  let book = layout::analyze(&ex, &breaks(&outline));
  if book.units.is_empty() {
    return Err(no_text(&ex));
  }
  let (chapters, of_unit) = chapters(&book, &outline, ex.pages.len());
  let units = book
    .units
    .iter()
    .enumerate()
    .map(|(i, u)| Unit { id: i as u32, chapter: of_unit[i], kind: u.kind, text: u.text.clone() })
    .collect();
  let (title, authors, language) = metadata(&doc);
  Ok(Parsed { format: Format::Pdf, title, authors, language, chapters, units, warnings: page_warnings(&ex) })
}

/// Title, authors (separated by ';') and the declared language.
fn metadata(doc: &PdfDocument) -> (Option<String>, Vec<String>, Option<String>) {
  let meta = doc.metadata();
  let title = meta
    .get(PdfDocumentMetadataTagType::Title)
    .map(|t| t.value().trim().to_string())
    .filter(|t| t.chars().any(char::is_alphanumeric));
  let authors = meta
    .get(PdfDocumentMetadataTagType::Author)
    .map(|a| a.value().split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
    .unwrap_or_default();
  let language = doc.catalog().get_language().ok().map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
  (title, authors, language)
}

fn no_text(ex: &extract::Doc) -> String {
  let invisible: usize = ex.pages.iter().map(|p| p.invisible).sum();
  let foreign: usize = ex.pages.iter().map(|p| p.foreign).sum();
  let visible: usize = ex.pages.iter().map(|p| p.glyphs.len()).sum();
  if invisible > 0 && visible == 0 {
    "Текст в этом PDF невидимый: это скан с наложенным слоем распознанного текста (OCR). Перевести его с сохранением \
     вида страниц нельзя — нужен PDF с настоящим текстом."
      .into()
  } else if foreign > 0 && visible == 0 {
    "Весь текст этого PDF находится внутри вложенных форм (XObject), такой текст пока не переводится.".into()
  } else if visible > 0 {
    "В PDF не нашлось текста для перевода.".into()
  } else {
    "В PDF нет текстового слоя — похоже, это скан. Сначала распознайте текст (OCR), потом переводите.".into()
  }
}

/// "1, 3–5, 9" (pages are 0-based inside, 1-based for people).
fn page_list(pages: &[usize]) -> String {
  let mut parts: Vec<String> = Vec::new();
  let mut i = 0;
  while i < pages.len() {
    let mut j = i;
    while j + 1 < pages.len() && pages[j + 1] == pages[j] + 1 {
      j += 1;
    }
    parts.push(if j > i { format!("{}–{}", pages[i] + 1, pages[j] + 1) } else { format!("{}", pages[i] + 1) });
    i = j + 1;
  }
  if parts.len() > 12 {
    let rest = parts.len() - 12;
    parts.truncate(12);
    parts.push(format!("и ещё {rest}"));
  }
  parts.join(", ")
}

fn page_warnings(ex: &extract::Doc) -> Vec<String> {
  let mut w = Vec::new();
  let empty: Vec<usize> =
    ex.pages.iter().enumerate().filter(|(_, p)| p.glyphs.is_empty() && p.invisible == 0 && p.foreign == 0).map(|(i, _)| i).collect();
  if !empty.is_empty() && empty.len() < ex.pages.len() {
    w.push(format!("Страницы без текста (иллюстрации или сканы) остаются как есть: {}", page_list(&empty)));
  }
  let invisible: Vec<usize> = ex.pages.iter().enumerate().filter(|(_, p)| p.invisible > 0).map(|(i, _)| i).collect();
  if !invisible.is_empty() {
    w.push(format!("Невидимый текст (слой OCR поверх скана) не переводится, стр.: {}", page_list(&invisible)));
  }
  let foreign: Vec<usize> = ex.pages.iter().enumerate().filter(|(_, p)| p.foreign > 0).map(|(i, _)| i).collect();
  if !foreign.is_empty() {
    w.push(format!("Текст внутри вложенных форм (XObject) не переводится, стр.: {}", page_list(&foreign)));
  }
  let rotated: Vec<usize> = ex.pages.iter().enumerate().filter(|(_, p)| p.rotated > 0).map(|(i, _)| i).collect();
  if !rotated.is_empty() {
    w.push(format!("Повёрнутый (не горизонтальный) текст не переводится, стр.: {}", page_list(&rotated)));
  }
  w
}

/// Top-level outline entries with their pages (one wrapping entry is looked into).
fn outline(doc: &PdfDocument) -> Vec<(usize, String)> {
  fn page_of(b: &PdfBookmark) -> Option<usize> {
    if let Some(d) = b.destination()
      && let Ok(p) = d.page_index()
    {
      return usize::try_from(p).ok();
    }
    let action = b.action()?;
    let local = action.as_local_destination_action()?;
    usize::try_from(local.destination().ok()?.page_index().ok()?).ok()
  }
  fn level(first: Option<PdfBookmark>) -> Vec<(usize, String, usize)> {
    let mut out = Vec::new();
    let mut cur = first;
    let mut guard = 0;
    while let Some(b) = cur {
      guard += 1;
      if guard > 5000 {
        break;
      }
      if let Some(p) = page_of(&b) {
        let title = b.title().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        out.push((p, title, b.children_len()));
      }
      cur = b.next_sibling();
    }
    out
  }
  let root = doc.bookmarks().root();
  let mut top = level(root);
  if top.len() == 1
    && top[0].2 >= 2
    && let Some(r) = doc.bookmarks().root()
  {
    top = level(r.first_child());
  }
  let mut out: Vec<(usize, String)> = Vec::new();
  for (p, t, _) in top {
    if out.last().is_some_and(|l| p <= l.0) {
      continue; // out of order or the same page: the first one wins
    }
    out.push((p, t));
  }
  out
}

/// Pages where the outline starts a chapter (when it has chapters at all).
fn breaks(outline: &[(usize, String)]) -> BTreeSet<usize> {
  if outline.len() >= 2 { outline.iter().map(|o| o.0).collect() } else { BTreeSet::new() }
}

fn pages_title(a: usize, b: usize) -> String {
  if a == b { format!("Стр. {}", a + 1) } else { format!("Стр. {}–{}", a + 1, b + 1) }
}

/// Chapters from the outline, else from the biggest headings, else every ten pages.
fn chapters(book: &Book, outline: &[(usize, String)], n_pages: usize) -> (Vec<Chapter>, Vec<u32>) {
  let units = &book.units;
  let mut starts: Vec<(usize, String)> = Vec::new(); // first unit, title
  if outline.len() >= 2 {
    for (p, t) in outline {
      if let Some(i) = units.iter().position(|u| u.page as usize >= *p)
        && starts.last().is_none_or(|s| s.0 < i)
      {
        let title = if t.is_empty() { pages_title(*p, *p) } else { t.clone() };
        starts.push((i, title));
      }
    }
  }
  if starts.len() < 2 {
    starts.clear();
    // Heading size classes, biggest first; the first one used at least twice marks chapters.
    let mut sizes: Vec<f32> = units.iter().filter(|u| u.kind == UnitKind::Heading).map(|u| u.size).collect();
    sizes.sort_by(|a, b| b.total_cmp(a));
    let mut classes: Vec<(f32, usize)> = Vec::new();
    for s in sizes {
      match classes.last_mut() {
        Some(c) if (c.0 - s).abs() <= 0.05 * c.0 => c.1 += 1,
        _ => classes.push((s, 1)),
      }
    }
    if let Some(&(size, _)) = classes.iter().find(|c| c.1 >= 2) {
      for (i, u) in units.iter().enumerate() {
        if u.kind == UnitKind::Heading && (u.size - size).abs() <= 0.05 * size {
          // Consecutive headings of the class ("Chapter 3" / "The Storm") make one start.
          if starts.last().is_some_and(|s: &(usize, String)| units[s.0..i].iter().all(|x| x.kind == UnitKind::Heading)) {
            let last = starts.last_mut().unwrap();
            last.1 = format!("{}. {}", last.1, tagged::plain(&u.text).trim());
            continue;
          }
          starts.push((i, tagged::plain(&u.text).trim().to_string()));
        }
      }
    }
    // Headings that leave one chapter holding most of a long book (title-page lines of the biggest size, say)
    // are no help in finding one's way: pages then.
    if !starts.is_empty() {
      let mut cuts: Vec<usize> = starts.iter().map(|s| s.0).collect();
      if cuts[0] > 0 {
        cuts.insert(0, 0);
      }
      cuts.push(units.len());
      let largest = cuts.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
      if n_pages > 15 && units.len() > 150 && largest * 10 > units.len() * 6 {
        starts.clear();
      }
    }
  }
  let mut of_unit = vec![0u32; units.len()];
  let mut chapters: Vec<Chapter> = Vec::new();
  if !starts.is_empty() {
    let mut bounds: Vec<(usize, String)> = Vec::new();
    if starts[0].0 > 0 {
      let last_page = units[starts[0].0 - 1].page as usize;
      bounds.push((0, pages_title(units[0].page as usize, last_page)));
    }
    bounds.extend(starts);
    for (c, (from, title)) in bounds.iter().enumerate() {
      let to = bounds.get(c + 1).map(|b| b.0).unwrap_or(units.len());
      for x in &mut of_unit[*from..to] {
        *x = c as u32;
      }
      chapters.push(Chapter { title: title.clone() });
    }
  } else {
    // Every ten pages.
    let mut by_block: BTreeMap<usize, u32> = BTreeMap::new();
    for (i, u) in units.iter().enumerate() {
      let block = u.page as usize / 10;
      let next = by_block.len() as u32;
      let c = *by_block.entry(block).or_insert(next);
      if c as usize == chapters.len() {
        chapters.push(Chapter { title: pages_title(block * 10, (block * 10 + 9).min(n_pages.saturating_sub(1))) });
      }
      of_unit[i] = c;
    }
  }
  (chapters, of_unit)
}

// ---------------------------------------------------------------------------------------------------------------
// Writing.

struct JobLook {
  req: FontReq,
  color: [u8; 4],
  ratio: f32,
  rise: f32,
}

struct Job {
  unit: usize,
  looks: Vec<JobLook>,
  runs: Vec<typeset::Run>,
}

fn req_of(ex: &extract::Doc, font: u32) -> FontReq {
  let f = &ex.fonts[font as usize];
  FontReq { class: f.class, bold: f.bold, italic: f.italic, hint: fonts::family_hint(&f.name) }
}

fn job_look(ex: &extract::Doc, l: &Look, base_size: f32) -> JobLook {
  JobLook { req: req_of(ex, l.font), color: l.color, ratio: l.size / base_size, rise: l.rise / base_size }
}

/// The translation as runs of looks: text outside tags in the unit's main look, inside a tag in the look of the
/// source run with that number.
fn job_for(ex: &extract::Doc, i: usize, u: &UnitGeo, translation: &str) -> Option<Job> {
  let fixed = tagged::repair(&u.text, translation);
  let base_size = u.base.size.max(0.1);
  let mut looks = vec![job_look(ex, &u.base, base_size)];
  let mut by_tag: HashMap<u32, usize> = HashMap::new();
  for (n, l) in &u.tags {
    by_tag.insert(*n, looks.len());
    looks.push(job_look(ex, l, base_size));
  }
  let mut stack: Vec<u32> = Vec::new();
  let mut runs: Vec<typeset::Run> = Vec::new();
  for t in tagged::tokenize(&fixed) {
    match t {
      tagged::Token::Text(s) => {
        let look = stack.iter().rev().find_map(|n| by_tag.get(n).copied()).unwrap_or(0);
        runs.push(typeset::Run { text: tagged::collapse_space(&s), look });
      }
      tagged::Token::Open(_, n) => stack.push(n),
      tagged::Token::Close(_, n) => {
        if let Some(p) = stack.iter().rposition(|x| *x == n) {
          stack.remove(p);
        }
      }
      tagged::Token::Empty(_, _) => runs.push(typeset::Run { text: " ".into(), look: 0 }),
    }
  }
  if !runs.iter().any(|r| r.text.chars().any(|c| !c.is_whitespace())) {
    return None;
  }
  Some(Job { unit: i, looks, runs })
}

struct JobMeasure<'a> {
  set: &'a FontSet,
  styles: Vec<&'a fonts::StyleFonts>,
}

impl typeset::Measure for JobMeasure<'_> {
  fn width(&self, look: usize, text: &str) -> f32 {
    self.set.width(self.styles[look], text)
  }
}

/// A text object to create, at the place of original object `anchor` in the content (keeps the reading order).
struct Draw {
  anchor: usize,
  x: f32,
  y: f32,
  size: f32,
  color: [u8; 4],
  face: usize,
  text: String,
  fake_bold: bool,
  fake_italic: bool,
}

fn kind_word(k: UnitKind) -> &'static str {
  match k {
    UnitKind::Heading => "Заголовок",
    UnitKind::Note => "Сноска",
    UnitKind::Header => "Колонтитул",
    UnitKind::Caption => "Подпись",
    _ => "Абзац",
  }
}

pub fn write(bytes: &[u8], opts: &WriteOptions, env: &Env) -> Result<Written, String> {
  let _only_one = bind::exclusive();
  let pdfium = bind::pdfium(env)?;
  let mut doc = bind::open(pdfium, bytes)?;
  let ex = extract::extract(&doc);
  let book = layout::analyze(&ex, &breaks(&outline(&doc)));
  let mut warnings: Vec<String> = Vec::new();

  let jobs: Vec<Job> = book
    .units
    .iter()
    .enumerate()
    .filter_map(|(i, u)| opts.translations.get(&(i as u32)).and_then(|t| job_for(&ex, i, u, t)))
    .collect();
  if jobs.is_empty() {
    return Ok(Written { bytes: bytes.to_vec(), warnings });
  }
  let translated: BTreeSet<u32> = jobs.iter().map(|j| j.unit as u32).collect();

  // Objects that go: every text object with a character of a translated unit (and exact copies over it).
  let mut remove: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new(); // page → object list positions (in Page::objs)
  for j in &jobs {
    for s in &book.units[j.unit].segs {
      let p = s.page as usize;
      for &li in &s.lines {
        for &g in &book.lines[p][li].gl {
          remove.entry(p).or_default().insert(ex.pages[p].glyphs[g as usize].obj as usize);
        }
      }
    }
  }
  // Text of other units or of no unit inside those objects is drawn again where it was (word by word).
  struct Leftover {
    page: usize,
    anchor: usize,
    x: f32,
    y: f32,
    look: Look,
    text: String,
  }
  let mut leftovers: Vec<Leftover> = Vec::new();
  for (&p, objs) in &remove {
    let page = &ex.pages[p];
    for l in &book.lines[p] {
      let mut cur: Option<Leftover> = None;
      for (k, &g) in l.gl.iter().enumerate() {
        let gl = &page.glyphs[g as usize];
        let keep = objs.contains(&(gl.obj as usize)) && !book.owner[p][g as usize].is_some_and(|u| translated.contains(&u));
        if (!keep || l.space[k])
          && let Some(c) = cur.take()
        {
          leftovers.push(c);
        }
        if keep {
          let o = &page.objs[gl.obj as usize];
          let look = Look { font: o.font, color: o.color, size: gl.size, rise: 0.0 };
          match cur.as_mut() {
            Some(c) if c.look == look => c.text.push(gl.ch),
            _ => {
              if let Some(c) = cur.take() {
                leftovers.push(c);
              }
              let anchor = o.index as usize;
              cur = Some(Leftover { page: p, anchor, x: gl.x0, y: gl.base, look, text: gl.ch.to_string() });
            }
          }
        }
      }
      if let Some(c) = cur.take() {
        leftovers.push(c);
      }
    }
  }

  // Fonts for everything that will be drawn.
  let mut needs: BTreeMap<FontReq, BTreeSet<char>> = BTreeMap::new();
  for j in &jobs {
    for r in &j.runs {
      let e = needs.entry(j.looks[r.look].req.clone()).or_default();
      e.extend(r.text.chars());
      e.insert('-');
    }
  }
  for l in &leftovers {
    needs.entry(req_of(&ex, l.look.font)).or_default().extend(l.text.chars());
  }
  let mut set = FontSet::resolve(&needs, &env.font_dirs)?;
  warnings.append(&mut set.warnings);

  // Typesetting. Translated units that followed each other through the same regions form a story and flow
  // together; where an untranslated unit shares a region, each unit keeps to its own areas.
  struct Task {
    jobs: Vec<usize>,
    areas: Vec<typeset::Area>,
  }
  let mut stories: Vec<(Vec<usize>, Vec<u32>)> = Vec::new();
  let mut open: HashMap<u32, usize> = HashMap::new(); // story's last region → story
  for (ji, j) in jobs.iter().enumerate() {
    let mut regs: Vec<u32> = Vec::new();
    for s in &book.units[j.unit].segs {
      if regs.last() != Some(&s.region) {
        regs.push(s.region);
      }
    }
    let si = match open.remove(&regs[0]) {
      Some(si) => {
        stories[si].0.push(ji);
        stories[si].1.extend(regs.iter().skip(1));
        si
      }
      None => {
        stories.push((vec![ji], regs));
        stories.len() - 1
      }
    };
    open.insert(*stories[si].1.last().unwrap(), si);
  }
  let mut tasks: Vec<Task> = Vec::new();
  for (js, regs) in stories {
    let whole = regs.iter().all(|&r| book.regions[r as usize].units.iter().all(|u| translated.contains(u)));
    if whole {
      let areas = regs
        .iter()
        .map(|&r| {
          let g = &book.regions[r as usize];
          typeset::Area { page: g.page, left: g.left, right: g.right, first_base: g.first_base, limit: g.limit }
        })
        .collect();
      tasks.push(Task { jobs: js, areas });
    } else {
      for ji in js {
        let areas = book.units[jobs[ji].unit]
          .segs
          .iter()
          .map(|s| typeset::Area { page: s.page, left: s.left, right: s.right, first_base: s.first_base, limit: s.limit })
          .collect();
        tasks.push(Task { jobs: vec![ji], areas });
      }
    }
  }
  tasks.sort_by_key(|t| t.jobs[0]);
  let looks_of = |j: &Job| -> Vec<typeset::LookM> { j.looks.iter().map(|l| typeset::LookM { ratio: l.ratio, rise: l.rise }).collect() };
  let measures: Vec<JobMeasure> =
    jobs.iter().map(|j| JobMeasure { set: &set, styles: j.looks.iter().map(|l| set.style(&l.req).expect("resolved")).collect() }).collect();
  let job_looks: Vec<Vec<typeset::LookM>> = jobs.iter().map(looks_of).collect();
  let run_task = |t: &Task, max_scale: f32| -> typeset::Flow {
    let paras: Vec<typeset::Para> = t
      .jobs
      .iter()
      .map(|&ji| {
        let u = &book.units[jobs[ji].unit];
        typeset::Para {
          runs: &jobs[ji].runs,
          looks: &job_looks[ji],
          m: &measures[ji],
          align: u.align,
          indent: u.indent,
          size: u.base.size,
          leading: u.segs[0].leading,
          gap: u.segs[0].gap,
        }
      })
      .collect();
    typeset::flow(&t.areas, &paras, max_scale)
  };
  let mut flows: Vec<typeset::Flow> = tasks.iter().map(|t| run_task(t, 1.0)).collect();
  // Body text (and notes) gets one size: per page the smallest any story there needed, and across the book the
  // size most of the text could keep (a few dense pages do not shrink the whole book).
  let class_of = |t: &Task| {
    let u = &book.units[jobs[t.jobs[0]].unit];
    matches!(u.kind, UnitKind::Paragraph | UnitKind::Note).then_some((u.kind == UnitKind::Note, (u.base.size * 2.0).round() as i32))
  };
  let mut caps: HashMap<(u32, bool, i32), f32> = HashMap::new();
  let mut by_class: HashMap<(bool, i32), Vec<(f32, usize)>> = HashMap::new();
  for (t, fl) in tasks.iter().zip(&flows) {
    if let (Some((note, size)), false) = (class_of(t), fl.overflow) {
      for a in &t.areas {
        let c = caps.entry((a.page, note, size)).or_insert(1.0);
        *c = c.min(fl.scale);
      }
      let chars: usize = t.jobs.iter().map(|&ji| jobs[ji].runs.iter().map(|r| r.text.len()).sum::<usize>()).sum();
      by_class.entry((note, size)).or_default().push((fl.scale, chars));
    }
  }
  let book_cap: HashMap<(bool, i32), f32> = by_class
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
    let Some((note, size)) = class_of(t) else { continue };
    let page_cap = t.areas.iter().map(|a| caps.get(&(a.page, note, size)).copied().unwrap_or(1.0)).fold(1.0f32, f32::min);
    let cap = page_cap.min(book_cap.get(&(note, size)).copied().unwrap_or(1.0));
    if cap < fl.scale - 1e-3 {
      *fl = run_task(t, cap);
    }
  }

  let mut draws: BTreeMap<usize, Vec<Draw>> = BTreeMap::new();
  let mut small: Vec<String> = Vec::new();
  let mut shrunk = 0usize;
  let mut min_scale: f32 = 1.0;
  // Where each unit's text was in each page's content.
  let anchor_of = |unit: usize| -> BTreeMap<usize, usize> {
    let mut anchors = BTreeMap::new();
    for s in &book.units[unit].segs {
      let p = s.page as usize;
      for &li in &s.lines {
        for &g in &book.lines[p][li].gl {
          let idx = ex.pages[p].objs[ex.pages[p].glyphs[g as usize].obj as usize].index as usize;
          let a = anchors.entry(p).or_insert(idx);
          *a = (*a).min(idx);
        }
      }
    }
    anchors
  };
  for (t, fl) in tasks.iter().zip(flows) {
    let first = &book.units[jobs[t.jobs[0]].unit];
    if fl.scale < 0.999 {
      shrunk += t.jobs.len();
      min_scale = min_scale.min(fl.scale);
    }
    if fl.overflow {
      small.push(format!("{} на стр. {} не поместился даже мелким шрифтом и выходит за свои границы", kind_word(first.kind), first.page + 1));
    } else if fl.scale < 0.695 {
      small.push(format!("{} на стр. {} не поместился и набран заметно мельче ({:.0}%)", kind_word(first.kind), first.page + 1, fl.scale * 100.0));
    }
    // The whole story goes where its first text object on the page was, in the story's own order (paragraphs
    // may have moved between its pages).
    let mut anchors: BTreeMap<usize, usize> = BTreeMap::new();
    for &ji in &t.jobs {
      for (p, a) in anchor_of(jobs[ji].unit) {
        let e = anchors.entry(p).or_insert(a);
        *e = (*e).min(a);
      }
    }
    for (k, ops) in fl.ops.into_iter().enumerate() {
      let j = &jobs[t.jobs[k]];
      let styles = &measures[t.jobs[k]].styles;
      for op in ops {
        let st = styles[op.look];
        let jl = &j.looks[op.look];
        let page = op.page as usize;
        let anchor = anchors.get(&page).copied().unwrap_or(usize::MAX);
        let mut x = op.x;
        for (face, text, w) in set.split_by_face(st, &op.text) {
          let (fake_bold, fake_italic) = (st.fake_bold, st.fake_italic);
          draws.entry(page).or_default().push(Draw { anchor, x, y: op.y, size: op.size, color: jl.color, face, text, fake_bold, fake_italic });
          x += w * op.size;
        }
      }
    }
  }
  for l in &leftovers {
    let req = req_of(&ex, l.look.font);
    let Some(st) = set.style(&req) else { continue };
    let mut x = l.x;
    for (face, text, w) in set.split_by_face(st, &l.text) {
      draws.entry(l.page).or_default().push(Draw {
        anchor: l.anchor,
        x,
        y: l.y,
        size: l.look.size,
        color: l.look.color,
        face,
        text,
        fake_bold: st.fake_bold,
        fake_italic: st.fake_italic,
      });
      x += w * l.look.size;
    }
  }
  if shrunk > 0 {
    warnings.push(format!(
      "Перевод длиннее оригинала: {shrunk} фрагм. набраны мельче исходного шрифта (до {:.0}%).",
      min_scale * 100.0
    ));
  }
  if small.len() > 20 {
    let rest = small.len() - 20;
    small.truncate(20);
    small.push(format!("…и ещё {rest} таких фрагментов"));
  }
  warnings.extend(small);

  for ds in draws.values() {
    for d in ds {
      set.mark_used(d.face, &d.text);
    }
  }
  set.embed(&mut doc)?;

  // Pages: remove, draw, regenerate once.
  let pages: BTreeSet<usize> = remove.keys().chain(draws.keys()).copied().collect();
  for p in pages {
    let mut page = doc.pages().get(p as PdfPageIndex).map_err(|e| format!("Не удалось открыть страницу {}: {e}", p + 1))?;
    page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    let pg = &ex.pages[p];
    let mut indices: BTreeSet<usize> = BTreeSet::new();
    if let Some(objs) = remove.get(&p) {
      for &o in objs {
        let r = pg.objs[o].rect;
        indices.insert(pg.objs[o].index as usize);
        // Copies PDFium merged away (fake bold, shadows) under the removed text.
        for (si, sr) in &pg.shadows {
          let inter = (r.x1.min(sr.x1) - r.x0.max(sr.x0)).max(0.0) * (r.y1.min(sr.y1) - r.y0.max(sr.y0)).max(0.0);
          let area = (sr.width() * sr.height()).max(0.01);
          if inter / area >= 0.8 {
            indices.insert(*si as usize);
          }
        }
      }
    }
    for &i in indices.iter().rev() {
      page.objects_mut().remove_object_at_index(i).map_err(|e| format!("Не удалось убрать текст на стр. {}: {e}", p + 1))?;
    }
    let removed: Vec<usize> = indices.into_iter().collect();
    let mut list: Vec<&Draw> = draws.get(&p).map(|v| v.iter().collect()).unwrap_or_default();
    list.sort_by_key(|d| d.anchor); // stable: the typesetting order stays within one anchor
    let mut inserted = 0usize;
    for d in list {
      if d.text.is_empty() {
        continue;
      }
      let Some(token) = set.faces[d.face].token else { continue };
      let mut obj = PdfPageTextObject::new(&doc, &d.text, token, PdfPoints::new(d.size)).map_err(|e| e.to_string())?;
      if d.fake_italic {
        obj.transform(1.0, 0.0, 0.2, 1.0, 0.0, 0.0).map_err(|e| e.to_string())?;
      }
      obj.translate(PdfPoints::new(d.x), PdfPoints::new(d.y)).map_err(|e| e.to_string())?;
      let color = PdfColor::new(d.color[0], d.color[1], d.color[2], d.color[3]);
      obj.set_fill_color(color).map_err(|e| e.to_string())?;
      if d.fake_bold {
        obj.set_render_mode(PdfPageTextRenderMode::FilledThenStroked).map_err(|e| e.to_string())?;
        obj.set_stroke_color(color).map_err(|e| e.to_string())?;
        obj.set_stroke_width(PdfPoints::new(d.size * 0.03)).map_err(|e| e.to_string())?;
      }
      // Where the anchor object was, after the removals and the objects already inserted before it.
      let at = d.anchor.saturating_sub(removed.partition_point(|&r| r < d.anchor)) + inserted;
      let objects = page.objects_mut();
      if at < objects.len() {
        objects.insert_object_at_index(at, PdfPageObject::Text(obj)).map_err(|e| e.to_string())?;
      } else {
        objects.add_text_object(obj).map_err(|e| e.to_string())?;
      }
      inserted += 1;
    }
    page.regenerate_content().map_err(|e| format!("Не удалось пересобрать стр. {}: {e}", p + 1))?;
  }
  if !opts.target_lang.is_empty() {
    let _ = doc.catalog_mut().set_language(opts.target_lang);
  }
  let out = doc.save_to_bytes().map_err(|e| format!("Не удалось сохранить PDF: {e}"))?;
  Ok(Written { bytes: out, warnings })
}

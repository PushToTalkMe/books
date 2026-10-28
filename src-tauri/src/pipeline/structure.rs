//! The structure of a scanned book: which blocks are its printed table of contents and which lines are the titles of
//! its parts and chapters. Recognition reads page by page (and the built-in Tesseract marks no headings at all), so
//! here the text model looks at the whole book: first its opening and closing pages, where a printed contents is,
//! then the book in parts, with the contents' titles to go by. The marks go into the pages as block kinds — the user
//! sees them on the «Страницы» tab and can change them; blocks the user edited are left alone. Where the model gives
//! no answer, the guesses of `scan::build_units` (contents by their page numbers, "Глава 3" lines) remain.

use super::text::parse_json;
use super::{AskError, Ctx, Res, Role, Stop};
use crate::book::scan::{BlockKind, ScanBlock, ScanPage};
use crate::book::{lang, tagged};
use crate::llm::Request;
use crate::project::StageKey;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;

/// Pages at each end of the book shown when looking for the printed contents.
const ENDS: usize = 12;
/// Characters of outline per request when looking for titles (about 3–4 thousand tokens).
const CHUNK_CHARS: usize = 9000;
/// The most pages in one request.
const CHUNK_PAGES: usize = 40;

const SYSTEM: &str = "You restore the structure of a printed book that was scanned and read by OCR. You see its pages as lines, one per text block: [page:block] text (long paragraphs are cut short). You never invent blocks: you only name the ones you are shown, by their [page:block] labels. Answer with JSON only.";

/// Blocks the model may mark: text that is not a running head, a footnote, a page number or a picture.
fn candidate(b: &ScanBlock) -> bool {
  !matches!(b.kind, BlockKind::Header | BlockKind::Note | BlockKind::PageNumber | BlockKind::Picture) && tagged::plain(&b.text).chars().any(char::is_alphabetic)
}

/// What the marks depend on: the pages' text (not the kinds, which the marks change) and what the user edited.
pub fn text_fingerprint(pages: &[ScanPage]) -> u64 {
  use std::hash::{Hash, Hasher};
  let mut h = std::collections::hash_map::DefaultHasher::new();
  for p in pages {
    p.index.hash(&mut h);
    for b in p.blocks.iter().filter(|b| candidate(b)) {
      b.id.hash(&mut h);
      b.text.hash(&mut h);
      b.edited.hash(&mut h);
    }
  }
  h.finish()
}

/// One page as the model sees it: "## Page 12" and a line per candidate block.
fn outline(p: &ScanPage) -> String {
  let mut out = format!("## Page {}\n", p.index + 1);
  for b in p.blocks.iter().filter(|b| candidate(b)) {
    let text = tagged::collapse_space(&tagged::plain(&b.text));
    let text = text.trim();
    let n = text.chars().count();
    let shown = if n > 110 { format!("{}… ({n} chars)", text.chars().take(90).collect::<String>()) } else { text.to_string() };
    out.push_str(&format!("[{}:{}] {}\n", p.index + 1, b.id, shown.replace('\n', " ")));
  }
  out
}

/// The (page index, block id) of the blocks a page shows the model.
fn shown_blocks(p: &ScanPage) -> Vec<(u32, u32)> {
  p.blocks.iter().filter(|b| candidate(b)).map(|b| (p.index, b.id)).collect()
}

/// "12:3" labels from the answer's array, as (page index, block id), only those that were shown.
fn labels(v: &Value, key: &str, shown: &HashSet<(u32, u32)>) -> Vec<(u32, u32)> {
  let re = regex::Regex::new(r"(\d+)\s*:\s*(\d+)").unwrap();
  let mut out = Vec::new();
  for item in v.get(key).and_then(Value::as_array).into_iter().flatten() {
    let s = match item {
      Value::String(s) => s.clone(),
      other => other.to_string(),
    };
    for c in re.captures_iter(&s) {
      let (Ok(page), Ok(block)) = (c[1].parse::<u32>(), c[2].parse::<u32>()) else { continue };
      let at = (page.saturating_sub(1), block);
      if page > 0 && shown.contains(&at) && !out.contains(&at) {
        out.push(at);
      }
    }
  }
  out
}

fn strings(v: &Value, key: &str) -> Vec<String> {
  v.get(key)
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .map(|s| tagged::collapse_space(s).trim().to_string())
    .filter(|s| s.chars().any(char::is_alphabetic))
    .collect()
}

/// Puts the marks into the pages: earlier marks are undone first; blocks the user edited are never touched.
/// Returns how many blocks are now contents and how many headings.
pub fn apply(pages: &mut [ScanPage], contents: &[(u32, u32)], headings: &[(u32, u32)]) -> (usize, usize) {
  for p in pages.iter_mut() {
    for (id, was) in std::mem::take(&mut p.marked) {
      if let Some(b) = p.blocks.iter_mut().find(|b| b.id == id && !b.edited) {
        b.kind = was;
      }
    }
  }
  let contents: HashSet<(u32, u32)> = contents.iter().copied().collect();
  let mut counts = (0, 0);
  for p in pages.iter_mut() {
    let index = p.index;
    let mut marked = Vec::new();
    for b in p.blocks.iter_mut().filter(|b| !b.edited && candidate(b)) {
      let want = if contents.contains(&(index, b.id)) {
        BlockKind::Contents
      } else if headings.contains(&(index, b.id)) && tagged::plain(&b.text).chars().count() <= 200 {
        BlockKind::Heading
      } else {
        continue;
      };
      if b.kind != want {
        marked.push((b.id, b.kind));
        b.kind = want;
      }
      if want == BlockKind::Contents { counts.0 += 1 } else { counts.1 += 1 }
    }
    p.marked = marked;
  }
  counts
}

/// Pages in requests of about CHUNK_CHARS of outline.
fn chunks(pages: &[ScanPage]) -> Vec<Vec<usize>> {
  let mut out: Vec<Vec<usize>> = Vec::new();
  let mut size = 0;
  for (k, p) in pages.iter().enumerate() {
    let len = outline(p).len();
    if out.last().is_none_or(|c| c.len() >= CHUNK_PAGES || (size + len > CHUNK_CHARS && !c.is_empty())) {
      out.push(Vec::new());
      size = 0;
    }
    out.last_mut().unwrap().push(k);
    size += len;
  }
  out
}

async fn ask_json(ctx: &Arc<Ctx>, user: String, max_tokens: u32, what: &str) -> Res<Option<Value>> {
  let thinking = ctx.endpoint(Role::Translator).thinking;
  let req = Request {
    system: SYSTEM.into(),
    user,
    temperature: 0.0,
    max_tokens: max_tokens + if thinking { 4000 } else { 0 },
    json: true,
    max_bytes: 60_000,
  };
  match ctx.ask(Role::Translator, &req).await {
    Ok(r) => match parse_json(&r.text) {
      Some(v) => Ok(Some(v)),
      None => {
        ctx.log("warn", format!("Структура книги: {what} — модель ответила не в том виде, эта часть размечена без неё"));
        Ok(None)
      }
    },
    Err(AskError::Stop(s)) => Err(s),
    Err(AskError::Runaway(why)) => {
      ctx.log("warn", format!("Структура книги: {what} — {why}; эта часть размечена без модели"));
      Ok(None)
    }
  }
}

/// The structure stage: marks the printed contents and the chapter titles, unless the pages' text is as it was
/// when they were last marked.
pub async fn mark(ctx: &Arc<Ctx>) -> Res<()> {
  let (title, src_lang, done_for) = {
    let st = ctx.state.lock().unwrap();
    (st.meta.title.clone(), st.meta.options.source_lang.clone(), st.meta.structure_hash)
  };
  let mut pages = ctx.store.ocr(&ctx.id);
  let hash = text_fingerprint(&pages);
  if pages.is_empty() || done_for == Some(hash) {
    return Ok(());
  }
  let book = format!("# Book\nTitle: {title}\nLanguage: {}\n", lang::name(&src_lang));
  let parts = chunks(&pages);
  ctx.stage_begin(StageKey::Structure, parts.len() as u32 + 1, 0);
  ctx.log("info", "Структура книги: модель ищет оглавление и заголовки глав");

  // 1. The printed contents, on the first and the last pages.
  ctx.message("Структура книги: ищу оглавление");
  let ends: Vec<usize> = if pages.len() <= ENDS * 2 { (0..pages.len()).collect() } else { (0..ENDS).chain(pages.len() - ENDS..pages.len()).collect() };
  let shown: HashSet<(u32, u32)> = ends.iter().flat_map(|&k| shown_blocks(&pages[k])).collect();
  let mut user = format!("{book}\n# The first and the last pages of the book\n");
  for &k in &ends {
    user.push_str(&outline(&pages[k]));
  }
  user.push_str(
    "\nFind the book's printed table of contents on these pages, if it has one, and answer:\n\
     {\"contents\": [\"page:block\", …], \"titles\": [\"…\", …]}\n\
     - \"contents\": every block of the table of contents — its heading (\"Contents\", \"Содержание\"…) and every entry. [] when these pages have none.\n\
     - \"titles\": the titles its entries name, in their order, as printed, without leader dots and page numbers.\n",
  );
  let mut answered = 0;
  let (contents, titles) = match ask_json(ctx, user, 3000, "оглавление").await? {
    Some(v) => {
      answered += 1;
      (labels(&v, "contents", &shown), strings(&v, "titles"))
    }
    None => (Vec::new(), Vec::new()),
  };
  ctx.stage_advance(StageKey::Structure, 1);

  // 2. The titles where parts and chapters begin, the book in parts.
  let contents_set: HashSet<(u32, u32)> = contents.iter().copied().collect();
  let mut headings: Vec<(u32, u32)> = Vec::new();
  for part in &parts {
    ctx.check_stop()?;
    let (first, last) = (pages[part[0]].index + 1, pages[*part.last().unwrap()].index + 1);
    ctx.message(format!("Структура книги: страницы {first}–{last} из {}", pages.len()));
    let shown: HashSet<(u32, u32)> = part.iter().flat_map(|&k| shown_blocks(&pages[k])).filter(|at| !contents_set.contains(at)).collect();
    if shown.is_empty() {
      ctx.stage_advance(StageKey::Structure, 1);
      continue;
    }
    let mut user = book.clone();
    if !titles.is_empty() {
      user.push_str("\n# Titles in the book's table of contents, in order\n");
      for (n, t) in titles.iter().enumerate() {
        user.push_str(&format!("{}. {t}\n", n + 1));
      }
    }
    user.push_str(&format!("\n# Pages {first}–{last}\n"));
    for &k in part {
      user.push_str(&outline(&pages[k]));
    }
    user.push_str(
      "\nWhich blocks are titles of the book's parts, chapters or sections, where such a part begins in the text? Answer:\n\
       {\"headings\": [\"page:block\", …]}\n\
       - A title split over two blocks (\"Chapter 3\" and its name on the next line): both.\n\
       - Not titles: running heads, the table of contents and its lines, the lines of the title page, epigraphs, ordinary sentences.\n\
       - [] when these pages have none.\n",
    );
    if let Some(v) = ask_json(ctx, user, 1500, &format!("страницы {first}–{last}")).await? {
      answered += 1;
      headings.extend(labels(&v, "headings", &shown));
    }
    ctx.stage_advance(StageKey::Structure, 1);
  }

  // Nothing answered: the pages stay as they are (the guesses of build_units work). Asked again only when the
  // pages' text changes — a model that cannot do it now would not do it on the next start either.
  if answered == 0 {
    ctx.log("warn", "Структура книги: модель не ответила — главы и оглавление определены по виду строк");
    ctx.state.lock().unwrap().meta.structure_hash = Some(hash);
    return Ok(());
  }
  let (c, h) = apply(&mut pages, &contents, &headings);
  ctx.store.save_ocr(&ctx.id, &pages).map_err(Stop::Fatal)?;
  ctx.state.lock().unwrap().meta.structure_hash = Some(hash);
  let where_contents = if c > 0 {
    let on: Vec<u32> = contents.iter().map(|(p, _)| p + 1).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    format!("оглавление — {c} строк (стр. {})", on.iter().map(u32::to_string).collect::<Vec<_>>().join(", "))
  } else {
    "печатного оглавления не найдено".into()
  };
  ctx.log("info", format!("Структура книги: {where_contents}; заголовков частей и глав — {h}"));
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn block(id: u32, kind: BlockKind, text: &str) -> ScanBlock {
    ScanBlock {
      id,
      kind,
      bbox: [0.0, 0.0, 10.0, 10.0],
      text: text.into(),
      raw: text.into(),
      control: None,
      confidence: 1.0,
      flags: vec![],
      edited: false,
      line_height: None,
      align: None,
    }
  }

  fn page(index: u32, blocks: Vec<ScanBlock>) -> ScanPage {
    ScanPage { index, width: 100, height: 100, blocks, ..Default::default() }
  }

  #[test]
  fn the_model_sees_short_lines_and_names_only_them() {
    let p = page(4, vec![
      block(1, BlockKind::Header, "THE QUIET COAST"),
      block(2, BlockKind::Paragraph, "ГЛАВА ПЕРВАЯ"),
      block(3, BlockKind::Paragraph, &"Long paragraph text. ".repeat(20)),
      block(4, BlockKind::PageNumber, "5"),
    ]);
    let o = outline(&p);
    assert!(o.starts_with("## Page 5\n[5:2] ГЛАВА ПЕРВАЯ\n[5:3] Long paragraph"), "{o}");
    assert!(o.contains("… (") && !o.contains("THE QUIET COAST") && !o.contains("[5:4]"));
    let shown: HashSet<(u32, u32)> = [(4, 2), (4, 3)].into_iter().collect();
    let v: Value = serde_json::from_str(r#"{"headings": ["5:2", "5:9", "[5 : 3]", "7:1"]}"#).unwrap();
    // Unknown labels are ignored; the page in the label is counted from 1.
    assert_eq!(labels(&v, "headings", &shown), vec![(4, 2), (4, 3)]);
  }

  #[test]
  fn marks_go_in_and_come_out_again_but_never_over_the_users_edits() {
    let mut pages = vec![
      page(0, vec![block(1, BlockKind::Paragraph, "Содержание"), block(2, BlockKind::Heading, "Глава 1 ....... 5")]),
      page(1, vec![block(1, BlockKind::Paragraph, "Глава 1"), block(2, BlockKind::Paragraph, "Текст главы."), block(3, BlockKind::Verse, "Строфа")]),
    ];
    pages[1].blocks[2].edited = true;
    let (c, h) = apply(&mut pages, &[(0, 1), (0, 2)], &[(1, 1), (1, 3)]);
    assert_eq!((c, h), (2, 1));
    assert_eq!(pages[0].blocks.iter().map(|b| b.kind).collect::<Vec<_>>(), vec![BlockKind::Contents, BlockKind::Contents]);
    assert_eq!(pages[1].blocks[0].kind, BlockKind::Heading);
    assert_eq!(pages[1].blocks[2].kind, BlockKind::Verse, "the user's edit stays");
    assert_eq!(pages[0].marked, vec![(1, BlockKind::Paragraph), (2, BlockKind::Heading)]);
    // Marked again with other answers: the earlier marks are undone first.
    let (c, h) = apply(&mut pages, &[], &[(1, 2)]);
    assert_eq!((c, h), (0, 1));
    assert_eq!(pages[0].blocks[0].kind, BlockKind::Paragraph);
    assert_eq!(pages[0].blocks[1].kind, BlockKind::Heading);
    assert_eq!(pages[1].blocks[0].kind, BlockKind::Paragraph);
    assert_eq!(pages[1].blocks[1].kind, BlockKind::Heading);
    // The fingerprint follows the text, not the kinds the marks change.
    let before = text_fingerprint(&pages);
    pages[1].blocks[1].kind = BlockKind::Paragraph;
    assert_eq!(text_fingerprint(&pages), before);
    pages[1].blocks[1].text = "Другой текст.".into();
    assert_ne!(text_fingerprint(&pages), before);
  }

  #[test]
  fn long_books_go_in_parts() {
    let pages: Vec<ScanPage> = (0..100).map(|i| page(i, vec![block(1, BlockKind::Paragraph, &"Text of a page. ".repeat(10))])).collect();
    let parts = chunks(&pages);
    assert!(parts.len() >= 3 && parts.iter().all(|c| !c.is_empty() && c.len() <= CHUNK_PAGES));
    assert_eq!(parts.iter().map(Vec::len).sum::<usize>(), 100);
  }
}

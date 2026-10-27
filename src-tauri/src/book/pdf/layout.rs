//! From characters to units: lines (baselines, word gaps, scripts), blocks (columns), paragraphs (gaps, first-line
//! indents, short last lines), running headers, footnotes, headings, and paragraphs that go on in the next column
//! or on the next page. Everything is deterministic: `write` runs it again on the same bytes.

use super::super::{UnitKind, tagged};
use super::extract::{Doc, Glyph, Page};
use super::fonts::Class;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
  Left,
  Justify,
  Center,
  Right,
}

#[derive(Clone, Debug)]
pub struct Line {
  /// Glyph indices in visual order.
  pub gl: Vec<u32>,
  /// A word space before each glyph (the first is always false).
  pub space: Vec<bool>,
  pub x0: f32,
  pub x1: f32,
  pub base: f32,
  pub size: f32,
  /// Content order (the first glyph's index).
  pub order: u32,
  pub text: String,
  /// Share of letters set in a bold font.
  pub bold: f32,
}

impl Line {
  fn top(&self) -> f32 {
    self.base + 0.8 * self.size
  }
}

/// How a run looks: font, colour, absolute size and baseline shift.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
  pub font: u32,
  pub color: [u8; 4],
  pub size: f32,
  pub rise: f32,
}

/// One area of a unit: the part of it in one column of one page.
#[derive(Clone, Debug)]
pub struct Seg {
  pub page: u32,
  pub left: f32,
  pub right: f32,
  pub first_base: f32,
  /// The lowest point of the original text.
  pub bottom: f32,
  pub leading: f32,
  pub size: f32,
  /// How low the translation may go: the next thing below, or the page's text bottom.
  pub limit: f32,
  /// Indices of the original lines on the page.
  pub lines: Vec<usize>,
  /// The region the paragraph part belongs to, and the extra space above it (beyond the leading) in that region.
  pub region: u32,
  pub gap: f32,
  para: (usize, usize),
}

/// Consecutive paragraphs of one block (column part) that are units: the place their translations flow through.
#[derive(Clone, Debug)]
pub struct Region {
  pub page: u32,
  pub left: f32,
  pub right: f32,
  pub first_base: f32,
  pub limit: f32,
  pub size: f32,
  pub units: Vec<u32>,
  lines: Vec<usize>,
  header: bool,
}

#[derive(Clone, Debug)]
pub struct UnitGeo {
  pub kind: UnitKind,
  pub text: String,
  pub base: Look,
  /// Tag number → look of the run it marks.
  pub tags: Vec<(u32, Look)>,
  pub segs: Vec<Seg>,
  pub align: Align,
  pub indent: f32,
  pub size: f32,
  pub page: u32,
}

pub struct Book {
  pub units: Vec<UnitGeo>,
  pub lines: Vec<Vec<Line>>,
  /// Per page, per glyph: the unit it belongs to.
  pub owner: Vec<Vec<Option<u32>>>,
  pub regions: Vec<Region>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
  None,
  Sup,
  Sub,
}

fn script(g: &Glyph, size: f32, base: f32) -> Script {
  if g.size < 0.85 * size {
    if g.base - base > 0.15 * size {
      return Script::Sup;
    }
    if base - g.base > 0.08 * size {
      return Script::Sub;
    }
  }
  Script::None
}

fn median(v: &[f32]) -> f32 {
  if v.is_empty() {
    return 0.0;
  }
  let mut s = v.to_vec();
  s.sort_by(|a, b| a.total_cmp(b));
  s[s.len() / 2]
}

/// Ends a sentence: ". ! ? : … ;", possibly followed by closing quotes or brackets.
fn ends_terminal(text: &str) -> bool {
  let t = text.trim_end().trim_end_matches(['"', '\'', '”', '’', '»', ')', ']', '*']);
  t.ends_with(['.', '!', '?', ':', '…', ';'])
}

// ---------------------------------------------------------------------------------------------------------------
// Lines.

struct Chain {
  gl: Vec<u32>,
  base: f32,
  size: f32,
  x0: f32,
  x1: f32,
  last: f32,
}

fn build_lines(page: &Page, doc: &Doc) -> Vec<Line> {
  let gs = &page.glyphs;
  // 1. Chains of glyphs in content order: same baseline (or a smaller raised/lowered script), moving right.
  let mut chains: Vec<Chain> = Vec::new();
  for (i, g) in gs.iter().enumerate() {
    if let Some(c) = chains.last_mut() {
      let s = c.size.max(g.size);
      let dy = g.base - c.base;
      let same = (g.size - c.size).abs() <= 0.15 * s;
      let vertical = if same { dy.abs() <= 0.2 * s } else { dy.abs() <= 0.6 * s };
      let gap = g.x0 - c.last;
      if vertical && gap >= -0.6 * s && gap <= 1.5 * s {
        c.gl.push(i as u32);
        if g.size > c.size * 1.15 {
          c.size = g.size;
          c.base = g.base;
        }
        c.x0 = c.x0.min(g.x0);
        c.x1 = c.x1.max(g.x1);
        c.last = g.x1;
        continue;
      }
    }
    chains.push(Chain { gl: vec![i as u32], base: g.base, size: g.size, x0: g.x0, x1: g.x1, last: g.x1 });
  }

  // 2. Fragments on one baseline that touch (text drawn out of order) become one line.
  let mut alive = vec![true; chains.len()];
  let mut idx: Vec<usize> = (0..chains.len()).collect();
  idx.sort_by(|&a, &b| chains[b].base.total_cmp(&chains[a].base).then(a.cmp(&b)));
  let mut i = 0;
  while i < idx.len() {
    let mut j = i + 1;
    while j < idx.len()
      && (chains[idx[i]].base - chains[idx[j]].base).abs() <= 0.2 * chains[idx[i]].size.min(chains[idx[j]].size)
    {
      j += 1;
    }
    if j - i > 1 {
      let mut group: Vec<usize> = idx[i..j].to_vec();
      group.sort_by(|&a, &b| chains[a].x0.total_cmp(&chains[b].x0).then(a.cmp(&b)));
      let mut cur = group[0];
      for &n in &group[1..] {
        let s = chains[cur].size.max(chains[n].size);
        let ratio = chains[cur].size.min(chains[n].size) / s;
        let gap = chains[n].x0 - chains[cur].x1;
        // A wider gap is a loose justified line, not a column gutter, when lines nearby run across it.
        let across = |a: f32, b: f32, base: f32| {
          chains
            .iter()
            .zip(&alive)
            .filter(|(c, alive)| **alive && (c.base - base).abs() > 0.5 * s && (c.base - base).abs() < 8.0 * s && c.x0 < a + 1.0 && c.x1 > b - 1.0)
            .count()
        };
        if ratio >= 0.75 && (gap <= 0.8 * s || (gap <= 6.0 * s && across(chains[cur].x1, chains[n].x0, chains[cur].base) >= 2)) {
          merge_chain(&mut chains, cur, n, gs);
          alive[n] = false;
        } else {
          cur = n;
        }
      }
    }
    i = j;
  }

  // 3. Small script fragments drawn apart from their line (note marks) join the line they sit on.
  for c in 0..chains.len() {
    if !alive[c] || chains[c].gl.len() > 4 {
      continue;
    }
    let mut best: Option<(usize, f32)> = None;
    for l in 0..chains.len() {
      if l == c || !alive[l] || chains[c].size >= 0.85 * chains[l].size {
        continue;
      }
      let (cc, ll) = (&chains[c], &chains[l]);
      let dy = cc.base - ll.base;
      if dy < -0.35 * ll.size || dy > 0.65 * ll.size || cc.x0 < ll.x0 - 0.5 * ll.size || cc.x0 > ll.x1 + 0.5 * ll.size {
        continue;
      }
      if best.is_none_or(|(_, d)| dy.abs() < d) {
        best = Some((l, dy.abs()));
      }
    }
    if let Some((l, _)) = best {
      merge_chain(&mut chains, l, c, gs);
      alive[c] = false;
    }
  }

  let mut lines: Vec<Line> =
    chains.into_iter().zip(alive).filter(|(_, a)| *a).map(|(c, _)| finish_line(page, doc, c.gl)).collect();
  lines.sort_by_key(|l| l.order);
  lines
}

fn merge_chain(chains: &mut [Chain], into: usize, from: usize, gs: &[Glyph]) {
  let moved = std::mem::take(&mut chains[from].gl);
  let interleaved = chains[from].x0 < chains[into].x1 - 0.3 * chains[into].size.max(chains[from].size)
    && chains[from].x1 > chains[into].x0;
  chains[into].gl.extend(moved);
  if interleaved || chains[from].x0 < chains[into].x0 {
    chains[into].gl.sort_by(|&a, &b| gs[a as usize].x0.total_cmp(&gs[b as usize].x0).then(a.cmp(&b)));
  }
  chains[into].x0 = chains[into].x0.min(chains[from].x0);
  chains[into].x1 = chains[into].x1.max(chains[from].x1);
}

fn finish_line(page: &Page, doc: &Doc, gl: Vec<u32>) -> Line {
  let gs = &page.glyphs;
  let mut counts: Vec<(f32, usize)> = Vec::new();
  for &g in &gl {
    let s = gs[g as usize].size;
    match counts.iter_mut().find(|(x, _)| (*x - s).abs() < 0.05) {
      Some(e) => e.1 += 1,
      None => counts.push((s, 1)),
    }
  }
  let size = counts.iter().max_by(|a, b| a.1.cmp(&b.1).then(a.0.total_cmp(&b.0))).map(|c| c.0).unwrap_or(10.0);
  let base = gl.iter().map(|&g| &gs[g as usize]).find(|g| (g.size - size).abs() < 0.05).map(|g| g.base).unwrap_or(0.0);
  let x0 = gl.iter().map(|&g| gs[g as usize].x0).fold(f32::MAX, f32::min);
  let x1 = gl.iter().map(|&g| gs[g as usize].x1).fold(f32::MIN, f32::max);
  let order = gl.iter().copied().min().unwrap_or(0);
  let mut space = vec![false; gl.len()];
  let mut text = String::new();
  let (mut letters, mut bold) = (0usize, 0usize);
  for k in 0..gl.len() {
    let b = &gs[gl[k] as usize];
    if k > 0 {
      let a = &gs[gl[k - 1] as usize];
      let s = a.size.min(b.size);
      let gap = b.x0 - a.x1;
      let scripted = script(b, size, base) != Script::None;
      space[k] = gap > 0.15 * s || (b.space_before && !scripted && gap > -0.1 * s);
      if space[k] {
        text.push(' ');
      }
    }
    text.push(b.ch);
    if b.ch.is_alphabetic() {
      letters += 1;
      if doc.fonts[page.objs[b.obj as usize].font as usize].bold {
        bold += 1;
      }
    }
  }
  Line { gl, space, x0, x1, base, size, order, text, bold: if letters == 0 { 0.0 } else { bold as f32 / letters as f32 } }
}

// ---------------------------------------------------------------------------------------------------------------
// Running headers and footers: short lines at the top or bottom that repeat on other pages.

fn find_headers(doc: &Doc, lines: &[Vec<Line>]) -> Vec<HashSet<usize>> {
  let mut out = vec![HashSet::new(); lines.len()];
  if lines.len() < 2 {
    return out;
  }
  // (top?, letters) → (page, line, baseline)
  type Cands = BTreeMap<(bool, String), Vec<(usize, usize, f32)>>;
  let mut cands: Cands = BTreeMap::new();
  for (p, ls) in lines.iter().enumerate() {
    let (w, h) = (doc.pages[p].width, doc.pages[p].height);
    let mut by_y: Vec<usize> = (0..ls.len()).collect();
    by_y.sort_by(|&a, &b| ls[b].base.total_cmp(&ls[a].base).then(a.cmp(&b)));
    let n = by_y.len();
    // The two topmost and the two lowest lines (not the same ones on a nearly empty page).
    let bottom_from = n.saturating_sub(2).max(n.min(2));
    let picks = by_y.iter().take(2).map(|&l| (true, l)).chain(by_y.iter().skip(bottom_from).map(|&l| (false, l)));
    for (top, li) in picks {
      let l = &ls[li];
      let in_band = if top { l.base > 0.85 * h } else { l.base < 0.15 * h };
      if !in_band || l.x1 - l.x0 > 0.9 * w {
        continue;
      }
      // Page numbers ("12", "— 12 —", "xii" is caught as a header below): furniture, never part of a paragraph.
      if !l.text.chars().any(char::is_alphabetic) && l.text.chars().any(|c| c.is_ascii_digit()) && l.text.chars().count() <= 12 {
        out[p].insert(li);
        continue;
      }
      // A running head is set apart from the text block by more than a line space.
      let neighbour = by_y
        .iter()
        .map(|&o| &ls[o])
        .filter(|o| if top { o.base < l.base - 0.5 } else { o.base > l.base + 0.5 })
        .filter(|o| o.x1.min(l.x1) - o.x0.max(l.x0) > -0.5 * w)
        .map(|o| ((o.base - l.base).abs(), o.size))
        .min_by(|a, b| a.0.total_cmp(&b.0));
      if neighbour.is_some_and(|(gap, size)| gap < 1.6 * size.max(l.size)) {
        continue;
      }
      let key: String = l.text.chars().filter(|c| c.is_alphabetic()).flat_map(|c| c.to_lowercase()).collect();
      if key.chars().count() >= 2 {
        cands.entry((top, key)).or_default().push((p, li, l.base));
      }
    }
  }
  for v in cands.values() {
    for &(p, li, base) in v {
      if v.iter().any(|&(p2, _, b2)| p2 != p && (b2 - base).abs() <= 3.0) {
        out[p].insert(li);
      }
    }
  }
  out
}

// ---------------------------------------------------------------------------------------------------------------
// Blocks: lines of one column with similar size and regular spacing.

struct Block {
  lines: Vec<usize>,
  x0: f32,
  x1: f32,
  size: f32,
}

fn build_blocks(ls: &[Line], skip: &HashSet<usize>) -> Vec<Block> {
  let mut blocks: Vec<Block> = Vec::new();
  for (li, l) in ls.iter().enumerate() {
    if skip.contains(&li) {
      continue;
    }
    let mut best: Option<(usize, f32)> = None;
    for (bi, b) in blocks.iter().enumerate() {
      let last = &ls[*b.lines.last().unwrap()];
      let s = b.size.max(l.size);
      if (b.size - l.size).abs() > 0.12 * s {
        continue;
      }
      let d = last.base - l.base;
      if d < 0.4 * s || d > 2.6 * s {
        continue;
      }
      let ov = l.x1.min(b.x1) - l.x0.max(b.x0);
      if ov < 0.5 * (l.x1 - l.x0).min(b.x1 - b.x0) {
        continue;
      }
      if best.is_none_or(|(_, bd)| d < bd) {
        best = Some((bi, d));
      }
    }
    match best {
      Some((bi, _)) => {
        let b = &mut blocks[bi];
        b.lines.push(li);
        b.x0 = b.x0.min(l.x0);
        b.x1 = b.x1.max(l.x1);
      }
      None => blocks.push(Block { lines: vec![li], x0: l.x0, x1: l.x1, size: l.size }),
    }
  }
  blocks
}

/// Left and right edges of a block that ignore a single line sticking out (hanging punctuation, a long URL):
/// the outermost edge shared by several lines.
fn robust_edges(ls: &[Line], lines: &[usize], s: f32) -> (f32, f32) {
  let x0s: Vec<f32> = lines.iter().map(|&l| ls[l].x0).collect();
  let x1s: Vec<f32> = lines.iter().map(|&l| ls[l].x1).collect();
  let min = x0s.iter().copied().fold(f32::MAX, f32::min);
  let max = x1s.iter().copied().fold(f32::MIN, f32::max);
  if lines.len() < 3 {
    return (min, max);
  }
  let tol = (0.5 * s).max(1.5);
  let need = (lines.len() / 4).max(2);
  let shared = |v: f32, all: &[f32]| all.iter().filter(|&&w| (w - v).abs() <= tol).count() >= need;
  let left = x0s.iter().copied().filter(|&v| shared(v, &x0s)).fold(f32::MAX, f32::min);
  let right = x1s.iter().copied().filter(|&v| shared(v, &x1s)).fold(f32::MIN, f32::max);
  (if left == f32::MAX { min } else { left }, if right == f32::MIN { max } else { right })
}

// ---------------------------------------------------------------------------------------------------------------
// Paragraphs.

#[derive(Clone, Debug)]
struct Para {
  page: usize,
  block: usize,
  lines: Vec<usize>,
  first_in_block: bool,
  last_in_block: bool,
  kind: UnitKind,
  align: Align,
  indent: f32,
  left: f32,
  right: f32,
  leading: f32,
  size: f32,
}

fn split_block(ls: &[Line], b: &Block) -> Vec<Vec<usize>> {
  let n = b.lines.len();
  if n == 1 {
    return vec![b.lines.clone()];
  }
  let s = b.size;
  let tol = (0.5 * s).max(1.5);
  let line = |k: usize| &ls[b.lines[k]];
  let d: Vec<f32> = (1..n).map(|k| line(k - 1).base - line(k).base).collect();
  let lead = median(&d);
  let full = |k: usize| b.x1 - line(k).x1 <= tol;
  let at_left = |k: usize| line(k).x0 - b.x0 <= tol;
  let indented = |k: usize| {
    let i = line(k).x0 - b.x0;
    i > tol && i < 8.0 * s
  };
  let nfull = (0..n).filter(|&k| full(k)).count();
  let justified = n >= 3 && nfull * 10 >= n * 5;
  // A short line centred in the block ("* * *", a centred title among body lines); in a block of centred lines
  // (a caption, a title on two lines) that means nothing.
  let mid = (b.x0 + b.x1) / 2.0;
  let all_centered = (0..n).all(|k| ((line(k).x0 + line(k).x1) / 2.0 - mid).abs() <= tol);
  let centered = |k: usize| {
    let l = line(k);
    !all_centered && l.x0 - b.x0 > 2.0 * s && ((l.x0 + l.x1) / 2.0 - mid).abs() <= tol
  };
  let mut out = vec![vec![b.lines[0]]];
  for k in 1..n {
    let p = k - 1;
    let gap_break = d[p] > lead * 1.3 + 0.05 * s;
    let size_break = (line(k).size - line(p).size).abs() > 0.06 * s;
    let indent_break = indented(k)
      && (!full(p) || ends_terminal(&line(p).text))
      && (k + 1 == n || at_left(k + 1) || !full(k));
    let short_break = justified && at_left(k) && !full(p) && ends_terminal(&line(p).text);
    let bold_break = (line(p).bold > 0.9) != (line(k).bold > 0.9) && (!full(p) || !full(k));
    let center_break = centered(k) != centered(p);
    if gap_break || size_break || indent_break || short_break || bold_break || center_break {
      out.push(Vec::new());
    }
    out.last_mut().unwrap().push(b.lines[k]);
  }
  out
}

fn para_align(ls: &[Line], lines: &[usize], frame: (f32, f32), block_justified: bool, s: f32) -> (Align, f32) {
  let (fl, fr) = frame;
  let tol = (0.5 * s).max(1.5);
  let n = lines.len();
  let first = &ls[lines[0]];
  let align = if n >= 2 {
    let non_last = &lines[..n - 1];
    let full = non_last.iter().filter(|&&l| fr - ls[l].x1 <= tol).count();
    let rest_left = lines[1..].iter().all(|&l| ls[l].x0 - fl <= tol);
    let centered = lines.iter().all(|&l| ((ls[l].x0 + ls[l].x1) / 2.0 - (fl + fr) / 2.0).abs() <= tol)
      && lines.iter().any(|&l| ls[l].x0 - fl > tol);
    if centered {
      Align::Center
    } else if full == non_last.len() && rest_left {
      Align::Justify
    } else if lines.iter().all(|&l| fr - ls[l].x1 <= tol) && lines.iter().any(|&l| ls[l].x0 - fl > tol) {
      Align::Right
    } else {
      Align::Left
    }
  } else {
    let lg = first.x0 - fl;
    let rg = fr - first.x1;
    if lg > tol && (lg - rg).abs() <= 2.0 * tol {
      Align::Center
    } else if block_justified {
      // Also an indented full line: the first line of a paragraph that goes on in the next column.
      Align::Justify
    } else if rg <= tol && lg > 2.0 * tol {
      Align::Right
    } else {
      Align::Left
    }
  };
  let i = first.x0 - fl;
  let indent = if matches!(align, Align::Left | Align::Justify) && i > tol { i } else { 0.0 };
  (align, indent)
}

// ---------------------------------------------------------------------------------------------------------------

/// Lines and paragraphs of every page, with what the later stages need.
struct Prepared {
  lines: Vec<Vec<Line>>,
  paras: Vec<Vec<Para>>,
  vocab: HashSet<String>,
  indent_style: bool,
  doc_bottom: Option<f32>,
}

fn prepare(doc: &Doc) -> Prepared {
  let lines: Vec<Vec<Line>> = doc.pages.iter().map(|p| build_lines(p, doc)).collect();
  let headers = find_headers(doc, &lines);
  let mut blocks: Vec<Vec<Block>> = lines.iter().zip(&headers).map(|(ls, h)| build_blocks(ls, h)).collect();
  for (ls, bs) in lines.iter().zip(&mut blocks) {
    for b in bs {
      (b.x0, b.x1) = robust_edges(ls, &b.lines, b.size);
    }
  }

  // Document statistics: body text size, line spacing, the usual text frame and bottom.
  let mut size_votes: BTreeMap<i32, usize> = BTreeMap::new();
  for (p, ls) in lines.iter().enumerate() {
    for (li, l) in ls.iter().enumerate() {
      if !headers[p].contains(&li) {
        *size_votes.entry((l.size * 2.0).round() as i32).or_default() += l.gl.len();
      }
    }
  }
  let body = size_votes.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(k, _)| *k as f32 / 2.0).unwrap_or(10.0);
  let is_body = |s: f32| (s - body).abs() <= 0.08 * body;
  let mut ratios = Vec::new();
  let mut frames: BTreeMap<(i32, i32), usize> = BTreeMap::new();
  let mut bottoms = Vec::new();
  for (p, bs) in blocks.iter().enumerate() {
    let ls = &lines[p];
    let mut low: Option<f32> = None;
    let mut body_lines = 0;
    for b in bs {
      if !is_body(b.size) {
        continue;
      }
      body_lines += b.lines.len();
      for w in b.lines.windows(2) {
        let d = ls[w[0]].base - ls[w[1]].base;
        if d > 0.0 && d < 2.0 * b.size {
          ratios.push(d / b.size);
        }
      }
      if b.lines.len() >= 3 {
        *frames.entry(((b.x0 / 2.0).round() as i32, (b.x1 / 2.0).round() as i32)).or_default() += b.lines.len();
      }
      for &l in &b.lines {
        let bottom = ls[l].base - 0.25 * ls[l].size;
        low = Some(low.map_or(bottom, |x: f32| x.min(bottom)));
      }
    }
    if body_lines >= 5
      && let Some(l) = low
    {
      bottoms.push(l);
    }
  }
  let lead_ratio = if ratios.is_empty() { 1.2 } else { median(&ratios).clamp(1.0, 2.0) };
  let doc_frame = frames.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|((a, b), _)| (*a as f32 * 2.0, *b as f32 * 2.0));
  let doc_bottom = if bottoms.is_empty() { None } else { Some(median(&bottoms)) };

  // Vocabulary for joining hyphenated words: words seen whole inside lines.
  let mut vocab: HashSet<String> = HashSet::new();
  for ls in &lines {
    for l in ls {
      let words: Vec<&str> = l.text.split(' ').collect();
      for (i, w) in words.iter().enumerate() {
        if i + 1 == words.len() && w.ends_with('-') {
          continue;
        }
        let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
        if !w.is_empty() {
          vocab.insert(w.to_lowercase());
        }
      }
    }
  }

  // Paragraphs per page, with kinds and frames.
  let mut paras: Vec<Vec<Para>> = Vec::new();
  for (p, page_blocks) in blocks.iter().enumerate() {
    let ls = &lines[p];
    let page = &doc.pages[p];
    let body_frames: Vec<(f32, f32)> = page_blocks.iter().filter(|b| b.lines.len() >= 3 && is_body(b.size)).map(|b| (b.x0, b.x1)).collect();
    let frame_for = |x0: f32, x1: f32| -> (f32, f32) {
      let over: Vec<&(f32, f32)> = body_frames.iter().filter(|f| f.1.min(x1) - f.0.max(x0) > 0.0).collect();
      if !over.is_empty() {
        let l = over.iter().map(|f| f.0).fold(f32::MAX, f32::min).min(x0);
        let r = over.iter().map(|f| f.1).fold(f32::MIN, f32::max).max(x1);
        return (l, r);
      }
      if let Some((l, r)) = doc_frame
        && r.min(x1) - l.max(x0) > 0.0
      {
        return (l.min(x0), r.max(x1));
      }
      (x0, x1)
    };
    let low_body = ls
      .iter()
      .enumerate()
      .filter(|(li, l)| !headers[p].contains(li) && is_body(l.size))
      .map(|(_, l)| l.base)
      .fold(f32::MAX, f32::min);
    let mut out: Vec<Para> = Vec::new();
    // Running headers first (top ones), as their own one-line paragraphs.
    let mut hdr: Vec<usize> = headers[p].iter().copied().collect();
    hdr.sort_by(|&a, &b| ls[b].base.total_cmp(&ls[a].base).then(a.cmp(&b)));
    let header_para = |li: usize| -> Para {
      let l = &ls[li];
      let frame = frame_for(l.x0, l.x1);
      let (align, indent) = para_align(ls, &[li], frame, false, l.size);
      Para {
        page: p,
        block: usize::MAX,
        lines: vec![li],
        first_in_block: true,
        last_in_block: true,
        kind: UnitKind::Header,
        align,
        indent,
        left: frame.0,
        right: frame.1,
        leading: lead_ratio * l.size,
        size: l.size,
      }
    };
    for &li in &hdr {
      if ls[li].base > page.height / 2.0 {
        out.push(header_para(li));
      }
    }
    for (bi, b) in page_blocks.iter().enumerate() {
      // One or two lines say little about the column width: the body text around them does.
      let frame = if b.lines.len() >= 3 { (b.x0, b.x1) } else { frame_for(b.x0, b.x1) };
      let s = b.size;
      let tol = (0.5 * s).max(1.5);
      let nfull = b.lines.iter().filter(|&&l| frame.1 - ls[l].x1 <= tol).count();
      let block_justified = b.lines.len() >= 3 && nfull * 10 >= b.lines.len() * 5;
      let groups = split_block(ls, b);
      let block_lead = {
        let mut d = Vec::new();
        for g in &groups {
          for w in g.windows(2) {
            d.push(ls[w[0]].base - ls[w[1]].base);
          }
        }
        if d.is_empty() { lead_ratio * s } else { median(&d) }
      };
      let ng = groups.len();
      for (gi, g) in groups.into_iter().enumerate() {
        let (align, indent) = para_align(ls, &g, frame, block_justified, s);
        let size = ls[g[0]].size;
        let leading = if g.len() >= 2 {
          median(&g.windows(2).map(|w| ls[w[0]].base - ls[w[1]].base).collect::<Vec<_>>())
        } else {
          block_lead
        };
        let first = &ls[g[0]];
        let last = &ls[*g.last().unwrap()];
        let letters: Vec<char> = g.iter().flat_map(|&l| ls[l].text.chars()).filter(|c| c.is_alphabetic()).collect();
        let upper = letters.iter().filter(|c| c.is_uppercase()).count();
        let all_bold = g.iter().all(|&l| ls[l].bold > 0.9);
        let width = g.iter().map(|&l| ls[l].x1 - ls[l].x0).fold(0.0, f32::max);
        let near_image = page.images.iter().any(|r| {
          r.overlap_x(first.x0, last.x1) > 0.0 && ((r.y0 - first.top()).abs() < 3.0 * size || (last.base - r.y1).abs() < 3.0 * size)
        });
        // A footnote: smaller text under the body that starts with a mark, or sits under a rule or a clear gap.
        let footnote = size <= 0.92 * body && low_body < f32::MAX && first.base < low_body && first.base < page.height * 0.5 && {
          let g0 = &page.glyphs[first.gl[0] as usize];
          let mark = g0.ch.is_ascii_digit() || "*†‡§¶#".contains(g0.ch) || script(g0, first.size, first.base) != Script::None;
          let rule = page.graphics.iter().any(|r| r.height() <= 2.0 && r.width() >= 20.0 && r.y0 > first.top() && r.y0 < low_body);
          let above = ls.iter().filter(|l| l.base > first.base && is_body(l.size)).map(|l| l.base).fold(f32::MAX, f32::min);
          mark || rule || (above < f32::MAX && above - first.base > 2.0 * body)
        };
        let starts_lower = first.text.chars().find(|c| c.is_alphabetic()).is_some_and(|c| c.is_lowercase());
        let kind = if size >= 1.15 * body && g.len() <= 3 && letters.len() <= 200 && !starts_lower {
          UnitKind::Heading
        } else if near_image && g.len() <= 3 && size <= 0.95 * body {
          UnitKind::Caption
        } else if footnote {
          UnitKind::Note
        } else if g.len() <= 2
          && !starts_lower
          && size >= 0.95 * body
          && width <= 0.85 * (frame.1 - frame.0)
          && !last.text.trim_end().ends_with(['.', ',', ';'])
          && (all_bold || (align == Align::Center && letters.len() >= 2 && upper * 10 >= letters.len() * 8))
        {
          UnitKind::Heading
        } else {
          UnitKind::Paragraph
        };
        out.push(Para {
          page: p,
          block: bi,
          lines: g,
          first_in_block: gi == 0,
          last_in_block: gi + 1 == ng,
          kind,
          align,
          indent,
          left: frame.0,
          right: frame.1,
          leading,
          size,
        });
      }
    }
    for &li in &hdr {
      if ls[li].base <= page.height / 2.0 {
        out.push(header_para(li));
      }
    }
    paras.push(out);
  }

  // Indent style of the book: do paragraphs inside blocks start with an indent?
  let (mut inner, mut inner_indented) = (0, 0);
  for ps in &paras {
    for pa in ps {
      if pa.kind == UnitKind::Paragraph && !pa.first_in_block && pa.lines.len() >= 2 {
        inner += 1;
        if pa.indent > 0.0 {
          inner_indented += 1;
        }
      }
    }
  }
  let indent_style = inner > 0 && inner_indented * 2 >= inner;
  Prepared { lines, paras, vocab, indent_style, doc_bottom }
}

/// One paragraph of a page as it stands (not joined with its continuation on the next page).
#[derive(Clone, Debug)]
pub struct PagePara {
  pub kind: UnitKind,
  /// No letters, only digits: a page number.
  pub number: bool,
  /// Tagged text (plain digits and signs when it has no letters).
  pub text: String,
  pub x0: f32,
  pub x1: f32,
  pub top: f32,
  pub bottom: f32,
  pub leading: f32,
  pub align: Align,
  /// The paragraph's main style (what its tags are relative to).
  pub bold: bool,
  pub italic: bool,
}

/// Paragraphs of every page in reading order, each on its own (the invisible text layer of a scan becomes
/// recognized blocks this way).
pub fn page_paras(doc: &Doc) -> Vec<Vec<PagePara>> {
  let Prepared { lines, paras, vocab, .. } = prepare(doc);
  let mut out = Vec::new();
  for (p, ps) in paras.iter().enumerate() {
    let ls = &lines[p];
    let mut page = Vec::new();
    for (i, pa) in ps.iter().enumerate() {
      let (x0, x1) = pa.lines.iter().fold((f32::MAX, f32::MIN), |(a, b), &l| (a.min(ls[l].x0), b.max(ls[l].x1)));
      let first = &ls[pa.lines[0]];
      let last = &ls[*pa.lines.last().unwrap()];
      let (text, number, bold, italic) = match build_text(doc, &lines, &paras, &[(p, i)], &vocab) {
        Some((t, base, _)) => {
          let f = &doc.fonts[base.font as usize];
          (t, false, f.bold, f.italic)
        }
        None => {
          let t: String = pa.lines.iter().map(|&l| ls[l].text.as_str()).collect::<Vec<_>>().join(" ");
          let digits = t.chars().any(|c| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_digit() || !c.is_alphanumeric());
          (tagged::escape(t.trim()), digits, false, false)
        }
      };
      if text.trim().is_empty() {
        continue;
      }
      page.push(PagePara {
        kind: pa.kind,
        number,
        text,
        x0,
        x1,
        top: first.top(),
        bottom: last.base - 0.25 * last.size,
        leading: pa.leading.max(pa.size),
        align: pa.align,
        bold,
        italic,
      });
    }
    out.push(page);
  }
  out
}

/// `breaks`: pages where the outline starts a chapter; no paragraph goes on across them.
pub fn analyze(doc: &Doc, breaks: &BTreeSet<usize>) -> Book {
  let Prepared { lines, paras, vocab, indent_style, doc_bottom } = prepare(doc);

  // Groups: a paragraph cut by a column or page end continues in the next body block.
  let mut groups: Vec<Vec<(usize, usize)>> = Vec::new();
  let mut last_body: Option<(usize, usize, usize)> = None; // page, para, group
  for (p, ps) in paras.iter().enumerate() {
    for (i, pa) in ps.iter().enumerate() {
      let has_letters = pa.lines.iter().any(|&l| lines[p][l].text.chars().any(char::is_alphabetic));
      match pa.kind {
        // "* * *", numbers: not text, they neither continue nor break a paragraph.
        _ if !has_letters => groups.push(vec![(p, i)]),
        UnitKind::Paragraph => {
          let mut merged = None;
          if let Some((ap, ai, gi)) = last_body {
            let a = &paras[ap][ai];
            let chapter_break = ap < p && breaks.range(ap + 1..=p).next().is_some();
            if a.last_in_block && pa.first_in_block && (ap, a.block) != (p, pa.block) && !chapter_break && continues(a, pa, &lines, indent_style) {
              merged = Some(gi);
            }
          }
          let gi = match merged {
            Some(gi) => {
              groups[gi].push((p, i));
              gi
            }
            None => {
              groups.push(vec![(p, i)]);
              groups.len() - 1
            }
          };
          last_body = Some((p, i, gi));
        }
        UnitKind::Heading => {
          last_body = None;
          groups.push(vec![(p, i)]);
        }
        _ => groups.push(vec![(p, i)]),
      }
    }
  }

  // Units.
  let mut owner: Vec<Vec<Option<u32>>> = doc.pages.iter().map(|p| vec![None; p.glyphs.len()]).collect();
  let mut units: Vec<UnitGeo> = Vec::new();
  let mut unit_of: HashMap<(usize, usize), u32> = HashMap::new();
  for g in &groups {
    let Some((text, base, tags)) = build_text(doc, &lines, &paras, g, &vocab) else { continue };
    let id = units.len() as u32;
    let first = &paras[g[0].0][g[0].1];
    let mut segs = Vec::new();
    for &(p, i) in g {
      let pa = &paras[p][i];
      let ls = &lines[p];
      unit_of.insert((p, i), id);
      for &li in &pa.lines {
        for &gl in &ls[li].gl {
          owner[p][gl as usize] = Some(id);
        }
      }
      let last = &ls[*pa.lines.last().unwrap()];
      segs.push(Seg {
        page: p as u32,
        left: pa.left,
        right: pa.right,
        first_base: ls[pa.lines[0]].base,
        bottom: last.base - 0.25 * last.size,
        leading: pa.leading.max(pa.size),
        size: pa.size,
        limit: last.base - 0.25 * last.size,
        lines: pa.lines.clone(),
        region: 0,
        gap: 0.0,
        para: (p, i),
      });
    }
    let kind = first.kind;
    units.push(UnitGeo {
      kind,
      text,
      base,
      tags,
      segs,
      align: if kind == UnitKind::Paragraph && g.len() > 1 { paras[g[g.len() - 1].0][g[g.len() - 1].1].align.max_justify(first.align) } else { first.align },
      indent: first.indent,
      size: first.size,
      page: first.page as u32,
    });
  }

  // How low text may grow under `bottom`: down to the next thing below, or to the usual bottom of the text.
  let limit_below = |p: usize, bottom: f32, left: f32, right: f32, mine: &[usize], size: f32| -> f32 {
    let mut limit: Option<f32> = None;
    let mut obstacle = |top: f32, x0: f32, x1: f32| {
      if top < bottom + 0.5 && x1.min(right) - x0.max(left) > 1.0 {
        limit = Some(limit.map_or(top, |l: f32| l.max(top)));
      }
    };
    for (li, l) in lines[p].iter().enumerate() {
      if !mine.contains(&li) {
        obstacle(l.top(), l.x0, l.x1);
      }
    }
    for r in &doc.pages[p].graphics {
      obstacle(r.y1, r.x0, r.x1);
    }
    let lim = match (limit, doc_bottom) {
      (Some(l), _) => l + 0.3 * size,
      (None, Some(b)) => b,
      (None, None) => bottom,
    };
    lim.min(bottom)
  };
  for u in &mut units {
    let header = u.kind == UnitKind::Header;
    for seg in &mut u.segs {
      seg.limit = if header { seg.bottom } else { limit_below(seg.page as usize, seg.bottom, seg.left, seg.right, &seg.lines, seg.size) };
    }
  }

  // Regions: runs of consecutive paragraphs of one block that are units; a translation may flow through them.
  let mut regions: Vec<Region> = Vec::new();
  let mut region_of: HashMap<(usize, usize), (u32, f32)> = HashMap::new();
  for (p, ps) in paras.iter().enumerate() {
    let ls = &lines[p];
    let mut cur: Option<(usize, usize, usize)> = None; // region, block, last paragraph
    for (i, pa) in ps.iter().enumerate() {
      let Some(&uid) = unit_of.get(&(p, i)) else {
        cur = None;
        continue;
      };
      match cur {
        Some((r, b, last)) if b == pa.block && pa.block != usize::MAX && last + 1 == i => {
          let prev_base = ls[*ps[last].lines.last().unwrap()].base;
          let gap = (prev_base - ls[pa.lines[0]].base - pa.leading.max(pa.size)).max(0.0);
          region_of.insert((p, i), (r as u32, gap));
          regions[r].lines.extend(&pa.lines);
          if !regions[r].units.contains(&uid) {
            regions[r].units.push(uid);
          }
          cur = Some((r, b, i));
        }
        _ => {
          region_of.insert((p, i), (regions.len() as u32, 0.0));
          regions.push(Region {
            page: p as u32,
            left: pa.left,
            right: pa.right,
            first_base: ls[pa.lines[0]].base,
            limit: 0.0,
            size: pa.size,
            units: vec![uid],
            lines: pa.lines.clone(),
            header: pa.kind == UnitKind::Header,
          });
          cur = Some((regions.len() - 1, pa.block, i));
        }
      }
    }
  }
  for r in &mut regions {
    let p = r.page as usize;
    let last = &lines[p][*r.lines.last().unwrap()];
    let bottom = last.base - 0.25 * last.size;
    r.limit = if r.header { bottom } else { limit_below(p, bottom, r.left, r.right, &r.lines, r.size) };
  }
  for u in &mut units {
    for seg in &mut u.segs {
      (seg.region, seg.gap) = region_of[&seg.para];
    }
  }

  Book { units, lines, owner, regions }
}

impl Align {
  /// For a paragraph spread over areas: justified if any part is.
  fn max_justify(self, other: Align) -> Align {
    if self == Align::Justify || other == Align::Justify { Align::Justify } else { self }
  }
}

/// Whether paragraph `b` (first in its block) goes on with `a` (last in the previous body block).
fn continues(a: &Para, b: &Para, lines: &[Vec<Line>], indent_style: bool) -> bool {
  if (a.size - b.size).abs() > 0.06 * a.size.max(b.size) {
    return false;
  }
  let al = &lines[a.page][*a.lines.last().unwrap()];
  let bl = &lines[b.page][b.lines[0]];
  let at = al.text.trim_end();
  let tol = (0.5 * a.size).max(1.5);
  let hyphen = at.ends_with('-') && at.chars().rev().nth(1).is_some_and(|c| c.is_alphabetic());
  let lower = bl.text.chars().next().is_some_and(|c| c.is_lowercase());
  let full = a.right - al.x1 <= tol;
  let b_indented = bl.x0 - b.left > tol;
  !b_indented && (hyphen || lower || (full && (!ends_terminal(at) || indent_style)))
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Key {
  class: Class,
  bold: bool,
  italic: bool,
  color: [u8; 4],
  script: Script,
}

enum Join {
  Space,
  /// Hyphenated word: drop the hyphen and join.
  Drop,
  /// Compound with a real hyphen: keep it and join.
  Keep,
}

const HYPHEN_PREFIXES: &[&str] = &["self", "half", "well", "quasi", "cross", "ex", "non", "all"];

fn join_of(prev: &str, next: &str, vocab: &HashSet<String>) -> Join {
  let p = prev.trim_end();
  if !(p.ends_with('-') || p.ends_with('\u{2010}')) {
    return Join::Space;
  }
  let body = &p[..p.len() - p.chars().last().unwrap().len_utf8()];
  // "1990-" + "1995": a range.
  if body.ends_with(|c: char| c.is_ascii_digit()) && next.trim_start().starts_with(|c: char| c.is_ascii_digit()) {
    return Join::Keep;
  }
  let left: String = body.chars().rev().take_while(|c| c.is_alphabetic()).collect::<Vec<_>>().into_iter().rev().collect();
  let right: String = next.trim_start().chars().take_while(|c| c.is_alphabetic()).collect();
  let Some(first) = right.chars().next() else { return Join::Space };
  if left.is_empty() {
    return Join::Space;
  }
  if !first.is_lowercase() {
    return Join::Keep;
  }
  // "self-" + "aware" keeps the hyphen when the book writes it so elsewhere.
  let l = left.to_lowercase();
  let joined = format!("{l}{right}");
  let hyph = format!("{l}-{right}");
  let left_full: String = body.split(' ').next_back().unwrap_or("").trim_matches(|c: char| !c.is_alphanumeric() && c != '-').to_lowercase();
  if left_full.contains('-') || (vocab.contains(&hyph) && !vocab.contains(&joined)) || HYPHEN_PREFIXES.contains(&l.as_str()) {
    Join::Keep
  } else {
    Join::Drop
  }
}

/// A unit's tagged text, its main look and the look of every tag.
type Text = (String, Look, Vec<(u32, Look)>);

/// Tagged text of a group of paragraphs: style runs that differ from the main style become tags.
fn build_text(doc: &Doc, lines: &[Vec<Line>], paras: &[Vec<Para>], g: &[(usize, usize)], vocab: &HashSet<String>) -> Option<Text> {
  struct Item {
    ch: char,
    key: Key,
    look: Look,
    space: bool,
  }
  let mut items: Vec<Item> = Vec::new();
  let mut prev_line: Option<(usize, usize)> = None;
  for &(p, i) in g {
    let pa = &paras[p][i];
    let page = &doc.pages[p];
    for &li in &pa.lines {
      let l = &lines[p][li];
      let mut join = Join::Space;
      if let Some((pp, pl)) = prev_line {
        join = join_of(&lines[pp][pl].text, &l.text, vocab);
        if matches!(join, Join::Drop) {
          // The hyphen is the last item.
          if items.last().is_some_and(|it| it.ch == '-' || it.ch == '\u{2010}') {
            items.pop();
          }
        }
      }
      for (k, &gi) in l.gl.iter().enumerate() {
        let gph = &page.glyphs[gi as usize];
        let obj = &page.objs[gph.obj as usize];
        let f = &doc.fonts[obj.font as usize];
        let sc = script(gph, l.size, l.base);
        let space = if k == 0 { prev_line.is_some() && matches!(join, Join::Space) } else { l.space[k] };
        items.push(Item {
          ch: gph.ch,
          key: Key { class: f.class, bold: f.bold, italic: f.italic, color: obj.color, script: sc },
          look: Look {
            font: obj.font,
            color: obj.color,
            size: if sc == Script::None { l.size } else { gph.size },
            rise: if sc == Script::None { 0.0 } else { gph.base - l.base },
          },
          space,
        });
      }
      prev_line = Some((p, li));
    }
  }
  if !items.iter().any(|it| it.ch.is_alphabetic()) {
    return None;
  }
  // The main style: the most common among normal-position characters.
  let mut votes: Vec<(Key, usize, Look)> = Vec::new();
  for it in items.iter().filter(|it| it.key.script == Script::None && !it.ch.is_whitespace()) {
    match votes.iter_mut().find(|v| v.0 == it.key) {
      Some(v) => v.1 += 1,
      None => votes.push((it.key, 1, it.look)),
    }
  }
  let (base_key, _, base_look) = votes.iter().fold(None::<&(Key, usize, Look)>, |best, v| match best {
    Some(b) if b.1 >= v.1 => Some(b),
    _ => Some(v),
  })?;
  let (base_key, base_look) = (*base_key, *base_look);

  let mut b = tagged::Builder::new();
  let mut tags: Vec<(u32, Look)> = Vec::new();
  let mut open: Option<(Key, &'static str, u32)> = None;
  for (n, it) in items.iter().enumerate() {
    let same_as_open = open.is_some_and(|(k, _, _)| k == it.key);
    if it.space && n > 0 {
      if !same_as_open && let Some((_, name, num)) = open.take() {
        b.close(name, num);
      }
      b.text(" ");
    }
    if it.key == base_key {
      if let Some((_, name, num)) = open.take() {
        b.close(name, num);
      }
    } else if !open.is_some_and(|(k, _, _)| k == it.key) {
      if let Some((_, name, num)) = open.take() {
        b.close(name, num);
      }
      let name = match it.key.script {
        Script::Sup => "sup",
        Script::Sub => "sub",
        Script::None => {
          let k = it.key;
          if k.class == base_key.class && k.color == base_key.color && k.bold && !base_key.bold && k.italic == base_key.italic {
            "b"
          } else if k.class == base_key.class && k.color == base_key.color && k.italic && !base_key.italic && k.bold == base_key.bold {
            "i"
          } else if k.class == base_key.class && k.color == base_key.color && k.bold && k.italic && !base_key.bold && !base_key.italic {
            "b"
          } else {
            "f"
          }
        }
      };
      let num = b.open(name);
      tags.push((num, it.look));
      open = Some((it.key, name, num));
    }
    let mut buf = [0u8; 4];
    b.text(it.ch.encode_utf8(&mut buf));
  }
  if let Some((_, name, num)) = open.take() {
    b.close(name, num);
  }
  let text = b.finish();
  Some((text, base_look, tags))
}

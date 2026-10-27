//! Typesetting translations into the areas of the original text. A story — paragraphs that followed each other in
//! one column, or across columns and pages joined by a paragraph that went on — flows through its areas in order:
//! greedy line breaking (Cyrillic words are hyphenated), the original alignment, first-line indent, leading and
//! spacing between paragraphs. A longer text first takes the free space below the last area, then the whole story
//! gets a smaller font (leading with it) step by step.

use super::hyphen;
use super::layout::Align;
use std::collections::VecDeque;

#[derive(Clone, Debug)]
pub struct Area {
  pub page: u32,
  pub left: f32,
  pub right: f32,
  /// Baseline of the first line in the original.
  pub first_base: f32,
  /// The lowest point text may reach.
  pub limit: f32,
}

pub struct Run {
  pub text: String,
  pub look: usize,
}

/// A look's size and baseline shift relative to the paragraph's font size.
#[derive(Clone, Copy, Debug)]
pub struct LookM {
  pub ratio: f32,
  pub rise: f32,
}

pub trait Measure {
  /// Width in em (font size 1) of `text` in `look`.
  fn width(&self, look: usize, text: &str) -> f32;
}

pub struct Para<'a> {
  pub runs: &'a [Run],
  pub looks: &'a [LookM],
  pub m: &'a dyn Measure,
  pub align: Align,
  pub indent: f32,
  pub size: f32,
  pub leading: f32,
  /// Extra space above the paragraph when it follows another in the same area.
  pub gap: f32,
}

#[derive(Clone, Debug)]
pub struct Placed {
  pub page: u32,
  pub x: f32,
  pub y: f32,
  pub text: String,
  pub look: usize,
  pub size: f32,
}

pub struct Flow {
  /// Text objects per paragraph.
  pub ops: Vec<Vec<Placed>>,
  pub scale: f32,
  pub overflow: bool,
}

#[derive(Clone, Debug)]
struct Piece {
  text: String,
  look: usize,
  /// Width at paragraph size 1 (look ratio included).
  w: f32,
}

#[derive(Clone, Debug)]
struct Word {
  pieces: Vec<Piece>,
  w: f32,
  /// Look of the space before the word.
  space: usize,
}

struct LineOut {
  para: usize,
  area: usize,
  y: f32,
  words: Vec<Word>,
  first: bool,
  last: bool,
  natural: f32,
}

const SCALES: &[f32] = &[1.0, 0.97, 0.94, 0.91, 0.88, 0.85, 0.82, 0.79, 0.76, 0.73, 0.70, 0.65, 0.60, 0.55, 0.50, 0.45, 0.40];

/// A paragraph ready for line breaking.
struct Prep<'a> {
  p: &'a Para<'a>,
  words: Vec<Word>,
  space_w: Vec<f32>,
}

pub fn flow(areas: &[Area], paras: &[Para], max_scale: f32) -> Flow {
  if areas.is_empty() || paras.is_empty() {
    return Flow { ops: paras.iter().map(|_| Vec::new()).collect(), scale: 1.0, overflow: false };
  }
  let preps: Vec<Prep> = paras
    .iter()
    .map(|p| {
      let space_w: Vec<f32> = (0..p.looks.len()).map(|i| p.m.width(i, " ") * p.looks[i].ratio).collect();
      let mut prep = Prep { p, words: Vec::new(), space_w };
      prep.words = words_of(&prep);
      prep
    })
    .collect();
  let mut last = None;
  let scales = std::iter::once(max_scale.min(1.0)).chain(SCALES.iter().copied().filter(|&f| f < max_scale - 1e-4));
  for f in scales {
    let (lines, overflow) = break_lines(areas, &preps, f);
    if !overflow {
      return place(&lines, areas, &preps, f, false);
    }
    last = Some((lines, f));
  }
  let (lines, f) = last.unwrap();
  place(&lines, areas, &preps, f, true)
}

fn words_of(pr: &Prep) -> Vec<Word> {
  let mut words: Vec<Word> = Vec::new();
  let mut cur: Option<Word> = None;
  let mut space_look = 0;
  for r in pr.p.runs {
    for ch in r.text.chars() {
      if ch.is_whitespace() && ch != '\u{a0}' && ch != '\u{202f}' {
        if let Some(w) = cur.take() {
          words.push(w);
        }
        space_look = r.look;
        continue;
      }
      // A no-break space stays inside the word and is drawn as a space.
      let ch = if ch.is_whitespace() { ' ' } else { ch };
      let w = cur.get_or_insert_with(|| Word { pieces: Vec::new(), w: 0.0, space: space_look });
      match w.pieces.last_mut() {
        Some(p) if p.look == r.look => p.text.push(ch),
        _ => w.pieces.push(Piece { text: ch.to_string(), look: r.look, w: 0.0 }),
      }
    }
  }
  if let Some(w) = cur {
    words.push(w);
  }
  for w in &mut words {
    measure_word(w, pr);
  }
  words
}

fn measure_word(w: &mut Word, pr: &Prep) {
  for p in &mut w.pieces {
    p.w = pr.p.m.width(p.look, &p.text) * pr.p.looks[p.look].ratio;
  }
  w.w = w.pieces.iter().map(|p| p.w).sum();
}

/// Splits a word before char `k`; `hyphen` adds a hyphen to the first part.
fn split_word(w: &Word, k: usize, hyphen: bool, pr: &Prep) -> (Word, Word) {
  let mut head = Word { pieces: Vec::new(), w: 0.0, space: w.space };
  let mut tail = Word { pieces: Vec::new(), w: 0.0, space: w.space };
  let mut n = 0;
  for p in &w.pieces {
    let len = p.text.chars().count();
    if n + len <= k {
      head.pieces.push(p.clone());
    } else if n >= k {
      tail.pieces.push(p.clone());
    } else {
      let a: String = p.text.chars().take(k - n).collect();
      let b: String = p.text.chars().skip(k - n).collect();
      head.pieces.push(Piece { text: a, look: p.look, w: 0.0 });
      tail.pieces.push(Piece { text: b, look: p.look, w: 0.0 });
    }
    n += len;
  }
  if hyphen && let Some(p) = head.pieces.last_mut() {
    p.text.push('-');
  }
  measure_word(&mut head, pr);
  measure_word(&mut tail, pr);
  (head, tail)
}

/// The longest hyphenated start of the word that fits in `room`.
fn split_fit(w: &Word, room: f32, fs: f32, pr: &Prep) -> Option<(Word, Word)> {
  if room <= 0.0 {
    return None;
  }
  let text: String = w.pieces.iter().map(|p| p.text.as_str()).collect();
  for &(k, add) in hyphen::points(&text).iter().rev() {
    let (head, tail) = split_word(w, k, add, pr);
    if head.w * fs <= room + 0.01 {
      return Some((head, tail));
    }
  }
  None
}

/// A word wider than a whole line: as many characters as fit (at least one).
fn split_chars(w: &Word, room: f32, fs: f32, pr: &Prep) -> (Word, Option<Word>) {
  let n: usize = w.pieces.iter().map(|p| p.text.chars().count()).sum();
  let mut best = 1;
  for k in 1..n {
    let (head, _) = split_word(w, k, false, pr);
    if head.w * fs <= room + 0.01 {
      best = k;
    } else {
      break;
    }
  }
  if best >= n {
    return (w.clone(), None);
  }
  let (head, tail) = split_word(w, best, false, pr);
  (head, Some(tail))
}

/// Takes one line's words from the queue (greedy, hyphenating the word that does not fit).
fn take_line(queue: &mut VecDeque<Word>, avail: f32, fs: f32, pr: &Prep) -> (Vec<Word>, f32) {
  let mut cur: Vec<Word> = Vec::new();
  let mut sum = 0.0;
  while let Some(w) = queue.pop_front() {
    let sp = if cur.is_empty() { 0.0 } else { pr.space_w[w.space] * fs };
    if sum + sp + w.w * fs <= avail + 0.01 {
      sum += sp + w.w * fs;
      cur.push(w);
      continue;
    }
    if let Some((head, tail)) = split_fit(&w, avail - sum - sp, fs, pr) {
      sum += sp + head.w * fs;
      cur.push(head);
      queue.push_front(tail);
      break;
    }
    if cur.is_empty() {
      let (head, tail) = split_chars(&w, avail, fs, pr);
      sum += head.w * fs;
      cur.push(head);
      if let Some(t) = tail {
        queue.push_front(t);
      }
      break;
    }
    queue.push_front(w);
    break;
  }
  (cur, sum)
}

fn break_lines(areas: &[Area], preps: &[Prep], f: f32) -> (Vec<LineOut>, bool) {
  let mut lines: Vec<LineOut> = Vec::new();
  let mut ai = 0usize;
  let mut y: Option<f32> = None; // the last baseline in area `ai`
  let mut overflow = false;
  for (pi, pr) in preps.iter().enumerate() {
    let p = pr.p;
    let fs = p.size * f;
    let mut queue: VecDeque<Word> = pr.words.iter().cloned().collect();
    let mut first = true;
    while !queue.is_empty() {
      let base = loop {
        let a = &areas[ai];
        let base = match y {
          // The top of the text stays where it was when the font gets smaller.
          None => a.first_base + 0.75 * p.size * (1.0 - f),
          Some(prev) => prev - p.leading * f - if first { p.gap * f } else { 0.0 },
        };
        if y.is_none() || overflow || base - 0.22 * fs >= a.limit - 0.5 {
          break base;
        }
        if ai + 1 < areas.len() {
          ai += 1;
          y = None;
        } else {
          overflow = true;
        }
      };
      let a = &areas[ai];
      let avail = (a.right - a.left - if first { p.indent } else { 0.0 }).max(2.0 * fs);
      let (words, natural) = take_line(&mut queue, avail, fs, pr);
      lines.push(LineOut { para: pi, area: ai, y: base, words, first, last: queue.is_empty(), natural });
      y = Some(base);
      first = false;
    }
  }
  (lines, overflow)
}

fn place(lines: &[LineOut], areas: &[Area], preps: &[Prep], f: f32, overflow: bool) -> Flow {
  let mut ops: Vec<Vec<Placed>> = preps.iter().map(|_| Vec::new()).collect();
  for ln in lines {
    let pr = &preps[ln.para];
    let p = pr.p;
    let fs = p.size * f;
    let a = &areas[ln.area];
    let left = a.left + if ln.first && matches!(p.align, Align::Left | Align::Justify) { p.indent } else { 0.0 };
    let gaps = ln.words.len().saturating_sub(1);
    let spare = (a.right - left - ln.natural).max(0.0);
    let (mut x, extra) = match p.align {
      Align::Justify if !ln.last && gaps > 0 && spare / (gaps as f32) <= 0.9 * fs => (left, spare / gaps as f32),
      Align::Center => (a.left + (a.right - a.left - ln.natural) / 2.0, 0.0),
      Align::Right => (a.right - ln.natural, 0.0),
      _ => (left, 0.0),
    };
    // Pieces in the same look that touch are drawn as one text object.
    let out = &mut ops[ln.para];
    let mut cur: Option<(Placed, f32)> = None;
    let mut emit = |text: &str, look: usize, x: f32, w: f32, out: &mut Vec<Placed>| {
      let lm = p.looks[look];
      let y = ln.y + lm.rise * fs;
      if let Some((op, end)) = cur.as_mut()
        && op.look == look
        && (*end - x).abs() < 0.01
        && op.y == y
      {
        op.text.push_str(text);
        *end = x + w;
        return;
      }
      if let Some((op, _)) = cur.take() {
        out.push(op);
      }
      cur = Some((Placed { page: a.page, x, y, text: text.to_string(), look, size: fs * lm.ratio }, x + w));
    };
    for (wi, w) in ln.words.iter().enumerate() {
      if wi > 0 {
        let sp = pr.space_w[w.space] * fs;
        if extra == 0.0 {
          emit(" ", w.space, x, sp, out);
        }
        x += sp + extra;
      }
      for pc in &w.pieces {
        emit(&pc.text, pc.look, x, pc.w * fs, out);
        x += pc.w * fs;
      }
    }
    if let Some((op, _)) = cur.take() {
      out.push(op);
    }
  }
  Flow { ops, scale: f, overflow }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct Mono;
  impl Measure for Mono {
    fn width(&self, _look: usize, text: &str) -> f32 {
      text.chars().count() as f32 * 0.5
    }
  }

  fn para<'a>(runs: &'a [Run], looks: &'a [LookM]) -> Para<'a> {
    Para { runs, looks, m: &Mono, align: Align::Justify, indent: 0.0, size: 10.0, leading: 12.0, gap: 0.0 }
  }

  #[test]
  fn shrinks_until_it_fits() {
    // Room for two lines of 10 pt, the text needs three.
    let areas = [Area { page: 0, left: 0.0, right: 100.0, first_base: 100.0, limit: 80.0 }];
    let runs = [Run { text: "один два три четыре пять шесть семь восемь девять десять".into(), look: 0 }];
    let looks = [LookM { ratio: 1.0, rise: 0.0 }];
    let out = flow(&areas, &[para(&runs, &looks)], 1.0);
    assert!(!out.overflow);
    assert!(out.scale < 1.0 && out.scale >= 0.7, "{}", out.scale);
    assert!(out.ops[0].iter().all(|o| o.y - 0.22 * o.size >= 79.5 && o.x >= -0.01 && o.x <= 100.0));
    let text: String = out.ops[0].iter().map(|o| o.text.as_str()).collect::<Vec<_>>().join(" ");
    assert!(text.contains("десять"));
  }

  #[test]
  fn flows_into_the_next_area() {
    let areas = [
      Area { page: 0, left: 0.0, right: 100.0, first_base: 100.0, limit: 85.0 },
      Area { page: 1, left: 0.0, right: 100.0, first_base: 500.0, limit: 400.0 },
    ];
    let a = [Run { text: "один два три четыре пять шесть семь восемь девять".into(), look: 0 }];
    let b = [Run { text: "десять одиннадцать".into(), look: 0 }];
    let looks = [LookM { ratio: 1.0, rise: 0.0 }];
    let out = flow(&areas, &[para(&a, &looks), para(&b, &looks)], 1.0);
    assert_eq!(out.scale, 1.0);
    assert!(out.ops[0].iter().any(|o| o.page == 1), "the first paragraph goes on in the second area");
    assert!(out.ops[1].iter().all(|o| o.page == 1));
  }
}

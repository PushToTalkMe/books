//! Tagged text: a unit's text with its inline markup replaced by short numbered tags that the model keeps in place.
//!
//! `<i1>…</i1>` italic / emphasis, `<b2>…</b2>` bold / strong, `<a3>…</a3>` link or note reference, `<u4>…</u4>`
//! underline, `<s5>…</s5>` strike-through, `<sup6>…</sup6>`, `<sub7>…</sub7>`, `<f8>…</f8>` any other formatting
//! (span, style, font, small caps…), `<br9/>` a line break, `<x10/>` an element kept whole (image, anchor, formula,
//! page marker). Numbers are unique within one unit; a format module maps each number back to its own raw markup.
//! Literal "<" and ">" of the text are written as "&lt;" and "&gt;"; nothing else is escaped.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
  /// Plain text, unescaped.
  Text(String),
  /// `<i1>`
  Open(String, u32),
  /// `</i1>`
  Close(String, u32),
  /// `<br2/>`
  Empty(String, u32),
}

fn tag_re() -> &'static regex::Regex {
  static RE: OnceLock<regex::Regex> = OnceLock::new();
  // Models sometimes write "< i1 >" or "<I1>": accepted and normalised.
  RE.get_or_init(|| regex::Regex::new(r"<\s*(/?)\s*([A-Za-z]{1,4})(\d{1,4})\s*(/?)\s*>").unwrap())
}

pub fn escape(text: &str) -> String {
  if !text.contains(['<', '>']) {
    return text.to_string();
  }
  text.replace('<', "&lt;").replace('>', "&gt;")
}

pub fn unescape(text: &str) -> String {
  if !text.contains('&') {
    return text.to_string();
  }
  text.replace("&lt;", "<").replace("&gt;", ">")
}

/// Never fails: anything that is not a well-formed tag stays text.
pub fn tokenize(s: &str) -> Vec<Token> {
  let mut out = Vec::new();
  let mut last = 0;
  for c in tag_re().captures_iter(s) {
    let m = c.get(0).unwrap();
    let closing = !c[1].is_empty();
    let empty = !c[4].is_empty();
    if closing && empty {
      continue; // "</i1/>" is not a tag
    }
    if m.start() > last {
      out.push(Token::Text(unescape(&s[last..m.start()])));
    }
    let name = c[2].to_ascii_lowercase();
    let n: u32 = c[3].parse().unwrap_or(0);
    out.push(if closing {
      Token::Close(name, n)
    } else if empty {
      Token::Empty(name, n)
    } else {
      Token::Open(name, n)
    });
    last = m.end();
  }
  if last < s.len() {
    out.push(Token::Text(unescape(&s[last..])));
  }
  out
}

pub fn render(tokens: &[Token]) -> String {
  let mut s = String::new();
  for t in tokens {
    match t {
      Token::Text(x) => s.push_str(&escape(x)),
      Token::Open(name, n) => s.push_str(&format!("<{name}{n}>")),
      Token::Close(name, n) => s.push_str(&format!("</{name}{n}>")),
      Token::Empty(name, n) => s.push_str(&format!("<{name}{n}/>")),
    }
  }
  s
}

/// The text alone: tags removed, "&lt;" and "&gt;" turned back into characters.
pub fn plain(s: &str) -> String {
  let mut out = String::with_capacity(s.len());
  for t in tokenize(s) {
    match t {
      Token::Text(x) => out.push_str(&x),
      // A line break still separates words.
      Token::Empty(name, _) if name == "br" => out.push(' '),
      _ => {}
    }
  }
  out
}

/// Runs of ASCII white space (new lines and indentation of the source file) become one space.
/// No-break spaces and other typographic spaces are kept: they are part of the text.
pub fn collapse_space(s: &str) -> String {
  let mut out = String::with_capacity(s.len());
  let mut in_space = false;
  for ch in s.chars() {
    if matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
      if !in_space {
        out.push(' ');
      }
      in_space = true;
    } else {
      out.push(ch);
      in_space = false;
    }
  }
  out
}

/// Builds tagged text while walking a document; numbers tags in order of appearance.
#[derive(Default)]
pub struct Builder {
  out: String,
  next: u32,
}

impl Builder {
  pub fn new() -> Self {
    Self { out: String::new(), next: 1 }
  }

  /// Text as it reads (already unescaped from the document's own syntax).
  pub fn text(&mut self, s: &str) {
    self.out.push_str(&escape(s));
  }

  /// Opens a paired tag and returns its number, to be given to `close`.
  pub fn open(&mut self, name: &str) -> u32 {
    let n = self.take();
    self.out.push_str(&format!("<{name}{n}>"));
    n
  }

  pub fn close(&mut self, name: &str, n: u32) {
    self.out.push_str(&format!("</{name}{n}>"));
  }

  pub fn empty(&mut self, name: &str) -> u32 {
    let n = self.take();
    self.out.push_str(&format!("<{name}{n}/>"));
    n
  }

  fn take(&mut self) -> u32 {
    if self.next == 0 {
      self.next = 1;
    }
    let n = self.next;
    self.next += 1;
    n
  }

  pub fn finish(self) -> String {
    self.out
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shape {
  Paired,
  Empty,
}

/// The tags of a tagged text: number → (name, shape).
fn tag_set(tokens: &[Token]) -> HashMap<u32, (String, Shape)> {
  let mut set = HashMap::new();
  for t in tokens {
    match t {
      Token::Open(name, n) | Token::Close(name, n) => {
        set.entry(*n).or_insert((name.clone(), Shape::Paired));
      }
      Token::Empty(name, n) => {
        set.entry(*n).or_insert((name.clone(), Shape::Empty));
      }
      Token::Text(_) => {}
    }
  }
  set
}

/// Whether the translation keeps exactly the source's tags, each once, properly nested.
/// The error says what is wrong in words a model can act on when asked to try again.
pub fn check(source: &str, translation: &str) -> Result<(), String> {
  let src = tokenize(source);
  let want = tag_set(&src);
  let got = tokenize(translation);
  let mut problems: Vec<String> = Vec::new();
  let mut opened: HashSet<u32> = HashSet::new();
  let mut closed: HashSet<u32> = HashSet::new();
  let mut seen_empty: HashSet<u32> = HashSet::new();
  let mut stack: Vec<u32> = Vec::new();
  for t in &got {
    match t {
      Token::Text(_) => {}
      Token::Open(name, n) => match want.get(n) {
        Some((w, Shape::Paired)) if w == name => {
          if !opened.insert(*n) {
            problems.push(format!("tag <{name}{n}> appears more than once"));
          }
          stack.push(*n);
        }
        _ => problems.push(format!("tag <{name}{n}> does not exist in the source")),
      },
      Token::Close(name, n) => match want.get(n) {
        Some((w, Shape::Paired)) if w == name => {
          if !opened.contains(n) {
            problems.push(format!("</{name}{n}> comes before <{name}{n}>"));
          } else if !closed.insert(*n) {
            problems.push(format!("tag </{name}{n}> appears more than once"));
          } else if stack.last() != Some(n) {
            problems.push(format!("tag <{name}{n}> is not properly nested with the tags around it"));
            stack.retain(|x| x != n);
          } else {
            stack.pop();
          }
        }
        _ => problems.push(format!("tag </{name}{n}> does not exist in the source")),
      },
      Token::Empty(name, n) => match want.get(n) {
        Some((w, Shape::Empty)) if w == name => {
          if !seen_empty.insert(*n) {
            problems.push(format!("tag <{name}{n}/> appears more than once"));
          }
        }
        _ => problems.push(format!("tag <{name}{n}/> does not exist in the source")),
      },
    }
  }
  let mut missing: Vec<(u32, String)> = Vec::new();
  for (n, (name, shape)) in &want {
    let ok = match shape {
      Shape::Paired => opened.contains(n) && closed.contains(n),
      Shape::Empty => seen_empty.contains(n),
    };
    if !ok {
      let tag = match shape {
        Shape::Paired => format!("<{name}{n}>…</{name}{n}>"),
        Shape::Empty => format!("<{name}{n}/>"),
      };
      missing.push((*n, tag));
    }
  }
  missing.sort();
  for (_, tag) in missing {
    problems.push(format!("tag {tag} is missing"));
  }
  if problems.is_empty() { Ok(()) } else { Err(problems.join("; ")) }
}

/// Makes any translation safe to write: tags the source does not have are dropped, broken pairs are dropped,
/// pairs that cross are untangled, and elements that must not be lost (images, anchors, line breaks, note
/// references) are put back at the end when the model left them out. Formatting the model lost stays lost.
pub fn repair(source: &str, translation: &str) -> String {
  if check(source, translation).is_ok() {
    return translation.to_string();
  }
  let src = tokenize(source);
  let want = tag_set(&src);
  let mut toks = tokenize(translation);

  // 1. Unknown tags, wrong shapes and repeats go.
  let mut opened: HashSet<u32> = HashSet::new();
  let mut closed: HashSet<u32> = HashSet::new();
  let mut empties: HashSet<u32> = HashSet::new();
  let mut keep = vec![true; toks.len()];
  for (i, t) in toks.iter().enumerate() {
    keep[i] = match t {
      Token::Text(_) => true,
      Token::Open(name, n) => matches!(want.get(n), Some((w, Shape::Paired)) if w == name) && opened.insert(*n),
      Token::Close(name, n) => {
        matches!(want.get(n), Some((w, Shape::Paired)) if w == name) && opened.contains(n) && closed.insert(*n)
      }
      Token::Empty(name, n) => matches!(want.get(n), Some((w, Shape::Empty)) if w == name) && empties.insert(*n),
    };
  }
  // 2. Opens without a close go.
  for (i, t) in toks.iter().enumerate() {
    if let Token::Open(_, n) = t
      && keep[i]
      && !closed.contains(n)
    {
      keep[i] = false;
    }
  }
  let mut toks2: Vec<Token> = toks.drain(..).zip(keep).filter_map(|(t, k)| k.then_some(t)).collect();

  // 3. Crossing pairs: the pair being closed out of order is dropped.
  loop {
    let mut stack: Vec<(u32, usize)> = Vec::new();
    let mut bad: Option<(usize, usize)> = None;
    for (i, t) in toks2.iter().enumerate() {
      match t {
        Token::Open(_, n) => stack.push((*n, i)),
        Token::Close(_, n) => {
          if stack.last().map(|x| x.0) == Some(*n) {
            stack.pop();
          } else if let Some(pos) = stack.iter().position(|x| x.0 == *n) {
            bad = Some((stack[pos].1, i));
            break;
          }
        }
        _ => {}
      }
    }
    match bad {
      Some((a, b)) => {
        toks2.remove(b);
        toks2.remove(a);
      }
      None => break,
    }
  }

  // 4. What must not be lost goes back at the end (tags around the whole unit go back around it in step 5).
  let present = tag_set(&toks2);
  let wrappers: HashSet<u32> = whole_wrappers(&src).into_iter().map(|(_, n)| n).collect();
  let mut tail: Vec<Token> = Vec::new();
  for (i, t) in src.iter().enumerate() {
    match t {
      Token::Empty(name, n) if !present.contains_key(n) => tail.push(Token::Empty(name.clone(), *n)),
      Token::Open(name, n) if !present.contains_key(n) && !wrappers.contains(n) && (name == "a" || name == "sup") => {
        // A note reference ("1", "*", "[12]") is copied whole; a link around words is just dropped.
        let mut depth = 0;
        let mut inner: Vec<Token> = Vec::new();
        for t2 in &src[i + 1..] {
          match t2 {
            Token::Close(_, m) if *m == *n && depth == 0 => break,
            Token::Open(..) => depth += 1,
            Token::Close(..) => depth -= 1,
            _ => {}
          }
          inner.push(t2.clone());
        }
        let text: String = inner.iter().filter_map(|x| if let Token::Text(s) = x { Some(s.as_str()) } else { None }).collect();
        if !text.chars().any(char::is_alphabetic) || text.chars().count() <= 3 {
          // Only text and tags not already present are copied.
          let mut piece = vec![Token::Open(name.clone(), *n)];
          for x in inner {
            match &x {
              Token::Text(_) => piece.push(x),
              Token::Open(_, m) | Token::Close(_, m) | Token::Empty(_, m) if !present.contains_key(m) => piece.push(x),
              _ => {}
            }
          }
          piece.push(Token::Close(name.clone(), *n));
          tail.extend(piece);
        }
      }
      _ => {}
    }
  }
  toks2.extend(tail);

  // 5. A tag around the whole unit — the link of a table-of-contents line, an italic paragraph — goes back around the
  //    whole translation: a contents line without its link would be plain text, and the reader's navigation breaks.
  let present = tag_set(&toks2);
  for (name, n) in whole_wrappers(&src).into_iter().rev() {
    if !present.contains_key(&n) {
      toks2.insert(0, Token::Open(name.clone(), n));
      toks2.push(Token::Close(name, n));
    }
  }
  render(&toks2)
}

/// The paired tags that wrap all the text of a unit, outermost first: "<a1><i2>One</i2></a1>" → a1, i2.
fn whole_wrappers(toks: &[Token]) -> Vec<(String, u32)> {
  let blank = |t: &Token| matches!(t, Token::Text(s) if s.trim().is_empty());
  let mut lo = 0;
  let mut hi = toks.len();
  let mut out = Vec::new();
  loop {
    while lo < hi && blank(&toks[lo]) {
      lo += 1;
    }
    while hi > lo && blank(&toks[hi - 1]) {
      hi -= 1;
    }
    let (Some(Token::Open(name, n)), Some(Token::Close(_, m))) = (toks.get(lo), toks.get(hi.wrapping_sub(1))) else { break };
    if hi - lo < 2 || n != m {
      break;
    }
    // The close at the end must be this open's own: no other close of `n` in between.
    if toks[lo + 1..hi - 1].iter().any(|t| matches!(t, Token::Close(_, k) if k == n)) {
      break;
    }
    out.push((name.clone(), *n));
    lo += 1;
    hi -= 1;
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn tokenize_and_render_round_trip() {
    let s = "He said <i1>hello</i1> to her<a2>1</a2>.<br3/>Next &lt;line&gt;";
    let t = tokenize(s);
    assert_eq!(t[1], Token::Open("i".into(), 1));
    assert_eq!(t.last().unwrap(), &Token::Text("Next <line>".into()));
    assert_eq!(render(&t), s);
    assert_eq!(plain(s), "He said hello to her1. Next <line>");
  }

  #[test]
  fn sloppy_tags_are_normalised() {
    let t = tokenize("a < I1 >b</ i1 > c");
    assert_eq!(render(&t), "a <i1>b</i1> c");
  }

  #[test]
  fn check_finds_problems() {
    let src = "A <i1>b</i1> c<a2>1</a2><br3/>";
    assert!(check(src, "А <i1>б</i1> в<a2>1</a2><br3/>").is_ok());
    assert!(check(src, "А <i1>б</i1> в<a2>1</a2>").unwrap_err().contains("<br3/> is missing"));
    assert!(check(src, "А <i1>б в<a2>1</i1></a2><br3/>").unwrap_err().contains("nested"));
    assert!(check(src, "А <i4>б</i4> в<a2>1</a2><br3/>").is_err());
    assert!(check(src, "А <b1>б</b1> в<a2>1</a2><br3/>").is_err());
  }

  #[test]
  fn a_link_around_the_whole_unit_is_never_lost() {
    // A contents line whose link the model dropped: the link comes back around the translation.
    assert_eq!(repair("<a1>Chapter One</a1>", "Глава первая"), "<a1>Глава первая</a1>");
    assert_eq!(repair(" <a1><i2>One</i2></a1> ", "<i2>Один</i2>"), "<a1><i2>Один</i2></a1>");
    assert_eq!(repair("<a1><i2>One</i2></a1>", "Один"), "<a1><i2>Один</i2></a1>");
    // A link around some words of a sentence is still just dropped.
    assert_eq!(repair("See <a1>chapter one</a1> again", "См. главу один"), "См. главу один");
    // Two links side by side do not wrap the whole unit.
    assert_eq!(repair("<a1>Chapter One</a1> <a2>Chapter Two</a2>", "Глава один, глава два"), "Глава один, глава два");
  }

  #[test]
  fn repair_always_gives_valid_text() {
    let src = "A <i1>b</i1> c<a2>1</a2><x3/>";
    // The lost italic stays lost; the note reference and the image come back.
    let fixed = repair(src, "А <i1>б в");
    assert_eq!(fixed, "А б в<a2>1</a2><x3/>");
    // The crossed pair is dropped; the italic around the whole unit then comes back around everything.
    let crossed = repair("<i1>a <b2>b</b2></i1>", "<i1>а <b2>б</i1></b2>");
    assert_eq!(crossed, "<i1>а <b2>б</b2></i1>");
    let unknown = repair("<i1>a</i1>", "<i1>а</i1><i7>x</i7>");
    assert_eq!(unknown, "<i1>а</i1>x");
  }

  #[test]
  fn builder_numbers_tags() {
    let mut b = Builder::new();
    b.text("x < y ");
    let n = b.open("i");
    b.text("z");
    b.close("i", n);
    b.empty("br");
    assert_eq!(b.finish(), "x &lt; y <i1>z</i1><br2/>");
  }

  #[test]
  fn collapse_keeps_nbsp() {
    assert_eq!(collapse_space("a \n\t b\u{a0}c"), "a b\u{a0}c");
  }
}

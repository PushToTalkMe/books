//! A lenient XML / XHTML tree that remembers the exact source range of every node, and the segmentation of such
//! a tree into translation units that EPUB and FB2 share.
//!
//! Nothing is normalised. A document is written back as its own source text with some ranges replaced (`apply`),
//! so whatever is not translated stays byte for byte as it was, broken markup included.
//!
//! Segmentation: inside every block element, consecutive inline children (text and inline elements) form a run;
//! a run with at least one letter becomes a unit (`Piece`). Inline markup becomes numbered tags (see `tagged`),
//! each remembering the raw markup it stands for, so a translation can be put back with the original tags.

use super::tagged::{self, Token};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Elements nest at most this deep; deeper start tags become leaves (keeps recursion bounded on broken HTML).
const MAX_DEPTH: usize = 256;

/// HTML elements that never have content, even without "/>".
const VOID: &[&str] =
  &["br", "img", "hr", "meta", "link", "input", "wbr", "col", "area", "base", "source", "track", "embed", "param"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
  /// The whole document (node 0).
  Root,
  Element,
  Text,
  Comment,
  CData,
  /// `<?target …?>` other than the XML declaration.
  Pi,
  /// `<?xml …?>`
  Decl,
  /// `<!DOCTYPE …>` (internal subset included) and any other `<!…>`.
  Doctype,
  /// An end tag that closes nothing open, kept as it is.
  Stray,
}

#[derive(Clone, Debug)]
pub struct Node {
  pub kind: Kind,
  pub start: usize,
  pub end: usize,
  /// Elements: where the start tag ends. Other nodes: `end`.
  pub open_end: usize,
  /// Elements: where the end tag starts (`end` when there is none). Other nodes: `end`.
  pub close_start: usize,
  pub parent: usize,
  pub children: Vec<usize>,
  name: (usize, usize),
}

/// A parsed document: node 0 is the root, nodes are numbered in document order (a subtree is a contiguous range).
pub struct Doc {
  pub src: String,
  pub nodes: Vec<Node>,
}

impl Doc {
  /// XML rules: every element may have content.
  pub fn parse(src: String) -> Doc {
    let nodes = Parser::new(&src, false).run();
    Doc { src, nodes }
  }

  /// XHTML / HTML rules: void elements ("<br>", "<img …>") have no content even without "/>".
  pub fn parse_html(src: String) -> Doc {
    let nodes = Parser::new(&src, true).run();
    Doc { src, nodes }
  }

  /// The element's name as written ("p", "dc:title", "epub:switch").
  pub fn name(&self, i: usize) -> &str {
    let (a, b) = self.nodes[i].name;
    &self.src[a..b]
  }

  /// The name without its prefix.
  pub fn local(&self, i: usize) -> &str {
    let n = self.name(i);
    n.rsplit(':').next().unwrap_or(n)
  }

  /// Whether node `i` is an element with this local name (ASCII case ignored).
  pub fn is(&self, i: usize, local: &str) -> bool {
    self.nodes[i].kind == Kind::Element && self.local(i).eq_ignore_ascii_case(local)
  }

  pub fn raw(&self, i: usize) -> &str {
    &self.src[self.nodes[i].start..self.nodes[i].end]
  }

  pub fn start_tag(&self, i: usize) -> &str {
    &self.src[self.nodes[i].start..self.nodes[i].open_end]
  }

  /// The raw content between the start and the end tag.
  #[cfg(test)]
  pub fn inner(&self, i: usize) -> &str {
    &self.src[self.nodes[i].open_end..self.nodes[i].close_start]
  }

  /// An attribute's value, entities decoded. "epub:type" matches that exact name; a name without a prefix
  /// ("type", "href") matches itself first, then any prefixed attribute with that local name.
  pub fn attr(&self, i: usize, name: &str) -> Option<String> {
    if self.nodes[i].kind != Kind::Element {
      return None;
    }
    let tag = self.start_tag(i);
    let spans = attr_spans(tag);
    let value = |s: &AttrSpan| s.value.map_or(String::new(), |(a, b)| decode_entities(&tag[a..b], &mut Vec::new()));
    if let Some(s) = spans.iter().find(|s| tag[s.name.0..s.name.1].eq_ignore_ascii_case(name)) {
      return Some(value(s));
    }
    if name.contains(':') {
      return None;
    }
    spans
      .iter()
      .find(|s| {
        let n = &tag[s.name.0..s.name.1];
        n.rsplit(':').next().is_some_and(|l| l.eq_ignore_ascii_case(name)) && n.contains(':') && !n.starts_with("xmlns")
      })
      .map(value)
  }

  /// Whether the start tag has an attribute with exactly this name.
  pub fn has_attr(&self, i: usize, name: &str) -> bool {
    let tag = self.start_tag(i);
    self.nodes[i].kind == Kind::Element && attr_spans(tag).iter().any(|s| tag[s.name.0..s.name.1].eq_ignore_ascii_case(name))
  }

  /// Index one past the last node of `i`'s subtree.
  pub fn subtree_end(&self, i: usize) -> usize {
    let mut j = i;
    while let Some(&c) = self.nodes[j].children.last() {
      j = c;
    }
    j + 1
  }

  /// Elements with this local name inside `i` (not `i` itself), in document order.
  pub fn find_all(&self, i: usize, local: &str) -> Vec<usize> {
    (i + 1..self.subtree_end(i)).filter(|&j| self.is(j, local)).collect()
  }

  pub fn find(&self, i: usize, local: &str) -> Option<usize> {
    (i + 1..self.subtree_end(i)).find(|&j| self.is(j, local))
  }

  /// The first child element of `i` with this local name.
  pub fn child(&self, i: usize, local: &str) -> Option<usize> {
    self.nodes[i].children.iter().copied().find(|&c| self.is(c, local))
  }

  pub fn child_elements(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
    self.nodes[i].children.iter().copied().filter(|&c| self.nodes[c].kind == Kind::Element)
  }

  /// The document element (the first top-level element).
  pub fn root_element(&self) -> Option<usize> {
    self.child_elements(0).next()
  }

  /// Enclosing elements of `i`, nearest first (the root node excluded).
  pub fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
    let mut cur = i;
    std::iter::from_fn(move || {
      let p = self.nodes[cur].parent;
      if p == usize::MAX || p == 0 {
        return None;
      }
      cur = p;
      Some(p)
    })
  }

  /// Plain text of `i`'s content: entities decoded, soft hyphens removed, white space collapsed and trimmed.
  /// Block boundaries (anything but common inline elements) separate words.
  pub fn text(&self, i: usize) -> String {
    const INLINE: &[&str] = &[
      "a",
      "b",
      "i",
      "u",
      "s",
      "em",
      "strong",
      "span",
      "sup",
      "sub",
      "small",
      "big",
      "font",
      "emphasis",
      "strikethrough",
      "style",
      "code",
      "abbr",
      "q",
      "cite",
      "mark",
      "tt",
    ];
    let mut out = String::new();
    let end = self.subtree_end(i);
    let mut closes: Vec<(usize, bool)> = Vec::new(); // (end offset, is block)
    for j in i + 1..end {
      let n = &self.nodes[j];
      while let Some(&(e, block)) = closes.last() {
        if e > n.start {
          break;
        }
        if block {
          out.push(' ');
        }
        closes.pop();
      }
      match n.kind {
        Kind::Text => out.push_str(&decode_entities(self.raw(j), &mut Vec::new())),
        Kind::CData => out.push_str(cdata_inner(self.raw(j))),
        Kind::Element => {
          let block = !INLINE.iter().any(|x| self.local(j).eq_ignore_ascii_case(x));
          if block {
            out.push(' ');
          }
          closes.push((n.end, block));
        }
        _ => {}
      }
    }
    let out: String = out.chars().filter(|&c| c != '\u{ad}').collect();
    tagged::collapse_space(&out).trim().to_string()
  }

  /// The document rebuilt from the tree; equals `src` (the tree loses nothing).
  #[cfg(test)]
  pub fn serialize(&self) -> String {
    let mut out = String::with_capacity(self.src.len());
    self.serialize_node(0, &mut out);
    out
  }

  #[cfg(test)]
  fn serialize_node(&self, i: usize, out: &mut String) {
    let n = &self.nodes[i];
    match n.kind {
      Kind::Root | Kind::Element => {
        out.push_str(&self.src[n.start..n.open_end]);
        for &c in &n.children {
          self.serialize_node(c, out);
        }
        out.push_str(&self.src[n.close_start..n.end]);
      }
      _ => out.push_str(&self.src[n.start..n.end]),
    }
  }
}

fn cdata_inner(raw: &str) -> &str {
  let s = raw.strip_prefix("<![CDATA[").unwrap_or(raw);
  s.strip_suffix("]]>").unwrap_or(s)
}

fn is_ws(b: u8) -> bool {
  matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

fn is_name_start(b: u8) -> bool {
  b.is_ascii_alphabetic() || b == b'_' || b == b':' || b >= 0x80
}

fn is_name_char(b: u8) -> bool {
  is_name_start(b) || b.is_ascii_digit() || b == b'-' || b == b'.'
}

enum Markup {
  /// Comment, CDATA, PI, declaration, DOCTYPE: a leaf ending at `.1`.
  Leaf(Kind, usize),
  Start {
    name: (usize, usize),
    end: usize,
    self_closing: bool,
  },
  End {
    name: (usize, usize),
    end: usize,
  },
}

struct Parser<'a> {
  src: &'a str,
  b: &'a [u8],
  html: bool,
  nodes: Vec<Node>,
  stack: Vec<usize>,
}

impl<'a> Parser<'a> {
  fn new(src: &'a str, html: bool) -> Self {
    let root = Node {
      kind: Kind::Root,
      start: 0,
      end: src.len(),
      open_end: 0,
      close_start: src.len(),
      parent: usize::MAX,
      children: Vec::new(),
      name: (0, 0),
    };
    Parser { src, b: src.as_bytes(), html, nodes: vec![root], stack: vec![0] }
  }

  fn run(mut self) -> Vec<Node> {
    let len = self.b.len();
    let mut i = 0;
    let mut text_from: Option<usize> = None;
    while i < len {
      if self.b[i] != b'<' {
        text_from.get_or_insert(i);
        i = self.src[i..].find('<').map_or(len, |k| i + k);
        continue;
      }
      match self.scan(i) {
        None => {
          // A "<" that starts no markup is text.
          text_from.get_or_insert(i);
          i += 1;
        }
        Some(m) => {
          if let Some(t) = text_from.take() {
            self.add(Kind::Text, t, i);
          }
          i = self.handle(i, m);
        }
      }
    }
    if let Some(t) = text_from.take() {
      self.add(Kind::Text, t, len);
    }
    while self.stack.len() > 1 {
      let e = self.stack.pop().unwrap();
      self.close_at(e, len);
    }
    self.nodes
  }

  fn add(&mut self, kind: Kind, start: usize, end: usize) -> usize {
    let parent = *self.stack.last().unwrap();
    let idx = self.nodes.len();
    self.nodes.push(Node { kind, start, end, open_end: end, close_start: end, parent, children: Vec::new(), name: (0, 0) });
    self.nodes[parent].children.push(idx);
    idx
  }

  /// Ends an element that has no end tag of its own at `at`.
  fn close_at(&mut self, e: usize, at: usize) {
    self.nodes[e].close_start = at;
    self.nodes[e].end = at;
  }

  fn find_from(&self, from: usize, pat: &str) -> Option<usize> {
    self.src.get(from..)?.find(pat).map(|k| from + k)
  }

  /// What markup starts at `i` (a "<"), or `None` when the "<" is just text.
  fn scan(&self, i: usize) -> Option<Markup> {
    let b = self.b;
    let len = b.len();
    let rest = &self.src[i..];
    if rest.starts_with("<!--") {
      let end = self.find_from(i + 4, "-->").map_or(len, |k| k + 3);
      return Some(Markup::Leaf(Kind::Comment, end));
    }
    if rest.starts_with("<![CDATA[") {
      let end = self.find_from(i + 9, "]]>").map_or(len, |k| k + 3);
      return Some(Markup::Leaf(Kind::CData, end));
    }
    if rest.starts_with("<!") {
      return Some(Markup::Leaf(Kind::Doctype, self.scan_doctype(i + 2)));
    }
    if rest.starts_with("<?") {
      let end = self.find_from(i + 2, "?>").map_or(len, |k| k + 2);
      let decl = rest.len() > 5 && rest.as_bytes()[2..5].eq_ignore_ascii_case(b"xml") && (is_ws(b[i + 5]) || b[i + 5] == b'?');
      return Some(Markup::Leaf(if decl { Kind::Decl } else { Kind::Pi }, end));
    }
    if rest.starts_with("</") {
      if i + 2 >= len || !is_name_start(b[i + 2]) {
        return None;
      }
      let name_end = self.name_end(i + 2);
      let end = self.tag_end(name_end).0;
      return Some(Markup::End { name: (i + 2, name_end), end });
    }
    if i + 1 < len && is_name_start(b[i + 1]) {
      let name_end = self.name_end(i + 1);
      let (end, closed) = self.tag_end(name_end);
      let self_closing = closed && end >= 2 && b[end - 2] == b'/' && end - 2 >= name_end;
      return Some(Markup::Start { name: (i + 1, name_end), end, self_closing });
    }
    None
  }

  fn name_end(&self, mut j: usize) -> usize {
    while j < self.b.len() && is_name_char(self.b[j]) {
      j += 1;
    }
    j
  }

  /// Where a tag that started before `j` ends: after its ">" (`true`), or before a "<" or at the end of the
  /// input when it is broken (`false`). Quoted attribute values may contain ">" and "<".
  fn tag_end(&self, mut j: usize) -> (usize, bool) {
    let b = self.b;
    let len = b.len();
    while j < len {
      match b[j] {
        b'>' => return (j + 1, true),
        b'<' => return (j, false),
        b'=' => {
          j += 1;
          while j < len && is_ws(b[j]) {
            j += 1;
          }
          if j < len && (b[j] == b'"' || b[j] == b'\'') {
            let q = b[j];
            match b[j + 1..].iter().position(|&c| c == q) {
              Some(k) => j += k + 2,
              None => j += 1,
            }
          }
        }
        _ => j += 1,
      }
    }
    (len, false)
  }

  /// The end of `<!…>`: quoted strings, an internal subset "[…]" and comments in it may contain ">".
  fn scan_doctype(&self, mut j: usize) -> usize {
    let b = self.b;
    let len = b.len();
    let mut depth = 0usize;
    while j < len {
      match b[j] {
        b'"' | b'\'' => {
          let q = b[j];
          j = b[j + 1..].iter().position(|&c| c == q).map_or(j + 1, |k| j + k + 2);
          continue;
        }
        b'[' => depth += 1,
        b']' => depth = depth.saturating_sub(1),
        b'<' if depth > 0 && self.src[j..].starts_with("<!--") => {
          j = self.find_from(j + 4, "-->").map_or(len, |k| k + 3);
          continue;
        }
        b'>' if depth == 0 => return j + 1,
        _ => {}
      }
      j += 1;
    }
    len
  }

  fn same_name(&self, a: (usize, usize), b: (usize, usize)) -> bool {
    self.src[a.0..a.1].eq_ignore_ascii_case(&self.src[b.0..b.1])
  }

  fn handle(&mut self, i: usize, m: Markup) -> usize {
    match m {
      Markup::Leaf(kind, end) => {
        self.add(kind, i, end);
        end
      }
      Markup::Start { name, end, self_closing } => {
        let local = {
          let n = &self.src[name.0..name.1];
          n.rsplit(':').next().unwrap_or(n)
        };
        // HTML habit: a new <p> (<li>) ends the open one.
        if local.eq_ignore_ascii_case("p") || local.eq_ignore_ascii_case("li") {
          let top = *self.stack.last().unwrap();
          if top != 0 && self.same_name(self.nodes[top].name, name) {
            self.stack.pop();
            self.close_at(top, i);
          }
        }
        let e = self.add(Kind::Element, i, end);
        self.nodes[e].name = name;
        if self_closing {
          return end;
        }
        if self.html && VOID.iter().any(|v| local.eq_ignore_ascii_case(v)) {
          // "<br></br>": the end tag right after belongs to it.
          let rest = &self.b[end..];
          let n = name.1 - name.0;
          if rest.starts_with(b"</")
            && rest.len() > n + 2
            && rest[2..2 + n].eq_ignore_ascii_case(&self.b[name.0..name.1])
            && rest[2 + n] == b'>'
          {
            self.nodes[e].close_start = end;
            self.nodes[e].end = end + n + 3;
            return end + n + 3;
          }
          return end;
        }
        if self.stack.len() <= MAX_DEPTH {
          self.stack.push(e);
        }
        end
      }
      Markup::End { name, end } => {
        let found = self.stack.iter().rposition(|&e| e != 0 && self.same_name(self.nodes[e].name, name));
        match found {
          Some(k) => {
            while self.stack.len() > k + 1 {
              let inner = self.stack.pop().unwrap();
              self.close_at(inner, i);
            }
            let e = self.stack.pop().unwrap();
            self.nodes[e].close_start = i;
            self.nodes[e].end = end;
          }
          None => {
            self.add(Kind::Stray, i, end);
          }
        }
        end
      }
    }
  }
}

// ---------------------------------------------------------------------------------------------------------------
// Attributes

struct AttrSpan {
  name: (usize, usize),
  /// The value without its quotes.
  value: Option<(usize, usize)>,
}

fn attr_spans(tag: &str) -> Vec<AttrSpan> {
  let b = tag.as_bytes();
  let len = b.len();
  let mut out = Vec::new();
  let mut j = 1;
  while j < len && is_name_char(b[j]) {
    j += 1;
  }
  loop {
    while j < len && (is_ws(b[j]) || b[j] == b'/') {
      j += 1;
    }
    if j >= len || b[j] == b'>' || b[j] == b'<' {
      break;
    }
    let ns = j;
    while j < len && !is_ws(b[j]) && !matches!(b[j], b'=' | b'>' | b'/' | b'<') {
      j += 1;
    }
    if j == ns {
      j += 1;
      continue;
    }
    let name = (ns, j);
    let mut k = j;
    while k < len && is_ws(b[k]) {
      k += 1;
    }
    let mut value = None;
    if k < len && b[k] == b'=' {
      k += 1;
      while k < len && is_ws(b[k]) {
        k += 1;
      }
      if k < len && (b[k] == b'"' || b[k] == b'\'') {
        let q = b[k];
        let close = b[k + 1..].iter().position(|&c| c == q).map_or(len, |p| k + 1 + p);
        value = Some((k + 1, close));
        k = (close + 1).min(len);
      } else {
        let vs = k;
        while k < len && !is_ws(b[k]) && b[k] != b'>' {
          k += 1;
        }
        value = Some((vs, k));
      }
      j = k;
    }
    out.push(AttrSpan { name, value });
  }
  out
}

/// The start tag with attribute `name` (exact name, ASCII case ignored) set to `value`: its value replaced in
/// place, or the attribute added before the tag's end. Everything else in the tag stays as written.
pub fn set_attr(tag: &str, name: &str, value: &str) -> String {
  let spans = attr_spans(tag);
  if let Some(s) = spans.iter().find(|s| tag[s.name.0..s.name.1].eq_ignore_ascii_case(name)) {
    return match s.value {
      Some((a, b)) => {
        let quoted = a > 0 && matches!(tag.as_bytes()[a - 1], b'"' | b'\'');
        if quoted {
          let q = tag.as_bytes()[a - 1] as char;
          format!("{}{}{}", &tag[..a], escape_attr(value, q), &tag[b..])
        } else {
          format!("{}\"{}\"{}", &tag[..a], escape_attr(value, '"'), &tag[b..])
        }
      }
      None => format!("{}=\"{}\"{}", &tag[..s.name.1], escape_attr(value, '"'), &tag[s.name.1..]),
    };
  }
  let b = tag.as_bytes();
  let mut p = tag.len();
  if p > 0 && b[p - 1] == b'>' {
    p -= 1;
    if p > 0 && b[p - 1] == b'/' {
      p -= 1;
    }
  }
  while p > 1 && is_ws(b[p - 1]) {
    p -= 1;
  }
  format!("{} {}=\"{}\"{}", &tag[..p], name, escape_attr(value, '"'), &tag[p..])
}

fn escape_attr(v: &str, quote: char) -> String {
  let mut out = String::with_capacity(v.len());
  for ch in v.chars() {
    match ch {
      '&' => out.push_str("&amp;"),
      '<' => out.push_str("&lt;"),
      '"' if quote == '"' => out.push_str("&quot;"),
      '\'' if quote == '\'' => out.push_str("&apos;"),
      _ => out.push(ch),
    }
  }
  out
}

// ---------------------------------------------------------------------------------------------------------------
// Entities and escaping

const LATIN1: [&str; 96] = [
  "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf", "laquo", "not", "shy", "reg",
  "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro", "para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14",
  "frac12", "frac34", "iquest", "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute",
  "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "times",
  "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute", "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml",
  "aring", "aelig", "ccedil", "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml", "eth", "ntilde",
  "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc", "uuml", "yacute", "thorn",
  "yuml",
];

/// Greek capitals from U+0391 ("" where there is no letter) and small letters from U+03B1.
const GREEK_UPPER: [&str; 25] = [
  "Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota", "Kappa", "Lambda", "Mu", "Nu", "Xi", "Omicron",
  "Pi", "Rho", "", "Sigma", "Tau", "Upsilon", "Phi", "Chi", "Psi", "Omega",
];
const GREEK_LOWER: [&str; 25] = [
  "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa", "lambda", "mu", "nu", "xi", "omicron",
  "pi", "rho", "sigmaf", "sigma", "tau", "upsilon", "phi", "chi", "psi", "omega",
];

#[rustfmt::skip]
const OTHER_ENTITIES: &[(&str, u32)] = &[
  ("amp", 38), ("lt", 60), ("gt", 62), ("quot", 34), ("apos", 39),
  ("Tab", 9), ("NewLine", 10), ("excl", 33), ("num", 35), ("dollar", 36), ("percnt", 37), ("lpar", 40),
  ("rpar", 41), ("ast", 42), ("plus", 43), ("comma", 44), ("period", 46), ("sol", 47), ("colon", 58),
  ("semi", 59), ("equals", 61), ("quest", 63), ("commat", 64), ("lsqb", 91), ("bsol", 92), ("rsqb", 93),
  ("Hat", 94), ("lowbar", 95), ("grave", 96), ("lcub", 123), ("verbar", 124), ("rcub", 125), ("half", 189),
  ("OElig", 338), ("oelig", 339), ("Scaron", 352), ("scaron", 353), ("Yuml", 376), ("fnof", 402), ("circ", 710),
  ("tilde", 732), ("ensp", 8194), ("emsp", 8195), ("emsp13", 8196), ("emsp14", 8197), ("numsp", 8199),
  ("puncsp", 8200), ("thinsp", 8201), ("hairsp", 8202), ("ZeroWidthSpace", 8203), ("zwnj", 8204), ("zwj", 8205),
  ("lrm", 8206), ("rlm", 8207), ("hyphen", 8208), ("dash", 8208), ("ndash", 8211), ("mdash", 8212),
  ("horbar", 8213), ("lsquo", 8216), ("rsquo", 8217), ("rsquor", 8217), ("sbquo", 8218), ("ldquo", 8220),
  ("rdquo", 8221), ("rdquor", 8221), ("bdquo", 8222), ("dagger", 8224), ("Dagger", 8225), ("bull", 8226),
  ("nldr", 8229), ("hellip", 8230), ("mldr", 8230), ("permil", 8240), ("prime", 8242), ("Prime", 8243),
  ("lsaquo", 8249), ("rsaquo", 8250), ("oline", 8254), ("frasl", 8260), ("NoBreak", 8288), ("euro", 8364),
  ("numero", 8470), ("copysr", 8471), ("trade", 8482), ("TRADE", 8482), ("larr", 8592), ("uarr", 8593),
  ("rarr", 8594), ("darr", 8595), ("harr", 8596), ("crarr", 8629), ("lArr", 8656), ("rArr", 8658),
  ("hArr", 8660), ("minus", 8722), ("lowast", 8727), ("radic", 8730), ("infin", 8734), ("asymp", 8776),
  ("ne", 8800), ("equiv", 8801), ("le", 8804), ("ge", 8805), ("sdot", 8901), ("loz", 9674), ("starf", 9733),
  ("star", 9734), ("spades", 9824), ("clubs", 9827), ("hearts", 9829), ("diams", 9830), ("check", 10003),
];

fn entities() -> &'static HashMap<&'static str, char> {
  static MAP: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
  MAP.get_or_init(|| {
    let mut m = HashMap::new();
    let mut put = |name: &'static str, code: u32| {
      if let (false, Some(c)) = (name.is_empty(), char::from_u32(code)) {
        m.insert(name, c);
      }
    };
    for (k, name) in LATIN1.iter().enumerate() {
      put(name, 160 + k as u32);
    }
    for (k, name) in GREEK_UPPER.iter().enumerate() {
      put(name, 0x391 + k as u32);
    }
    for (k, name) in GREEK_LOWER.iter().enumerate() {
      put(name, 0x3b1 + k as u32);
    }
    for &(name, code) in OTHER_ENTITIES {
      put(name, code);
    }
    m
  })
}

/// The entity at the start of `s` ("&amp;", "&#8212;", "&#x2014;", "&mdash;"): its length and, when known, its
/// character. `None` when `s` does not start with an entity pattern.
fn entity_at(s: &str) -> Option<(usize, Option<char>)> {
  let b = s.as_bytes();
  let semi = b.iter().take(40).position(|&c| c == b';')?;
  let body = &s[1..semi];
  if body.is_empty() {
    return None;
  }
  if let Some(num) = body.strip_prefix('#') {
    let code = match num.strip_prefix(['x', 'X']) {
      Some(hex) if !hex.is_empty() && hex.bytes().all(|c| c.is_ascii_hexdigit()) => u32::from_str_radix(hex, 16).ok(),
      None if !num.is_empty() && num.bytes().all(|c| c.is_ascii_digit()) => num.parse::<u32>().ok(),
      _ => return None,
    };
    return Some((semi + 1, code.filter(|&c| c != 0).and_then(char::from_u32)));
  }
  if !body.as_bytes()[0].is_ascii_alphabetic() || !body.bytes().all(|c| c.is_ascii_alphanumeric()) {
    return None;
  }
  Some((semi + 1, entities().get(body).copied()))
}

/// Entities decoded: the XML ones, numeric ones and the common HTML named ones. Unknown named entities stay as
/// written and their names are added to `unknown`.
pub fn decode_entities(s: &str, unknown: &mut Vec<String>) -> String {
  if !s.contains('&') {
    return s.to_string();
  }
  let mut out = String::with_capacity(s.len());
  let mut rest = s;
  while let Some(k) = rest.find('&') {
    out.push_str(&rest[..k]);
    rest = &rest[k..];
    match entity_at(rest) {
      Some((len, Some(c))) => {
        out.push(c);
        rest = &rest[len..];
      }
      Some((len, None)) => {
        let name = &rest[1..len - 1];
        if !name.starts_with('#') && !unknown.iter().any(|u| u == name) {
          unknown.push(name.to_string());
        }
        out.push_str(&rest[..len]);
        rest = &rest[len..];
      }
      None => {
        out.push('&');
        rest = &rest[1..];
      }
    }
  }
  out.push_str(rest);
  out
}

/// Text for XML content: "<", ">" and "&" escaped, except "&name;" for the entity names in `keep` (entities the
/// source used and that the document must define itself). Characters XML forbids are dropped.
pub fn escape_text(s: &str, keep: &[String]) -> String {
  let mut out = String::with_capacity(s.len() + 8);
  for (k, ch) in s.char_indices() {
    match ch {
      '<' => out.push_str("&lt;"),
      '>' => out.push_str("&gt;"),
      '&' => {
        let kept = keep.iter().any(|name| {
          let r = &s[k + 1..];
          r.starts_with(name.as_str()) && r[name.len()..].starts_with(';')
        });
        out.push_str(if kept { "&" } else { "&amp;" });
      }
      '\t' | '\n' | '\r' => out.push(ch),
      c if (c as u32) < 0x20 || c == '\u{fffe}' || c == '\u{ffff}' => {}
      c => out.push(c),
    }
  }
  out
}

// ---------------------------------------------------------------------------------------------------------------
// Decoding and encoding documents

/// A document's text and how it was stored.
pub struct Decoded {
  pub text: String,
  pub encoding: &'static encoding_rs::Encoding,
  /// The source started with a byte order mark.
  pub bom: bool,
  /// The encoding its XML declaration or HTML meta names, if any (may be wrong: see `decode`).
  pub declared: Option<&'static encoding_rs::Encoding>,
}

impl Decoded {
  /// Whether a document written back as UTF-8 must have its declaration (and meta charset) changed to say so:
  /// it was stored in another encoding, or it declares one.
  pub fn redeclare(&self) -> bool {
    use encoding_rs::UTF_8;
    self.encoding != UTF_8 || self.declared.is_some_and(|d| d != UTF_8)
  }
}

fn declared_encoding(bytes: &[u8]) -> Option<&'static encoding_rs::Encoding> {
  static RE: OnceLock<regex::bytes::Regex> = OnceLock::new();
  let re = RE.get_or_init(|| {
    regex::bytes::Regex::new(
      r#"(?i-u)^\s*<\?xml[^>]*?encoding\s*=\s*["']([A-Za-z0-9._:-]+)["']|<meta[^>]*?charset\s*=\s*["']?([A-Za-z0-9._:-]+)"#,
    )
    .unwrap()
  });
  let head = &bytes[..bytes.len().min(2048)];
  let c = re.captures(head)?;
  let label = c.get(1).or_else(|| c.get(2))?.as_bytes();
  encoding_rs::Encoding::for_label(label)
}

/// Decodes by the byte order mark, then by the encoding the document declares (XML declaration or HTML meta),
/// else as UTF-8. Non-ASCII text that is valid UTF-8 is read as UTF-8 whatever the declaration says (a tool
/// re-encoded the file and left the old declaration). Never fails: malformed sequences become U+FFFD.
pub fn decode(bytes: &[u8]) -> Decoded {
  use encoding_rs::{UTF_8, UTF_16BE, UTF_16LE};
  let utf16 = |enc: &'static encoding_rs::Encoding, body: &[u8], bom| Decoded {
    text: enc.decode_without_bom_handling(body).0.into_owned(),
    encoding: enc,
    bom,
    declared: None,
  };
  if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
    let body = &bytes[bom_len..];
    if enc != UTF_8 {
      return utf16(enc, body, true);
    }
    let text = String::from_utf8_lossy(body).into_owned();
    return Decoded { text, encoding: UTF_8, bom: true, declared: declared_encoding(body) };
  }
  // UTF-16 without a byte order mark still starts with "<".
  if bytes.len() >= 2 && bytes[0] == b'<' && bytes[1] == 0 {
    return utf16(UTF_16LE, bytes, false);
  }
  if bytes.len() >= 2 && bytes[0] == 0 && bytes[1] == b'<' {
    return utf16(UTF_16BE, bytes, false);
  }
  let declared = declared_encoding(bytes);
  let utf8 = std::str::from_utf8(bytes).ok();
  let enc = match declared {
    // A declaration read as ASCII cannot be right about UTF-16.
    Some(e) if e == UTF_16LE || e == UTF_16BE => UTF_8,
    Some(_) if utf8.is_some() && !bytes.is_ascii() => UTF_8,
    Some(e) => e,
    None => UTF_8,
  };
  if enc == UTF_8 {
    let text = utf8.map_or_else(|| String::from_utf8_lossy(bytes).into_owned(), str::to_string);
    return Decoded { text, encoding: UTF_8, bom: false, declared };
  }
  Decoded { text: enc.decode_without_bom_handling(bytes).0.into_owned(), encoding: enc, bom: false, declared }
}

/// UTF-8 bytes of a document decoded by `decode`; a UTF-8 byte order mark is kept.
pub fn encode(text: &str, from: &Decoded) -> Vec<u8> {
  let mut out = Vec::with_capacity(text.len() + 3);
  if from.bom && from.encoding == encoding_rs::UTF_8 {
    out.extend_from_slice(b"\xEF\xBB\xBF");
  }
  out.extend_from_slice(text.as_bytes());
  out
}

/// The XML declaration with its encoding pseudo-attribute set to `enc` (added when missing).
pub fn set_decl_encoding(decl: &str, enc: &str) -> String {
  static RE: OnceLock<regex::Regex> = OnceLock::new();
  let re = RE.get_or_init(|| regex::Regex::new(r#"encoding\s*=\s*(["'])[^"']*["']"#).unwrap());
  match re.captures(decl) {
    Some(c) => {
      let q = &c[1];
      re.replace(decl, format!("encoding={q}{enc}{q}").as_str()).into_owned()
    }
    None => match decl.rfind("?>") {
      Some(p) => {
        let head = decl[..p].trim_end();
        format!("{head} encoding=\"{enc}\"{}", &decl[p..])
      }
      None => decl.to_string(),
    },
  }
}

/// The source with edits applied: (start, end, replacement), on byte ranges of `src`. Insertions are empty
/// ranges. Edits must not overlap (an overlapping one is ignored).
pub fn apply(src: &str, mut edits: Vec<(usize, usize, String)>) -> String {
  edits.sort_by_key(|e| (e.0, e.1));
  let extra: usize = edits.iter().map(|e| e.2.len()).sum();
  let mut out = String::with_capacity(src.len() + extra);
  let mut pos = 0;
  for (a, b, s) in edits {
    if a < pos || b < a || b > src.len() {
      continue;
    }
    out.push_str(&src[pos..a]);
    out.push_str(&s);
    pos = b;
  }
  out.push_str(&src[pos..]);
  out
}

// ---------------------------------------------------------------------------------------------------------------
// Segmentation

/// How an element takes part in segmentation (decided by the format).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
  /// Holds runs of text and other blocks; entered.
  Block,
  /// Never entered, never part of a unit (head, script, FB2 binary…).
  Skip,
  /// Inline markup shown as a paired tag with this name ("i", "b", "a", "f"…). Without any text inside it is kept
  /// whole as "x"; with a block inside it counts as a block.
  Inline(&'static str),
  /// Kept whole and shown as an empty tag with this name ("br", "x"); its content is never translated.
  Empty(&'static str),
}

#[derive(Clone, Debug)]
enum Tag {
  /// Raw start tag and raw end tag (the end tag range is empty when the source has none).
  Pair((usize, usize), (usize, usize)),
  /// The whole raw element.
  Whole(usize, usize),
}

/// One unit: a run of inline content and the raw markup behind its tags.
#[derive(Clone, Debug)]
pub struct Piece {
  /// The byte range of `Doc::src` the unit replaces (outer white space excluded).
  pub start: usize,
  pub end: usize,
  /// Tagged text, white space collapsed.
  pub text: String,
  /// The element directly holding the run.
  pub container: usize,
  /// Tag number - 1 → raw markup.
  tags: Vec<Tag>,
  /// Comments and processing instructions inside the run, written after the translation.
  hidden: Vec<(usize, usize)>,
  /// Unknown entities the source used: written back as entities, not escaped.
  keep: Vec<String>,
}

impl Piece {
  /// The raw markup that replaces `start..end`: the translation (repaired first) with the original tags.
  pub fn render(&self, src: &str, translation: &str) -> String {
    let fixed = tagged::repair(&self.text, translation);
    let mut out = String::with_capacity(fixed.len() + 64);
    let get = |n: u32| n.checked_sub(1).and_then(|k| self.tags.get(k as usize));
    for t in tagged::tokenize(&fixed) {
      match t {
        Token::Text(s) => out.push_str(&escape_text(&decode_entities(&s, &mut Vec::new()), &self.keep)),
        Token::Open(_, n) => {
          if let Some(Tag::Pair(o, _)) = get(n) {
            out.push_str(&src[o.0..o.1]);
          }
        }
        Token::Close(_, n) => {
          if let Some(Tag::Pair(_, c)) = get(n) {
            out.push_str(&src[c.0..c.1]);
          }
        }
        Token::Empty(_, n) => {
          if let Some(Tag::Whole(a, b)) = get(n) {
            out.push_str(&src[*a..*b]);
          }
        }
      }
    }
    for &(a, b) in &self.hidden {
      out.push_str(&src[a..b]);
    }
    out
  }
}

/// The translation to write for a unit: none when missing or blank (a blank one would erase the paragraph).
pub fn translation(tr: &HashMap<u32, String>, id: u32) -> Option<&str> {
  tr.get(&id).map(String::as_str).filter(|t| !t.trim().is_empty())
}

/// Whether writing `translation` loses formatting of the source: its tags were broken and repair had to drop a pair.
pub fn loses_formatting(source: &str, translation: &str) -> bool {
  if tagged::check(source, translation).is_ok() {
    return false;
  }
  let kept: Vec<u32> = tagged::tokenize(&tagged::repair(source, translation))
    .iter()
    .filter_map(|t| if let Token::Open(_, n) = t { Some(*n) } else { None })
    .collect();
  tagged::tokenize(source).iter().any(|t| matches!(t, Token::Open(_, n) if !kept.contains(n)))
}

/// Russian warnings about units (by id) that lost formatting: the first few by number, the rest counted.
pub fn formatting_warnings(ids: &[u32]) -> Vec<String> {
  const SHOWN: usize = 10;
  let mut out: Vec<String> = ids.iter().take(SHOWN).map(|id| format!("В фрагменте {} потеряно выделение", id + 1)).collect();
  if ids.len() > SHOWN {
    let n = ids.len() - SHOWN;
    let word = if n % 10 == 1 && n % 100 != 11 { "фрагменте" } else { "фрагментах" };
    out.push(format!("Выделение потеряно ещё в {n} {word}"));
  }
  out
}

/// The units of a document in document order. `role` is asked once for every element.
pub fn segment(doc: &Doc, role: &dyn Fn(&Doc, usize) -> Role) -> Vec<Piece> {
  let n = doc.nodes.len();
  let mut roles = vec![Role::Block; n];
  for (i, node) in doc.nodes.iter().enumerate() {
    if node.kind == Kind::Element {
      roles[i] = role(doc, i);
    }
  }
  // Bottom-up (children come after their parent): does an element hold text, does it hold a block?
  let mut has_text = vec![false; n];
  let mut has_block = vec![false; n];
  for i in (1..n).rev() {
    let node = &doc.nodes[i];
    let p = node.parent;
    match node.kind {
      Kind::Text => {
        if !doc.raw(i).bytes().all(is_ws) {
          has_text[p] = true;
        }
      }
      Kind::CData => {
        if !cdata_inner(doc.raw(i)).bytes().all(is_ws) {
          has_text[p] = true;
        }
      }
      Kind::Element => match roles[i] {
        Role::Block | Role::Skip => has_block[p] = true,
        Role::Inline(_) => {
          has_text[p] |= has_text[i];
          has_block[p] |= has_block[i];
        }
        Role::Empty(_) => {}
      },
      _ => {}
    }
  }
  let mut seg = Segmenter { doc, roles, has_text, has_block, out: Vec::new() };
  seg.walk(0);
  seg.out
}

struct Segmenter<'a> {
  doc: &'a Doc,
  roles: Vec<Role>,
  has_text: Vec<bool>,
  has_block: Vec<bool>,
  out: Vec<Piece>,
}

struct Run {
  b: tagged::Builder,
  tags: Vec<Tag>,
  hidden: Vec<(usize, usize)>,
  keep: Vec<String>,
}

impl Segmenter<'_> {
  fn in_run(&self, i: usize) -> bool {
    match self.doc.nodes[i].kind {
      Kind::Text | Kind::CData | Kind::Comment | Kind::Pi | Kind::Stray => true,
      Kind::Element => match self.roles[i] {
        Role::Inline(_) => !self.has_block[i],
        Role::Empty(_) => true,
        Role::Block | Role::Skip => false,
      },
      Kind::Root | Kind::Decl | Kind::Doctype => false,
    }
  }

  fn walk(&mut self, el: usize) {
    let doc = self.doc;
    let children = &doc.nodes[el].children;
    let mut run_from: Option<usize> = None;
    for (k, &c) in children.iter().enumerate() {
      if self.in_run(c) {
        run_from.get_or_insert(k);
        continue;
      }
      if let Some(s) = run_from.take() {
        self.flush(el, &children[s..k]);
      }
      if doc.nodes[c].kind == Kind::Element && self.roles[c] != Role::Skip {
        self.walk(c);
      }
    }
    if let Some(s) = run_from {
      self.flush(el, &children[s..]);
    }
  }

  fn flush(&mut self, container: usize, run: &[usize]) {
    let doc = self.doc;
    let content = |i: usize| match doc.nodes[i].kind {
      Kind::Text => !doc.raw(i).bytes().all(is_ws),
      Kind::CData | Kind::Element => true,
      _ => false,
    };
    let mut run = run;
    let (a, b) = loop {
      let Some(a) = run.iter().position(|&i| content(i)) else { return };
      let b = run.iter().rposition(|&i| content(i)).unwrap_or(a);
      // One inline element around all the text (a TOC link, a wholly italic paragraph): its tags stay outside
      // the unit, so a model cannot lose them.
      let only = run[a];
      if a == b && matches!(self.roles[only], Role::Inline(_)) && self.has_text[only] && doc.nodes[only].kind == Kind::Element {
        run = &doc.nodes[only].children;
        continue;
      }
      break (a, b);
    };
    let (first, last) = (&doc.nodes[run[a]], &doc.nodes[run[b]]);
    let start = if first.kind == Kind::Text {
      first.start + doc.raw(run[a]).len() - doc.raw(run[a]).trim_start_matches(|c: char| c.is_ascii_whitespace()).len()
    } else {
      first.start
    };
    let end = if last.kind == Kind::Text {
      last.start + doc.raw(run[b]).trim_end_matches(|c: char| c.is_ascii_whitespace()).len()
    } else {
      last.end
    };
    let mut r = Run { b: tagged::Builder::new(), tags: Vec::new(), hidden: Vec::new(), keep: Vec::new() };
    for &i in &run[a..=b] {
      self.emit(i, start, end, &mut r);
    }
    let text = trim_edges(&tagged::collapse_space(&r.b.finish()));
    if !tagged::plain(&text).chars().any(char::is_alphabetic) {
      return;
    }
    self.out.push(Piece { start, end, text, container, tags: r.tags, hidden: r.hidden, keep: r.keep });
  }

  fn emit(&self, i: usize, from: usize, to: usize, r: &mut Run) {
    let doc = self.doc;
    let node = &doc.nodes[i];
    match node.kind {
      Kind::Text => {
        let s = &doc.src[node.start.max(from)..node.end.min(to)];
        let t = decode_entities(s, &mut r.keep).replace('\u{ad}', "");
        r.b.text(&t);
      }
      Kind::CData => r.b.text(&cdata_inner(doc.raw(i)).replace('\u{ad}', "")),
      Kind::Element => match self.roles[i] {
        Role::Inline(name) if self.has_text[i] => {
          let n = r.b.open(name);
          r.tags.push(Tag::Pair((node.start, node.open_end), (node.close_start, node.end)));
          for &c in &node.children {
            self.emit(c, 0, usize::MAX, r);
          }
          r.b.close(name, n);
        }
        Role::Inline(_) => {
          // No text inside (an anchor, a page marker): kept whole. White space inside still separates words.
          r.b.empty("x");
          r.tags.push(Tag::Whole(node.start, node.end));
          if (i + 1..doc.subtree_end(i)).any(|j| doc.nodes[j].kind == Kind::Text) {
            r.b.text(" ");
          }
        }
        Role::Empty(name) => {
          r.b.empty(name);
          r.tags.push(Tag::Whole(node.start, node.end));
        }
        Role::Block | Role::Skip => {
          r.b.empty("x");
          r.tags.push(Tag::Whole(node.start, node.end));
        }
      },
      _ => r.hidden.push((node.start, node.end)),
    }
  }
}

/// Spaces at the very start and end of the text (inside leading or trailing paired tags) removed.
fn trim_edges(s: &str) -> String {
  let mut toks = tagged::tokenize(s);
  for t in toks.iter_mut() {
    match t {
      Token::Text(x) => {
        let trimmed = x.trim_start_matches(' ');
        let done = !trimmed.is_empty();
        *x = trimmed.to_string();
        if done {
          break;
        }
      }
      Token::Open(..) => {}
      _ => break,
    }
  }
  for t in toks.iter_mut().rev() {
    match t {
      Token::Text(x) => {
        let trimmed = x.trim_end_matches(' ');
        let done = !trimmed.is_empty();
        *x = trimmed.to_string();
        if done {
          break;
        }
      }
      Token::Close(..) => {}
      _ => break,
    }
  }
  toks.retain(|t| !matches!(t, Token::Text(x) if x.is_empty()));
  tagged::render(&toks)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn html_role(doc: &Doc, i: usize) -> Role {
    match doc.local(i).to_ascii_lowercase().as_str() {
      "i" | "em" => Role::Inline("i"),
      "b" | "strong" => Role::Inline("b"),
      "a" => Role::Inline("a"),
      "span" => Role::Inline("f"),
      "sup" => Role::Inline("sup"),
      "br" => Role::Empty("br"),
      "img" | "code" => Role::Empty("x"),
      "head" | "script" | "style" | "pre" => Role::Skip,
      _ => Role::Block,
    }
  }

  fn units(src: &str) -> Vec<String> {
    let doc = Doc::parse_html(src.to_string());
    segment(&doc, &html_role).into_iter().map(|p| p.text).collect()
  }

  /// Writes every unit's translation and returns the new source.
  fn write(src: &str, tr: &dyn Fn(usize, &str) -> String) -> String {
    let doc = Doc::parse_html(src.to_string());
    let pieces = segment(&doc, &html_role);
    let edits = pieces.iter().enumerate().map(|(k, p)| (p.start, p.end, p.render(&doc.src, &tr(k, &p.text)))).collect();
    apply(&doc.src, edits)
  }

  #[test]
  fn untouched_tree_is_byte_exact() {
    let samples = [
      "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.1//EN\" \"x.dtd\">\n<html><body><p>A</p></body></html>\n",
      "<!DOCTYPE note [ <!ENTITY w \"wolf > fox\"> <!-- a ] > comment --> ]><note>&w;</note>",
      "<p class=\"a>b\" title='x\"<y'>t</p><br><img src=a.png>tail",
      "<div><p>one<p>two</div></span>stray<b>open",
      "text < 3 and a<b and </ x> and <> and <!-- unterminated",
      "<a><b><c></a>after<![CDATA[ <raw> ]]><?pi data?>",
      "<br></br><BR/><Img SRC='x'></Img><p>x</P>",
      "\u{feff}<?xml version='1.0'?><r a=\"1\"\n  b='2' c=d e/>",
      "<p attr=\"unterminated>text</p>",
      "<binary>QUJD\nREVG</binary><p>Ünïcødé — текст</p>",
      "",
      "<",
      "<a",
      "</",
    ];
    for s in samples {
      for doc in [Doc::parse(s.to_string()), Doc::parse_html(s.to_string())] {
        assert_eq!(doc.serialize(), s, "round trip of {s:?}");
        // Writing with no translations changes nothing either.
        let pieces = segment(&doc, &html_role);
        assert!(pieces.iter().all(|p| p.start <= p.end && p.end <= s.len()));
        assert_eq!(apply(&doc.src, Vec::new()), s);
      }
    }
  }

  #[test]
  fn void_elements_only_in_html() {
    let src = "<metadata><meta property=\"role\">ill</meta><br>x</metadata>";
    let xml = Doc::parse(src.to_string());
    let meta = xml.find(0, "meta").unwrap();
    assert_eq!(xml.inner(meta), "ill");
    let html = Doc::parse_html(src.to_string());
    let meta = html.find(0, "meta").unwrap();
    assert_eq!(html.nodes[meta].end, html.nodes[meta].open_end);
    assert_eq!(html.serialize(), src);
  }

  #[test]
  fn wrapping_inline_stays_outside_the_unit() {
    let src = "<ol><li> <a href=\"ch1.xhtml\"><span>Chapter One</span></a> </li><li><i>All italic</i> <!-- c --></li></ol>";
    assert_eq!(units(src), vec!["Chapter One", "All italic"]);
    let out = write(src, &|k, _| ["Глава первая", "Всё курсивом"][k].into());
    assert_eq!(
      out,
      "<ol><li> <a href=\"ch1.xhtml\"><span>Глава первая</span></a> </li><li><i>Всё курсивом</i> <!-- c --></li></ol>"
    );
  }

  #[test]
  fn generated_soup_round_trips() {
    let parts = [
      "<p>",
      "</p>",
      "<i>",
      "</i>",
      "text ",
      "<br/>",
      "<!-- c -->",
      "&amp;",
      "<",
      ">",
      "\"",
      "<a href='x>y'>",
      "</a>",
      "<![CDATA[x]]>",
      "</div>",
      "<div class=\"q\">",
      "\n",
      "<img>",
      "&unknown;",
      "ü",
    ];
    let mut seed: u64 = 12345;
    for _ in 0..300 {
      let mut s = String::new();
      for _ in 0..40 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        s.push_str(parts[(seed >> 33) as usize % parts.len()]);
      }
      assert_eq!(Doc::parse(s.clone()).serialize(), s);
      assert_eq!(Doc::parse_html(s.clone()).serialize(), s);
      // Every unit's range is inside the text and translating every unit keeps the rest intact.
      let out = write(&s, &|_, t| t.to_string());
      let again = Doc::parse_html(out.clone());
      assert_eq!(again.serialize(), out);
    }
  }

  #[test]
  fn tree_shape() {
    let doc = Doc::parse("<div><p>one<p>two</div><x></y>".to_string());
    let div = doc.find(0, "div").unwrap();
    let ps = doc.find_all(0, "p");
    assert_eq!(ps.len(), 2);
    assert_eq!(doc.nodes[ps[0]].parent, div);
    assert_eq!(doc.nodes[ps[1]].parent, div, "a new <p> closes the open one");
    let x = doc.find(0, "x").unwrap();
    assert_eq!(doc.nodes[doc.nodes[x].children[0]].kind, Kind::Stray);
    let doc = Doc::parse_html("<p title=\"a > b\">x<br>y</p>".to_string());
    let p = doc.find(0, "p").unwrap();
    assert_eq!(doc.attr(p, "title").as_deref(), Some("a > b"));
    assert_eq!(doc.nodes[p].children.len(), 3, "br is a leaf");
  }

  #[test]
  fn inline_markup_becomes_tags() {
    let u = units(
      "<html><head><title>T</title></head><body>\n<p>  He <i>said</i> <b>hello</b><a href=\"#n1\"><sup>1</sup></a>.<br/>\n  Next <img src=\"a.png\"/> line  </p>\n</body></html>",
    );
    assert_eq!(u, vec!["He <i1>said</i1> <b2>hello</b2><a3><sup4>1</sup4></a3>.<br5/> Next <x6/> line"]);
  }

  #[test]
  fn empty_inline_elements_are_kept_whole() {
    let u = units("<p><a id=\"p5\"></a>Word<span class=\"pb\"> </span>word <span title=\"7\"/>end</p>");
    assert_eq!(u, vec!["<x1/>Word<x2/> word <x3/>end"]);
  }

  #[test]
  fn nested_blocks_and_mixed_content() {
    let u = units(
      "<body><blockquote><p>Quoted words</p></blockquote><ul><li><p>Item one</p></li><li>Item two</li></ul>\
       <div>Loose text <p>inner para</p> tail text</div><p>12</p><p>* * *</p><span>Span <p>with block</p></span></body>",
    );
    assert_eq!(u, vec!["Quoted words", "Item one", "Item two", "Loose text", "inner para", "tail text", "Span", "with block"]);
  }

  #[test]
  fn entities_and_soft_hyphens() {
    let u = units("<p>Fish &amp; chips&nbsp;&mdash; &#8220;good&#x201D; &lt;ok&gt; &custom; trans\u{ad}lation &shy;x</p>");
    assert_eq!(u, vec!["Fish & chips\u{a0}— \u{201c}good\u{201d} &lt;ok&gt; &custom; translation x"]);
  }

  #[test]
  fn writing_puts_translations_and_original_tags() {
    let src = "<body><p class=\"c\">\n  He <i class=\"e\">said</i><!-- n -->, <a href=\"#n1\">1</a>  </p><p>Keep me</p></body>";
    let out =
      write(src, &|k, _| if k == 0 { "Он <i1>сказал</i1>, <a2>1</a2> & <тег>".into() } else { "Оставь".into() });
    assert_eq!(
      out,
      "<body><p class=\"c\">\n  Он <i class=\"e\">сказал</i>, <a href=\"#n1\">1</a> &amp; &lt;тег&gt;<!-- n -->  </p><p>Оставь</p></body>"
    );
    // Unknown entities of the source survive, known ones from the model become characters.
    let out = write("<p>A &custom; b</p>", &|_, _| "А &custom; б &mdash; &amp; &zzz;".into());
    assert_eq!(out, "<p>А &custom; б — &amp; &amp;zzz;</p>");
  }

  #[test]
  fn broken_translation_tags_are_repaired() {
    let src = "<p>A <i>b</i> c<a href=\"#1\">1</a><img src=\"x\"/></p>";
    let out = write(src, &|_, _| "А <i1>б в</b7> </i1></i1>".into());
    let doc = Doc::parse(out.clone());
    assert_eq!(doc.serialize(), out);
    assert_eq!(out, "<p>А <i>б в </i><a href=\"#1\">1</a><img src=\"x\"/></p>");
  }

  #[test]
  fn set_attr_edits_minimally() {
    assert_eq!(set_attr("<html xmlns=\"x\" lang='en'>", "lang", "ru"), "<html xmlns=\"x\" lang='ru'>");
    assert_eq!(set_attr("<html xmlns=\"x\">", "xml:lang", "ru"), "<html xmlns=\"x\" xml:lang=\"ru\">");
    assert_eq!(set_attr("<html/>", "lang", "ru"), "<html lang=\"ru\"/>");
    assert_eq!(set_attr("<html lang=en >", "lang", "ru"), "<html lang=\"ru\" >");
    assert_eq!(
      set_decl_encoding("<?xml version=\"1.0\" encoding='windows-1251'?>", "utf-8"),
      "<?xml version=\"1.0\" encoding='utf-8'?>"
    );
    assert_eq!(set_decl_encoding("<?xml version=\"1.0\"?>", "utf-8"), "<?xml version=\"1.0\" encoding=\"utf-8\"?>");
  }

  #[test]
  fn decoding_by_declaration_and_bom() {
    let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode("<?xml version=\"1.0\" encoding=\"windows-1251\"?><p>Привет</p>");
    let d = decode(&bytes);
    assert!(d.text.contains("Привет") && d.encoding == encoding_rs::WINDOWS_1251 && d.redeclare());
    let mut utf16 = vec![0xFF, 0xFE];
    for u in "<p>Hi</p>".encode_utf16() {
      utf16.extend_from_slice(&u.to_le_bytes());
    }
    let d = decode(&utf16);
    assert!(d.text == "<p>Hi</p>" && d.redeclare());
    let d = decode(b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"UTF-8\"?><p>x</p>");
    assert!(d.bom && !d.redeclare());
    assert_eq!(encode(&d.text, &d), b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"UTF-8\"?><p>x</p>");
    // A stale declaration: the bytes are UTF-8 Cyrillic, not windows-1251.
    let d = decode("<?xml version=\"1.0\" encoding=\"windows-1251\"?><p>Привет</p>".as_bytes());
    assert!(d.text.contains("Привет") && d.encoding == encoding_rs::UTF_8 && d.redeclare());
    // HTML meta charset counts too.
    let d = decode(b"<html><head><meta charset=\"iso-8859-1\"/></head><body>caf\xE9</body></html>");
    assert!(d.text.contains("café") && d.redeclare());
  }
}

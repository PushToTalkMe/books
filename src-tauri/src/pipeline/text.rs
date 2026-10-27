//! Text helpers of the pipeline: the "[[N]]" block format exchanged with the model, lenient JSON from model
//! answers, chunking, finding glossary names in text.

use crate::book::{Unit, UnitKind, tagged};
use crate::llm::estimate_tokens;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// "[[1]]\ntext\n\n[[2]]\ntext"
pub fn render_blocks<'a>(items: impl IntoIterator<Item = (usize, &'a str)>) -> String {
  let mut s = String::new();
  for (n, text) in items {
    if !s.is_empty() {
      s.push_str("\n\n");
    }
    s.push_str(&format!("[[{n}]]\n{text}"));
  }
  s
}

fn marker_re() -> &'static Regex {
  static RE: OnceLock<Regex> = OnceLock::new();
  // "[[3]]", "**[[3]]**", "[[3]]:" — models decorate the markers now and then.
  RE.get_or_init(|| Regex::new(r"^\s*[*#>]*\s*\[\[\s*(\d+)\s*\]\]\s*[*:]*\s*(.*)$").unwrap())
}

fn label_re() -> &'static Regex {
  static RE: OnceLock<Regex> = OnceLock::new();
  // An echoed label in front of the text: "Translation:", "Перевод:", "Corrected translation:".
  RE.get_or_init(|| {
    Regex::new(r"(?i)^\s*(?:\*\*)?(?:corrected |polished |final |new |исправленный |отредактированный |новый )?(?:translation|перевод)(?:\*\*)?\s*:\s*")
      .unwrap()
  })
}

/// The blocks of an answer by number. Lines of one block are joined with spaces (units are single paragraphs).
pub fn parse_blocks(answer: &str) -> BTreeMap<usize, String> {
  let mut out: BTreeMap<usize, String> = BTreeMap::new();
  let mut current: Option<(usize, Vec<String>)> = None;
  let finish = |cur: Option<(usize, Vec<String>)>, out: &mut BTreeMap<usize, String>| {
    if let Some((n, lines)) = cur {
      let text = tagged::collapse_space(lines.join(" ").trim());
      let text = label_re().replace(&text, "").trim().to_string();
      // The first occurrence wins: a model repeating a block at the end is ignored.
      out.entry(n).or_insert(text);
    }
  };
  for line in answer.lines() {
    if let Some(c) = marker_re().captures(line) {
      finish(current.take(), &mut out);
      let n: usize = c[1].parse().unwrap_or(0);
      let rest = c[2].trim().to_string();
      current = Some((n, if rest.is_empty() { Vec::new() } else { vec![rest] }));
    } else if let Some((_, lines)) = current.as_mut() {
      let l = line.trim();
      if !l.is_empty() && !l.starts_with("```") {
        lines.push(l.to_string());
      }
    }
  }
  finish(current.take(), &mut out);
  out
}

/// The blocks of a prompt with their lines kept (the fake model server of the tests reads its requests so).
#[cfg(test)]
pub fn parse_blocks_raw(text: &str) -> Vec<(usize, String)> {
  let mut out: Vec<(usize, String)> = Vec::new();
  for line in text.lines() {
    if let Some(c) = marker_re().captures(line) {
      out.push((c[1].parse().unwrap_or(0), c[2].to_string()));
    } else if let Some((_, body)) = out.last_mut() {
      body.push('\n');
      body.push_str(line);
    }
  }
  out
}

/// The JSON object in a model's answer: code fences, chatter around it and trailing commas are forgiven.
pub fn parse_json(answer: &str) -> Option<Value> {
  let s = answer.trim();
  let start = s.find('{')?;
  let end = s.rfind('}')?;
  if end <= start {
    return None;
  }
  let body = &s[start..=end];
  if let Ok(v) = serde_json::from_str::<Value>(body) {
    return Some(v);
  }
  static TRAILING: OnceLock<Regex> = OnceLock::new();
  let re = TRAILING.get_or_init(|| Regex::new(r",\s*([}\]])").unwrap());
  let fixed = re.replace_all(body, "$1");
  serde_json::from_str::<Value>(&fixed).ok()
}

pub fn json_str(v: &Value, key: &str) -> String {
  v.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// Consecutive units grouped into requests of about `max_tokens` source tokens. A heading never ends a
/// chunk: it goes with the text it heads.
pub fn chunks(units: &[&Unit], max_tokens: u32) -> Vec<Vec<u32>> {
  let mut out: Vec<Vec<u32>> = Vec::new();
  let mut cur: Vec<u32> = Vec::new();
  let mut cur_kinds: Vec<UnitKind> = Vec::new();
  let mut size = 0u32;
  for u in units {
    let t = estimate_tokens(&u.text);
    if !cur.is_empty() && size + t > max_tokens {
      let mut carry: Vec<u32> = Vec::new();
      while cur.len() > 1 && cur_kinds.last() == Some(&UnitKind::Heading) {
        carry.insert(0, cur.pop().unwrap());
        cur_kinds.pop();
      }
      out.push(std::mem::take(&mut cur));
      cur_kinds.clear();
      size = 0;
      for id in carry {
        cur.push(id);
        cur_kinds.push(UnitKind::Heading);
        size += 20;
      }
    }
    cur.push(u.id);
    cur_kinds.push(u.kind);
    size += t;
  }
  if !cur.is_empty() {
    out.push(cur);
  }
  out
}

fn is_word_char(c: char) -> bool {
  c.is_alphanumeric() || c == '_' || c == '\''
}

/// Whether `needle` occurs in `hay` as a whole word (or words).
pub fn contains_word(hay: &str, needle: &str) -> bool {
  count_word(hay, needle, 1) > 0
}

/// Occurrences of `needle` as a whole word, counting up to `limit`.
pub fn count_word(hay: &str, needle: &str, limit: usize) -> usize {
  let needle = needle.trim();
  if needle.is_empty() {
    return 0;
  }
  let mut n = 0;
  for (i, _) in hay.match_indices(needle) {
    let before = hay[..i].chars().next_back();
    let after = hay[i + needle.len()..].chars().next();
    if before.is_none_or(|c| !is_word_char(c)) && after.is_none_or(|c| !is_word_char(c)) {
      n += 1;
      if n >= limit {
        break;
      }
    }
  }
  n
}

/// Whether a translation uses a rendering, allowing for inflection: every word of the rendering appears as a
/// word starting with its stem (the word without a final vowel) plus an ending of up to three letters
/// ("Лондон" matches "Лондоне", "Анна" matches "Анны", "Маргарет" does not match "Маргарита").
pub fn uses_rendering(translation: &str, rendering: &str) -> bool {
  let words: Vec<String> =
    translation.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '\'')).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
  rendering.split_whitespace().all(|word| {
    let w: String = word.chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '\'').collect::<String>().to_lowercase();
    if w.is_empty() {
      return true;
    }
    let vowel = |c: char| "аеёиоуыэюяйьaeiouy".contains(c);
    let mut stem: Vec<char> = w.chars().collect();
    while stem.len() > 3 && stem.last().is_some_and(|&c| vowel(c)) {
      stem.pop();
    }
    let stem: String = stem.into_iter().collect();
    let stem_len = stem.chars().count();
    words.iter().any(|t| t.starts_with(&stem) && t.chars().count() <= stem_len + 3)
  })
}

/// Plain text of a unit for context sections (tags would only distract there).
pub fn plain(text: &str) -> String {
  tagged::plain(text).trim().to_string()
}

/// Cuts text to about `tokens`, at a sentence or word boundary.
pub fn cut(text: &str, tokens: u32) -> String {
  if estimate_tokens(text) <= tokens {
    return text.to_string();
  }
  let mut out = String::new();
  for sentence in text.split_inclusive(['.', '!', '?', '…', '\n']) {
    if estimate_tokens(&out) + estimate_tokens(sentence) > tokens {
      break;
    }
    out.push_str(sentence);
  }
  if out.is_empty() {
    for word in text.split_inclusive(' ') {
      if estimate_tokens(&out) + estimate_tokens(word) > tokens {
        break;
      }
      out.push_str(word);
    }
  }
  out.trim_end().to_string() + " …"
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn blocks_round_trip_and_tolerance() {
    let s = render_blocks([(1, "Один"), (2, "Два")]);
    assert_eq!(s, "[[1]]\nОдин\n\n[[2]]\nДва");
    let answer = "Вот перевод:\n**[[1]]**\nПервая\nстрока\n[[2]]: Перевод: Вторая\n\n[[2]]\nповтор\n```";
    let b = parse_blocks(answer);
    assert_eq!(b[&1], "Первая строка");
    assert_eq!(b[&2], "Вторая");
  }

  #[test]
  fn json_is_found() {
    let v = parse_json("Sure!\n```json\n{\"issues\": [{\"id\": 1,},]}\n```").unwrap();
    assert_eq!(v["issues"][0]["id"], 1);
    assert!(parse_json("no json").is_none());
  }

  #[test]
  fn words_and_renderings() {
    assert!(contains_word("Mr. Hale said", "Hale"));
    assert!(!contains_word("Halestorm", "Hale"));
    assert_eq!(count_word("Ann, Ann and Anna", "Ann", 10), 2);
    assert!(uses_rendering("Они приехали в Лондоне вечером", "Лондон"));
    assert!(uses_rendering("Маргарет Хейл кивнула", "Маргарет Хейл"));
    assert!(!uses_rendering("Маргарита кивнула", "Маргарет"));
  }

  #[test]
  fn headings_go_with_their_text() {
    let mk = |id: u32, kind: UnitKind, words: usize| Unit { id, chapter: 0, kind, text: "word ".repeat(words) };
    let units = [mk(0, UnitKind::Paragraph, 300), mk(1, UnitKind::Heading, 3), mk(2, UnitKind::Paragraph, 300)];
    let refs: Vec<&Unit> = units.iter().collect();
    let c = chunks(&refs, 450);
    assert_eq!(c, vec![vec![0], vec![1, 2]]);
  }
}

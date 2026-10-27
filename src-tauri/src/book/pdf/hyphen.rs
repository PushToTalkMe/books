//! Where a word may be broken at a line end. Cyrillic words follow the usual syllable rules (a break between
//! vowels, before a single consonant, inside a consonant cluster; never before й, ь, ъ; at least two letters on
//! each side). Any word may also break after a hyphen it already has. Other scripts are not hyphenated.

fn vowel(c: char) -> bool {
  "аеёиоуыэюяіїєў".contains(c)
}

fn sticky(c: char) -> bool {
  "йьъ".contains(c)
}

fn cyrillic(c: char) -> bool {
  ('\u{0400}'..='\u{04FF}').contains(&c)
}

/// Break points as char indices `k` (the break goes before char `k`) and whether a hyphen must be added there.
pub fn points(word: &str) -> Vec<(usize, bool)> {
  let chars: Vec<char> = word.chars().collect();
  let mut out = Vec::new();
  for k in 2..chars.len().saturating_sub(1) {
    if chars[k - 1] == '-' && chars[k - 2].is_alphabetic() && chars[k].is_alphabetic() {
      out.push((k, false));
    }
  }
  // The letter core: "«словами»," → "словами".
  let Some(start) = chars.iter().position(|c| c.is_alphabetic()) else { return out };
  let mut end = start;
  while end < chars.len() && (chars[end].is_alphabetic() || chars[end] == '\u{301}') {
    end += 1;
  }
  let core: Vec<char> = chars[start..end].iter().flat_map(|c| c.to_lowercase()).collect();
  if core.len() != end - start || core.len() < 4 || !core.iter().all(|&c| cyrillic(c) || c == '\u{301}') {
    out.sort();
    return out;
  }
  if chars[start..end].iter().filter(|c| c.is_uppercase()).count() >= 2 {
    out.sort();
    return out; // abbreviations
  }
  let vowels: Vec<usize> = (0..core.len()).filter(|&i| vowel(core[i])).collect();
  for w in vowels.windows(2) {
    let (i, j) = (w[0], w[1]);
    let mut k = match j - i - 1 {
      0 => j,
      1 => i + 1,
      _ => i + 2,
    };
    while k < j && sticky(core[k]) {
      k += 1;
    }
    if k >= 2 && core.len() - k >= 2 && !sticky(core[k]) && core[k] != '\u{301}' {
      out.push((start + k, true));
    }
  }
  out.sort();
  out.dedup_by_key(|p| p.0);
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  fn show(w: &str) -> String {
    let pts = points(w);
    let mut s = String::new();
    for (i, c) in w.chars().enumerate() {
      if pts.iter().any(|p| p.0 == i && p.1) {
        s.push('|');
      }
      s.push(c);
    }
    s
  }

  #[test]
  fn russian_syllables() {
    assert_eq!(show("перевод"), "пе|ре|вод");
    assert_eq!(show("война"), "вой|на");
    assert_eq!(show("большой"), "боль|шой");
    assert_eq!(show("сестра"), "сес|тра");
    assert_eq!(show("оно"), "оно");
    assert_eq!(show("«словами»,"), "«сло|ва|ми»,");
    assert_eq!(show("translation"), "translation");
    assert!(points("черно-белый").contains(&(6, false)));
  }
}

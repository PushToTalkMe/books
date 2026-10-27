//! Automatic checks of a unit's translation, no model involved. They catch what models get wrong in
//! practice: an empty or chatty answer, lost tags, text left in the source language, a translation much shorter
//! (something skipped) or much longer (something added) than the original, a loop, missing numbers.

use super::text::plain;
use crate::book::lang::{self, Script};
use crate::book::tagged;
use crate::project::{Issue, Severity};
use regex::Regex;
use std::sync::OnceLock;

fn issue(kind: &str, severity: Severity, text: impl Into<String>) -> Issue {
  Issue { kind: kind.into(), severity, text: text.into(), stage: "check".into(), fixed: false }
}

/// How much longer a translation usually is than its source, in characters.
fn expected_ratio(src: &str, tgt: &str) -> Option<f64> {
  let (s, t) = (lang::normalize(src), lang::normalize(tgt));
  let cjk = |c: &str| matches!(c, "zh" | "ja" | "ko");
  if cjk(&s) || cjk(&t) {
    return None; // characters don't compare across these scripts
  }
  let verbose = |c: &str| match c {
    "en" => 1.0,
    "ru" | "uk" | "be" | "bg" | "sr" => 1.1,
    "de" | "nl" => 1.15,
    "fr" | "es" | "it" | "pt" | "ro" => 1.15,
    "pl" | "cs" | "sk" => 1.08,
    "fi" | "hu" | "et" => 1.08,
    _ => 1.05,
  };
  Some(verbose(&t) / verbose(&s))
}

fn chatter_re() -> &'static Regex {
  static RE: OnceLock<Regex> = OnceLock::new();
  RE.get_or_init(|| {
    Regex::new(
      r"(?i)^\s*(here is|here's|sure[,!]|certainly|of course[,!]|translation\s*:|translated text|вот перевод|перевод\s*:|конечно[,!]|примечание переводчика|note:)",
    )
    .unwrap()
  })
}

fn digits_re() -> &'static Regex {
  static RE: OnceLock<Regex> = OnceLock::new();
  RE.get_or_init(|| Regex::new(r"\d{2,}").unwrap())
}

/// Words written in the source script while the target uses another one.
fn foreign_words(text: &str, script: Script, allowed: &[String]) -> (usize, usize, usize) {
  let words: Vec<&str> = text.split(|c: char| !(c.is_alphabetic() || c == '\'' || c == '-')).filter(|w| w.chars().any(char::is_alphabetic)).collect();
  let mut foreign = 0;
  let mut run = 0;
  let mut longest = 0;
  for w in &words {
    let letters: Vec<Script> = w.chars().filter_map(lang::script_of).collect();
    let in_source = letters.iter().filter(|s| **s == script).count() * 2 > letters.len();
    let ok = allowed.iter().any(|a| a.split_whitespace().any(|x| x.eq_ignore_ascii_case(w)));
    if in_source && !ok {
      foreign += 1;
      run += 1;
      longest = longest.max(run);
    } else {
      run = 0;
    }
  }
  (foreign, words.len(), longest)
}

/// How many times the most repeated sentence (20 characters or more) occurs.
fn max_repeat(text: &str) -> usize {
  let sentences: Vec<&str> = text.split_inclusive(['.', '!', '?', '…']).map(str::trim).filter(|s| s.chars().count() >= 20).collect();
  sentences.iter().map(|s| sentences.iter().filter(|x| *x == s).count()).max().unwrap_or(0)
}

/// Problems of one translated unit. `keep` — words that may legitimately stay as in the original
/// (glossary entries rendered unchanged: brand names, Latin terms…).
pub fn check(source: &str, translation: &str, src_lang: &str, tgt_lang: &str, keep: &[String]) -> Vec<Issue> {
  let mut out = Vec::new();
  let src = plain(source);
  let tr = plain(translation);
  let src_has_letters = src.chars().any(char::is_alphabetic);
  if tr.trim().is_empty() {
    if src_has_letters {
      out.push(issue("empty", Severity::Critical, "Перевод пустой"));
    }
    return out;
  }
  if let Err(e) = tagged::check(source, translation) {
    out.push(issue("tags", Severity::Major, format!("Разметка повреждена: {e}")));
  }
  if chatter_re().is_match(&tr) && !chatter_re().is_match(&src) {
    out.push(issue("format", Severity::Major, "В переводе лишние слова модели («Вот перевод…»)"));
  }
  if tr.contains("[[") || tr.contains("```") {
    out.push(issue("format", Severity::Major, "В переводе остались служебные пометки"));
  }

  let src_words = src.split_whitespace().count();
  let src_script = lang::main_script(&src);
  let tgt_script = lang::script_of_language(tgt_lang);
  if src_words >= 3 && src.trim() == tr.trim() {
    out.push(issue("untranslated", Severity::Critical, "Фрагмент не переведён"));
  } else if let Some(script) = src_script.filter(|s| *s != tgt_script) {
    let (foreign, total, longest) = foreign_words(&tr, script, keep);
    if total >= 3 && foreign * 100 > total * 35 {
      out.push(issue("untranslated", Severity::Critical, "Большая часть фрагмента осталась на языке оригинала"));
    } else if longest >= 4 {
      out.push(issue("untranslated", Severity::Major, "Часть фрагмента осталась непереведённой"));
    }
  }

  if let Some(expected) = expected_ratio(src_lang, tgt_lang) {
    let (s, t) = (src.chars().count() as f64, tr.chars().count() as f64);
    let ratio = t / s.max(1.0) / expected;
    if s >= 80.0 {
      if ratio < 0.55 {
        out.push(issue("omission", Severity::Major, "Перевод заметно короче оригинала — возможен пропуск"));
      } else if ratio > 1.9 {
        out.push(issue("addition", Severity::Major, "Перевод заметно длиннее оригинала — возможны добавления"));
      }
    } else if s >= 25.0 && (ratio < 0.3 || ratio > 3.5) {
      out.push(issue("length", Severity::Minor, "Длина перевода сильно отличается от оригинала"));
    }
  }

  // The same sentence three times over is a loop, unless the author repeats it just as often.
  let repeats = max_repeat(&tr);
  if repeats >= 3 && repeats > max_repeat(&src) {
    out.push(issue("repetition", Severity::Major, "Одна и та же фраза повторяется несколько раз"));
  }

  let missing: Vec<&str> = digits_re().find_iter(&src).map(|m| m.as_str()).filter(|d| !tr.contains(d)).collect();
  if !missing.is_empty() && expected_ratio(src_lang, tgt_lang).is_some() {
    out.push(issue("numbers", Severity::Minor, format!("Числа из оригинала не найдены в переводе: {}", missing.join(", "))));
  }
  out
}

/// Whether any of the issues means the translation must not be used as it is.
pub fn blocking(issues: &[Issue]) -> bool {
  issues.iter().any(|i| i.severity == Severity::Critical || matches!(i.kind.as_str(), "tags" | "format" | "repetition"))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn good_translation_passes() {
    let src = "He opened the <i1>old</i1> door and stepped into the cold morning air of 1912.";
    let tr = "Он открыл <i1>старую</i1> дверь и шагнул в холодный утренний воздух 1912 года.";
    assert!(check(src, tr, "en", "ru", &[]).is_empty(), "{:?}", check(src, tr, "en", "ru", &[]));
  }

  #[test]
  fn problems_are_found() {
    let src = "He opened the old door and stepped into the cold morning air, thinking about the long road ahead of him and the letter.";
    let untouched = check(src, src, "en", "ru", &[]);
    assert!(untouched.iter().any(|i| i.kind == "untranslated" && i.severity == Severity::Critical));
    let half = check(src, "Он открыл старую дверь and stepped into the cold morning air", "en", "ru", &[]);
    assert!(half.iter().any(|i| i.kind == "untranslated"));
    let short = check(src, "Он открыл дверь.", "en", "ru", &[]);
    assert!(short.iter().any(|i| i.kind == "omission"));
    let chatty = check(src, "Вот перевод: Он открыл старую дверь и шагнул в холодный утренний воздух, думая о долгой дороге и письме.", "en", "ru", &[]);
    assert!(chatty.iter().any(|i| i.kind == "format"));
    assert!(blocking(&untouched));
  }

  #[test]
  fn repetition_the_author_wrote_is_fine() {
    let src = "Off we go to the market today! Off we go to the market today! Off we go to the market today!";
    let tr = "Мы идём на рынок сегодня утром! Мы идём на рынок сегодня утром! Мы идём на рынок сегодня утром!";
    assert!(!check(src, tr, "en", "ru", &[]).iter().any(|i| i.kind == "repetition"));
    let looped = "Мы идём на рынок сегодня утром! Мы идём на рынок сегодня утром! Мы идём на рынок сегодня утром!";
    let once = "We are going to the market this morning, she said, and we will be back soon enough.";
    assert!(check(once, looped, "en", "ru", &[]).iter().any(|i| i.kind == "repetition"));
  }

  #[test]
  fn brand_names_may_stay() {
    let src = "She bought a new iPhone at the Apple Store yesterday afternoon.";
    let tr = "Вчера днём она купила новый iPhone в Apple Store.";
    let keep = vec!["iPhone".to_string(), "Apple Store".to_string()];
    assert!(check(src, tr, "en", "ru", &keep).is_empty());
  }
}

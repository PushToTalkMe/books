//! Prompts. Instructions are in English (models follow English instructions best, whatever languages they
//! translate between); the book's own text, summaries and the style guide are in their languages.
//! Every request carries what a human translator keeps in mind: what the book is, its style, the names and
//! terms already decided, what happened just before and how it was put.

use super::text::{cut, render_blocks};
use crate::book::lang;
use crate::llm::estimate_tokens;
use crate::project::{Bible, EntryKind, GlossaryEntry};

/// What every prompt about this book needs to know.
pub struct BookInfo {
  pub title: String,
  pub authors: Vec<String>,
  pub src: String,
  pub tgt: String,
  pub notes: String,
}

impl BookInfo {
  fn src_name(&self) -> String {
    lang::name(&self.src)
  }

  fn tgt_name(&self) -> String {
    lang::name(&self.tgt)
  }

  fn book(&self) -> String {
    if self.authors.is_empty() {
      format!("\"{}\"", self.title)
    } else {
      format!("\"{}\" by {}", self.title, self.authors.join(", "))
    }
  }
}

fn gender_word(g: &Option<String>) -> Option<&'static str> {
  match g.as_deref() {
    Some("m") => Some("male"),
    Some("f") => Some("female"),
    Some("n") => Some("neuter"),
    Some("pl") => Some("plural"),
    _ => None,
  }
}

fn kind_word(k: EntryKind) -> &'static str {
  match k {
    EntryKind::Character => "character",
    EntryKind::Place => "place",
    EntryKind::Organization => "organisation",
    EntryKind::Term => "term",
    EntryKind::Other => "other",
  }
}

/// One glossary line for a translator: "- Margaret Hale (also: Meg, Miss Hale) → Маргарет Хейл; female; …"
pub fn glossary_line(e: &GlossaryEntry) -> String {
  let mut s = format!("- {}", e.source);
  if !e.aliases.is_empty() {
    s.push_str(&format!(" (also: {})", e.aliases.join(", ")));
  }
  if !e.target.is_empty() {
    s.push_str(&format!(" → {}", e.target));
  }
  let mut extra: Vec<String> = Vec::new();
  if e.kind != EntryKind::Character {
    extra.push(kind_word(e.kind).into());
  }
  if let Some(g) = gender_word(&e.gender) {
    extra.push(g.into());
  }
  if !e.note.trim().is_empty() {
    extra.push(e.note.trim().into());
  }
  if !extra.is_empty() {
    s.push_str("; ");
    s.push_str(&extra.join("; "));
  }
  s
}

/// Sections of a prompt in order of importance; the less important ones are shortened or dropped to fit.
pub struct Sections {
  parts: Vec<(u8, String, String)>,
}

impl Sections {
  pub fn new() -> Self {
    Self { parts: Vec::new() }
  }

  /// `priority`: 0 — must stay whole; higher — dropped earlier.
  pub fn add(&mut self, priority: u8, title: &str, body: impl Into<String>) {
    let body = body.into();
    if !body.trim().is_empty() {
      self.parts.push((priority, title.to_string(), body.trim().to_string()));
    }
  }

  /// Joins the sections, keeping the total within `budget` tokens.
  pub fn render(mut self, budget: u32) -> String {
    let size = |p: &[(u8, String, String)]| p.iter().map(|(_, t, b)| estimate_tokens(t) + estimate_tokens(b) + 4).sum::<u32>();
    while size(&self.parts) > budget {
      // The least important section is first halved, then dropped.
      let Some((idx, _)) = self.parts.iter().enumerate().filter(|(_, p)| p.0 > 0).max_by_key(|(i, p)| (p.0, *i)) else { break };
      let tokens = estimate_tokens(&self.parts[idx].2);
      if tokens > 120 {
        self.parts[idx].2 = cut(&self.parts[idx].2, tokens / 2);
      } else {
        self.parts.remove(idx);
      }
    }
    self.parts.iter().map(|(_, t, b)| format!("# {t}\n{b}")).collect::<Vec<_>>().join("\n\n")
  }
}

// ---------------------------------------------------------------- translation

pub fn translator_system(b: &BookInfo) -> String {
  let (src, tgt) = (b.src_name(), b.tgt_name());
  let mut rules: Vec<String> = vec![
    format!(
      "Translate meaning, intent and effect, not words. Rebuild every sentence the way a gifted {tgt} writer would put it; avoid calques, literal idioms and the original's word order. Idioms, proverbs, wordplay and cultural references get natural {tgt} equivalents with the same effect."
    ),
    "Keep the author's voice: the rhythm and length of sentences, the register (literary, colloquial, archaic, slang, rude), the narrator's tone and each character's manner of speech. Do not make the text more formal, more polite or more ornate than it is.".into(),
    format!(
      "Names and terms: use the glossary renderings exactly, inflecting them as {tgt} grammar requires. Render any new name by the standard conventions of {tgt} and keep it the same everywhere."
    ),
  ];
  if lang::has_gendered_past(&b.tgt) {
    rules.push(format!(
      "In {tgt} verbs, adjectives and participles agree in gender and number: use the genders given in the glossary and the style guide, work out who is speaking or acting from the context, and keep the narrator's gender consistent."
    ));
  }
  if lang::has_tv_distinction(&b.tgt) {
    rules.push(format!(
      "{tgt} distinguishes a familiar and a polite \"you\": choose by the characters' relationship and the situation, as the style guide says, and keep the choice consistent for each pair of characters until the story changes it."
    ));
  }
  rules.push("Continue the previous text naturally: same voice, same terms, same forms of address; the context sections tell what has happened.".into());
  rules.push(format!("Typography: {}", lang::typography(&b.tgt)));
  rules.push(
    "Formatting tags such as <i1>…</i1>, <b2>…</b2>, <a3>…</a3>, <sup4>…</sup4>, <f5>…</f5>, <br6/>, <x7/> must be kept: put each pair around the words that correspond in your translation, keep every tag of a block exactly once, never add tags of your own. &lt; and &gt; stand for the characters < and >."
      .into(),
  );
  rules.push(
    "Translate everything in every block: headings, epigraphs, letters, notes, signs, songs and poems (verse stays verse; keep rhyme and meter where you can without betraying the meaning). Leave in the original language only what the author deliberately wrote in a foreign language."
      .into(),
  );
  rules.push(
    "Answer format: for every input block [[N]] write a line [[N]] followed by its translation, in the same order, one translation per block, nothing else: no comments, notes, explanations, headings or quotation marks around the text."
      .into(),
  );
  let numbered: Vec<String> = rules.iter().enumerate().map(|(i, r)| format!("{}. {r}", i + 1)).collect();
  format!(
    "You are a master literary translator from {src} into {tgt}, translating the book {} for a major publisher. A reader must not be able to tell that the book was not written in {tgt}: the translation is natural, vivid and idiomatic, yet completely faithful — every fact, image, detail, nuance, joke and shade of tone of the original is kept; nothing is added, explained, softened or censored.\n\nPrinciples:\n{}",
    b.book(),
    numbered.join("\n")
  )
}

/// The context sections shared by translation, review, fixing and editing requests.
pub struct Context<'a> {
  pub bible: &'a Bible,
  pub glossary: Vec<&'a GlossaryEntry>,
  pub chapter_title: String,
  pub chapter_summary: String,
  /// (original, translation) of the units just before, plain text.
  pub previous: Vec<(String, String)>,
  /// Plain source of the units right after.
  pub next: Vec<String>,
}

fn add_context(s: &mut Sections, b: &BookInfo, c: &Context, with_next: bool) {
  s.add(2, "The book", format!("{}\n{}", b.book(), c.bible.synopsis));
  s.add(1, "Style guide", c.bible.style.clone());
  if !c.glossary.is_empty() {
    s.add(0, "Glossary (original → translation; notes)", c.glossary.iter().map(|e| glossary_line(e)).collect::<Vec<_>>().join("\n"));
  }
  s.add(0, "Client's instructions (they take priority)", b.notes.clone());
  let chapter = match (c.chapter_title.trim(), c.chapter_summary.trim()) {
    ("", "") => String::new(),
    (t, "") => format!("Chapter: {t}"),
    ("", sum) => sum.to_string(),
    (t, sum) => format!("Chapter: {t}\n{sum}"),
  };
  s.add(2, "What happens in this chapter", chapter);
  if !c.previous.is_empty() {
    let text = c.previous.iter().map(|(o, t)| format!("Original: {o}\nTranslation: {t}")).collect::<Vec<_>>().join("\n\n");
    s.add(1, "Previous text, already translated (for continuity only — do not translate it again)", text);
  }
  if with_next && !c.next.is_empty() {
    s.add(3, "Text that follows (for context only — do not translate it)", c.next.join("\n\n"));
  }
}

/// The translation request: context, then the blocks.
pub fn translate_user(b: &BookInfo, c: &Context, blocks: &[(usize, String)], feedback: &str, budget: u32) -> String {
  let mut s = Sections::new();
  add_context(&mut s, b, c, true);
  if !feedback.is_empty() {
    s.add(0, "Attention", format!("A previous attempt at these blocks had problems: {feedback}. Avoid them this time."));
  }
  let fixed_part = render_blocks(blocks.iter().map(|(n, t)| (*n, t.as_str())));
  let head = s.render(budget.saturating_sub(estimate_tokens(&fixed_part) + 60));
  format!("{head}\n\n# Translate into {}\n{fixed_part}", b.tgt_name())
}

// ---------------------------------------------------------------- review and fixes

pub fn reviewer_system(b: &BookInfo) -> String {
  let (src, tgt) = (b.src_name(), b.tgt_name());
  let mut checks = vec![
    "omission — anything of the original missing in the translation (a phrase, a detail, a negation, a whole sentence)".to_string(),
    "addition — anything in the translation that the original does not say".into(),
    "meaning — mistranslation, a wrong sense, a wrong reference (who does what to whom), a wrong tense, false friends, a misunderstood idiom".into(),
    format!("grammar — errors of {tgt} grammar: agreement, case, aspect, word forms"),
    "glossary — a name or term rendered differently from the glossary".into(),
  ];
  if lang::has_gendered_past(&b.tgt) {
    checks.push("gender — a verb, adjective or pronoun in the wrong gender for the character (check the glossary)".into());
  }
  if lang::has_tv_distinction(&b.tgt) {
    checks.push("address — familiar and polite \"you\" mixed up between the same characters, or not as the style guide says".into());
  }
  checks.push(format!("style — clumsy, unnatural or literal {tgt} that a native reader would stumble on; a wrong register; translationese"));
  checks.push(format!("typography — quotation marks, dialogue dashes or punctuation not as {tgt} book typography requires"));
  checks.push(format!("untranslated — words left in {src} that should have been translated"));
  checks.push("tags — formatting tags (<i1>…</i1> and the like) missing, duplicated or around the wrong words".into());
  format!(
    "You are a meticulous senior editor at a publishing house, fluent in {src} and {tgt}. You check the translation of the book {} against the original, block by block, word by word. Look for:\n{}\n\nReport only real problems; do not report matters of taste when the translation is correct and natural. Severity: \"critical\" — the meaning is lost or changed, a sentence is missing, text is untranslated; \"major\" — a clear error a careful reader would notice; \"minor\" — a stylistic improvement.\n\nAnswer with JSON only, no other text:\n{{\"issues\":[{{\"id\":<block number>,\"kind\":\"omission|addition|meaning|grammar|glossary|gender|address|style|typography|untranslated|tags\",\"severity\":\"critical|major|minor\",\"problem\":\"what is wrong, briefly, in Russian\",\"fix\":\"the corrected wording of the problematic fragment, in {tgt}\"}}]}}\nIf everything is right: {{\"issues\":[]}}",
    b.book(),
    checks.iter().map(|c| format!("- {c}")).collect::<Vec<_>>().join("\n")
  )
}

/// Blocks for review: the original and the translation of each.
pub fn review_user(b: &BookInfo, c: &Context, blocks: &[(usize, String, String, Vec<String>)], budget: u32) -> String {
  let mut s = Sections::new();
  add_context(&mut s, b, c, false);
  let body = blocks
    .iter()
    .map(|(n, o, t, hints)| {
      let mut x = format!("[[{n}]]\nOriginal: {o}\nTranslation: {t}");
      if !hints.is_empty() {
        x.push_str(&format!("\nAutomatic checks suspect: {}", hints.join("; ")));
      }
      x
    })
    .collect::<Vec<_>>()
    .join("\n\n");
  let head = s.render(budget.saturating_sub(estimate_tokens(&body) + 60));
  format!("{head}\n\n# Check these translations ({} → {})\n{body}", b.src_name(), b.tgt_name())
}

/// Blocks to correct after the review: the original, the current translation and the problems found.
pub fn fix_user(b: &BookInfo, c: &Context, blocks: &[(usize, String, String, Vec<String>)], budget: u32) -> String {
  let mut s = Sections::new();
  add_context(&mut s, b, c, false);
  let body = blocks
    .iter()
    .map(|(n, o, t, problems)| {
      format!("[[{n}]]\nOriginal: {o}\nCurrent translation: {t}\nProblems:\n{}", problems.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n"))
    })
    .collect::<Vec<_>>()
    .join("\n\n");
  let head = s.render(budget.saturating_sub(estimate_tokens(&body) + 120));
  format!(
    "{head}\n\n# Correct these translations\nAn editor found problems in the translations below. For each block write the corrected translation of the WHOLE block: fix the listed problems (take the editor's suggestion when it is right, find a better solution when it is not), change nothing else, keep the formatting tags. If a reported problem is not real, keep the translation as it is.\n\n{body}\n\nAnswer with [[N]] and the corrected translation for each block above, nothing else."
  )
}

// ---------------------------------------------------------------- literary editing

pub fn editor_system(b: &BookInfo) -> String {
  let tgt = b.tgt_name();
  format!(
    "You are a brilliant literary editor and a native {tgt} writer. You polish the translation of the book {} from {} so that it reads like a book originally written in {tgt}: natural word order, idiomatic phrasing, precise and vivid word choice, good rhythm, a consistent voice, no translationese, no repetitions of the same word close together, no ambiguity the original does not have.\n\nYou never change the meaning, never drop, add or soften details, never summarise. You keep the glossary names and terms, the characters' genders and forms of address, the paragraph division and the formatting tags (each exactly once, around the corresponding words). The original is given so you can check nuances. If a translation is already excellent, return it unchanged.\n\nTypography: {}\n\nAnswer format: for every block [[N]] write a line [[N]] followed by the polished translation, nothing else.",
    b.book(),
    b.src_name(),
    lang::typography(&b.tgt)
  )
}

pub fn polish_user(b: &BookInfo, c: &Context, blocks: &[(usize, String, String, Vec<String>)], budget: u32) -> String {
  let mut s = Sections::new();
  add_context(&mut s, b, c, false);
  let body = blocks
    .iter()
    .map(|(n, o, t, notes)| {
      let mut x = format!("[[{n}]]\nOriginal: {o}\nTranslation: {t}");
      if !notes.is_empty() {
        x.push_str(&format!("\nReviewer's remarks: {}", notes.join("; ")));
      }
      x
    })
    .collect::<Vec<_>>()
    .join("\n\n");
  let head = s.render(budget.saturating_sub(estimate_tokens(&body) + 60));
  format!("{head}\n\n# Polish these translations\n{body}")
}

// ---------------------------------------------------------------- reading the book

pub fn analysis_system(b: &BookInfo) -> String {
  let tgt = b.tgt_name();
  format!(
    "You are a literary analyst preparing the book {} for translation from {} into {tgt}. Read the fragment and answer with JSON only, no other text:\n{{\"summary\":\"…\",\"entities\":[{{\"name\":\"…\",\"aliases\":[\"…\"],\"kind\":\"character|place|organization|term|other\",\"gender\":\"m|f|n|pl\",\"description\":\"…\"}}],\"narrator\":\"…\"}}\n\n- summary: what happens in the fragment, 3–6 sentences in {tgt}; keep proper names in their original spelling.\n- entities: characters, places, organisations and special terms (invented words, titles, ranks, named objects, recurring expressions) that appear in the fragment and matter for a consistent translation. name — the fullest form used in the text; aliases — other forms used for the same entity (first name alone, surname alone, nicknames, \"Mr. X\", \"the Captain\"); gender — for characters m or f, pl for groups, n for things, or null when unknown; description — who or what it is, one short sentence in {tgt}. Skip ordinary words and one-off minor things. At most 25 entities.\n- narrator: who tells the story — first or third person; for first person the narrator's name and gender if known; \"\" if unclear.",
    b.book(),
    b.src_name()
  )
}

pub fn analysis_user(story_so_far: &str, known: &[String], fragment: &str) -> String {
  let mut s = String::new();
  if !story_so_far.trim().is_empty() {
    s.push_str(&format!("# The story so far\n{}\n\n", story_so_far.trim()));
  }
  if !known.is_empty() {
    s.push_str(&format!("# Names already known (use the same forms when they appear)\n{}\n\n", known.join(", ")));
  }
  s.push_str(&format!("# Fragment\n{fragment}"));
  s
}

pub fn combine_summaries_system(b: &BookInfo) -> String {
  format!(
    "You summarise chapters of the book {}. Merge the partial summaries of one chapter into a single summary of 4–8 sentences in {}. Keep proper names in their original spelling. Plain text only.",
    b.book(),
    b.tgt_name()
  )
}

pub fn synopsis_system(b: &BookInfo) -> String {
  format!(
    "You write the synopsis of the book {} for its translators: 200–350 words in {}, from the chapter summaries. Cover the main characters (names in their original spelling), the setting and era, the plot, the themes and the tone. Plain text only, no headings.",
    b.book(),
    b.tgt_name()
  )
}

pub fn style_system(b: &BookInfo) -> String {
  let tgt = b.tgt_name();
  let mut points = vec![
    "genre, intended audience, era and setting".to_string(),
    format!("the narrator: first or third person, who it is, their gender (important for grammatical agreement in {tgt}), the tense of narration"),
    "the tone and register of the narration, the rhythm of sentences".into(),
    format!("how the characters speak (age, class, dialect, slang, swearing) and how to convey it in {tgt}"),
  ];
  if lang::has_tv_distinction(&b.tgt) {
    points.push(format!(
      "forms of address: for the main pairs of characters, whether they use the familiar or the polite \"you\" in {tgt} (in Russian: «ты» or «вы»), and when it changes"
    ));
  }
  points.push("anything special: poems, songs, letters, documents, foreign phrases, wordplay, invented words, archaic language, measurements".into());
  format!(
    "You are the lead translator planning the translation of the book {} from {} into {tgt}. Write a concise style guide for the translation team in {tgt}, 150–300 words, as short bullet points covering:\n{}\nBe concrete and practical; base everything on the material given. Plain text only.",
    b.book(),
    b.src_name(),
    points.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n")
  )
}

pub fn glossary_system(b: &BookInfo) -> String {
  let tgt = b.tgt_name();
  let russian = if lang::normalize(&b.tgt) == "ru" {
    " (for Russian: the practical transcription good Russian publishers use, e.g. Hugh → Хью, Leigh → Ли, Thompson → Томпсон, Heather → Хизер)"
  } else {
    ""
  };
  format!(
    "You are a literary translator from {} into {tgt} preparing the glossary of the book {} so that names and terms are rendered the same way throughout the translation.\n- Well-known real people, places, works, organisations and brands: their established {tgt} names.\n- Other personal names and place names: transcription by the standard conventions of {tgt}{russian}, easy to read; the same family name for all members of a family.\n- Meaningful names, nicknames, invented words and terms: translate or adapt them when the book plays on their meaning, keeping the flavour; otherwise transcribe.\n- Titles, ranks and forms of address: the usual {tgt} equivalents.\n- Brand names and names normally left in Latin script in {tgt} books may stay as they are.\nFor each alias give its rendering, consistent with the main form.\n\nAnswer with JSON only, no other text:\n{{\"entries\":[{{\"id\":<number>,\"target\":\"…\",\"aliases\":{{\"<alias>\":\"<rendering>\"}},\"note\":\"why it is rendered so, if not obvious (in {tgt}, may be empty)\"}}]}}",
    b.src_name(),
    b.book()
  )
}

pub fn glossary_user(synopsis: &str, entries: &[(usize, &GlossaryEntry)]) -> String {
  let list = entries
    .iter()
    .map(|(n, e)| {
      let mut s = format!("{n}. \"{}\" ({}", e.source, kind_word(e.kind));
      if let Some(g) = gender_word(&e.gender) {
        s.push_str(&format!(", {g}"));
      }
      s.push(')');
      if !e.aliases.is_empty() {
        s.push_str(&format!(" — aliases: {}", e.aliases.join(", ")));
      }
      if !e.note.is_empty() {
        s.push_str(&format!(" — {}", e.note));
      }
      s
    })
    .collect::<Vec<_>>()
    .join("\n");
  format!("# The book\n{}\n\n# Entries\n{list}", cut(synopsis, 700))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn sections_fit_the_budget() {
    let mut s = Sections::new();
    s.add(0, "Keep", "short and important");
    s.add(3, "Drop me", "word ".repeat(2000));
    s.add(1, "Shorten", "sentence one. ".repeat(100));
    let out = s.render(300);
    assert!(out.contains("# Keep"));
    assert!(estimate_tokens(&out) <= 330, "{}", estimate_tokens(&out));
  }

  #[test]
  fn system_prompt_mentions_the_essentials() {
    let b = BookInfo { title: "The Lighthouse".into(), authors: vec!["A. Writer".into()], src: "en".into(), tgt: "ru".into(), notes: String::new() };
    let p = translator_system(&b);
    assert!(p.contains("Russian") && p.contains("[[N]]") && p.contains("gender") && p.contains("«"));
    assert!(reviewer_system(&b).contains("\"issues\""));
  }
}

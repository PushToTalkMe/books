//! Languages: names for prompts, the typography a translator into each language follows, and recognising
//! the language of a book's text (the declared one is often missing or wrong).

pub struct Language {
  pub code: &'static str,
  /// English name, for prompts.
  pub name: &'static str,
  /// Russian name, for messages.
  pub name_ru: &'static str,
}

pub const LANGUAGES: &[Language] = &[
  Language { code: "en", name: "English", name_ru: "английский" },
  Language { code: "ru", name: "Russian", name_ru: "русский" },
  Language { code: "uk", name: "Ukrainian", name_ru: "украинский" },
  Language { code: "be", name: "Belarusian", name_ru: "белорусский" },
  Language { code: "de", name: "German", name_ru: "немецкий" },
  Language { code: "fr", name: "French", name_ru: "французский" },
  Language { code: "es", name: "Spanish", name_ru: "испанский" },
  Language { code: "it", name: "Italian", name_ru: "итальянский" },
  Language { code: "pt", name: "Portuguese", name_ru: "португальский" },
  Language { code: "pl", name: "Polish", name_ru: "польский" },
  Language { code: "cs", name: "Czech", name_ru: "чешский" },
  Language { code: "sk", name: "Slovak", name_ru: "словацкий" },
  Language { code: "bg", name: "Bulgarian", name_ru: "болгарский" },
  Language { code: "sr", name: "Serbian", name_ru: "сербский" },
  Language { code: "hr", name: "Croatian", name_ru: "хорватский" },
  Language { code: "sl", name: "Slovenian", name_ru: "словенский" },
  Language { code: "nl", name: "Dutch", name_ru: "нидерландский" },
  Language { code: "sv", name: "Swedish", name_ru: "шведский" },
  Language { code: "nb", name: "Norwegian (Bokmål)", name_ru: "норвежский" },
  Language { code: "da", name: "Danish", name_ru: "датский" },
  Language { code: "fi", name: "Finnish", name_ru: "финский" },
  Language { code: "et", name: "Estonian", name_ru: "эстонский" },
  Language { code: "lv", name: "Latvian", name_ru: "латышский" },
  Language { code: "lt", name: "Lithuanian", name_ru: "литовский" },
  Language { code: "hu", name: "Hungarian", name_ru: "венгерский" },
  Language { code: "ro", name: "Romanian", name_ru: "румынский" },
  Language { code: "el", name: "Greek", name_ru: "греческий" },
  Language { code: "tr", name: "Turkish", name_ru: "турецкий" },
  Language { code: "ar", name: "Arabic", name_ru: "арабский" },
  Language { code: "he", name: "Hebrew", name_ru: "иврит" },
  Language { code: "fa", name: "Persian", name_ru: "персидский" },
  Language { code: "hi", name: "Hindi", name_ru: "хинди" },
  Language { code: "zh", name: "Chinese (Simplified)", name_ru: "китайский" },
  Language { code: "ja", name: "Japanese", name_ru: "японский" },
  Language { code: "ko", name: "Korean", name_ru: "корейский" },
  Language { code: "vi", name: "Vietnamese", name_ru: "вьетнамский" },
  Language { code: "id", name: "Indonesian", name_ru: "индонезийский" },
  Language { code: "kk", name: "Kazakh", name_ru: "казахский" },
  Language { code: "uz", name: "Uzbek", name_ru: "узбекский" },
  Language { code: "hy", name: "Armenian", name_ru: "армянский" },
  Language { code: "ka", name: "Georgian", name_ru: "грузинский" },
];

/// "en-US" → "en"; "nor"/"no" → "nb"; unknown codes are kept as given.
pub fn normalize(code: &str) -> String {
  let base = code.trim().split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
  match base.as_str() {
    "no" | "nn" | "nob" | "nor" => "nb".into(),
    "eng" => "en".into(),
    "rus" => "ru".into(),
    "ukr" => "uk".into(),
    "ger" | "deu" => "de".into(),
    "fre" | "fra" => "fr".into(),
    "spa" => "es".into(),
    "ita" => "it".into(),
    "por" => "pt".into(),
    "pol" => "pl".into(),
    "chi" | "zho" => "zh".into(),
    "jpn" => "ja".into(),
    _ => base,
  }
}

pub fn find(code: &str) -> Option<&'static Language> {
  let code = normalize(code);
  LANGUAGES.iter().find(|l| l.code == code)
}

pub fn name(code: &str) -> String {
  find(code).map(|l| l.name.to_string()).unwrap_or_else(|| code.to_string())
}

pub fn name_ru(code: &str) -> String {
  find(code).map(|l| l.name_ru.to_string()).unwrap_or_else(|| code.to_string())
}

/// What a professional translator into this language does with punctuation and dialogue.
pub fn typography(code: &str) -> &'static str {
  match normalize(code).as_str() {
    "ru" | "be" => {
      "Russian book typography: quotation marks «…», nested „…“; dialogue lines start with an em dash (— Привет, — сказал он.), \
       not with quotation marks, even when the original uses quotes; author's words inside a line are set off with em dashes; \
       an ellipsis is one character …; use the letter ё where it changes the reading or the meaning; numbers with spaces as thousands separators."
    }
    "uk" => {
      "Ukrainian book typography: quotation marks «…», nested „…“; dialogue lines start with an em dash (— Привіт, — сказав він.); \
       author's words set off with em dashes; ellipsis …; apostrophe ’ in words like м’ята."
    }
    "de" => "German book typography: quotation marks „…“ (or »…« if the text prefers), nested ‚…‘; dialogue in quotation marks; ellipsis …; Gedankenstrich –.",
    "fr" => "French book typography: guillemets « … » with no-break spaces inside; dialogue introduced with an em dash — for each new speaker inside guillemets; no-break space before : ; ! ?; ellipsis ….",
    "es" => "Spanish book typography: dialogue with the raya — (—Hola —dijo él—.); quotation marks «…», nested “…”; opening ¿ and ¡; ellipsis ….",
    "it" => "Italian book typography: quotation marks «…», nested “…”; dialogue in «…» or with em dashes as the original style suggests; ellipsis ….",
    "pt" => "Portuguese book typography: dialogue with em dashes (— Olá — disse ele.); quotation marks «…» or “…”; ellipsis ….",
    "pl" => "Polish book typography: dialogue with dashes (— Cześć — powiedział.); quotation marks „…”, nested «…»; ellipsis ….",
    "cs" | "sk" => "Czech/Slovak typography: quotation marks „…“, nested ‚…‘; dialogue in quotation marks; ellipsis ….",
    "en" => "English book typography: curly quotation marks “…”, nested ‘…’; dialogue in quotation marks; em dashes — without spaces; ellipsis ….",
    "ja" => "Japanese typography: dialogue in 「…」, nested 『…』; full-width punctuation 。、！？.",
    "zh" => "Chinese typography: full-width punctuation ，。！？；：; quotation marks “…” (or 「…」 if the text prefers); ellipsis ……; dash ——.",
    _ => "Follow the standard book typography of the target language for quotation marks, dialogue and dashes.",
  }
}

/// Grammatical gender matters: verbs and adjectives agree with the speaker or the subject.
pub fn has_gendered_past(code: &str) -> bool {
  matches!(normalize(code).as_str(), "ru" | "uk" | "be" | "pl" | "cs" | "sk" | "bg" | "sr" | "hr" | "sl" | "he" | "ar" | "lt" | "lv")
}

/// Polite vs familiar "you" (ты/вы, du/Sie, tu/vous…): a translator has to choose consistently.
pub fn has_tv_distinction(code: &str) -> bool {
  !matches!(normalize(code).as_str(), "en" | "ja" | "zh" | "ko" | "id" | "vi")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Script {
  Latin,
  Cyrillic,
  Greek,
  Arabic,
  Hebrew,
  Han,
  Kana,
  Hangul,
  Devanagari,
  Armenian,
  Georgian,
  Thai,
  Other,
}

pub fn script_of(c: char) -> Option<Script> {
  if !c.is_alphabetic() {
    return None;
  }
  let u = c as u32;
  Some(match u {
    0x0041..=0x024F | 0x1E00..=0x1EFF => Script::Latin,
    0x0400..=0x052F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => Script::Cyrillic,
    0x0370..=0x03FF | 0x1F00..=0x1FFF => Script::Greek,
    0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => Script::Arabic,
    0x0590..=0x05FF => Script::Hebrew,
    0x3040..=0x30FF | 0x31F0..=0x31FF => Script::Kana,
    0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F => Script::Han,
    0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F => Script::Hangul,
    0x0900..=0x097F => Script::Devanagari,
    0x0530..=0x058F => Script::Armenian,
    0x10A0..=0x10FF => Script::Georgian,
    0x0E00..=0x0E7F => Script::Thai,
    _ => Script::Other,
  })
}

/// The script most letters of the text are written in.
pub fn main_script(text: &str) -> Option<Script> {
  let mut counts: Vec<(Script, usize)> = Vec::new();
  for s in text.chars().filter_map(script_of) {
    match counts.iter_mut().find(|(k, _)| *k == s) {
      Some((_, n)) => *n += 1,
      None => counts.push((s, 1)),
    }
  }
  counts.into_iter().max_by_key(|(_, n)| *n).map(|(s, _)| s)
}

pub fn script_of_language(code: &str) -> Script {
  match normalize(code).as_str() {
    "ru" | "uk" | "be" | "bg" | "sr" | "kk" => Script::Cyrillic,
    "el" => Script::Greek,
    "ar" | "fa" => Script::Arabic,
    "he" => Script::Hebrew,
    "zh" => Script::Han,
    "ja" => Script::Kana,
    "ko" => Script::Hangul,
    "hi" => Script::Devanagari,
    "hy" => Script::Armenian,
    "ka" => Script::Georgian,
    _ => Script::Latin,
  }
}

/// Frequent short words: enough to tell the languages of one script apart on a few thousand words.
const STOPWORDS: &[(&str, &[&str])] = &[
  ("en", &["the", "and", "of", "to", "a", "in", "was", "he", "that", "it", "his", "her", "you", "with", "for", "had", "is", "she", "not", "but"]),
  ("de", &["der", "die", "und", "das", "nicht", "ich", "sie", "ist", "zu", "den", "mit", "sich", "ein", "es", "auf", "war", "dem", "er", "auch", "aber"]),
  ("fr", &["le", "la", "de", "et", "les", "des", "il", "un", "une", "est", "que", "pas", "en", "elle", "je", "qui", "dans", "du", "au", "ne"]),
  ("es", &["el", "la", "de", "que", "y", "en", "los", "se", "del", "las", "un", "por", "con", "no", "una", "su", "para", "es", "al", "lo"]),
  ("it", &["il", "di", "che", "e", "la", "non", "un", "per", "una", "in", "è", "mi", "si", "lo", "ma", "gli", "le", "con", "del", "della"]),
  ("pt", &["o", "a", "de", "que", "e", "do", "da", "em", "um", "para", "não", "uma", "os", "com", "se", "no", "na", "por", "mais", "as"]),
  ("pl", &["i", "w", "nie", "się", "na", "że", "z", "do", "to", "jest", "jak", "ale", "o", "co", "tak", "go", "jego", "by", "już", "mnie"]),
  ("cs", &["a", "se", "na", "je", "že", "v", "to", "ve", "jsem", "ale", "jak", "do", "si", "byl", "by", "mu", "tak", "jsou", "jeho", "ne"]),
  ("nl", &["de", "het", "een", "en", "van", "ik", "te", "dat", "die", "in", "is", "niet", "hij", "zijn", "op", "aan", "met", "als", "voor", "maar"]),
  ("sv", &["och", "i", "att", "det", "som", "en", "på", "är", "av", "för", "med", "till", "den", "har", "inte", "om", "ett", "han", "hon", "var"]),
  ("nb", &["og", "i", "det", "som", "på", "er", "en", "til", "å", "han", "av", "for", "med", "at", "var", "de", "ikke", "den", "har", "jeg"]),
  ("da", &["og", "i", "at", "det", "en", "den", "til", "er", "som", "på", "de", "med", "han", "af", "for", "ikke", "der", "var", "mig", "sig"]),
  ("fi", &["ja", "on", "ei", "se", "että", "hän", "oli", "ole", "mutta", "kun", "niin", "kuin", "jo", "nyt", "vain", "minä", "sen", "hänen", "mitä", "tämä"]),
  ("hu", &["a", "az", "és", "hogy", "nem", "is", "egy", "van", "meg", "már", "csak", "de", "volt", "el", "mint", "ki", "még", "azt", "ez", "fel"]),
  ("ro", &["și", "în", "de", "la", "nu", "cu", "pe", "o", "că", "un", "se", "a", "din", "mai", "este", "ce", "care", "fost", "dar", "sa"]),
  ("tr", &["ve", "bir", "bu", "da", "de", "için", "ne", "ile", "o", "çok", "ama", "gibi", "daha", "sonra", "kadar", "değil", "mi", "ben", "sen", "var"]),
  ("ru", &["и", "в", "не", "на", "что", "он", "я", "с", "как", "а", "то", "она", "это", "но", "его", "к", "по", "так", "было", "её"]),
  ("uk", &["і", "в", "не", "на", "що", "він", "я", "з", "як", "та", "це", "вона", "але", "до", "його", "так", "було", "у", "й", "її"]),
  ("be", &["і", "у", "не", "на", "што", "ён", "я", "з", "як", "а", "гэта", "яна", "але", "да", "яго", "так", "было", "ў", "ці", "яе"]),
  ("bg", &["и", "в", "не", "на", "да", "се", "че", "той", "с", "за", "от", "е", "по", "като", "тя", "но", "беше", "му", "ми", "ще"]),
  ("sr", &["и", "у", "не", "на", "да", "се", "је", "то", "са", "за", "од", "као", "али", "ми", "би", "он", "она", "био", "сам", "ће"]),
];

/// The language of a sample of the book's text (a few thousand words is plenty).
pub fn detect(text: &str) -> Option<String> {
  let script = main_script(text)?;
  match script {
    Script::Greek => return Some("el".into()),
    Script::Hebrew => return Some("he".into()),
    Script::Hangul => return Some("ko".into()),
    Script::Kana => return Some("ja".into()),
    Script::Han => {
      // Japanese text is full of kana even when kanji dominate.
      let kana = text.chars().filter(|c| script_of(*c) == Some(Script::Kana)).count();
      return Some(if kana * 20 > text.chars().count() { "ja" } else { "zh" }.into());
    }
    Script::Devanagari => return Some("hi".into()),
    Script::Armenian => return Some("hy".into()),
    Script::Georgian => return Some("ka".into()),
    Script::Arabic => {
      // Persian letters پ چ ژ گ are not used in Arabic.
      let persian = text.chars().filter(|c| matches!(c, 'پ' | 'چ' | 'ژ' | 'گ')).count();
      return Some(if persian > 3 { "fa" } else { "ar" }.into());
    }
    Script::Thai | Script::Other => return None,
    Script::Latin | Script::Cyrillic => {}
  }
  if script == Script::Cyrillic {
    let count = |set: &[char]| text.chars().filter(|c| set.contains(&c.to_lowercase().next().unwrap_or(*c))).count();
    let letters = text.chars().filter(|c| script_of(*c) == Some(Script::Cyrillic)).count().max(1);
    // Letters only one of the languages has.
    if count(&['ў']) * 300 > letters {
      return Some("be".into());
    }
    if count(&['ї', 'є', 'ґ']) * 300 > letters {
      return Some("uk".into());
    }
    if count(&['ђ', 'ћ', 'џ', 'љ', 'њ', 'ј']) * 300 > letters {
      return Some("sr".into());
    }
    if count(&['ә', 'ғ', 'қ', 'ң', 'ө', 'ұ', 'ү', 'һ']) * 300 > letters {
      return Some("kk".into());
    }
  }
  let words: Vec<String> = text
    .split(|c: char| !c.is_alphabetic())
    .filter(|w| !w.is_empty())
    .take(20_000)
    .map(|w| w.to_lowercase())
    .collect();
  if words.is_empty() {
    return None;
  }
  let mut best: Option<(&str, usize)> = None;
  for (code, list) in STOPWORDS {
    if script_of_language(code) != script {
      continue;
    }
    let hits = words.iter().filter(|w| list.contains(&w.as_str())).count();
    if best.is_none_or(|(_, b)| hits > b) {
      best = Some((code, hits));
    }
  }
  match best {
    Some((code, hits)) if hits * 20 >= words.len() => Some(code.to_string()),
    // Too few frequent words for any known language: the script's most likely one.
    _ => Some(if script == Script::Cyrillic { "ru" } else { "en" }.into()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn detects_common_languages() {
    assert_eq!(detect("The old man walked to the harbour and he looked at the boats that were in the water.").as_deref(), Some("en"));
    assert_eq!(detect("Он вышел из дома и пошёл к реке, но она была уже далеко, и было холодно.").as_deref(), Some("ru"));
    assert_eq!(detect("Він вийшов з дому і пішов до річки, але вона була вже далеко. Їй було холодно, і це є правда.").as_deref(), Some("uk"));
    assert_eq!(detect("Der alte Mann ging zum Hafen und er sah die Boote, die nicht auf dem Wasser waren.").as_deref(), Some("de"));
    assert_eq!(detect("Le vieil homme marchait vers le port et il regardait les bateaux qui étaient dans la mer.").as_deref(), Some("fr"));
    assert_eq!(detect("El viejo caminaba hacia el puerto y miraba los barcos que estaban en el agua de la bahía.").as_deref(), Some("es"));
    assert_eq!(detect("彼は港へ歩いて行った。船を見ていた。").as_deref(), Some("ja"));
  }

  #[test]
  fn normalizes_codes() {
    assert_eq!(normalize("en-US"), "en");
    assert_eq!(normalize("no"), "nb");
    assert_eq!(name("ru"), "Russian");
    assert_eq!(name_ru("de"), "немецкий");
  }
}

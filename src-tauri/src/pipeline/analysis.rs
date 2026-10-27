//! Reading the book before translating it, as a translator would: chapter summaries, the characters with their
//! genders, places and terms, the narrator; then the renderings of names and terms, the synopsis and the
//! style guide. All of it goes into every later request, so chapter 30 is translated knowing chapters 1–29.

use super::prompts::{self, BookInfo};
use super::text::{cut, json_str, parse_json, plain};
use super::{AskError, Ctx, Res, Role, chapter_units, is_prose};
use crate::book::UnitKind;
use crate::llm::{Request, estimate_tokens};
use crate::project::{EntryKind, GlossaryEntry, StageKey};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

pub fn book_info(ctx: &Ctx) -> BookInfo {
  let st = ctx.state.lock().unwrap();
  BookInfo {
    title: st.meta.title.clone(),
    authors: st.meta.authors.clone(),
    src: st.meta.options.source_lang.clone(),
    tgt: st.meta.options.target_lang.clone(),
    notes: st.meta.options.notes.clone(),
  }
}

/// Asks for a JSON answer; one more try with a reminder when the answer isn't JSON.
async fn ask_json(ctx: &Ctx, role: Role, system: &str, user: &str, max_tokens: u32) -> Res<Option<Value>> {
  let max_tokens = max_tokens + if ctx.endpoint(role).thinking { 4000 } else { 0 };
  for attempt in 0..2 {
    let req = Request {
      system: system.to_string(),
      user: if attempt == 0 { user.to_string() } else { format!("{user}\n\nAnswer with valid JSON only.") },
      temperature: 0.2,
      max_tokens,
      json: true,
      max_bytes: (max_tokens as usize) * 8,
    };
    match ctx.ask(role, &req).await {
      Ok(r) => {
        if let Some(v) = parse_json(&r.text) {
          return Ok(Some(v));
        }
      }
      Err(AskError::Stop(s)) => return Err(s),
      Err(AskError::Runaway(_)) => {}
    }
  }
  Ok(None)
}

async fn ask_text(ctx: &Ctx, role: Role, system: &str, user: &str, max_tokens: u32) -> Res<Option<String>> {
  let max_tokens = max_tokens + if ctx.endpoint(role).thinking { 4000 } else { 0 };
  let req =
    Request { system: system.into(), user: user.into(), temperature: 0.3, max_tokens, json: false, max_bytes: (max_tokens as usize) * 8 };
  match ctx.ask(role, &req).await {
    Ok(r) => Ok(Some(r.text.trim().to_string()).filter(|s| !s.is_empty())),
    Err(AskError::Stop(s)) => Err(s),
    Err(AskError::Runaway(_)) => Ok(None),
  }
}

fn norm(s: &str) -> String {
  s.trim().trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

fn parse_kind(s: &str) -> EntryKind {
  match s.trim().to_lowercase().as_str() {
    "character" | "person" => EntryKind::Character,
    "place" | "location" => EntryKind::Place,
    "organization" | "organisation" => EntryKind::Organization,
    "term" => EntryKind::Term,
    _ => EntryKind::Other,
  }
}

fn parse_gender(s: &str) -> Option<String> {
  match s.trim().to_lowercase().as_str() {
    "m" | "male" | "masculine" => Some("m".into()),
    "f" | "female" | "feminine" => Some("f".into()),
    "n" | "neuter" => Some("n".into()),
    "pl" | "plural" => Some("pl".into()),
    _ => None,
  }
}

/// Adds what a fragment's analysis found to the glossary, merging with entries already known.
fn merge_entities(glossary: &mut Vec<GlossaryEntry>, found: &[Value]) {
  for e in found {
    let name = json_str(e, "name");
    if name.chars().filter(|c| c.is_alphabetic()).count() < 2 || name.chars().count() > 80 {
      continue;
    }
    let aliases: Vec<String> = e
      .get("aliases")
      .and_then(Value::as_array)
      .map(|a| a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && *s != name).collect())
      .unwrap_or_default();
    let mut keys: Vec<String> = aliases.iter().map(|a| norm(a)).collect();
    keys.push(norm(&name));
    let existing = glossary.iter_mut().find(|g| {
      let mut own: Vec<String> = g.aliases.iter().map(|a| norm(a)).collect();
      own.push(norm(&g.source));
      own.iter().any(|k| keys.contains(k))
    });
    match existing {
      Some(g) => {
        // The fullest form becomes the main one.
        if name.chars().count() > g.source.chars().count() && !g.locked {
          let old = std::mem::replace(&mut g.source, name.clone());
          g.aliases.push(old);
        }
        for a in aliases.iter().chain(std::iter::once(&name)) {
          if *a != g.source && !g.aliases.contains(a) && g.aliases.len() < 12 {
            g.aliases.push(a.clone());
          }
        }
        if g.gender.is_none() {
          g.gender = parse_gender(&json_str(e, "gender"));
        }
        if g.note.is_empty() {
          g.note = json_str(e, "description");
        }
      }
      None => glossary.push(GlossaryEntry {
        id: format!("g{}", glossary.len() + 1),
        source: name,
        target: String::new(),
        kind: parse_kind(&json_str(e, "kind")),
        gender: parse_gender(&json_str(e, "gender")),
        note: json_str(e, "description"),
        aliases,
        count: 0,
        locked: false,
      }),
    }
  }
}

/// Analysis stage: every chapter not yet summarised.
pub async fn analyse(ctx: &Arc<Ctx>) -> Res<()> {
  let chapters = ctx.chapter_titles.len();
  let done = ctx.state.lock().unwrap().bible.chapter_summaries.len().min(chapters);
  ctx.stage_begin(StageKey::Analysis, chapters as u32, done as u32);
  if done >= chapters {
    return Ok(());
  }
  let info = book_info(ctx);
  let system = prompts::analysis_system(&info);
  let ep = ctx.endpoint(Role::Translator).clone();
  // Room for the fragment: the context minus the instructions, the story so far, the known names and the answer.
  let thinking = if ep.thinking { 4000 } else { 0 };
  let window = ep.context_size.saturating_sub(4500 + thinking).clamp(1200, 7000);
  for ch in done..chapters {
    ctx.check_stop()?;
    let title = ctx.chapter_titles[ch].clone();
    ctx.message(format!("Читаю главу {} из {}: «{}»", ch + 1, chapters, cut(&title, 20)));
    let paragraphs: Vec<String> =
      chapter_units(&ctx.book, ch as u32).filter(|u| is_prose(u.kind) && u.kind != UnitKind::Meta).map(|u| plain(&u.text)).collect();
    // Fragments of the chapter that fit the window.
    let mut windows: Vec<String> = Vec::new();
    let mut cur = String::new();
    for p in paragraphs {
      if !cur.is_empty() && estimate_tokens(&cur) + estimate_tokens(&p) > window {
        windows.push(std::mem::take(&mut cur));
      }
      if !cur.is_empty() {
        cur.push_str("\n\n");
      }
      cur.push_str(&cut(&p, window));
    }
    if !cur.trim().is_empty() {
      windows.push(cur);
    }
    let mut pieces: Vec<String> = Vec::new();
    for (wi, fragment) in windows.iter().enumerate() {
      ctx.check_stop()?;
      let (story, known) = {
        let st = ctx.state.lock().unwrap();
        let sums = &st.bible.chapter_summaries;
        let mut story: Vec<String> = sums.iter().rev().take(3).rev().cloned().collect();
        story.extend(pieces.iter().cloned());
        let mut by_count: Vec<&GlossaryEntry> = st.bible.glossary.iter().collect();
        by_count.sort_by_key(|g| std::cmp::Reverse(g.aliases.len()));
        let known: Vec<String> = by_count.iter().take(150).map(|g| g.source.clone()).collect();
        (cut(&story.join("\n"), 700), known)
      };
      let user = prompts::analysis_user(&story, &known, fragment);
      match ask_json(ctx, Role::Translator, &system, &user, 2000).await? {
        Some(v) => {
          let summary = json_str(&v, "summary");
          if !summary.is_empty() {
            pieces.push(summary);
          }
          if let Some(list) = v.get("entities").and_then(Value::as_array) {
            ctx.with_bible(|b| merge_entities(&mut b.glossary, list));
          }
          let narrator = json_str(&v, "narrator");
          if !narrator.is_empty() {
            ctx.with_bible(|b| {
              if b.narrator.is_empty() {
                b.narrator = narrator;
              }
            });
          }
        }
        None => ctx.log("warn", format!("Глава {}: фрагмент {} не удалось разобрать — пропущен", ch + 1, wi + 1)),
      }
    }
    let summary = if pieces.len() > 1 {
      let joined = pieces.join("\n");
      match ask_text(ctx, Role::Translator, &prompts::combine_summaries_system(&info), &joined, 700).await? {
        Some(s) => s,
        None => cut(&joined, 500),
      }
    } else {
      pieces.pop().unwrap_or_default()
    };
    ctx.with_bible(|b| {
      b.chapter_summaries.truncate(ch);
      b.chapter_summaries.push(summary);
    });
    ctx.stage_advance(StageKey::Analysis, 1);
    ctx.save(false);
  }
  let n = ctx.state.lock().unwrap().bible.glossary.len();
  ctx.log("info", format!("Книга прочитана: {chapters} глав, найдено имён и терминов: {n}"));
  Ok(())
}

fn words_of(s: &str) -> Vec<&str> {
  s.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’' || c == '-')).filter(|w| !w.is_empty()).collect()
}

/// Occurrences of each phrase (a name of one to several words) in the texts, in one pass over the words.
fn count_phrases(texts: &[String], phrases: &[String]) -> HashMap<String, u32> {
  let mut counts: HashMap<String, u32> = HashMap::new();
  let mut longest = 1;
  for p in phrases {
    let w = words_of(p);
    if !w.is_empty() {
      longest = longest.max(w.len());
      counts.insert(w.join(" "), 0);
    }
  }
  for t in texts {
    let words = words_of(t);
    for i in 0..words.len() {
      let mut phrase = String::new();
      for w in words.iter().skip(i).take(longest) {
        if !phrase.is_empty() {
          phrase.push(' ');
        }
        phrase.push_str(w);
        if let Some(n) = counts.get_mut(&phrase) {
          *n += 1;
        }
      }
    }
  }
  counts
}

/// How often every entry occurs in the book; entries the book never mentions go (the model imagined them).
fn count_entries(ctx: &Ctx) {
  let texts: Vec<String> = ctx.book.iter().filter(|u| is_prose(u.kind)).map(|u| plain(&u.text)).collect();
  let phrases: Vec<String> = {
    let st = ctx.state.lock().unwrap();
    st.bible.glossary.iter().flat_map(|g| std::iter::once(g.source.clone()).chain(g.aliases.iter().cloned())).collect()
  };
  let counts = count_phrases(&texts, &phrases);
  let count = |p: &str| counts.get(&words_of(p).join(" ")).copied().unwrap_or(0);
  ctx.with_bible(|b| {
    for g in b.glossary.iter_mut() {
      g.count = count(&g.source) + g.aliases.iter().map(|a| count(a)).sum::<u32>();
    }
    b.glossary.retain(|g| g.count > 0 || g.locked);
    b.glossary.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.source.cmp(&b.source)));
    b.glossary.truncate(500);
  });
}

/// Glossary stage. Returns whether anything was made now (the pause for the user is only worth it then).
pub async fn glossary(ctx: &Arc<Ctx>) -> Res<bool> {
  let info = book_info(ctx);
  count_entries(ctx);
  let (need_synopsis, need_style, todo): (bool, bool, Vec<usize>) = {
    let st = ctx.state.lock().unwrap();
    let b = &st.bible;
    let todo = b.glossary.iter().enumerate().filter(|(_, g)| g.target.trim().is_empty() && !g.locked).map(|(i, _)| i).collect();
    (b.synopsis.trim().is_empty(), b.style.trim().is_empty(), todo)
  };
  let batches: Vec<Vec<usize>> = todo.chunks(40).map(<[usize]>::to_vec).collect();
  let total = need_synopsis as u32 + need_style as u32 + batches.len() as u32;
  ctx.stage_begin(StageKey::Glossary, total, 0);
  if total == 0 {
    return Ok(false);
  }

  if need_synopsis {
    ctx.message("Составляю синопсис книги");
    let summaries = ctx.state.lock().unwrap().bible.chapter_summaries.clone();
    let listed: Vec<String> = summaries
      .iter()
      .enumerate()
      .filter(|(_, s)| !s.is_empty())
      .map(|(i, s)| format!("Chapter {} ({}): {s}", i + 1, ctx.chapter_titles.get(i).cloned().unwrap_or_default()))
      .collect();
    let budget = ctx.endpoint(Role::Translator).context_size.saturating_sub(2500).max(2000);
    let mut material = listed.join("\n");
    if estimate_tokens(&material) > budget {
      // Long books: every chapter gets an equal share.
      let share = (budget / listed.len().max(1) as u32).max(40);
      material = listed.iter().map(|s| cut(s, share)).collect::<Vec<_>>().join("\n");
    }
    if let Some(s) = ask_text(ctx, Role::Translator, &prompts::synopsis_system(&info), &material, 900).await? {
      ctx.with_bible(|b| b.synopsis = s);
    }
    ctx.stage_advance(StageKey::Glossary, 1);
    ctx.save(true);
  }

  if need_style {
    ctx.message("Составляю руководство по стилю");
    let (synopsis, narrator, cast) = {
      let st = ctx.state.lock().unwrap();
      let b = &st.bible;
      let cast: Vec<String> = b.glossary.iter().filter(|g| g.kind == EntryKind::Character).take(15).map(prompts::glossary_line).collect();
      (b.synopsis.clone(), b.narrator.clone(), cast)
    };
    // Samples: the opening of the book and the passage richest in dialogue.
    let prose: Vec<String> = ctx.book.iter().filter(|u| u.kind == UnitKind::Paragraph).map(|u| plain(&u.text)).collect();
    let opening = cut(&prose.iter().take(25).cloned().collect::<Vec<_>>().join("\n"), 1100);
    let dialogue_score = |p: &String| p.matches(['"', '“', '”', '«', '—']).count();
    let best = (0..prose.len().saturating_sub(12)).step_by(6).max_by_key(|&i| prose[i..i + 12].iter().map(dialogue_score).sum::<usize>());
    let dialogue = best.map(|i| cut(&prose[i..i + 12].join("\n"), 900)).unwrap_or_default();
    let user = format!(
      "# Synopsis\n{synopsis}\n\n# Narrator (as analysed)\n{narrator}\n\n# Main characters\n{}\n\n# The opening of the book\n{opening}\n\n# A passage with dialogue\n{dialogue}",
      cast.join("\n")
    );
    if let Some(s) = ask_text(ctx, Role::Translator, &prompts::style_system(&info), &user, 1200).await? {
      ctx.with_bible(|b| b.style = s);
    }
    ctx.stage_advance(StageKey::Glossary, 1);
    ctx.save(true);
  }

  let system = prompts::glossary_system(&info);
  for (bi, batch) in batches.iter().enumerate() {
    ctx.check_stop()?;
    ctx.message(format!("Имена и термины: часть {} из {}", bi + 1, batches.len()));
    let (synopsis, entries) = {
      let st = ctx.state.lock().unwrap();
      let entries: Vec<(usize, GlossaryEntry)> =
        batch.iter().enumerate().filter_map(|(n, &i)| st.bible.glossary.get(i).map(|g| (n + 1, g.clone()))).collect();
      (st.bible.synopsis.clone(), entries)
    };
    let refs: Vec<(usize, &GlossaryEntry)> = entries.iter().map(|(n, g)| (*n, g)).collect();
    let user = prompts::glossary_user(&synopsis, &refs);
    match ask_json(ctx, Role::Translator, &system, &user, 3000).await? {
      Some(v) => {
        let by_number: HashMap<usize, &Value> = v
          .get("entries")
          .and_then(Value::as_array)
          .map(|a| a.iter().filter_map(|e| Some((e.get("id")?.as_u64()? as usize, e))).collect())
          .unwrap_or_default();
        ctx.with_bible(|b| {
          for (n, original) in &entries {
            let Some(e) = by_number.get(n) else { continue };
            let target = json_str(e, "target");
            // The entry may have been edited meanwhile: matched by id, not by position.
            let Some(g) = b.glossary.iter_mut().find(|g| g.id == original.id) else { continue };
            if g.locked || target.is_empty() {
              continue;
            }
            g.target = target;
            let forms: Vec<String> = e
              .get("aliases")
              .and_then(Value::as_object)
              .map(|o| o.iter().filter_map(|(k, v)| Some(format!("{k} → {}", v.as_str()?.trim()))).collect())
              .unwrap_or_default();
            let note = json_str(e, "note");
            let mut parts: Vec<String> = Vec::new();
            if !g.note.is_empty() {
              parts.push(g.note.clone());
            }
            if !note.is_empty() && !g.note.contains(&note) {
              parts.push(note);
            }
            if !forms.is_empty() {
              parts.push(format!("Формы: {}", forms.join(", ")));
            }
            g.note = parts.join(". ");
          }
        });
      }
      None => ctx.log("warn", format!("Глоссарий: часть {} не удалось разобрать — эти имена переведёт переводчик по ходу", bi + 1)),
    }
    ctx.stage_advance(StageKey::Glossary, 1);
    ctx.save(true);
  }
  let left = ctx.state.lock().unwrap().bible.glossary.iter().filter(|g| g.target.is_empty()).count();
  if left > 0 {
    ctx.log("warn", format!("Без перевода в глоссарии осталось записей: {left}"));
  }
  ctx.log("info", "Глоссарий, синопсис и руководство по стилю готовы");
  Ok(true)
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn phrases_are_counted_as_whole_words() {
    let texts = vec!["Mr. Hale met Tobias Wren. Tobias smiled.".to_string(), "Wrenfield is far; Tobias Wren is near.".to_string()];
    let c = count_phrases(&texts, &["Tobias Wren".into(), "Tobias".into(), "Wren".into(), "Mr. Hale".into()]);
    assert_eq!(c["Tobias Wren"], 2);
    assert_eq!(c["Tobias"], 3);
    assert_eq!(c["Wren"], 2);
    assert_eq!(c["Mr Hale"], 1);
  }

  #[test]
  fn entities_merge_by_alias() {
    let mut g: Vec<GlossaryEntry> = Vec::new();
    merge_entities(&mut g, &[json!({"name":"Margaret","aliases":["Meg"],"kind":"character","gender":"f","description":"героиня"})]);
    merge_entities(&mut g, &[json!({"name":"Margaret Hale","aliases":["Margaret","Miss Hale"],"kind":"character","gender":null})]);
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].source, "Margaret Hale");
    assert!(g[0].aliases.contains(&"Meg".to_string()) && g[0].aliases.contains(&"Margaret".to_string()));
    assert_eq!(g[0].gender.as_deref(), Some("f"));
    merge_entities(&mut g, &[json!({"name":"Milton","kind":"place"})]);
    assert_eq!(g.len(), 2);
    assert_eq!(g[1].kind, EntryKind::Place);
  }
}

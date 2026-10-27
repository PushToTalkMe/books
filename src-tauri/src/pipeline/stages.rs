//! The text stages: translation, review with fixes, literary editing, the final consistency pass.

use super::analysis::book_info;
use super::checks;
use super::prompts::{self, Context};
use super::text::{chunks, contains_word, cut, parse_blocks, plain, uses_rendering};
use super::{AskError, Ctx, Res, Role, is_prose};
use crate::book::lang::{self, Script};
use crate::book::{UnitKind, tagged};
use crate::llm::{Endpoint, Request, estimate_tokens};
use crate::project::*;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

// ---------------------------------------------------------------- shared helpers

/// Answer tokens per source token: Cyrillic needs more tokens than Latin for the same text, and translations
/// into most languages are a little longer than the original.
fn out_factor(src: &str, tgt: &str) -> f64 {
  match (lang::script_of_language(src), lang::script_of_language(tgt)) {
    (Script::Latin, Script::Cyrillic) => 1.7,
    (Script::Cyrillic, Script::Latin) => 0.75,
    (_, Script::Han | Script::Kana | Script::Hangul) => 1.3,
    _ => 1.3,
  }
}

/// Source tokens per request: the user's choice, kept small enough that the context holds the instructions,
/// the book's context, the text and the answer.
fn chunk_budget(ctx: &Ctx, ep: &Endpoint) -> u32 {
  let opts = ctx.opts();
  let by_context = ep.context_size.saturating_sub(3000) / 3;
  opts.chunk_tokens.clamp(200, 4000).min(by_context).max(150)
}

/// How a request fits into the context: tokens for the user part of the prompt and the answer limit.
struct Fit {
  prompt_budget: u32,
  max_tokens: u32,
}

fn fit(ep: &Endpoint, system: &str, src_tokens: u32, factor: f64) -> Fit {
  let expected = (src_tokens as f64 * factor) as u32;
  let thinking = if ep.thinking { 4000 } else { 0 };
  let reserve = expected * 135 / 100 + 200 + thinking;
  let system_tokens = estimate_tokens(system);
  let prompt_budget = ep.context_size.saturating_sub(reserve + system_tokens + 150).max(src_tokens + 200);
  let max_tokens = (expected * 3 + 600 + thinking).min(ep.context_size.saturating_sub(system_tokens + prompt_budget).max(reserve));
  Fit { prompt_budget, max_tokens }
}

fn snapshot_bible(ctx: &Ctx) -> Bible {
  ctx.state.lock().unwrap().bible.clone()
}

/// Glossary entries that matter for these texts, plus the main characters (genders matter even where only
/// "she" appears).
fn relevant_glossary<'a>(bible: &'a Bible, texts: &[String]) -> Vec<&'a GlossaryEntry> {
  let mut out: Vec<&GlossaryEntry> = Vec::new();
  for g in &bible.glossary {
    let hit = texts.iter().any(|t| contains_word(t, &g.source) || g.aliases.iter().any(|a| contains_word(t, a)));
    if hit {
      out.push(g);
    }
  }
  for g in bible.glossary.iter().filter(|g| g.kind == EntryKind::Character).take(6) {
    if !out.iter().any(|x| x.id == g.id) {
      out.push(g);
    }
  }
  out.truncate(70);
  out
}

/// Words that may stay in the original script: glossary names rendered unchanged (brands, Latin terms).
fn keep_words(bible: &Bible, tgt: &str) -> Vec<String> {
  let tgt_script = lang::script_of_language(tgt);
  bible
    .glossary
    .iter()
    .filter(|g| !g.target.is_empty() && lang::main_script(&g.target).is_some_and(|s| s != tgt_script))
    .flat_map(|g| [g.target.clone(), g.source.clone()])
    .collect()
}

/// Context around units `first..=last` of a chapter: what happened before and how it was translated,
/// what comes next, the chapter, the glossary.
fn build_context<'a>(ctx: &Ctx, bible: &'a Bible, chapter: u32, ids: &[u32], with_next: bool) -> Context<'a> {
  let first = *ids.first().unwrap_or(&0);
  let last = *ids.last().unwrap_or(&0);
  let mut previous: Vec<(String, String)> = Vec::new();
  {
    let st = ctx.state.lock().unwrap();
    let mut tokens = 0;
    let mut id = first as i64 - 1;
    while id >= 0 && previous.len() < 6 && tokens < 1400 {
      let u = &ctx.book[id as usize];
      if u.chapter + 1 < chapter {
        break;
      }
      if is_prose(u.kind) {
        if let Some(t) = &st.work.units[id as usize].text {
          let pair = (cut(&plain(&u.text), 350), cut(&plain(t), 450));
          tokens += estimate_tokens(&pair.0) + estimate_tokens(&pair.1);
          previous.insert(0, pair);
        } else if !previous.is_empty() || id < first as i64 - 3 {
          // A gap in the translation: what is before it does not continue into this text.
          break;
        }
      }
      id -= 1;
    }
  }
  let next: Vec<String> = if with_next {
    ctx.book[last as usize + 1..].iter().filter(|u| u.chapter == chapter && is_prose(u.kind)).take(2).map(|u| cut(&plain(&u.text), 150)).collect()
  } else {
    Vec::new()
  };
  let mut texts: Vec<String> = ids.iter().map(|&i| plain(&ctx.book[i as usize].text)).collect();
  texts.extend(previous.iter().map(|p| p.0.clone()));
  Context {
    bible,
    glossary: relevant_glossary(bible, &texts),
    chapter_title: ctx.chapter_titles.get(chapter as usize).cloned().unwrap_or_default(),
    chapter_summary: bible.chapter_summaries.get(chapter as usize).cloned().unwrap_or_default(),
    previous,
    next,
  }
}

/// Chunks of `ids` (all of one chapter) by source tokens.
fn chunk_ids(ctx: &Ctx, ids: &[u32], max_tokens: u32) -> Vec<Vec<u32>> {
  let units: Vec<&crate::book::Unit> = ids.iter().map(|&i| &ctx.book[i as usize]).collect();
  chunks(&units, max_tokens)
}

/// A chapter and some of its unit ids.
type ChapterIds = (u32, Vec<u32>);

/// Ids grouped by chapter, in order.
fn by_chapter(ctx: &Ctx, ids: &[u32]) -> Vec<ChapterIds> {
  let mut out: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
  for &id in ids {
    out.entry(ctx.book[id as usize].chapter).or_default().push(id);
  }
  out.into_iter().collect()
}

fn source(ctx: &Ctx, id: u32) -> &str {
  &ctx.book[id as usize].text
}

/// The model's blocks mapped back to unit ids. A single block answered without its marker is taken whole.
fn blocks_to_ids(answer: &str, ids: &[u32]) -> HashMap<u32, String> {
  let parsed = parse_blocks(answer);
  let mut out = HashMap::new();
  if parsed.is_empty() && ids.len() == 1 && !answer.trim().is_empty() && !answer.contains("[[") {
    out.insert(ids[0], tagged::collapse_space(answer.trim()));
    return out;
  }
  for (n, text) in parsed {
    if n >= 1 && n <= ids.len() && !text.is_empty() {
      out.insert(ids[n - 1], text);
    }
  }
  out
}

// ---------------------------------------------------------------- translation

/// Repeated short texts (running headers, TOC entries, headings repeated in the TOC) take the translation
/// already made for the same text instead of a new request.
fn reuse_duplicates(ctx: &Ctx) -> u32 {
  let key = |s: &str| plain(s).to_lowercase().trim_matches(|c: char| !c.is_alphanumeric()).split_whitespace().collect::<Vec<_>>().join(" ");
  let mut st = ctx.state.lock().unwrap();
  let mut known: HashMap<String, String> = HashMap::new();
  for (i, u) in ctx.book.iter().enumerate() {
    if let Some(t) = &st.work.units[i].text
      && plain(&u.text).chars().count() <= 200
    {
      known.entry(key(&u.text)).or_insert_with(|| plain(t));
    }
  }
  let mut n = 0;
  for (i, u) in ctx.book.iter().enumerate() {
    let w = &st.work.units[i];
    if w.text.is_some() || w.locked || !matches!(u.kind, UnitKind::Header | UnitKind::Toc | UnitKind::Meta | UnitKind::Heading) {
      continue;
    }
    let Some(t) = known.get(&key(&u.text)) else { continue };
    // Only plain texts or a text wrapped whole in one tag (a TOC link) can take another unit's words.
    let tokens = tagged::tokenize(&u.text);
    let text = match tokens.as_slice() {
      [tagged::Token::Text(_)] => tagged::escape(t),
      [tagged::Token::Open(name, n1), tagged::Token::Text(_), tagged::Token::Close(_, n2)] if n1 == n2 => {
        format!("<{name}{n1}>{}</{name}{n1}>", tagged::escape(t))
      }
      _ => continue,
    };
    let w = &mut st.work.units[i];
    w.text = Some(text.clone());
    w.draft = Some(text);
    w.status = UnitStatus::Draft;
    n += 1;
  }
  if n > 0 {
    drop(st);
    ctx.with_work(|_| {});
  }
  n
}

pub async fn translate(ctx: &Arc<Ctx>) -> Res<()> {
  let reused = reuse_duplicates(ctx);
  let (todo, total, done) = {
    let st = ctx.state.lock().unwrap();
    let todo: Vec<u32> = (0..ctx.book.len() as u32).filter(|&i| st.work.units[i as usize].text.is_none() && !st.work.units[i as usize].locked).collect();
    let total = ctx.book.len() as u32;
    (todo.clone(), total, total - todo.len() as u32)
  };
  ctx.stage_begin(StageKey::Translate, total, done);
  if reused > 0 {
    ctx.log("info", format!("Повторяющиеся заголовки и колонтитулы: {reused} взято из уже переведённых"));
  }
  if todo.is_empty() {
    return Ok(());
  }
  let parallel = ctx.endpoint(Role::Translator).parallel.clamp(1, 16) as usize;
  // The table of contents goes last: most of its entries repeat headings translated by then.
  let (navigation, text): (Vec<ChapterIds>, Vec<ChapterIds>) = by_chapter(ctx, &todo)
    .into_iter()
    .partition(|(_, ids)| ids.iter().all(|&i| matches!(ctx.book[i as usize].kind, UnitKind::Toc | UnitKind::Meta)));
  ctx.log("info", format!("Перевод: {} фрагментов в {} главах", todo.len(), text.len() + navigation.len()));
  ctx.parallel(text, parallel, |ctx, (ch, ids)| async move { translate_chapter(&ctx, ch, ids).await }).await?;
  let again = reuse_duplicates(ctx);
  if again > 0 {
    ctx.stage_advance(StageKey::Translate, again);
  }
  let navigation: Vec<(u32, Vec<u32>)> = {
    let st = ctx.state.lock().unwrap();
    navigation
      .into_iter()
      .map(|(ch, ids)| (ch, ids.into_iter().filter(|&i| st.work.units[i as usize].text.is_none()).collect::<Vec<_>>()))
      .filter(|(_, ids)| !ids.is_empty())
      .collect()
  };
  ctx.parallel(navigation, parallel, |ctx, (ch, ids)| async move { translate_chapter(&ctx, ch, ids).await }).await?;
  ctx.save(true);
  Ok(())
}

async fn translate_chapter(ctx: &Arc<Ctx>, chapter: u32, ids: Vec<u32>) -> Res<()> {
  let ep = ctx.endpoint(Role::Translator).clone();
  let groups = chunk_ids(ctx, &ids, chunk_budget(ctx, &ep));
  let chapters = ctx.chapter_titles.len();
  for (i, group) in groups.iter().enumerate() {
    ctx.check_stop()?;
    ctx.message(format!("Глава {} из {} · перевод, часть {} из {}", chapter + 1, chapters, i + 1, groups.len()));
    translate_units(ctx, chapter, group).await?;
    ctx.stage_advance(StageKey::Translate, group.len() as u32);
    ctx.save(false);
  }
  Ok(())
}

/// Translates units, checking each answer; units whose translation fails the checks are tried again —
/// first together with a note about the problem, then one by one. What still fails is kept with its issues
/// for the review stage (or left untranslated if there is nothing at all).
pub async fn translate_units(ctx: &Arc<Ctx>, chapter: u32, ids: &[u32]) -> Res<()> {
  let info = book_info(ctx);
  let ep = ctx.endpoint(Role::Translator).clone();
  let system = prompts::translator_system(&info);
  let keep = keep_words(&snapshot_bible(ctx), &info.tgt);
  let mut pending: Vec<u32> = ids.to_vec();
  let mut best: HashMap<u32, (String, Vec<Issue>)> = HashMap::new();
  let mut feedback = String::new();
  let mut one_by_one = false;
  for attempt in 0..3u32 {
    if pending.is_empty() {
      break;
    }
    let groups: Vec<Vec<u32>> = if one_by_one || attempt == 2 { pending.iter().map(|&i| vec![i]).collect() } else { vec![pending.clone()] };
    let mut failed: Vec<u32> = Vec::new();
    for group in groups {
      ctx.check_stop()?;
      let bible = snapshot_bible(ctx);
      let context = build_context(ctx, &bible, chapter, &group, true);
      let blocks: Vec<(usize, String)> = group.iter().enumerate().map(|(n, &id)| (n + 1, source(ctx, id).to_string())).collect();
      let src_tokens: u32 = blocks.iter().map(|(_, t)| estimate_tokens(t)).sum();
      let f = fit(&ep, &system, src_tokens, out_factor(&info.src, &info.tgt));
      let user = prompts::translate_user(&info, &context, &blocks, &feedback, f.prompt_budget);
      let src_bytes: usize = blocks.iter().map(|(_, t)| t.len()).sum();
      let req = Request {
        system: system.clone(),
        user,
        temperature: (ep.temperature + 0.1 * attempt as f32).min(1.0),
        max_tokens: f.max_tokens,
        json: false,
        max_bytes: src_bytes * 5 + 1500,
      };
      match ctx.ask(Role::Translator, &req).await {
        Ok(reply) => {
          let got = blocks_to_ids(&reply.text, &group);
          for &id in &group {
            match got.get(&id) {
              Some(t) => {
                let issues = checks::check(source(ctx, id), t, &info.src, &info.tgt, &keep);
                if checks::blocking(&issues) {
                  let worse = best.get(&id).is_none_or(|(_, old)| severity_sum(old) > severity_sum(&issues));
                  if worse {
                    best.insert(id, (t.clone(), issues));
                  }
                  failed.push(id);
                } else {
                  accept_translation(ctx, id, t, issues);
                  best.remove(&id);
                }
              }
              None => failed.push(id),
            }
          }
        }
        Err(AskError::Stop(s)) => return Err(s),
        Err(AskError::Runaway(why)) => {
          ctx.log("warn", format!("Глава {}: {why} — пробую по одному абзацу", chapter + 1));
          one_by_one = true;
          failed.extend(group);
        }
      }
    }
    // What went wrong, for the next attempt.
    let mut problems: Vec<String> = failed
      .iter()
      .filter_map(|id| best.get(id))
      .flat_map(|(_, issues)| issues.iter().filter(|i| checks::blocking(std::slice::from_ref(i))).map(|i| problem_for_model(&i.kind)))
      .collect();
    problems.sort();
    problems.dedup();
    if failed.iter().any(|id| !best.contains_key(id)) {
      problems.push("some blocks were missing from the answer — every [[N]] must be present".into());
    }
    feedback = problems.join("; ");
    pending = failed;
  }
  for id in pending {
    match best.remove(&id) {
      Some((t, issues)) => {
        ctx.log("warn", format!("Фрагмент {}: перевод с замечаниями — {}", id + 1, issues.iter().map(|i| i.text.clone()).collect::<Vec<_>>().join("; ")));
        accept_translation(ctx, id, &t, issues);
      }
      None => ctx.log("warn", format!("Фрагмент {}: модель не дала перевода — остался в оригинале", id + 1)),
    }
  }
  Ok(())
}

fn severity_sum(issues: &[Issue]) -> u32 {
  issues
    .iter()
    .map(|i| match i.severity {
      Severity::Critical => 100,
      Severity::Major => 10,
      Severity::Minor => 1,
    })
    .sum()
}

/// The automatic check's finding in words a model can act on.
fn problem_for_model(kind: &str) -> String {
  match kind {
    "empty" => "a block was left empty".into(),
    "tags" => "formatting tags were lost or changed — keep every tag of the block exactly once".into(),
    "format" => "the answer contained comments or labels — write only [[N]] lines and translations".into(),
    "untranslated" => "text was left untranslated — translate everything".into(),
    "repetition" => "the same sentence was repeated several times".into(),
    other => other.to_string(),
  }
}

fn accept_translation(ctx: &Ctx, id: u32, text: &str, issues: Vec<Issue>) {
  let text = tagged::repair(source(ctx, id), text);
  ctx.with_work(|w| {
    let u = &mut w.units[id as usize];
    u.text = Some(text.clone());
    u.draft = Some(text);
    u.status = UnitStatus::Draft;
    u.issues = issues;
    u.reviewed = false;
    u.polished = false;
    u.checked = false;
  });
}

// ---------------------------------------------------------------- review

pub async fn review(ctx: &Arc<Ctx>) -> Res<()> {
  let (todo, total) = {
    let st = ctx.state.lock().unwrap();
    let candidates: Vec<u32> = (0..ctx.book.len() as u32).filter(|&i| st.work.units[i as usize].text.is_some() && !st.work.units[i as usize].locked).collect();
    let todo: Vec<u32> = candidates.iter().copied().filter(|&i| !st.work.units[i as usize].reviewed).collect();
    (todo, candidates.len() as u32)
  };
  ctx.stage_begin(StageKey::Review, total, total - todo.len() as u32);
  if todo.is_empty() {
    return Ok(());
  }
  let ep = ctx.endpoint(Role::Reviewer).clone();
  // Review answers are short: a request can carry more text than a translation one.
  let size = (chunk_budget(ctx, &ep) * 3 / 2).min(ep.context_size.saturating_sub(3500) / 3).max(200);
  let mut items: Vec<(u32, Vec<u32>)> = Vec::new();
  for (ch, ids) in by_chapter(ctx, &todo) {
    // Source and translation both count.
    for group in chunk_ids(ctx, &ids, size / 2) {
      items.push((ch, group));
    }
  }
  ctx.log("info", format!("Проверка: {} фрагментов ({} запросов), рецензент — {}", todo.len(), items.len(), ep.model));
  let parallel = ep.parallel.clamp(1, 16) as usize;
  let count = items.len();
  let numbered: Vec<(usize, (u32, Vec<u32>))> = items.into_iter().enumerate().collect();
  ctx.parallel(numbered, parallel, move |ctx, (n, (ch, ids))| async move {
    ctx.message(format!("Проверка: часть {} из {count} (глава {})", n + 1, ch + 1));
    review_units(&ctx, ch, &ids).await?;
    ctx.stage_advance(StageKey::Review, ids.len() as u32);
    ctx.save(false);
    Ok(())
  })
  .await?;
  ctx.save(true);
  let (open, fixed) = {
    let st = ctx.state.lock().unwrap();
    let all = st.work.units.iter().flat_map(|u| u.issues.iter()).filter(|i| i.stage == "review");
    all.fold((0, 0), |(o, f), i| if i.fixed { (o, f + 1) } else { (o + 1, f) })
  };
  ctx.log("info", format!("Проверка завершена: исправлено замечаний — {fixed}, осталось — {open}"));
  Ok(())
}

struct Found {
  kind: String,
  severity: Severity,
  problem: String,
  fix: String,
}

fn parse_severity(s: &str) -> Severity {
  match s.trim().to_lowercase().as_str() {
    "critical" => Severity::Critical,
    "major" => Severity::Major,
    _ => Severity::Minor,
  }
}

async fn review_units(ctx: &Arc<Ctx>, chapter: u32, ids: &[u32]) -> Res<()> {
  let info = book_info(ctx);
  let ep = ctx.endpoint(Role::Reviewer).clone();
  let bible = snapshot_bible(ctx);
  let keep = keep_words(&bible, &info.tgt);
  let current: Vec<(u32, String)> = {
    let st = ctx.state.lock().unwrap();
    ids.iter().filter_map(|&id| st.work.units[id as usize].text.clone().map(|t| (id, t))).collect()
  };
  let ids: Vec<u32> = current.iter().map(|(id, _)| *id).collect();
  let blocks: Vec<(usize, String, String, Vec<String>)> = current
    .iter()
    .enumerate()
    .map(|(n, (id, t))| {
      let hints: Vec<String> = checks::check(source(ctx, *id), t, &info.src, &info.tgt, &keep).into_iter().map(|i| i.text).collect();
      (n + 1, source(ctx, *id).to_string(), t.clone(), hints)
    })
    .collect();
  let context = build_context(ctx, &bible, chapter, &ids, false);
  let system = prompts::reviewer_system(&info);
  let src_tokens: u32 = blocks.iter().map(|b| estimate_tokens(&b.1) + estimate_tokens(&b.2)).sum();
  let budget = ep.context_size.saturating_sub(estimate_tokens(&system) + 2600).max(src_tokens + 300);
  let user = prompts::review_user(&info, &context, &blocks, budget);
  let mut found: HashMap<u32, Vec<Found>> = HashMap::new();
  let mut parsed_ok = false;
  for attempt in 0..2 {
    let req = Request {
      system: system.clone(),
      user: if attempt == 0 { user.clone() } else { format!("{user}\n\nAnswer with valid JSON only.") },
      temperature: 0.1,
      max_tokens: 2500 + if ep.thinking { 4000 } else { 0 },
      json: true,
      max_bytes: 40_000,
    };
    match ctx.ask(Role::Reviewer, &req).await {
      Ok(reply) => {
        let Some(v) = super::text::parse_json(&reply.text) else { continue };
        parsed_ok = true;
        for item in v.get("issues").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
          let n = item.get("id").and_then(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim_matches(['[', ']']).parse().ok()))).unwrap_or(0) as usize;
          if n == 0 || n > ids.len() {
            continue;
          }
          let problem = super::text::json_str(&item, "problem");
          if problem.is_empty() {
            continue;
          }
          found.entry(ids[n - 1]).or_default().push(Found {
            kind: super::text::json_str(&item, "kind"),
            severity: parse_severity(&super::text::json_str(&item, "severity")),
            problem,
            fix: super::text::json_str(&item, "fix"),
          });
        }
        break;
      }
      Err(AskError::Stop(s)) => return Err(s),
      Err(AskError::Runaway(_)) => {}
    }
  }
  if !parsed_ok {
    ctx.log("warn", format!("Глава {}: ответ рецензента не удалось разобрать — фрагменты {}–{} без проверки", chapter + 1, ids[0] + 1, ids[ids.len() - 1] + 1));
  }

  // Serious problems are fixed now; style remarks go to the editor.
  let mut to_fix: Vec<(u32, Vec<String>)> = Vec::new();
  for (id, t) in &current {
    let mut problems: Vec<String> = found
      .get(id)
      .map(|v| {
        v.iter()
          .filter(|f| f.severity >= Severity::Major)
          .map(|f| if f.fix.is_empty() { format!("{} ({})", f.problem, f.kind) } else { format!("{} ({}). Suggested: {}", f.problem, f.kind, f.fix) })
          .collect()
      })
      .unwrap_or_default();
    for i in checks::check(source(ctx, *id), t, &info.src, &info.tgt, &keep) {
      if i.severity >= Severity::Major {
        problems.push(format!("{} ({})", i.text, i.kind));
      }
    }
    if !problems.is_empty() {
      to_fix.push((*id, problems));
    }
  }
  let fixed = if to_fix.is_empty() { HashMap::new() } else { fix_units(ctx, Role::Reviewer, chapter, &to_fix).await? };

  ctx.with_work(|w| {
    for (id, t) in &current {
      let u = &mut w.units[*id as usize];
      if u.locked {
        continue;
      }
      let new_text = fixed.get(id).cloned();
      let mut issues: Vec<Issue> = found
        .get(id)
        .map(|v| {
          v.iter()
            .map(|f| Issue {
              kind: f.kind.clone(),
              severity: f.severity,
              text: f.problem.clone(),
              stage: "review".into(),
              fixed: new_text.is_some() && f.severity >= Severity::Major,
            })
            .collect()
        })
        .unwrap_or_default();
      let final_text = new_text.unwrap_or_else(|| t.clone());
      issues.extend(checks::check(source(ctx, *id), &final_text, &info.src, &info.tgt, &keep));
      u.text = Some(final_text);
      u.issues = issues;
      u.reviewed = true;
      if u.status == UnitStatus::Draft {
        u.status = UnitStatus::Reviewed;
      }
    }
  });
  if !fixed.is_empty() {
    ctx.log("info", format!("Глава {}: исправлено фрагментов после проверки — {}", chapter + 1, fixed.len()));
  }
  Ok(())
}

/// Asks the model of `role` to correct units given their problems. Returns the corrections that pass the
/// automatic checks.
async fn fix_units(ctx: &Arc<Ctx>, role: Role, chapter: u32, items: &[(u32, Vec<String>)]) -> Res<HashMap<u32, String>> {
  let info = book_info(ctx);
  let ep = ctx.endpoint(role).clone();
  let bible = snapshot_bible(ctx);
  let keep = keep_words(&bible, &info.tgt);
  let system = prompts::translator_system(&info);
  let mut out: HashMap<u32, String> = HashMap::new();
  // Requests of a sensible size.
  let size = chunk_budget(ctx, &ep);
  let mut groups: Vec<Vec<&(u32, Vec<String>)>> = vec![Vec::new()];
  let mut tokens = 0;
  for item in items {
    let t = estimate_tokens(source(ctx, item.0)) * 2;
    if tokens + t > size && !groups.last().unwrap().is_empty() {
      groups.push(Vec::new());
      tokens = 0;
    }
    tokens += t;
    groups.last_mut().unwrap().push(item);
  }
  for group in groups.into_iter().filter(|g| !g.is_empty()) {
    ctx.check_stop()?;
    let ids: Vec<u32> = group.iter().map(|(id, _)| *id).collect();
    let blocks: Vec<(usize, String, String, Vec<String>)> = {
      let st = ctx.state.lock().unwrap();
      group
        .iter()
        .enumerate()
        .map(|(n, (id, problems))| (n + 1, source(ctx, *id).to_string(), st.work.units[*id as usize].text.clone().unwrap_or_default(), problems.clone()))
        .collect()
    };
    let context = build_context(ctx, &bible, chapter, &ids, false);
    let src_tokens: u32 = blocks.iter().map(|b| estimate_tokens(&b.1)).sum();
    let f = fit(&ep, &system, src_tokens * 2, out_factor(&info.src, &info.tgt) / 2.0);
    let user = prompts::fix_user(&info, &context, &blocks, f.prompt_budget);
    let src_bytes: usize = blocks.iter().map(|b| b.1.len()).sum();
    let req = Request { system: system.clone(), user, temperature: 0.3, max_tokens: f.max_tokens, json: false, max_bytes: src_bytes * 5 + 1500 };
    match ctx.ask(role, &req).await {
      Ok(reply) => {
        for (id, text) in blocks_to_ids(&reply.text, &ids) {
          let issues = checks::check(source(ctx, id), &text, &info.src, &info.tgt, &keep);
          if !checks::blocking(&issues) {
            out.insert(id, tagged::repair(source(ctx, id), &text));
          }
        }
      }
      Err(AskError::Stop(s)) => return Err(s),
      Err(AskError::Runaway(why)) => ctx.log("warn", format!("Исправление не удалось: {why}")),
    }
  }
  Ok(out)
}

// ---------------------------------------------------------------- literary editing

pub async fn polish(ctx: &Arc<Ctx>) -> Res<()> {
  let (todo, total) = {
    let st = ctx.state.lock().unwrap();
    let candidates: Vec<u32> = (0..ctx.book.len() as u32)
      .filter(|&i| st.work.units[i as usize].text.is_some() && !st.work.units[i as usize].locked && is_prose(ctx.book[i as usize].kind))
      .collect();
    let todo: Vec<u32> = candidates.iter().copied().filter(|&i| !st.work.units[i as usize].polished).collect();
    (todo, candidates.len() as u32)
  };
  ctx.stage_begin(StageKey::Polish, total, total - todo.len() as u32);
  if todo.is_empty() {
    return Ok(());
  }
  let ep = ctx.endpoint(Role::Editor).clone();
  ctx.log("info", format!("Редактура: {} фрагментов, редактор — {}", todo.len(), ep.model));
  let parallel = ep.parallel.clamp(1, 16) as usize;
  ctx.parallel(by_chapter(ctx, &todo), parallel, |ctx, (ch, ids)| async move { polish_chapter(&ctx, ch, ids).await }).await?;
  ctx.save(true);
  Ok(())
}

async fn polish_chapter(ctx: &Arc<Ctx>, chapter: u32, ids: Vec<u32>) -> Res<()> {
  let info = book_info(ctx);
  let ep = ctx.endpoint(Role::Editor).clone();
  let system = prompts::editor_system(&info);
  let groups = chunk_ids(ctx, &ids, chunk_budget(ctx, &ep) * 3 / 4);
  let chapters = ctx.chapter_titles.len();
  for (gi, group) in groups.iter().enumerate() {
    ctx.check_stop()?;
    ctx.message(format!("Глава {} из {} · редактура, часть {} из {}", chapter + 1, chapters, gi + 1, groups.len()));
    let bible = snapshot_bible(ctx);
    let keep = keep_words(&bible, &info.tgt);
    let current: Vec<(u32, String, Vec<String>)> = {
      let st = ctx.state.lock().unwrap();
      group
        .iter()
        .filter_map(|&id| {
          let u = &st.work.units[id as usize];
          let notes: Vec<String> = u.issues.iter().filter(|i| !i.fixed && i.stage == "review").map(|i| i.text.clone()).collect();
          u.text.clone().map(|t| (id, t, notes))
        })
        .collect()
    };
    let ids: Vec<u32> = current.iter().map(|c| c.0).collect();
    if ids.is_empty() {
      continue;
    }
    let blocks: Vec<(usize, String, String, Vec<String>)> =
      current.iter().enumerate().map(|(n, (id, t, notes))| (n + 1, source(ctx, *id).to_string(), t.clone(), notes.clone())).collect();
    let context = build_context(ctx, &bible, chapter, &ids, false);
    let src_tokens: u32 = blocks.iter().map(|b| estimate_tokens(&b.1)).sum();
    let f = fit(&ep, &system, src_tokens * 2, out_factor(&info.src, &info.tgt) / 2.0);
    let user = prompts::polish_user(&info, &context, &blocks, f.prompt_budget);
    let src_bytes: usize = blocks.iter().map(|b| b.2.len()).sum();
    let req = Request { system: system.clone(), user, temperature: (ep.temperature + 0.1).min(1.0), max_tokens: f.max_tokens, json: false, max_bytes: src_bytes * 3 + 1500 };
    let polished = match ctx.ask(Role::Editor, &req).await {
      Ok(reply) => blocks_to_ids(&reply.text, &ids),
      Err(AskError::Stop(s)) => return Err(s),
      Err(AskError::Runaway(why)) => {
        ctx.log("warn", format!("Глава {}: редактура части пропущена — {why}", chapter + 1));
        HashMap::new()
      }
    };
    let mut changed = 0;
    ctx.with_work(|w| {
      for (id, old, _) in &current {
        let u = &mut w.units[*id as usize];
        if u.locked {
          continue;
        }
        if let Some(new) = polished.get(id) {
          let new = tagged::repair(source(ctx, *id), new);
          let issues = checks::check(source(ctx, *id), &new, &info.src, &info.tgt, &keep);
          // An edit must not lose or invent content: it stays close to the old length.
          let (a, b) = (plain(old).chars().count() as f64, plain(&new).chars().count() as f64);
          let sane = a < 40.0 || (b / a > 0.8 && b / a < 1.3);
          if !checks::blocking(&issues) && sane && tagged::check(source(ctx, *id), &new).is_ok() {
            if new != *old {
              changed += 1;
            }
            u.text = Some(new);
            u.issues.retain(|i| i.stage != "check");
            u.issues.extend(issues);
            u.status = UnitStatus::Polished;
          }
        }
        u.polished = true;
      }
    });
    ctx.stage_advance(StageKey::Polish, group.len() as u32);
    ctx.save(false);
    if changed > 0 {
      log::info!("chapter {chapter}: {changed} units polished");
    }
  }
  Ok(())
}

// ---------------------------------------------------------------- the final pass

pub async fn final_pass(ctx: &Arc<Ctx>) -> Res<()> {
  let info = book_info(ctx);
  let bible = snapshot_bible(ctx);
  let keep = keep_words(&bible, &info.tgt);
  let (todo, total) = {
    let st = ctx.state.lock().unwrap();
    let candidates: Vec<u32> = (0..ctx.book.len() as u32).filter(|&i| st.work.units[i as usize].text.is_some() && !st.work.units[i as usize].locked).collect();
    let todo: Vec<u32> = candidates.iter().copied().filter(|&i| !st.work.units[i as usize].checked).collect();
    (todo, candidates.len() as u32)
  };
  ctx.stage_begin(StageKey::Final, total, total - todo.len() as u32);
  if todo.is_empty() {
    return Ok(());
  }
  ctx.message("Сверка имён и терминов по всей книге");
  // The glossary forms that must appear where the original names them.
  let names: Vec<&GlossaryEntry> = bible.glossary.iter().filter(|g| !g.target.trim().is_empty() && g.source.chars().count() >= 3).collect();
  let mut problems: Vec<(u32, Vec<String>)> = Vec::new();
  {
    let st = ctx.state.lock().unwrap();
    for &id in &todo {
      let Some(t) = &st.work.units[id as usize].text else { continue };
      let src = plain(source(ctx, id));
      let tr = plain(t);
      let mut list: Vec<String> = Vec::new();
      for g in &names {
        if contains_word(&src, &g.source) && !uses_rendering(&tr, &g.target) && !uses_rendering(&tr, &g.source) {
          list.push(format!(
            "\"{}\" must be rendered as \"{}\" (inflected as needed) — unless the translation deliberately refers to it with a pronoun or another legitimate form, then keep it",
            g.source, g.target
          ));
        }
      }
      for i in checks::check(source(ctx, id), t, &info.src, &info.tgt, &keep) {
        if checks::blocking(std::slice::from_ref(&i)) {
          list.push(format!("{} ({})", i.text, i.kind));
        }
      }
      if !list.is_empty() {
        problems.push((id, list));
      }
    }
  }
  let mut fixed_total = 0;
  for (ch, ids) in by_chapter(ctx, &problems.iter().map(|p| p.0).collect::<Vec<_>>()) {
    ctx.check_stop()?;
    let items: Vec<(u32, Vec<String>)> = problems.iter().filter(|p| ids.contains(&p.0)).cloned().collect();
    let fixed = fix_units(ctx, Role::Translator, ch, &items).await?;
    fixed_total += fixed.len();
    ctx.with_work(|w| {
      for (id, text) in fixed {
        let u = &mut w.units[id as usize];
        if u.locked {
          continue;
        }
        u.text = Some(text);
        u.issues.push(Issue { kind: "consistency".into(), severity: Severity::Major, text: "Исправлено при финальной сверке".into(), stage: "final".into(), fixed: true });
      }
    });
    ctx.save(false);
  }
  ctx.with_work(|w| {
    for &id in &todo {
      w.units[id as usize].checked = true;
    }
  });
  ctx.stage_advance(StageKey::Final, todo.len() as u32);
  ctx.save(true);
  let untranslated = ctx.state.lock().unwrap().work.units.iter().filter(|u| u.text.is_none()).count();
  ctx.log(
    "info",
    format!(
      "Финальная сверка: найдено расхождений — {}, исправлено — {fixed_total}{}",
      problems.len(),
      if untranslated > 0 { format!("; без перевода фрагментов — {untranslated}") } else { String::new() }
    ),
  );
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn blocks_map_to_ids() {
    let m = blocks_to_ids("[[1]]\nА\n[[2]]\nБ\n[[7]]\nлишний", &[10, 11]);
    assert_eq!(m.len(), 2);
    assert_eq!(m[&10], "А");
    let single = blocks_to_ids("Просто перевод без метки", &[5]);
    assert_eq!(single[&5], "Просто перевод без метки");
  }

  #[test]
  fn fit_keeps_answer_room() {
    let ep = Endpoint {
      id: "a".into(),
      name: "a".into(),
      kind: crate::llm::EndpointKind::Ollama,
      url: "http://x".into(),
      model: "m".into(),
      api_key: String::new(),
      context_size: 8192,
      temperature: 0.4,
      parallel: 1,
      thinking: false,
    };
    let f = fit(&ep, &"x".repeat(3000), 1000, 1.7);
    assert!(f.max_tokens >= 1700 * 135 / 100);
    assert!(f.prompt_budget + f.max_tokens + 800 <= 8192 + 200, "{} {}", f.prompt_budget, f.max_tokens);
  }
}

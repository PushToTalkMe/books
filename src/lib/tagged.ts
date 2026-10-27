// Tagged text from the core: "<i1>…</i1>", "<br6/>", "<x7/>"; literal "<" and ">" come as "&lt;" "&gt;".
// The parser never fails: anything that isn't a well-formed tag stays text. Mirrors src-tauri/src/book/tagged.rs.

export type TaggedNode =
  | { type: 'text'; text: string }
  | { type: 'el'; name: string; n: number; children: TaggedNode[] }
  | { type: 'empty'; name: string; n: number };

type Token =
  | { t: 'text'; text: string }
  | { t: 'open' | 'close' | 'empty'; name: string; n: number; raw: string };

// Models sometimes write "< i1 >" or "<I1>"; the core accepts them, so do we.
const TAG = /<\s*(\/?)\s*([A-Za-z]{1,4})(\d{1,4})\s*(\/?)\s*>/g;

export const unescapeText = (s: string): string => s.replace(/&lt;/g, '<').replace(/&gt;/g, '>');

function tokenize(input: string): Token[] {
  const out: Token[] = [];
  let last = 0;
  for (const m of input.matchAll(TAG)) {
    const closing = m[1] !== '';
    const empty = m[4] !== '';
    if (closing && empty) continue; // "</i1/>" is not a tag
    const start = m.index ?? 0;
    if (start > last) out.push({ t: 'text', text: unescapeText(input.slice(last, start)) });
    const name = m[2].toLowerCase();
    const n = Number(m[3]);
    out.push({ t: closing ? 'close' : empty ? 'empty' : 'open', name, n, raw: m[0] });
    last = start + m[0].length;
  }
  if (last < input.length) out.push({ t: 'text', text: unescapeText(input.slice(last)) });
  return out;
}

interface Frame {
  name: string;
  n: number;
  children: TaggedNode[];
}

export function parseTagged(input: string): TaggedNode[] {
  const root: TaggedNode[] = [];
  const stack: Frame[] = [];
  const target = (): TaggedNode[] => (stack.length ? stack[stack.length - 1].children : root);
  const pushText = (text: string) => {
    const list = target();
    const prev = list[list.length - 1];
    if (prev && prev.type === 'text') prev.text += text;
    else list.push({ type: 'text', text });
  };
  const closeTop = () => {
    const f = stack.pop();
    if (f) target().push({ type: 'el', name: f.name, n: f.n, children: f.children });
  };

  for (const tok of tokenize(input)) {
    if (tok.t === 'text') pushText(tok.text);
    else if (tok.t === 'empty') target().push({ type: 'empty', name: tok.name, n: tok.n });
    else if (tok.t === 'open') stack.push({ name: tok.name, n: tok.n, children: [] });
    else {
      let at = stack.length - 1;
      while (at >= 0 && !(stack[at].name === tok.name && stack[at].n === tok.n)) at--;
      if (at < 0) {
        pushText(tok.raw); // stray closing tag: show it as text
        continue;
      }
      while (stack.length > at) closeTop();
    }
  }
  while (stack.length) closeTop(); // unclosed tags end with the text
  return root;
}

/** Tag tokens of a text, e.g. ["<i1>", "</i1>", "<br2/>"], for comparing a translation with its source. */
export function tagList(input: string): string[] {
  return tokenize(input)
    .filter((t): t is Extract<Token, { t: 'open' | 'close' | 'empty' }> => t.t !== 'text')
    .map((t) => (t.t === 'open' ? `<${t.name}${t.n}>` : t.t === 'close' ? `</${t.name}${t.n}>` : `<${t.name}${t.n}/>`));
}

export interface TagDiff {
  missing: string[];
  extra: string[];
}

/** Tags present in the source but not in the translation, and the other way round. */
export function compareTags(source: string, translation: string): TagDiff {
  const count = (list: string[]) => list.reduce((m, t) => m.set(t, (m.get(t) ?? 0) + 1), new Map<string, number>());
  const a = count(tagList(source));
  const b = count(tagList(translation));
  const missing: string[] = [];
  const extra: string[] = [];
  for (const [t, k] of a) if ((b.get(t) ?? 0) < k) missing.push(t);
  for (const [t, k] of b) if ((a.get(t) ?? 0) < k) extra.push(t);
  return { missing, extra };
}

/** Malformed markup in an edited text: closing tags with no opening one, tags left open. */
export function tagProblems(input: string): string[] {
  const problems: string[] = [];
  const open: string[] = [];
  for (const tok of tokenize(input)) {
    if (tok.t === 'open') open.push(`${tok.name}${tok.n}`);
    else if (tok.t === 'close') {
      const key = `${tok.name}${tok.n}`;
      const at = open.lastIndexOf(key);
      if (at < 0) {
        problems.push(`лишний закрывающий тег </${key}>`);
        continue;
      }
      for (const k of open.splice(at)) if (k !== key) problems.push(`тег <${k}> не закрыт`);
    }
  }
  for (const k of open) problems.push(`тег <${k}> не закрыт`);
  return problems;
}

/** The text without tags, for search and length estimates. */
export function plainText(input: string): string {
  return tokenize(input)
    .map((t) => (t.t === 'text' ? t.text : t.t === 'empty' && t.name === 'br' ? '\n' : ''))
    .join('');
}

// Scanned sample books for the browser mock: printed pages (original text written for this demo), their layout,
// page pictures drawn on a canvas, and the comparison with what the control OCR reads.
import { plainText } from '../lib/tagged';
import type { BlockKind, Format, GlossaryEntry, OcrControlResult, PageStatus, ProjectOptions, Rect, ScanBlock, ScanKind } from './types';

export interface PrintedBlock {
  kind: BlockKind;
  /** Tagged text as printed. */
  text: string;
  /** Its translation, for the sample translator. */
  t: string;
  variant?: 'title' | 'author' | 'imprint';
  art?: 'cloud' | 'kettle' | 'glasshouse';
  /** How the sample recognizer read it, when not perfectly. */
  ocr?: {
    kind?: BlockKind;
    raw?: string;
    text?: string;
    control?: string;
    flags?: string[];
    confidence?: number;
    edited?: boolean;
  };
}

export interface ScanBookSeed {
  id: string;
  title: string;
  authors: string[];
  format: Format;
  scan: ScanKind;
  fileName: string;
  sourceLang: string;
  targetLang: string;
  options: Partial<ProjectOptions>;
  pages: PrintedBlock[][];
  /** Status of each page when the sample starts; null — nothing recognized yet. */
  recognized: PageStatus[] | null;
  engine: string;
  synopsis: string;
  style: string;
  glossary: Omit<GlossaryEntry, 'id'>[];
}

const P = (s: string, t: string, ocr?: PrintedBlock['ocr']): PrintedBlock => ({ kind: 'paragraph', text: s, t, ocr });
const head = (s: string, t: string, ocr?: PrintedBlock['ocr']): PrintedBlock => ({ kind: 'heading', text: s, t, ocr });
const runningHead = (s: string, t: string): PrintedBlock => ({ kind: 'header', text: s, t });
const pageNo = (n: number): PrintedBlock => ({ kind: 'pageNumber', text: String(n), t: String(n) });

const DIFFERS = 'Расходится с контрольным распознаванием';
const LOW = 'Низкая уверенность распознавания';

// ---------------------------------------------------------------- A Field Guide to Small Weather (checked by the user)

const WEATHER_HEAD = runningHead('A FIELD GUIDE TO SMALL WEATHER', 'ПУТЕВОДИТЕЛЬ ПО МАЛЕНЬКОЙ ПОГОДЕ');

const weather: ScanBookSeed = {
  id: 'weather',
  title: 'A Field Guide to Small Weather',
  authors: ['Harriet Lowell'],
  format: 'pdf',
  scan: 'pdfImages',
  fileName: 'A Field Guide to Small Weather.pdf',
  sourceLang: 'en',
  targetLang: 'ru',
  options: { quality: 'standard', pauseAfterOcr: true },
  recognized: ['checked', 'checked', 'corrected', 'recognized', 'recognized', 'recognized', 'recognized', 'recognized'],
  engine: 'glm-ocr · исправлено: gemma3:27b',
  synopsis: 'Шутливый «полевой определитель» погоды, которая случается в лужах, на кухне и в карманах: наблюдения, советы начинающим, стихи.',
  style: 'Неторопливая ироничная интонация старого научного справочника; обращение к читателю на «вы».',
  glossary: [
    { source: 'small weather', target: 'маленькая погода', kind: 'term', gender: 'f', note: 'главное понятие книги', aliases: [], count: 9, locked: false },
    { source: 'Fernhill', target: 'Фернхилл', kind: 'place', gender: 'm', note: 'дом автора', aliases: [], count: 2, locked: false },
    { source: 'kettle front', target: 'чайниковый фронт', kind: 'term', gender: 'm', note: 'шутливый термин', aliases: [], count: 1, locked: false },
  ],
  pages: [
    [
      { kind: 'heading', variant: 'title', text: 'A FIELD GUIDE TO SMALL WEATHER', t: 'ПУТЕВОДИТЕЛЬ ПО МАЛЕНЬКОЙ ПОГОДЕ' },
      { kind: 'other', variant: 'author', text: 'Harriet Lowell', t: 'Гарриет Лоуэлл' },
      { kind: 'picture', art: 'cloud', text: '', t: '' },
      { kind: 'other', variant: 'imprint', text: 'Fernhill Press · 1931', t: 'Издательство «Фернхилл» · 1931' },
    ],
    [
      WEATHER_HEAD,
      head('I. On Puddles', 'I. О лужах'),
      P(
        'A puddle is a small sky that has decided to stay. Look into one on a still morning and you will find the clouds moving more slowly there, as if the water were remembering them rather than reflecting them.',
        'Лужа — это маленькое небо, которое решило остаться. Загляните в неё тихим утром, и вы увидите, что облака там плывут медленнее, будто вода не отражает их, а вспоминает.',
      ),
      P(
        'After rain, a single drop will often wait at the end of a branch for a long time, choosing its moment. Children who watch it closely are said to become excellent at waiting for buses.',
        'После дождя одна капля часто подолгу ждёт на кончике ветки, выбирая момент. Говорят, дети, которые внимательно за ней следят, потом прекрасно умеют ждать автобус.',
      ),
      pageNo(2),
    ],
    [
      WEATHER_HEAD,
      P(
        'The observer needs very little equipment: a notebook, a pencil that has been sharpened twice, and the patience to wait for a weather that is not in any hurry.',
        'Наблюдателю почти ничего не нужно: тетрадь, дважды заточенный карандаш и терпение, чтобы дождаться погоды, которая никуда не спешит.',
      ),
      P(
        'Frost on a window is best observed before breakfast, when it still believes it is a fern. By ten o’clock it has usually given up the idea and become water again.',
        'Иней на окне лучше всего наблюдать до завтрака, пока он ещё уверен, что он папоротник. К десяти часам он обычно оставляет эту мысль и снова становится водой.',
        {
          raw: 'Frost on a window is best observed before breakfast, when it still beIieves it is a fern. By ten o’clock it has usually given up the idea and become water again.',
          control: 'Frost on a window is best observed before breakfast, when it still believes it is a fern. By ten o’clock it has usually given up the idea and become water again.',
          flags: [DIFFERS],
          confidence: 0.86,
          edited: true,
        },
      ),
      P(
        'A careful record kept for a year will show that small weather has seasons of its own, which do not always agree with the calendar on the kitchen wall.',
        'Аккуратные записи за год покажут, что у маленькой погоды свои времена года, и они не всегда совпадают с календарём на кухонной стене.',
      ),
      pageNo(3),
    ],
    [
      WEATHER_HEAD,
      P(
        'The breeze that lives under garden benches is rarely noticed. It is shy, it smells faintly of cut grass, and it will lift a single page of a forgotten newspaper without disturbing the rest.',
        'Ветерок, что живёт под садовыми скамейками, редко кто замечает. Он робок, чуть пахнет скошенной травой и умеет приподнять одну страницу забытой газеты, не потревожив остальные.',
      ),
      P(
        'Mist that gathers in a hollow at dusk should not be disturbed. It has come a long way, usually from the river, and it intends to leave before anyone is awake.',
        'Туман, собравшийся в низине в сумерках, тревожить не следует. Он проделал долгий путь, обычно от реки, и собирается уйти до того, как все проснутся.',
        {
          raw: 'Mist that gathers in a hollow at dusk should not be disturbed. It has come a long way, usual1y from the river, and it intends to leave before anyone is awake.',
          text: 'Mist that gathers in a hollow at dusk should not be disturbed. It has come a long way, usual1y from the river, and it intends to leave before anyone is awake.',
          control: 'Mist that gathers in a hollow at dusk should not be disturbed. It has come a long way, usually from the river, and it intends to leave before anyone is awake.',
          flags: [DIFFERS, LOW],
          confidence: 0.71,
        },
      ),
      {
        kind: 'note',
        text: '<i1>* The author’s own kitchen, Fernhill, in the wet spring of 1929.</i1>',
        t: '<i1>* Кухня самого автора, Фернхилл, дождливая весна 1929 года.</i1>',
        ocr: { kind: 'paragraph', flags: ['Похоже на сноску: мелкий шрифт внизу страницы — проверьте тип блока'], confidence: 0.88 },
      },
      pageNo(4),
    ],
    [
      WEATHER_HEAD,
      head('II. Indoor Climates', 'II. Комнатный климат', {
        raw: 'Il. Indoor Climates',
        flags: ['Текстовая модель исправила номер главы: «Il» → «II»'],
        confidence: 0.82,
      }),
      P(
        'Some kettles produce their own climate. Over a long afternoon a kitchen may develop a mild fog, a warm front near the stove and a persistent drizzle on the inside of the glass.',
        'Некоторые чайники создают собственный климат. За долгий день на кухне может образоваться лёгкий туман, тёплый фронт у плиты и затяжная морось на внутренней стороне стекла.',
      ),
      P(
        'Condensation on a cold jug is an excellent subject for beginners. It appears in minutes, keeps still while it is drawn, and disappears without a fuss when the lesson is over.',
        'Испарина на холодном кувшине — отличный предмет для начинающих. Она появляется за несколько минут, не шевелится, пока её рисуют, и спокойно исчезает, когда урок окончен.',
        {
          raw: 'Condensation on a cold jug is an excellent subject for beginners. It appears in min- utes, keeps still while it is drawn, and disappears without a fuss when the lesson is over.',
          flags: ['Склеен перенос слова: «min- utes» → «minutes»'],
          confidence: 0.9,
        },
      ),
      pageNo(5),
    ],
    [
      WEATHER_HEAD,
      P(
        'Dust in a beam of sunlight behaves like a slow snowfall that has forgotten which way is down. It is the most reliable weather indoors and the least appreciated.',
        'Пылинки в солнечном луче ведут себя как медленный снегопад, забывший, где низ. Это самая надёжная погода в доме и самая недооценённая.',
      ),
      {
        kind: 'verse',
        text: '<i1>Rain on the roof and rain on the sill,</i1><br2/><i3>the clouds go home but the puddles stay still.</i3>',
        t: '<i1>Дождь по крыше, дождь по окну,</i1><br2/><i3>тучи уходят, а лужи — ни шагу.</i3>',
        ocr: { kind: 'paragraph', flags: ['Похоже на стихи: короткие строки по центру — проверьте тип блока'], confidence: 0.91 },
      },
      P(
        'Wind in a chimney is the same wind that crosses the moor, only it has been obliged to speak in a smaller voice. It complains, as anyone would.',
        'Ветер в дымоходе — тот же ветер, что гуляет по пустоши, только ему пришлось говорить тише. Он жалуется, как жаловался бы любой.',
      ),
      pageNo(6),
    ],
    [
      WEATHER_HEAD,
      P(
        'A kitchen in winter is best observed from the doorway. Step inside too quickly and the whole system collapses into ordinary steam.',
        'Зимнюю кухню лучше наблюдать с порога. Войдёшь слишком быстро — и вся система обрушится в обыкновенный пар.',
      ),
      { kind: 'picture', art: 'kettle', text: '', t: '' },
      {
        kind: 'caption',
        text: '<i1>Fig. 2. A kettle front over the kitchen table.</i1>',
        t: '<i1>Рис. 2. Чайниковый фронт над кухонным столом.</i1>',
        ocr: {
          raw: '<i1>Fig. 2. A kettle front over the kitchen tab1e.</i1>',
          control: 'Fig. 2. A kettle front over the kitchen table.',
          flags: [DIFFERS],
          confidence: 0.84,
        },
      },
      pageNo(7),
    ],
    [
      WEATHER_HEAD,
      head('III. Weather in Pockets', 'III. Погода в карманах'),
      P(
        'The weather inside a coat pocket is generally settled and warm. Occasional showers of crumbs have been recorded, but storms are almost unknown.',
        'Погода в кармане пальто обычно устойчивая и тёплая. Изредка отмечаются ливни из крошек, но бури там почти не случаются.',
      ),
      P(
        'Readers who wish to begin at once may start with their own pockets. Turn them out on the table, record what the season has left there, and put everything back exactly as it was.',
        'Читатели, желающие начать немедленно, могут начать с собственных карманов. Выверните их на стол, запишите, что оставило там время года, и сложите всё обратно точно так же, как было.',
      ),
      pageNo(8),
    ],
  ],
};

// ---------------------------------------------------------------- Letters from the Glasshouse (not recognized yet)

const letters: ScanBookSeed = {
  id: 'glasshouse',
  title: 'Letters from the Glasshouse',
  authors: ['Oona Fairweather'],
  format: 'epub',
  scan: 'epubImages',
  fileName: 'Letters from the Glasshouse.epub',
  sourceLang: 'en',
  targetLang: 'ru',
  options: { quality: 'fast', review: false, pauseAfterOcr: true },
  recognized: null,
  engine: 'glm-ocr · исправлено: gemma3:27b',
  synopsis: 'Письма садовницы подруге: оранжерея, растения со своим характером, соседи и погода за стеклом.',
  style: 'Тёплая разговорная интонация частных писем; обращение к подруге на «ты».',
  glossary: [
    { source: 'Agnes', target: 'Агнес', kind: 'character', gender: 'f', note: 'адресат писем', aliases: [], count: 2, locked: false },
    { source: 'the glasshouse', target: 'оранжерея', kind: 'place', gender: 'f', note: '', aliases: ['glasshouse'], count: 3, locked: false },
  ],
  pages: [
    [
      { kind: 'heading', variant: 'title', text: 'LETTERS FROM THE GLASSHOUSE', t: 'ПИСЬМА ИЗ ОРАНЖЕРЕИ' },
      { kind: 'other', variant: 'author', text: 'Edited by Oona Fairweather', t: 'Под редакцией Уны Фэруэзер' },
      { kind: 'picture', art: 'glasshouse', text: '', t: '' },
      { kind: 'other', variant: 'imprint', text: 'Second edition', t: 'Второе издание' },
    ],
    [
      head('First Letter', 'Письмо первое'),
      P(
        'Dear Agnes, the tomatoes have opinions this year. They lean towards the door every morning as if expecting a visitor, and I have stopped turning the pots back.',
        'Дорогая Агнес, у помидоров в этом году появились собственные взгляды. Каждое утро они клонятся к двери, будто ждут гостя, и я перестала разворачивать горшки обратно.',
      ),
      P(
        'The glass sings when the wind is from the east. It is not a pleasant song, but it is a faithful one, and I have come to rely on it more than on the wireless.',
        'Когда ветер с востока, стекло поёт. Песня не слишком приятная, зато верная, и я теперь полагаюсь на неё больше, чем на радио.',
      ),
      pageNo(2),
    ],
    [
      P(
        'Your seeds arrived in an envelope that had clearly been opened and closed again by someone with very careful fingers. Three of them have already sprouted, which I take as forgiveness.',
        'Твои семена пришли в конверте, который явно открыли и снова заклеили очень аккуратными пальцами. Три уже проросли — я считаю это прощением.',
        {
          raw: 'Your seeds arrived in an envelope that had clearly been opened and c1osed again by someone with very careful fingers. Three of them have already sprouted, which I take as forgiveness.',
          flags: ['Текстовая модель исправила распознавание: «c1osed» → «closed»'],
          confidence: 0.87,
        },
      ),
      P(
        'I have begun to keep the watering can full overnight, so that the water is the same temperature as the room. The ferns approve; the cactus says nothing, as usual.',
        'Я стала оставлять лейку полной на ночь, чтобы вода была одной температуры с комнатой. Папоротники одобряют; кактус, как обычно, молчит.',
      ),
      pageNo(3),
    ],
    [
      head('Second Letter', 'Письмо второе'),
      P(
        'On Sunday the vicar came to see the orchid and stayed for two hours. He said very little about the orchid and a great deal about his brother in Canada.',
        'В воскресенье викарий пришёл посмотреть на орхидею и пробыл два часа. Об орхидее он сказал очень мало, а о своём брате в Канаде — очень много.',
      ),
      pageNo(4),
    ],
    [
      P(
        'Write soon, and tell me whether the lemon tree survived the journey. If it did not, tell me gently, and tell me after you have told me something else.',
        'Пиши скорее и расскажи, пережило ли лимонное дерево дорогу. Если нет — скажи мягко, и сначала расскажи что-нибудь другое.',
      ),
      { kind: 'other', text: '— Margaret', t: '— Маргарет' },
      pageNo(5),
    ],
  ],
};

export const SCAN_SEEDS: ScanBookSeed[] = [weather, letters];

// ---------------------------------------------------------------- layout

export const PAGE_W = 1000;
export const PAGE_H = 1414;
const MARGIN_X = 110;
const TEXT_W = PAGE_W - 2 * MARGIN_X;
const SERIF = "Georgia, 'Times New Roman', serif";

interface Style {
  font: string;
  size: number;
  lineHeight: number;
  align: 'left' | 'center';
  indent: number;
  before: number;
  after: number;
}

const style = (font: string, size: number, lineHeight: number, align: Style['align'], indent = 0, before = 0, after = 0): Style => ({
  font: `${font} ${size}px ${SERIF}`,
  size,
  lineHeight,
  align,
  indent,
  before,
  after,
});

const STYLES = {
  title: style('bold', 44, 58, 'center', 0, 200, 24),
  author: style('normal', 28, 38, 'center', 0, 6, 60),
  imprint: style('normal', 21, 30, 'center', 0, 60),
  heading: style('bold', 32, 44, 'center', 0, 34, 26),
  paragraph: style('normal', 25, 38, 'left', 42, 0, 10),
  verse: style('italic', 25, 38, 'center', 0, 16, 26),
  caption: style('italic', 21, 30, 'center', 0, 8, 26),
  note: style('italic', 19, 28, 'left'),
  header: style('normal', 16, 22, 'center'),
  pageNumber: style('normal', 19, 26, 'center'),
  other: style('normal', 24, 34, 'center', 0, 16, 16),
} satisfies Record<string, Style>;

function styleOf(b: PrintedBlock): Style {
  if (b.variant) return STYLES[b.variant];
  switch (b.kind) {
    case 'heading':
    case 'paragraph':
    case 'verse':
    case 'caption':
    case 'note':
    case 'header':
    case 'pageNumber':
      return STYLES[b.kind];
    default:
      return STYLES.other;
  }
}

export interface Laid {
  block: PrintedBlock;
  bbox: Rect;
  style: Style | null;
  lines: { text: string; x: number; y: number }[];
}

let measurer: CanvasRenderingContext2D | null = null;
function measure(): CanvasRenderingContext2D {
  if (!measurer) {
    const ctx = document.createElement('canvas').getContext('2d');
    if (!ctx) throw new Error('Canvas недоступен');
    measurer = ctx;
  }
  return measurer;
}

function wrap(ctx: CanvasRenderingContext2D, text: string, width: number, firstIndent: number): string[] {
  const words = text.split(/\s+/).filter(Boolean);
  const lines: string[] = [];
  let line = '';
  for (const w of words) {
    const candidate = line ? `${line} ${w}` : w;
    const limit = lines.length === 0 ? width - firstIndent : width;
    if (line && ctx.measureText(candidate).width > limit) {
      lines.push(line);
      line = w;
    } else line = candidate;
  }
  if (line) lines.push(line);
  return lines;
}

/** Text lines of a block placed from `top`; returns the block and the y after it. */
function placeText(b: PrintedBlock, st: Style, top: number): { laid: Laid; bottom: number } {
  const ctx = measure();
  ctx.font = st.font;
  const lines: Laid['lines'] = [];
  let y = top;
  let x0 = PAGE_W;
  let x1 = 0;
  for (const segment of plainText(b.text).split('\n')) {
    const wrapped = wrap(ctx, segment, TEXT_W, st.indent);
    wrapped.forEach((text, i) => {
      const w = ctx.measureText(text).width;
      const x = st.align === 'center' ? (PAGE_W - w) / 2 : MARGIN_X + (i === 0 && lines.length === 0 ? st.indent : 0);
      lines.push({ text, x, y: y + st.size });
      x0 = Math.min(x0, x);
      x1 = Math.max(x1, x + w);
      y += st.lineHeight;
    });
  }
  const bbox: Rect = [Math.round(x0 - 6), Math.round(top + st.size * 0.12), Math.round(x1 + 6), Math.round(y - st.lineHeight + st.size * 1.32)];
  return { laid: { block: b, bbox, style: st, lines }, bottom: y };
}

const layouts = new Map<PrintedBlock[], Laid[]>();

/** Where each block of a printed page lies, in reading order. */
export function layoutPage(blocks: PrintedBlock[]): Laid[] {
  const cached = layouts.get(blocks);
  if (cached) return cached;
  const out = new Map<PrintedBlock, Laid>();
  let y = 110;
  // Notes sit at the bottom, above the page number.
  const notes = blocks.filter((b) => b.kind === 'note');
  let noteTop = PAGE_H - 120 - notes.reduce((h, b) => h + placeText(b, styleOf(b), 0).bottom, 0);
  for (const b of blocks) {
    const st = styleOf(b);
    if (b.kind === 'header') out.set(b, placeText(b, st, 46).laid);
    else if (b.kind === 'pageNumber') out.set(b, placeText(b, st, PAGE_H - 92).laid);
    else if (b.kind === 'note') {
      const placed = placeText(b, st, noteTop);
      out.set(b, placed.laid);
      noteTop = placed.bottom;
    } else if (b.kind === 'picture') {
      const w = 520;
      const h = 300;
      y += 24;
      out.set(b, { block: b, bbox: [(PAGE_W - w) / 2, y, (PAGE_W + w) / 2, y + h], style: null, lines: [] });
      y += h + 12;
    } else {
      const placed = placeText(b, st, y + st.before);
      out.set(b, placed.laid);
      y = placed.bottom + st.after;
    }
  }
  const laid = blocks.flatMap((b) => {
    const l = out.get(b);
    return l ? [l] : [];
  });
  layouts.set(blocks, laid);
  return laid;
}

// ---------------------------------------------------------------- pictures

function drawArt(ctx: CanvasRenderingContext2D, art: NonNullable<PrintedBlock['art']>, [x0, y0, x1, y1]: Rect): void {
  const cx = (x0 + x1) / 2;
  const cy = (y0 + y1) / 2;
  ctx.save();
  ctx.strokeStyle = '#3a342d';
  ctx.lineWidth = 3;
  ctx.lineCap = 'round';
  ctx.beginPath();
  if (art === 'cloud') {
    ctx.arc(cx - 80, cy - 20, 50, Math.PI * 0.5, Math.PI * 1.5);
    ctx.arc(cx - 20, cy - 70, 70, Math.PI, Math.PI * 1.9);
    ctx.arc(cx + 70, cy - 30, 55, Math.PI * 1.35, Math.PI * 0.5);
    ctx.closePath();
    for (let i = -3; i <= 3; i++) {
      ctx.moveTo(cx + i * 34, cy + 55);
      ctx.lineTo(cx + i * 34 - 12, cy + 105);
    }
  } else if (art === 'kettle') {
    ctx.ellipse(cx, cy + 40, 110, 80, 0, Math.PI * 1.05, Math.PI * 1.95, true);
    ctx.moveTo(cx - 100, cy + 70);
    ctx.lineTo(cx + 100, cy + 70);
    ctx.moveTo(cx + 95, cy + 20);
    ctx.lineTo(cx + 170, cy - 30);
    ctx.moveTo(cx - 60, cy - 30);
    ctx.quadraticCurveTo(cx, cy - 110, cx + 60, cy - 30);
    for (let i = 0; i < 3; i++) {
      const sx = cx + 180 + i * 18;
      ctx.moveTo(sx, cy - 50);
      ctx.bezierCurveTo(sx - 20, cy - 80, sx + 20, cy - 100, sx, cy - 130);
    }
  } else {
    ctx.moveTo(cx - 170, cy + 110);
    ctx.lineTo(cx - 170, cy - 30);
    ctx.lineTo(cx, cy - 120);
    ctx.lineTo(cx + 170, cy - 30);
    ctx.lineTo(cx + 170, cy + 110);
    ctx.closePath();
    for (let i = -2; i <= 2; i++) {
      ctx.moveTo(cx + i * 68, cy - 30 - (2 - Math.abs(i)) * 36);
      ctx.lineTo(cx + i * 68, cy + 110);
    }
    ctx.moveTo(cx - 170, cy + 40);
    ctx.lineTo(cx + 170, cy + 40);
  }
  ctx.stroke();
  ctx.restore();
}

const pictures = new Map<string, Promise<ArrayBuffer>>();

/** The page as a PNG, drawn like a slightly yellowed scan. */
export function pagePicture(key: string, blocks: PrintedBlock[], binding: boolean): Promise<ArrayBuffer> {
  let picture = pictures.get(key);
  if (!picture) {
    picture = draw(blocks, binding);
    pictures.set(key, picture);
  }
  return picture.then((b) => b.slice(0));
}

async function draw(blocks: PrintedBlock[], binding: boolean): Promise<ArrayBuffer> {
  const canvas = document.createElement('canvas');
  canvas.width = PAGE_W;
  canvas.height = PAGE_H;
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('Canvas недоступен');
  ctx.fillStyle = '#f7f3e8';
  ctx.fillRect(0, 0, PAGE_W, PAGE_H);
  if (binding) {
    const g = ctx.createLinearGradient(0, 0, 70, 0);
    g.addColorStop(0, 'rgba(60, 50, 30, 0.22)');
    g.addColorStop(1, 'rgba(60, 50, 30, 0)');
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, 70, PAGE_H);
  }
  ctx.fillStyle = '#26221d';
  ctx.textBaseline = 'alphabetic';
  for (const l of layoutPage(blocks)) {
    if (l.block.art) {
      drawArt(ctx, l.block.art, l.bbox);
      continue;
    }
    if (!l.style) continue;
    ctx.font = l.style.font;
    if (l.block.kind === 'note') {
      ctx.fillRect(MARGIN_X, l.bbox[1] - 12, 120, 1.5);
    }
    for (const line of l.lines) ctx.fillText(line.text, line.x, line.y);
  }
  const blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('Не удалось нарисовать страницу'))), 'image/png'));
  return blob.arrayBuffer();
}

export function toBase64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

// ---------------------------------------------------------------- recognition

/** The sample recognizer's reading of a page. */
export function recognizedBlocks(blocks: PrintedBlock[]): ScanBlock[] {
  return layoutPage(blocks).map((l, i) => {
    const b = l.block;
    const o = b.ocr ?? {};
    const text = b.kind === 'picture' ? '' : (o.text ?? b.text);
    return {
      id: i + 1,
      kind: o.kind ?? b.kind,
      bbox: l.bbox,
      text,
      raw: b.kind === 'picture' ? '' : (o.raw ?? text),
      control: o.control ?? null,
      confidence: o.confidence ?? 0.9 + ((i * 37) % 9) / 100,
      flags: [...(o.flags ?? [])],
      edited: o.edited ?? false,
      lineHeight: l.style?.lineHeight ?? null,
      align: l.style?.align ?? null,
    };
  });
}

const normalise = (s: string) =>
  s
    .toLowerCase()
    .replace(/[‘’“”"'`]/g, '')
    .replace(/[–—-]/g, ' ')
    .replace(/[^\p{L}\p{N}\s]/gu, '')
    .replace(/\s+/g, ' ')
    .trim();

function similarity(a: string, b: string): number {
  if (a === b) return 1;
  if (!a.length || !b.length) return 0;
  let prev = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i++) {
    const cur = [i];
    for (let j = 1; j <= b.length; j++) cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    prev = cur;
  }
  return 1 - prev[b.length] / Math.max(a.length, b.length);
}

/** Flags blocks whose text the control OCR read differently; returns how many. */
export function applyControl(blocks: ScanBlock[], result: OcrControlResult): number {
  const sx = PAGE_W / Math.max(1, result.width);
  const sy = PAGE_H / Math.max(1, result.height);
  let differing = 0;
  for (const b of blocks) {
    if (b.kind === 'picture' || !b.text) continue;
    const [x0, y0, x1, y1] = b.bbox;
    const reading = result.lines
      .filter((l) => {
        const cx = ((l.bbox[0] + l.bbox[2]) / 2) * sx;
        const cy = ((l.bbox[1] + l.bbox[3]) / 2) * sy;
        return cx >= x0 - 8 && cx <= x1 + 8 && cy >= y0 - 8 && cy <= y1 + 8;
      })
      .map((l) => l.text)
      .join(' ')
      .trim();
    if (!reading || similarity(normalise(plainText(b.text)), normalise(reading)) >= 0.95) continue;
    b.control = reading;
    if (!b.flags.includes(DIFFERS)) b.flags.push(DIFFERS);
    differing++;
  }
  return differing;
}

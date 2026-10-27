// Sample books for the browser mock. All text here is original, written for this demo.
import type { Format, GlossaryEntry, Issue, ProjectOptions, UnitKind } from './types';

export interface Pair {
  s: string;
  t: string;
}

export interface SeedUnit extends Pair {
  kind?: UnitKind;
  issues?: Issue[];
}

export interface ChapterSeed {
  title: string;
  titleT: string;
  summary: string;
  /** Hand-written units; the rest of the chapter is generated from the book's pool. */
  units?: SeedUnit[];
  generated?: number;
}

export interface BookSeed {
  id: string;
  title: string;
  authors: string[];
  format: Format;
  fileName: string;
  sourceLang: string;
  targetLang: string;
  declaredLang: string | null;
  detectedLang: string | null;
  warnings: string[];
  options: Partial<ProjectOptions>;
  pool: Pair[];
  chapters: ChapterSeed[];
  synopsis: string;
  style: string;
  glossary: Omit<GlossaryEntry, 'id'>[];
}

const issue = (kind: string, severity: Issue['severity'], text: string, stage: Issue['stage'] = 'check', fixed = false): Issue => ({
  kind,
  severity,
  text,
  stage,
  fixed,
});

// ---------------------------------------------------------------- 1. The Lighthouse Keeper's Almanac (running)

const almanacPool: Pair[] = [
  { s: 'The tide went out further than anyone remembered.', t: 'Отлив ушёл дальше, чем помнил кто-либо.' },
  { s: 'Marta climbed the stairs again and counted them twice.', t: 'Марта снова поднялась по лестнице и дважды пересчитала ступени.' },
  { s: 'Nobody in the village spoke of the schooner after dark.', t: 'После наступления темноты о шхуне в деревне не говорили.' },
  { s: 'The lamp needed trimming every four hours, storm or no storm.', t: 'Фитиль приходилось подрезать каждые четыре часа — хоть в бурю, хоть в штиль.' },
  { s: 'Pell wrote three letters to the mainland and received no answer to any of them.', t: 'Пелл написал на большую землю три письма и не получил ответа ни на одно.' },
  { s: 'The chapel bell rang once, although the rope had been taken down in autumn.', t: 'Колокол часовни ударил один раз, хотя верёвку сняли ещё осенью.' },
  { s: 'Mrs Ashdown began to keep her umbrella by the door.', t: 'Миссис Эшдаун стала держать зонт у самой двери.' },
  { s: 'Tobias said little and ate less.', t: 'Тобиас говорил мало, а ел ещё меньше.' },
  { s: 'Snow fell on the sea and did not melt at once.', t: 'Снег падал на море и таял не сразу.' },
  { s: 'The Almanac grew heavier, though Marta wrote nothing new in it.', t: 'Альманах становился тяжелее, хотя Марта ничего нового в него не вписывала.' },
  { s: 'Every evening the harbour showed one light more than the evening before.', t: 'Каждый вечер в гавани загоралось на один огонь больше, чем накануне.' },
  { s: 'She dreamed of a table laid for two.', t: 'Ей снился стол, накрытый на двоих.' },
  { s: 'The fishermen mended nets they had no intention of using.', t: 'Рыбаки чинили сети, которыми не собирались пользоваться.' },
  { s: 'A gull sat on the bowsprit of the <i1>Patience</i1> for a week and never once cried out.', t: 'Неделю на бушприте «<i1>Терпения</i1>» просидела чайка и ни разу не крикнула.' },
  { s: 'The wind kept to the south, warm and patient.', t: 'Ветер держался южный — тёплый и терпеливый.' },
  { s: 'Somewhere below the cliffs a door opened and closed.', t: 'Где-то под утёсами открылась и закрылась дверь.' },
  { s: 'Pell took to sleeping in the harbour office.', t: 'Пелл стал ночевать в конторе гавани.' },
  { s: 'The children invented a game in which one of them was the sea.', t: 'Дети придумали игру, в которой кто-нибудь один был морем.' },
  { s: 'Marta began to answer the letter, and then thought better of it.', t: 'Марта начала было отвечать на письмо, но передумала.' },
  { s: 'No one could say afterwards on which night the ice came.', t: 'Потом никто не мог сказать, в какую ночь пришёл лёд.' },
];

const almanac: BookSeed = {
  id: 'almanac',
  title: "The Lighthouse Keeper's Almanac",
  authors: ['Iris Calloway'],
  format: 'epub',
  fileName: "The Lighthouse Keeper's Almanac.epub",
  sourceLang: 'en',
  targetLang: 'ru',
  declaredLang: 'en',
  detectedLang: 'en',
  warnings: [],
  options: { quality: 'standard', review: true, polish: false, chunkTokens: 1200, notes: 'Марта и Тобиас говорят друг другу «ты». Название шхуны — «Терпение», в кавычках-ёлочках.' },
  pool: almanacPool,
  synopsis:
    'На маленький северный остров Хэрроумир море каждую весну возвращает что-нибудь потерянное, а дочь смотрителя маяка Марта Велл записывает всё в тетрадь, которую отец называет Альманахом. Однажды в гавань под всеми парусами входит шхуна «Терпение», пропавшая одиннадцать лет назад, — без команды, со столом, накрытым на двоих. Начальник гавани Эдвин Пелл находит в старом реестре имя шкипера — Дж. Велл, а Марта вскрывает письмо с зелёной печатью и узнаёт в нём собственный почерк.',
  style:
    'Тихая, чуть сказочная проза с британской сдержанностью и сухим юмором. Повествование от третьего лица, близко к Марте. Короткие фразы чередуются с длинными описательными. Диалоги — через тире, реплики живые, без канцелярита. Марта и отец на «ты»; соседи обращаются друг к другу «миссис», «мистер». Морские термины переводить точно, но без перегрузки. Английские меры и реалии сохранять.',
  chapters: [
    {
      title: 'The Almanac',
      titleT: 'Альманах',
      summary: 'Весной море возвращает на Хэрроумир шхуну «Терпение», пропавшую одиннадцать лет назад. Марта первой видит её с галереи маяка и записывает это в Альманах.',
      units: [
        { kind: 'heading', s: 'Chapter One. The Almanac', t: 'Глава первая. Альманах' },
        { s: 'Every spring the sea gave back something it had borrowed, and every spring Marta Vell wrote it down.', t: 'Каждую весну море возвращало что-нибудь из того, что брало взаймы, и каждую весну Марта Велл это записывала.' },
        {
          s: 'Her father called the book <i1>the Almanac</i1>, though it held no tides and no phases of the moon, only a careful list of returned things: a boot, a brass key, a doll with one glass eye, a letter sealed with green wax that nobody on Harrowmere had dared to open.',
          t: 'Отец называл эту книгу <i1>Альманахом</i1>, хотя в ней не было ни приливов, ни фаз луны — только аккуратный перечень возвращённого: сапог, латунный ключ, кукла с одним стеклянным глазом, письмо под зелёной сургучной печатью, которое никто на Хэрроумире так и не решился вскрыть.',
        },
        { s: '“You write it all down as if the sea were a neighbour,” said Tobias, warming his hands at the lamp-room stove.', t: '— Ты всё записываешь так, будто море — соседка, — сказал Тобиас, грея руки у печки в фонарном помещении.' },
        { s: '“It is a neighbour,” Marta said. “A rude one. It never knocks.”', t: '— Соседка и есть, — ответила Марта. — Только невоспитанная. Никогда не стучится.' },
        { s: 'The lighthouse stood on the northern spur of the island, where the wind arrived first and left last.', t: 'Маяк стоял на северном мысу острова, куда ветер прилетал первым и откуда уходил последним.' },
        {
          s: 'From the gallery you could see the whole of Harrowmere: the chapel with its crooked bell, the drying sheds, the twelve houses that turned their backs to the weather like cattle in a storm.',
          t: 'С галереи был виден весь Хэрроумир: часовня с покосившимся колоколом, сушильные сараи, двенадцать домов, повернувшихся спиной к непогоде, как скот в бурю.',
        },
        {
          s: 'Beyond them lay the harbour, and beyond the harbour nothing at all until Norway, or so the fishermen said, though none of them had ever been there.',
          t: 'За ними лежала гавань, а за гаванью — ничего до самой Норвегии; так, по крайней мере, говорили рыбаки, хотя никто из них там не бывал.',
        },
        {
          s: 'On the morning the <i1>Patience</i1> came back, Marta was the first to see her.<a2>1</a2>',
          t: 'Утром, когда вернулась «<i1>Терпеливая</i1>», Марта первой её заметила.<a2>1</a2>',
          issues: [issue('glossary', 'major', 'Название шхуны передано как «Терпеливая», а в глоссарии — «Терпение».')],
        },
        { s: 'She had been gone eleven years.', t: 'Одиннадцать лет о ней не было никаких вестей.' },
        {
          s: 'There was no crew on deck, no smoke from the galley, and yet the schooner came round the point under full sail, as neatly as if a harbour pilot stood at the wheel.',
          t: 'На палубе не было ни души, из камбуза не шёл дым, и всё же шхуна обогнула мыс под всеми парусами — так чисто, будто у штурвала стоял лоцман.',
        },
        {
          s: 'Marta did not run down the stairs. She counted them, as she always did, one hundred and fourteen, and only at the bottom did she let herself breathe.',
          t: 'Марта не сбежала по лестнице. Она пересчитала ступени, как всегда, — сто четырнадцать — и только внизу позволила себе вздохнуть.',
        },
        {
          kind: 'verse',
          s: '<i1>Salt in the rigging and salt in the bread,</i1><br2/><i3>the sea keeps the living and lends us the dead.</i3>',
          t: '<i1>Соль на снастях и соль на столе,</i1><br2/><i3>живых держит море, а мёртвых вернёт по весне.</i3>',
        },
        { s: 'The harbour was already full of people when she reached it.', t: 'Когда она добралась до гавани, там уже собрался народ.' },
        { s: 'Mrs Ashdown had brought her umbrella, though it was not raining, and held it before her like a sword.', t: 'Миссис Эшдаун прихватила зонт, хотя дождя не было, и держала его перед собой, как шпагу.' },
        { s: '“Nobody touches her,” said the harbourmaster, Edwin Pell, “until the Company has been told.”', t: '— Никто к ней не прикасается, — сказал начальник гавани Эдвин Пелл, — пока не известят Компанию.' },
        { s: '“The Company has been dead for thirty years,” someone answered from the back.', t: '— Компания уже тридцать лет как приказала долго жить, — отозвался кто-то из задних рядов.' },
        { s: '“Then it will not mind waiting.”', t: '— Значит, подождать она не откажется.' },
        {
          s: "Marta looked at the schooner's hull, at the weed that should have grown there and had not, and she thought of the letter with the green seal, which was still upstairs in the Almanac, pressed between March and April.",
          t: 'Марта смотрела на корпус шхуны — на водоросли, которые должны были его облепить, но не облепили, — и думала о письме с зелёной печатью: оно так и лежало наверху, в Альманахе, между мартом и апрелем.',
        },
        {
          kind: 'note',
          s: '<sup1>1</sup1> The schooner <i2>Patience</i2> was registered in Harrowmere in the year the old pier was built.',
          t: '<sup1>1</sup1> Шхуна «<i2>Терпение</i2>» была приписана к Хэрроумиру в год постройки старого пирса.',
        },
        { s: 'That night the lamp burned blue for a minute and a half.<x1/> Tobias swore it was the oil.', t: 'В ту ночь фонарь полторы минуты горел синим.<x1/> Тобиас клялся, что дело в масле.' },
        { s: 'Marta wrote it down anyway.', t: 'Марта всё равно это записала.' },
      ],
    },
    {
      title: 'The Harbourmaster',
      titleT: 'Начальник гавани',
      summary: 'Эдвин Пелл осматривает шхуну: в каюте стол накрыт на двоих, хлеб свежий, один стул ещё тёплый. В реестре 1887 года шкипером «Терпения» значится Дж. Велл.',
      units: [
        { kind: 'heading', s: 'Chapter Two. The Harbourmaster', t: 'Глава вторая. Начальник гавани' },
        { s: 'Edwin Pell had kept the harbour for twenty-two years and had never once been surprised by it.', t: 'Эдвин Пелл заведовал гаванью двадцать два года и ни разу не позволил ей себя удивить.' },
        {
          s: "He kept a ledger too, a thicker and duller one than Marta's, in which ships arrived, paid their dues and departed, as ships ought to.",
          t: 'Он тоже вёл книгу — толще и скучнее Мартиной: в ней суда приходили, платили сборы и уходили, как и подобает судам.',
        },
        { s: 'The <i1>Patience</i1> had paid nothing.', t: '«<i1>Терпение</i1>» не заплатило ничего.' },
        {
          s: 'He walked her deck at noon with a lantern he did not need, because the hold was dark in a way that daylight could not reach.',
          t: 'В полдень он обошёл палубу с фонарём, который был ему не нужен: трюм был тёмен так, что дневной свет туда не доставал.',
        },
        { s: "In the captain's cabin the table was laid for two. The bread had not gone stale.", t: 'В капитанской каюте стол был накрыт на двоих. Хлеб не зачерствел.' },
        { s: '“Well?” called Mrs Ashdown from the quay.', t: '— Ну что? — крикнула с причала миссис Эшдаун.' },
        { s: '“Supper,” said Pell. “Somebody was expecting company.”', t: '— Ужин, — сказал Пелл. — Кто-то ждал гостей.' },
        { s: 'He did not mention the chair that was still warm.', t: 'О том, что один стул ещё тёплый, он умолчал.' },
        {
          s: 'Later, in the harbour office, he took down the register for 1887 and ran his finger along the column of names until it stopped of its own accord.',
          t: 'Позже, в конторе гавани, он снял с полки реестр за 1887 год и вёл пальцем по столбцу имён, пока палец не остановился сам.',
        },
        {
          s: '<b1>Master: J. Vell.</b1>',
          t: '<b1>Шкипер: Дж. Велл.</b1>',
          issues: [issue('names', 'minor', 'Инициал «J.» передан как «Дж.»: уточните в глоссарии полное имя шкипера.')],
        },
        { s: 'Pell closed the register very gently, the way one closes a door on a sleeping child.', t: 'Пелл закрыл реестр очень бережно — так закрывают дверь в комнату, где спит ребёнок.' },
        { s: "Then he went to find the keeper's daughter.", t: 'Потом пошёл искать дочь смотрителя.' },
      ],
    },
    {
      title: 'Green Wax',
      titleT: 'Зелёный сургуч',
      summary: 'Марта вскрывает письмо с зелёной печатью и узнаёт собственный почерк: это список возвращённых морем вещей, а последняя строка датирована будущей весной — «Смотритель».',
      units: [
        { kind: 'heading', s: 'Chapter Three. Green Wax', t: 'Глава третья. Зелёный сургуч' },
        {
          s: 'Marta had always imagined that when the moment came she would open the letter at once, with a knife, like a sensible person.',
          t: 'Марта всегда представляла, что, когда придёт время, она сразу вскроет письмо ножом, как разумный человек.',
        },
        { s: 'Instead she sat with it on her knees for the better part of an hour while the kettle boiled dry.', t: 'Вместо этого она почти час просидела с ним на коленях, пока чайник не выкипел.' },
        {
          s: 'The wax bore a crest she did not know: a hand holding a key, and beneath it a word worn too smooth to read.',
          t: 'На сургуче был незнакомый герб: рука, держащая ключ, а под ней слово, стёртое так, что не прочесть.',
        },
        {
          s: '“Open it or give it to me,” said Tobias. “One or the other. I am too old for suspense.”',
          t: '— Открой или отдай мне, — сказал Тобиас. — Я слишком стар для неизвестности.',
          issues: [issue('omission', 'major', 'Пропущена фраза «One or the other.» («Одно из двух»).')],
        },
        { s: 'She opened it.', t: 'Она открыла.' },
        {
          s: 'Inside was a single sheet, and on the sheet a list, and Marta knew the hand at once, because it was her own.',
          t: 'Внутри был один листок, на листке — список, и Марта сразу узнала почерк, потому что это был её собственный.',
        },
        { s: '<i1>A boot. A brass key. A doll with one glass eye.</i1>', t: '<i1>Сапог. Латунный ключ. Кукла с одним стеклянным глазом.</i1>' },
        {
          s: 'The list went on, item after item, every one of them a thing she had written in the Almanac, in the same order, with the same small hesitations of the pen.',
          t: 'Список продолжался, пункт за пунктом, и всё это она когда-то вписала в Альманах — в том же порядке, с теми же мелкими запинками пера.',
        },
        { s: 'The last line was dated next spring.', t: 'Последняя строка была датирована будущей весной.' },
        { s: 'It read: <i1>The keeper.</i1>', t: 'В ней значилось: <i1>Смотритель.</i1>' },
        { s: 'Tobias did not ask what it said. He had seen her face.', t: 'Тобиас не спросил, что там написано. Он видел её лицо.' },
        {
          s: "Outside, the wind changed, and for the first time in Marta's memory it came from the south.",
          t: 'Снаружи переменился ветер, и впервые на памяти Марты он задул с юга.',
        },
      ],
    },
    { title: 'A Southern Wind', titleT: 'Южный ветер', summary: 'Южный ветер не стихает. Пелл пишет на большую землю, но ответа нет; остров словно отрезан от мира.', generated: 42 },
    { title: 'The Bell Without a Rope', titleT: 'Колокол без верёвки', summary: 'Колокол часовни звонит, хотя верёвку давно сняли. Жители делают вид, что ничего не слышали.', generated: 38 },
    { title: 'Company', titleT: 'Гости', summary: 'Миссис Эшдаун приходит на маяк с зонтом и рассказывает о Компании и о шкипере, которого помнит девочкой.', generated: 45 },
    {
      title: 'The Long Winter',
      titleT: 'Долгая зима',
      summary: 'Зима не кончается. Каждый вечер в гавани загорается на один огонь больше. Марта перечитывает Альманах и сверяет его со списком из письма.',
      generated: 1250,
    },
    { title: 'Ice', titleT: 'Лёд', summary: 'Приходит лёд и запирает «Терпение» в гавани. Пелл переселяется в контору.', generated: 40 },
    { title: 'The Inventory', titleT: 'Опись', summary: 'Марта и Пелл составляют опись шхуны и находят ключ с тем же гербом, что на печати.', generated: 44 },
    { title: 'The Master', titleT: 'Шкипер', summary: 'Тобиас рассказывает о брате, который ушёл на «Терпении» и не вернулся.', generated: 39 },
    { title: 'One Hundred and Fourteen Steps', titleT: 'Сто четырнадцать ступеней', summary: 'Ночью на лестнице маяка оказывается на одну ступень больше.', generated: 36 },
    { title: 'The Last Line', titleT: 'Последняя строка', summary: 'Весна. Марта решает, кто станет смотрителем, и вписывает в Альманах последнюю строку сама.', generated: 41 },
  ],
  glossary: [
    { source: 'Marta Vell', target: 'Марта Велл', kind: 'character', gender: 'f', note: 'дочь смотрителя маяка, главная героиня', aliases: ['Marta'], count: 214, locked: true },
    { source: 'Tobias Vell', target: 'Тобиас Велл', kind: 'character', gender: 'm', note: 'смотритель маяка, отец Марты', aliases: ['Tobias', 'the keeper'], count: 131, locked: true },
    { source: 'Edwin Pell', target: 'Эдвин Пелл', kind: 'character', gender: 'm', note: 'начальник гавани', aliases: ['Pell', 'the harbourmaster'], count: 96, locked: true },
    { source: 'the Almanac', target: 'Альманах', kind: 'term', gender: 'm', note: 'тетрадь Марты, куда она записывает возвращённое морем', aliases: ['Almanac'], count: 71, locked: true },
    { source: 'Harrowmere', target: 'Хэрроумир', kind: 'place', gender: 'm', note: 'остров, где стоит маяк', aliases: [], count: 58, locked: true },
    { source: 'Patience', target: '«Терпение»', kind: 'other', gender: 'n', note: 'шхуна, вернувшаяся через одиннадцать лет', aliases: ['the schooner'], count: 44, locked: false },
    { source: 'Mrs Ashdown', target: 'миссис Эшдаун', kind: 'character', gender: 'f', note: 'соседка, всегда с зонтом', aliases: ['Ashdown'], count: 37, locked: false },
    { source: 'harbour office', target: 'контора гавани', kind: 'term', gender: 'f', note: '', aliases: [], count: 14, locked: false },
    { source: 'the Company', target: 'Компания', kind: 'organization', gender: 'f', note: 'старая торговая компания, давно закрытая', aliases: [], count: 12, locked: false },
    { source: 'lamp room', target: 'фонарное помещение', kind: 'term', gender: 'n', note: 'верхняя комната маяка с фонарём', aliases: ['lamp-room'], count: 9, locked: false },
    { source: 'J. Vell', target: 'Дж. Велл', kind: 'character', gender: 'm', note: 'шкипер «Терпения» по реестру 1887 года', aliases: [], count: 3, locked: false },
  ],
};

// ---------------------------------------------------------------- 2. Salt and Clockwork (waiting for the glossary check)

const saltPool: Pair[] = [
  { s: 'The scales in the Salt Office were never quite level.', t: 'Весы в Соляной палате никогда не стояли ровно.' },
  { s: 'Wren wrote the figures twice, once for the ledger and once for herself.', t: 'Рен записывала цифры дважды: один раз в гроссбух, другой — для себя.' },
  { s: "The clockmaker's box ticked whenever it rained.", t: 'Шкатулка часовщика тикала всякий раз, когда шёл дождь.' },
  { s: 'Barges loaded with grey salt crowded the canal by the old customs house.', t: 'Баржи с серой солью теснились в канале у старой таможни.' },
  { s: 'Nobody in Brack trusted a clock they had not wound themselves.', t: 'Никто в Бракке не доверял часам, которые не заводил сам.' },
  { s: 'The Duchess sent her compliments and a purse of coins that weighed too little.', t: 'Герцогиня передала поклон и кошелёк с монетами, который весил слишком мало.' },
  { s: 'At high water the lower streets became rivers, and by noon the rivers became streets again.', t: 'В большую воду нижние улицы превращались в реки, а к полудню реки снова становились улицами.' },
  { s: 'Mister Abernathy kept his hat on even indoors, as if the roof might leave without warning.', t: 'Мистер Эбернети не снимал шляпу даже в помещении, словно крыша могла уйти не попрощавшись.' },
  { s: 'Wren opened the box with a hairpin and immediately wished she had not.', t: 'Рен открыла шкатулку шпилькой и тут же об этом пожалела.' },
  { s: 'Somewhere inside the mechanism, something small and patient was counting.', t: 'Где-то внутри механизма что-то маленькое и терпеливое вело счёт.' },
];

const salt: BookSeed = {
  id: 'salt',
  title: 'Salt and Clockwork',
  authors: ['Theodora Quill', 'Ben Aldous'],
  format: 'fb2',
  fileName: 'Salt and Clockwork.fb2',
  sourceLang: 'en',
  targetLang: 'ru',
  declaredLang: 'en',
  detectedLang: 'en',
  warnings: ['В файле две аннотации; использована первая.'],
  options: { quality: 'best', review: true, polish: true, pauseForGlossary: true, chunkTokens: 1600 },
  pool: saltPool,
  synopsis:
    'В портовом городе Бракке соль заменяет деньги, а Соляная палата — банк, суд и собор одновременно. Счетовод Рен Хэллоуэй получает от часовщика Эбернети шкатулку с механизмом, который работает на соли, и пытается выяснить, кому она принадлежит. Ниточки ведут к Герцогине и в Затопленный квартал.',
  style:
    'Плутовской городской роман с иронией и динамичными диалогами. Повествование от третьего лица, близко к Рен. Лёгкая стилизация под XIX век без архаики. Обращения: «мисс», «мистер», «ваша светлость». Часовые термины переводить по-русски точно.',
  chapters: [
    {
      title: 'The Salt Office',
      titleT: 'Соляная палата',
      summary: 'Рен Хэллоуэй служит в Соляной палате; к ней приходит часовщик со шкатулкой, которая работает на соли.',
      units: [
        { kind: 'heading', s: '1. The Salt Office', t: '1. Соляная палата' },
        {
          s: 'In the city of Brack, salt was money, and the Salt Office was the bank, the court and the cathedral all at once.',
          t: 'В городе Бракке соль была деньгами, а Соляная палата — банком, судом и собором одновременно.',
        },
        {
          s: "Wren Halloway had worked there for six years, weighing other people's fortunes on brass scales that were never quite level.",
          t: 'Рен Хэллоуэй служила там шестой год и взвешивала чужие состояния на латунных весах, которые никогда не стояли ровно.',
        },
        { s: 'She knew this, and she knew who paid to keep them that way.', t: 'Она это знала — и знала, кто платит, чтобы так оставалось и впредь.' },
        {
          s: '“A clockmaker to see you, Miss Halloway,” said the porter, in the voice he kept for rain and bad news.',
          t: '— К вам часовщик, мисс Хэллоуэй, — сказал привратник тем голосом, каким сообщал о дожде и дурных новостях.',
        },
        {
          s: 'The clockmaker was a small man with enormous hands. He set a box on her desk and did not take off his hat.',
          t: 'Часовщик оказался маленьким человеком с огромными руками. Он поставил на её стол шкатулку и не снял шляпы.',
        },
        { s: '“It runs on salt,” he said. “I should like to know whom it belongs to.”', t: '— Она работает на соли, — сказал он. — Хотелось бы знать, кому она принадлежит.' },
      ],
      generated: 30,
    },
    { title: 'Tick', titleT: 'Тик', summary: 'Рен изучает шкатулку и замечает, что она тикает только в дождь.', generated: 34 },
    { title: 'A Clock for the Duchess', titleT: 'Часы для герцогини', summary: 'Герцогиня присылает кошелёк, который весит слишком мало, и приглашение.', generated: 38 },
    { title: 'The Flooded Quarter', titleT: 'Затопленный квартал', summary: 'В большую воду Рен спускается в нижний город искать мастерскую Эбернети.', generated: 41 },
    { title: 'Escapement', titleT: 'Спуск', summary: 'Эбернети объясняет устройство механизма; выясняется, что он отсчитывает не время.', generated: 35 },
    { title: 'Brine', titleT: 'Рассол', summary: 'Соляная палата начинает проверку счетов Рен.', generated: 37 },
    { title: 'Mainspring', titleT: 'Заводная пружина', summary: 'Рен понимает, кто подкручивает весы палаты.', generated: 33 },
    { title: 'High Water', titleT: 'Большая вода', summary: 'Наводнение, развязка в соборе палаты.', generated: 44 },
  ],
  glossary: [
    { source: 'Wren Halloway', target: 'Рен Хэллоуэй', kind: 'character', gender: 'f', note: 'счетовод Соляной палаты, главная героиня', aliases: ['Wren', 'Miss Halloway'], count: 188, locked: false },
    { source: 'Brack', target: 'Бракк', kind: 'place', gender: 'm', note: 'портовый город, место действия', aliases: [], count: 92, locked: false },
    { source: 'Salt Office', target: 'Соляная палата', kind: 'organization', gender: 'f', note: 'банк, суд и собор Бракка', aliases: ['the Office'], count: 77, locked: false },
    { source: 'Mister Abernathy', target: 'мистер Эбернети', kind: 'character', gender: 'm', note: 'часовщик, никогда не снимает шляпу', aliases: ['Abernathy', 'the clockmaker'], count: 64, locked: false },
    { source: 'the Duchess', target: 'Герцогиня', kind: 'character', gender: 'f', note: 'обращение — «ваша светлость»', aliases: ['Her Grace'], count: 41, locked: false },
    { source: 'the Flooded Quarter', target: 'Затопленный квартал', kind: 'place', gender: 'm', note: 'нижний город', aliases: [], count: 23, locked: false },
    { source: 'escapement', target: 'спуск', kind: 'term', gender: 'm', note: 'часть часового механизма (анкерный спуск)', aliases: [], count: 11, locked: false },
    { source: 'mainspring', target: 'заводная пружина', kind: 'term', gender: 'f', note: '', aliases: [], count: 8, locked: false },
  ],
};

// ---------------------------------------------------------------- 3. Die Uhrmacherin von Lindenau (done)

const lindenauPool: Pair[] = [
  { s: 'Die Werkstatt lag im Hinterhof, zwischen einer Bäckerei und einem Brunnen, der seit Jahren kein Wasser mehr gab.', t: 'Мастерская была во дворе, между пекарней и колодцем, в котором уже много лет не было воды.' },
  { s: 'Agnes Hartmann reparierte Uhren, die niemand mehr vermisste.', t: 'Агнес Хартман чинила часы, о которых давно никто не вспоминал.' },
  { s: 'Jede Uhr, sagte sie, erzählt die Zeit ein wenig anders.', t: 'Каждые часы, говорила она, рассказывают время немного по-своему.' },
  { s: 'Im Winter kamen die Kunden seltener, aber sie blieben länger.', t: 'Зимой заказчики приходили реже, зато задерживались дольше.' },
  { s: 'Der Bürgermeister brachte eine Taschenuhr ohne Zeiger und fragte nicht nach dem Preis.', t: 'Бургомистр принёс карманные часы без стрелок и не спросил о цене.' },
  { s: 'Auf dem Marktplatz schlug die Turmuhr dreizehn.', t: 'На рыночной площади башенные часы пробили тринадцать.' },
  { s: 'Agnes legte das Werkzeug beiseite und hörte zu.', t: 'Агнес отложила инструменты и прислушалась.' },
  { s: 'Niemand in Lindenau wollte zugeben, dass er es gehört hatte.', t: 'Никто в Линденау не хотел признаваться, что слышал это.' },
  { s: 'Am nächsten Morgen stand ein fremder Junge vor der Tür, mit einem Schlüssel um den Hals.', t: 'Наутро у двери стоял незнакомый мальчик с ключом на шее.' },
  { s: '„Sie haben mich gerufen“, sagte er höflich.', t: '— Вы меня звали, — вежливо сказал он.' },
];

const lindenau: BookSeed = {
  id: 'lindenau',
  title: 'Die Uhrmacherin von Lindenau',
  authors: ['Margarete Vogel'],
  format: 'pdf',
  fileName: 'Die Uhrmacherin von Lindenau.pdf',
  sourceLang: 'de',
  targetLang: 'ru',
  declaredLang: null,
  detectedLang: 'de',
  warnings: ['Страницы 3 и 47 — сканы без текстового слоя: они останутся как в оригинале.', 'Колонтитулы распознаны на 212 страницах и не переводятся.'],
  options: { quality: 'best', review: true, polish: true, chunkTokens: 900 },
  pool: lindenauPool,
  synopsis:
    'Часовщица Агнес Хартман чинит в маленьком городке Линденау старые часы. Однажды башенные часы на рыночной площади бьют тринадцать раз, и наутро к Агнес приходит незнакомый мальчик с ключом на шее, уверенный, что его позвали.',
  style: 'Неторопливая камерная проза, сказочный реализм. Повествование от третьего лица. Немецкие реалии и обращения («фрау», «герр») сохранять. Бургомистр — «бургомистр».',
  chapters: [
    { title: 'Der Hinterhof', titleT: 'Задний двор', summary: 'Мастерская Агнес и её заказчики.', generated: 32 },
    { title: 'Dreizehn Schläge', titleT: 'Тринадцать ударов', summary: 'Башенные часы бьют тринадцать.', generated: 35 },
    { title: 'Der Junge mit dem Schlüssel', titleT: 'Мальчик с ключом', summary: 'К Агнес приходит мальчик с ключом.', generated: 30 },
    { title: 'Winterkunden', titleT: 'Зимние заказчики', summary: 'Заказчики рассказывают Агнес о своих часах.', generated: 28 },
    { title: 'Die Taschenuhr ohne Zeiger', titleT: 'Часы без стрелок', summary: 'Бургомистр и его карманные часы.', generated: 33 },
    { title: 'Lindenau schläft', titleT: 'Линденау спит', summary: 'Город засыпает; Агнес заводит башенные часы.', generated: 29 },
  ],
  glossary: [
    { source: 'Agnes Hartmann', target: 'Агнес Хартман', kind: 'character', gender: 'f', note: 'часовщица', aliases: ['Agnes', 'Frau Hartmann'], count: 156, locked: true },
    { source: 'Lindenau', target: 'Линденау', kind: 'place', gender: 'm', note: 'городок, место действия', aliases: [], count: 48, locked: true },
    { source: 'der Bürgermeister', target: 'бургомистр', kind: 'character', gender: 'm', note: '', aliases: [], count: 27, locked: true },
    { source: 'Turmuhr', target: 'башенные часы', kind: 'term', gender: 'pl', note: 'часы на рыночной площади', aliases: [], count: 19, locked: true },
  ],
};

// ---------------------------------------------------------------- 4. A Short Guide to Imaginary Birds (just imported)

export const birdsPool: Pair[] = [
  { s: 'The lamp-wren nests only in houses where someone is reading late.', t: 'Ламповый крапивник гнездится лишь в домах, где кто-нибудь допоздна читает.' },
  { s: 'Its song is said to resemble a page being turned very slowly.', t: 'Говорят, его песня похожа на шелест очень медленно перелистываемой страницы.' },
  { s: 'The rain-heron cannot be seen in dry weather, which has made it difficult to study.', t: 'Дождевую цаплю не видно в сухую погоду, отчего изучать её непросто.' },
  { s: 'Observers report that it stands on one leg in puddles and looks offended.', t: 'Наблюдатели сообщают, что она стоит на одной ноге в лужах и выглядит обиженной.' },
  { s: 'No one has ever photographed the clock-owl, though many have heard it at a quarter past three.', t: 'Часовую сову ещё никому не удалось сфотографировать, хотя многие слышали её в четверть четвёртого.' },
  { s: 'The author takes no responsibility for birds encountered after reading this guide.', t: 'Автор не несёт ответственности за птиц, встреченных после прочтения этого справочника.' },
];

const birds: BookSeed = {
  id: 'birds',
  title: 'A Short Guide to Imaginary Birds',
  authors: ['Fenwick Hale'],
  format: 'fb2zip',
  fileName: 'A Short Guide to Imaginary Birds.fb2.zip',
  sourceLang: 'en',
  targetLang: 'ru',
  declaredLang: 'en',
  detectedLang: 'en',
  warnings: [],
  options: {},
  pool: birdsPool,
  synopsis: '',
  style: '',
  chapters: [
    { title: 'Introduction', titleT: 'Вступление', summary: '', generated: 12 },
    { title: 'Birds of the Attic', titleT: 'Птицы чердаков', summary: '', generated: 26 },
    { title: 'Birds of the Rain', titleT: 'Птицы дождя', summary: '', generated: 24 },
    { title: 'Birds Nobody Has Seen', titleT: 'Птицы, которых никто не видел', summary: '', generated: 30 },
    { title: 'Afterword', titleT: 'Послесловие', summary: '', generated: 8 },
  ],
  glossary: [],
};

export const SEEDS: BookSeed[] = [almanac, salt, lindenau, birds];

export const GENERATED_GLOSSARY: Omit<GlossaryEntry, 'id'>[] = [
  { source: 'lamp-wren', target: 'ламповый крапивник', kind: 'term', gender: 'm', note: 'вымышленная птица', aliases: [], count: 17, locked: false },
  { source: 'rain-heron', target: 'дождевая цапля', kind: 'term', gender: 'f', note: 'вымышленная птица', aliases: [], count: 12, locked: false },
  { source: 'clock-owl', target: 'часовая сова', kind: 'term', gender: 'f', note: 'вымышленная птица', aliases: [], count: 9, locked: false },
];

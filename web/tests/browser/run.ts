import { start, stop, type Look } from './lib.ts';
import { FLOWS } from './flows.ts';
import { sceptic, tour } from './tour.ts';

const args = process.argv.slice(2);
const has = (n: string) => args.find((a) => a.startsWith('--' + n + '='))?.split('=')[1];
// --only=tour, --only=flows or --only=sceptic (every page by keyboard alone, with letters twice as large, and with long names); --pages=home,item and --looks=360-ms-dark narrow the tour; --flows=pattern narrows the flows.
const only = has('pages'), looks = has('looks'), part = has('only'), wanted = has('flows');
let failed = 0, passed = 0;
/** The same finding on many pages is one finding. */
function gather(bad: string[]) {
  const by = new Map<string, string[]>();
  for (const b of bad) { const m = /^(\S+ \S+: )([\s\S]+)$/.exec(b); const k = m ? m[2]! : b; by.set(k, [...by.get(k) ?? [], m ? m[1]!.slice(0, -2) : '']); }
  return [...by].map(([k, where]) => k + (where[0] ? '\n  on ' + where.length + ': ' + where.slice(0, 6).join(', ') : ''));
}
async function test(name: string, f: () => Promise<string[] | undefined | void>) {
  const from = Date.now();
  let bad: string[];
  try { bad = await f() ?? []; } catch (e) { bad = [e instanceof Error ? e.stack ?? e.message : String(e)]; }
  if (bad.length) { failed++; console.log('FAIL ' + name + ' (' + (Date.now() - from) + ' ms)'); for (const b of gather(bad)) console.log('     ' + b.replaceAll('\n', '\n     ')); } else { passed++; console.log('ok   ' + name + ' (' + (Date.now() - from) + ' ms)'); }
}
await start();
try {
  const all: Look[] = [360, 768, 1440].flatMap((width) => (['en', 'ms'] as const).flatMap((lang) => (['light', 'dark'] as const).map((theme) => ({ width, lang, theme }))));
  const shown = all.filter((x) => !looks || looks.split(',').includes(x.width + '-' + x.lang + '-' + x.theme));
  if (part !== 'flows' && part !== 'sceptic') for (const l of shown) await test('every page, ' + l.width + ' px, ' + l.lang + ', ' + l.theme, () => tour(l, only));
  // With letters twice as large 720 px is as narrow as a phone, and 1440 px as a tablet. 320 px is a desk at 400 %.
  if (part !== 'flows' && part !== 'tour') for (const [how, width, lang] of [['zoom', 1440, 'ms'], ['zoom', 720, 'ms'], ['keys', 1440, 'en'], ['keys', 320, 'ms'], ['names', 320, 'ms'], ['names', 1440, 'en']] as const) if (!looks || looks.split(',').includes(width + '-' + lang + '-' + how)) await test('every page ' + (how === 'keys' ? 'by keyboard' : how === 'names' ? 'with long names' : 'twice as large') + ', ' + width + ' px, ' + lang, () => sceptic({ width, lang, theme: 'light' }, how, only));
  // Every flow on a desk in English and on a phone in Malay; both languages, both widths and both themes are covered.
  const flowLooks: Look[] = [{ width: 1440, lang: 'en', theme: 'light' }, { width: 360, lang: 'ms', theme: 'dark' }, { width: 768, lang: 'ms', theme: 'light' }];
  if (part !== 'tour' && part !== 'sceptic') for (const f of FLOWS.filter((x) => !wanted || new RegExp(wanted).test(x.name))) for (const l of flowLooks.filter((x) => (!f.widths || f.widths.includes(x.width)) && (!looks || looks.split(',').includes(x.width + '-' + x.lang + '-' + x.theme)))) await test(f.name + ', ' + l.width + ' px, ' + l.lang, () => f.run(l));
} finally { await stop(); }
console.log(passed + ' passed, ' + failed + ' failed');
process.exitCode = failed ? 1 : 0;

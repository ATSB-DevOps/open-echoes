import type { Rendition, Segment } from './types';

/** What the worker counts as nothing: its idea of white space has a few more characters than ours. */
const WORDS = /[^\s\x1c-\x1f\x85]/;

/** Lines with words that no point names. null when a point names a line that is not there, so that a count would be wrong. */
export function unlinked(lines: readonly Segment[], points: NonNullable<Rendition['points']>): { list: Segment[]; total: number } | null {
  const here = new Map(lines.map((s) => [s.id, s])), linked = new Set(points.flatMap((p) => p.segment_ids));
  if ([...linked].some((id) => !here.has(id))) return null;
  // One id with two texts cannot be counted.
  if (lines.some((s) => here.get(s.id)!.text !== s.text)) return null;
  const words = [...here.values()].filter((s) => WORDS.test(s.text));
  return { list: words.filter((s) => !linked.has(s.id)), total: words.length };
}

type Entity = NonNullable<Rendition['entities']>[number];
export interface Alike { others: Entity[]; /** The name fits several who cannot all be one. */ any: boolean }
interface Person { entity: Entity; given: string; parent: string; family: string; sex: string }

const MEN = ['encik', 'en', 'mr', 'tuan', 'sir', 'haji', 'hj'];
const WOMEN = ['puan sri', 'toh puan', 'puan', 'pn', 'cik', 'mrs', 'ms', 'mdm', 'madam', 'miss', 'datin seri', 'datin sri', 'datin', 'hajah', 'hjh'];
const EITHER = ['tan sri', 'datuk seri', "dato' seri", 'dato seri', "dato' sri", 'dato sri', 'datuk', "dato'", 'dato', 'tun', 'dr', 'doctor', 'prof', 'professor', 'ir', 'inspektor', 'inspector', 'sarjan', 'sergeant', 'koperal', 'corporal'];
const TITLES = [...MEN, ...WOMEN, ...EITHER].sort((a, b) => b.length - a.length);
/** Words for what somebody is, which name nobody. */
const ROLES = new Set(['manager', 'officer', 'witness', 'suspect', 'victim', 'complainant', 'director', 'boss', 'driver', 'guard', 'staff', 'pengurus', 'pegawai', 'saksi', 'suspek', 'mangsa', 'pengadu', 'pengarah', 'pemandu', 'pengawal', 'kakitangan']);
const PARENT = / (binti|bin|bte|bt|a\/l|a\/p) /;
const UNSPACED = /[\p{Script=Han}\p{Script=Tamil}]/u;
/** A code that stands for a hidden value, or a doubt. */
const CODE = /[[\]{}<>?⟦⟧]/;
/** A group this large tells an officer nothing, and comparing all of it with all of it would take long. */
const MOST = 30;

const plain = (s: string) => s.normalize('NFC').toLowerCase().replace(/[‘’]/g, "'").replace(/。/g, '.').replace(/\s+/g, ' ').replace(/ a ?\/ ?([lp]) /g, ' a/$1 ').trim();
const role = (name: string) => { const words = name.split(' '); return ROLES.has(words[0]!) || ROLES.has(words.at(-1)!) || name.startsWith('ketua '); };
/** A vehicle plate is not the name of an organisation. */
const PLATE = /^\p{L}{1,4} ?\d{1,4} ?\p{L}?$/u;
/** A name in Chinese or Tamil script is compared whole, so spaces and full stops are all that may differ. */
const whole = (s: string) => s.replace(/[. ]/g, '');

function person(entity: Entity): Person | null {
  let name = plain(entity.text).replace(/[.,;:]+$/, ''), sex = '';
  // Numbers, codes, several people at once and doubts are not one name.
  if (CODE.test(name) || /[\d&+()]/.test(name) || / (and|dan|or|atau) /.test(name) || name.startsWith('the ') || name.replace(/a\/[lp]/g, '').includes('/')) return null;
  for (;;) {
    const title = TITLES.find((t) => name.startsWith(t + ' ') || name.startsWith(t + '.'));
    if (!title) break;
    sex ||= MEN.includes(title) ? 'm' : WOMEN.includes(title) ? 'f' : '';
    name = name.slice(title.length).replace(/^[. ]+/, '');
  }
  const marker = PARENT.exec(name);
  const given = (marker ? name.slice(0, marker.index) : name).trim(), parent = marker ? name.slice(marker.index + marker[0].length).trim() : '';
  // Single letters are initials.
  if (!/\p{L}/u.test(given) || (!UNSPACED.test(given) && given.split(/[ .]+/).every((word) => word.length < 2)) || role(given) || TITLES.includes(given)) return null;
  let family = '';
  if (marker) {
    family = marker[1]!.startsWith('a/') ? 'a/' : 'bin';
    const by = marker[1] === 'bin' || marker[1] === 'a/l' ? 'm' : 'f';
    if (sex && sex !== by) return null;
    sex = by;
  }
  return { entity, given, parent, family, sex };
}

const fits = (a: Person, b: Person) => !(a.sex && b.sex && a.sex !== b.sex) && !(a.parent && b.parent && (a.parent !== b.parent || a.family !== b.family));
const group = <T>(list: readonly T[], key: (x: T) => string) => {
  const out = new Map<string, T[]>();
  for (const x of list) { const k = key(x), known = out.get(k); if (known) known.push(x); else out.set(k, [x]); }
  return [out, [...out.values()].filter((g) => g.length <= MOST)] as const;
};

/** Which names of a fact list may be one person or organisation. A hint from fixed rules: it says nothing when unsure. */
export function alike(entities: readonly Entity[]): Map<Entity, Alike> {
  const found = new Map<Entity, { others: Set<Entity>; any: boolean }>();
  const add = (of: Entity, others: Entity[], any: boolean) => {
    if (!others.length) return;
    const known = found.get(of) ?? { others: new Set<Entity>(), any: false };
    for (const x of others) known.others.add(x);
    known.any ||= any;
    found.set(of, known);
  };
  const all = (same: Entity[]) => { for (const e of same) add(e, same.filter((x) => x !== e), false); };
  const type = (e: Entity) => e.type.toLowerCase();

  const organisations = entities.filter((e) => (type(e) === 'organisation' || type(e) === 'organization') && /\p{L}/u.test(e.text) && !CODE.test(e.text) && !PLATE.test(plain(e.text).replace(/\.+$/, '')) && !role(plain(e.text)));
  group(organisations, (e) => whole(plain(e.text)))[1].forEach(all);

  const people = entities.filter((e) => type(e) === 'person').map(person).filter((p) => p !== null);
  const unspaced = (p: Person) => UNSPACED.test(p.given + p.parent);
  for (const same of group(people.filter(unspaced), (p) => whole(p.given) + '|' + p.family + '|' + whole(p.parent))[1]) {
    for (const p of same) {
      const others = same.filter((x) => x !== p && fits({ ...p, parent: '' }, x));
      add(p.entity, others.map((x) => x.entity), others.some((x) => others.some((y) => x.sex && y.sex && x.sex !== y.sex)));
    }
  }

  const named = people.filter((p) => !unspaced(p));
  for (const same of group(named, (p) => p.given)[1]) {
    for (const p of same) {
      const others = same.filter((x) => x !== p && fits(p, x));
      add(p.entity, others.map((x) => x.entity), others.some((x) => others.some((y) => !fits(x, y))));
    }
  }
  // "Encik Tan" may be family name or given name: only said where it begins several names.
  const [unmarked] = group(named.filter((p) => !p.parent && p.given.includes(' ')), (p) => p.given.split(' ')[0]!);
  for (const short of named.filter((p) => !p.parent && !p.given.includes(' '))) {
    const candidates = unmarked.get(short.given) ?? [];
    if (candidates.length > MOST) continue;
    const longer = candidates.filter((x) => fits(short, x));
    if (new Set(longer.map((x) => x.given)).size < 2) continue;
    add(short.entity, longer.map((x) => x.entity), true);
    for (const x of longer) add(x.entity, [short.entity], true);
  }
  return new Map([...found].map(([e, f]) => [e, { others: [...f.others], any: f.any }]));
}

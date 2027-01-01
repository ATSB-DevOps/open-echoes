import { say } from '../../lib/i18n';
import { readings, type Reading } from '../../lib/readings';
import { layout, type Token } from '../../lib/timing';
import type { Item, Segment } from '../../lib/types';

const cache = new WeakMap<Segment, Token[]>();
/** Words of a segment with their times. Where the engine gave no word times, none are shown: a guess would look like fact. */
export function tokensOf(seg: Segment): Token[] {
  let t = cache.get(seg);
  if (!t) {
    t = layout(seg.text, seg.words, seg.start_ms, seg.end_ms);
    if (seg.flags.includes('no_timing')) t = t.map((x) => ({ ...x, s: null, e: null }));
    cache.set(seg, t);
  }
  return t;
}
const found = new WeakMap<Segment, Reading[]>();
/** The places of a segment that are in dispute, or where something else was read as well. */
export function readingsOf(seg: Segment): Reading[] {
  let r = found.get(seg);
  if (!r) { r = readings(seg, tokensOf(seg)); found.set(seg, r); }
  return r;
}
export const speakerName = (item: Pick<Item, 'speakers'>, label: string | null) => {
  if (!label) return null;
  const known = item.speakers.find((s) => s.label === label)?.name;
  return known || label.replace(/^Speaker (?=\d+$)/, say('Speaker ', 'Penutur ')).replace(/^Channel (?=\d+$)/, say('Channel ', 'Saluran '));
};
/** Who said it. Where voices were told apart, words that belong to none of them say so instead of standing under the name before them. */
export const whoSpoke = (item: Pick<Item, 'speakers'>, label: string | null) => speakerName(item, label) ?? (item.speakers.length ? say('Speaker not known', 'Penutur tidak diketahui') : null);
/** Fixed colour slot for each speaker, in the order they are listed. A sixth speaker and later share the neutral slot 0. */
export const speakerSlot = (item: Pick<Item, 'speakers'>, label: string | null) => {
  const i = item.speakers.findIndex((s) => s.label === label);
  return i >= 0 && i < 5 ? i + 1 : 0;
};
/** What has to be known about a passage before its words are relied on. */
export function flagNotes(flags: readonly string[]): string[] {
  const notes: Record<string, string> = {
    new_speaker_label: say('New voice, or one heard earlier. Check who is speaking.', 'Suara baharu, atau pernah didengar tadi. Semak siapa yang bercakap.'),
    low_audio: say('The sound is faint here.', 'Bunyi di sini perlahan.'),
    second_request: say('The first pass found no words here. These come from a second one; listen to them.', 'Pusingan pertama tidak menemui perkataan di sini. Perkataan ini daripada pusingan kedua; sila dengar.'),
    text_layer_only: say('Only the text stored by the copier or scanner has this. The model that read the page did not see it. Compare it with the original.', 'Hanya teks yang disimpan oleh mesin salin atau pengimbas ada ini. Model yang membaca halaman tidak nampaknya. Bandingkan dengan dokumen asal.'),
    second_model_only: say('Only the second model heard this. Listen before you keep it.', 'Hanya model kedua mendengar ini. Dengar dahulu sebelum mengekalkannya.'),
    hidden_in_file: say('This is hidden in the file. Whoever looks at the file does not see it.', 'Ini tersembunyi dalam fail. Orang yang melihat fail itu tidak nampaknya.'),
    compare_with_original: say('Compare this with the original file. A program may show it in another way than it is read here, for example ticked, struck out or with other words.', 'Bandingkan ini dengan fail asal. Sesuatu program mungkin memaparkannya secara berlainan daripada yang dibaca di sini, misalnya ditanda, dipotong atau dengan perkataan lain.'),
  };
  return Object.keys(notes).filter((f) => flags.includes(f)).map((f) => notes[f]!);
}
/** Turns a position such as page2/p4@72,90,520,130 into words. */
export function placeName(locator: string | null): string {
  if (!locator) return '';
  const part = /^(.+)\/(deleted|comment|hidden)\d+(?:@.*)?$/.exec(locator);
  if (part) return placeName(part[1]!) + { deleted: say(', text taken out', ', teks yang dikeluarkan'), comment: say(', comment', ', ulasan'), hidden: say(', hidden text', ', teks tersembunyi') }[part[2] as 'hidden'];
  // Words from a picture, chart, diagram or text box: where it stands, and which one it is.
  const pic = /^(?:(.+)[/!])?(picture|chart|diagram|box)(\d+)(?:\/[^!]*)?$/.exec(locator);
  if (pic) {
    const n = { picture: say('picture ', 'gambar '), chart: say('chart ', 'carta '), diagram: say('diagram ', 'rajah '), box: say('text box ', 'kotak teks ') }[pic[2] as 'box'] + pic[3], at = pic[1];
    if (!at || at === 'body') return n[0]!.toUpperCase() + n.slice(1);
    return (locator.startsWith(at + '!') ? at : placeName(at)) + ', ' + n;
  }
  const sheet = /^(.+)!([A-Z]+\d+)$/.exec(locator);
  if (sheet) return sheet[1] + ' ' + sheet[2];
  const margin = /^(.+)!margin\d+$/.exec(locator);
  if (margin) return margin[1] + say(', header or footer', ', pengepala atau pengaki');
  const layout = /^layout(\d+)(?:\/|$)/.exec(locator);
  if (layout) return say('Behind the slides, layout ', 'Di belakang slaid, reka letak ') + layout[1];
  const row = /^page(\d+)\/t(\d+)\/r(\d+)/.exec(locator);
  if (row) return say('Page ' + row[1] + ', table ' + row[2] + ', row ' + row[3], 'Halaman ' + row[1] + ', jadual ' + row[2] + ', baris ' + row[3]);
  const page = /^page(\d+)(?:\/(field|note)(\d+))?/.exec(locator);
  if (page) return say('Page ', 'Halaman ') + page[1] + (page[2] === 'field' ? say(', form field ', ', medan borang ') + page[3] : page[2] ? say(', note ', ', nota ') + page[3] : '');
  const slide = /^slide(\d+)(?:\/(notes)?|$)/.exec(locator);
  if (slide) return say('Slide ', 'Slaid ') + slide[1] + (slide[2] ? say(' notes', ' nota') : '');
  const cell = /^body\/t(\d+)\/r(\d+)\/c(\d+)/.exec(locator);
  if (cell) return say('Table ' + cell[1] + ', row ' + cell[2], 'Jadual ' + cell[1] + ', baris ' + cell[2]);
  const box = /^r(\d+)\/c(\d+)$/.exec(locator);
  if (box) return say('Row ' + box[1] + ', column ' + box[2], 'Baris ' + box[1] + ', lajur ' + box[2]);
  const para = /^(?:body\/)?p(\d+)$/.exec(locator);
  if (para) return say('Paragraph ', 'Perenggan ') + para[1];
  if (locator.startsWith('header')) return say('Page header', 'Pengepala');
  if (locator.startsWith('footer')) return say('Page footer', 'Pengaki');
  if (locator.startsWith('foot')) return say('Footnote', 'Nota kaki');
  if (locator === 'settings') return say('Settings of the file', 'Tetapan fail');
  const code = /^code(\d+)$/.exec(locator);
  if (code) return say('Block of code ', 'Blok kod ') + code[1];
  const cue = /^cue(\d+)$/.exec(locator);
  if (cue) return say('Subtitle ', 'Sari kata ') + cue[1];
  return locator;
}
export const isMedia = (item: Pick<Item, 'kind'>) => item.kind === 'audio' || item.kind === 'video';
/** No copy for playing could be made of some recordings. Their text and its times are there all the same. */
export const canPlay = (item: Pick<Item, 'kind' | 'warnings'>) => isMedia(item) && !item.warnings.some((w) => w.code === 'playback_missing');

/** Prefer the text read from this picture to a line at the surrounding place. */
export function pictureSource<T extends Pick<Segment, 'locator'>>(segments: readonly T[], place: string): T | undefined {
  const at = (name: string) => segments.find((s) => s.locator === name || s.locator?.startsWith(name + '/') || s.locator?.startsWith(name + '@'));
  const parent = place.replace(/[/!]picture\d+$/, '');
  return at(place) ?? (parent === place ? undefined : at(parent));
}

export function pictureStatus(set: { running: boolean; set_id: string | null; unreviewed: number } | undefined, failed: boolean) {
  if (failed) return say('The picture list could not be loaded.', 'Senarai gambar tidak dapat dimuatkan.');
  if (!set) return say('Loading pictures…', 'Memuatkan gambar…');
  if (set.running) return say('Picture descriptions are in progress.', 'Huraian gambar sedang disediakan.');
  if (!set.set_id) return say('Pictures have not been described.', 'Gambar belum dihuraikan.');
  return say('Picture descriptions still unchecked', 'Huraian gambar yang belum disemak') + ' (' + set.unreviewed + ')';
}

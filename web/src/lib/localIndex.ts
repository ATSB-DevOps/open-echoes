import MiniSearch from 'minisearch';

const segmenter = typeof Intl.Segmenter === 'function' ? new Intl.Segmenter(undefined, { granularity: 'word' }) : null;
const han = /\p{Script=Han}/u;
const fold = (text: string) => text.normalize('NFKC').toLowerCase();

export function words(text: string, split = segmenter): string[] {
  const s = fold(text);
  if (split) return Array.from(split.segment(s)).filter((w) => w.isWordLike).map((w) => w.segment);
  return (s.match(/\p{Script=Han}+|(?:(?!\p{Script=Han})[\p{L}\p{M}\p{N}])+/gu) ?? []).flatMap((word) => {
    const chars = Array.from(word);
    return han.test(word) && chars.length > 1 ? chars.slice(1).map((c, i) => chars[i]! + c) : [word];
  });
}

export interface Match { index: number; terms: string[] }

/** A page owns the index. Replacing its rows also discards removed revisions. */
export function build(rows: readonly string[]) {
  const index = new MiniSearch({ fields: ['text'], tokenize: (s) => words(s) });
  const texts = rows.map(fold);
  index.addAll(texts.map((text, id) => ({ text, id })));
  return (q: string): Match[] => {
    const search = fold(q.trim()), tokens = words(search);
    if (!search) return [];
    const exact: Match[] = [], close: Match[] = [];
    const results = new Map<number, string[]>();
    if (tokens.length) for (const hit of index.search(search, {
      combineWith: 'AND', prefix: true,
      fuzzy: (term) => han.test(term) ? false : Math.min(2, Math.floor(Array.from(term).length / 4)) || false,
    })) results.set(Number(hit.id), Object.keys(hit.match));
    texts.forEach((s, i) => {
      const matched = results.get(i);
      if (s.includes(search) || (tokens.length > 1 && tokens.every((x) => s.includes(x)))) exact.push({ index: i, terms: tokens.length ? tokens : [search] });
      else if (matched) close.push({ index: i, terms: matched });
    });
    return exact.concat(close);
  };
}

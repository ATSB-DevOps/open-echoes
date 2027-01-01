import type { Token } from './timing';

/** A term can cover several timed words, especially when each Han character
 * has its own time. Find on the whole line and keep the player's boundaries. */
export function markedTokens(tokens: readonly Pick<Token, 'text' | 'gap'>[], terms: readonly string[]) {
  if (!terms.length) return null;
  let line = '';
  const spans = tokens.map((token) => {
    line += token.gap;
    const start = line.length;
    line += token.text.normalize('NFKC').toLowerCase();
    return [start, line.length] as const;
  });
  const covered = new Uint8Array(line.length);
  for (const term of terms) {
    if (!term) continue;
    for (let i = line.indexOf(term); i >= 0; i = line.indexOf(term, i + 1)) covered.fill(1, i, i + term.length);
  }
  return spans.map(([start, end]) => covered.subarray(start, end).includes(1));
}

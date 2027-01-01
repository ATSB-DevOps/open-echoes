import { diffWords } from './editing';
import type { Token } from './timing';
import type { OtherReading, Segment } from './types';

/** Stands where a passage was deleted that has no word beside it. */
export const GONE = '[…]';
/** Passages that one source alone has: the copier's text, or the second speech model. */
const ONLY: Record<string, string> = { text_layer_only: 'text_layer', second_model_only: 'second_model' };

/**
 * A place in a passage that is in dispute, or where something else was read as well. from and to are positions in the tokens, at holds the positions in
 * the words that settle it. kind: 'only' when just one source has these words at all, 'deleted' when they were taken out of the document.
 */
export interface Reading {
  from: number; to: number; at: number[]; kind: 'words' | 'only' | 'deleted'; text: string; disputed: boolean; s: number | null; e: number | null;
  /** null: nobody knows what else was read. '': the other source has nothing here. */ alt: string | null; source: string | null;
  /** The other reading was too long: this is its beginning, and a passage of its own has all of it. */ cut: boolean;
}

/** The other reading stands on the first word of its run; the rest of the run points back to it. A marked word without one stands for itself. */
export function readings({ text, words, flags }: Pick<Segment, 'text' | 'words' | 'flags'>, tokens: readonly Token[]): Reading[] {
  const out: Reading[] = [], only = flags.map((f) => ONLY[f]).find((x) => x !== undefined);
  for (let i = 0; i < words.length;) {
    const first = i, w = words[i]!, at = [i];
    let alt = w.alt ?? null, kind: Reading['kind'] = 'words';
    i++;
    if (alt !== null && w.t === GONE) {
      // A long deletion comes in pieces. It is one deletion, and one decision.
      kind = 'deleted';
      for (let n = words[i]; n?.t === GONE && n.alt; n = words[i]) { alt += ' ' + n.alt; at.push(i++); }
    } else if (alt !== null) while (words[i]?.alt_span) i++;
    else if (only && w.d) {
      kind = 'only'; alt = '';
      while (words[i]?.d && (words[i]!.alt ?? null) === null) at.push(i++);
    }
    const disputed = words.slice(first, i).some((x) => x.d);
    if (!disputed && alt === null) continue;
    const mine = tokens.flatMap((k, n) => (k.w !== null && k.w >= first && k.w < i ? [n] : []));
    if (!mine.length) continue;
    const from = mine[0]!, to = mine.at(-1)! + 1, run = tokens.slice(from, to), last = run.at(-1)!;
    out.push({ from, to, at, kind, text: text.slice(run[0]!.at, last.at + last.text.length), disputed, alt, source: kind === 'only' ? only! : w.alt_from ?? null, cut: kind === 'words' && !!alt?.endsWith(' …'), s: run.find((k) => k.s !== null)?.s ?? null, e: run.findLast((k) => k.e !== null)?.e ?? null });
  }
  return out;
}

/** Marked words side by side, of which nothing else is known, make one line in the history. */
export function joined(list: readonly OtherReading[]): OtherReading[] {
  const out: OtherReading[] = [];
  for (const r of list) {
    const p = out.at(-1);
    if (p?.alt === null && r.alt === null && p.at + p.count === r.at) out[out.length - 1] = { ...p, count: p.count + r.count, text: p.text + ' ' + r.text, disputed: p.disputed || r.disputed };
    else out.push(r);
  }
  return out;
}

/** The passage with the other reading in place of these words. */
export function withOther(text: string, tokens: readonly Token[], r: Reading): string {
  const last = tokens[r.to - 1]!, before = text.slice(0, tokens[r.from]!.at), after = text.slice(last.at + last.text.length);
  return r.alt ? before + r.alt + after : (before.trimEnd() + (/\s$/.test(before) ? ' ' : '') + after.trimStart()).trim();
}

export interface Part { text: string; differs: boolean }
/** Both readings, with the words that are not the same in the other one. */
export function sideBySide(text: string, other: string): { text: Part[]; other: Part[] } {
  const pieces = diffWords(text, other), side = (skip: 'add' | 'del') => pieces.filter((p) => p.op !== skip).map((p) => ({ text: p.text, differs: p.op !== 'same' }));
  return { text: side('add'), other: side('del') };
}

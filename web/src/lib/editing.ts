import type { Block, Segment } from './types';

export interface Piece { op: 'same' | 'add' | 'del'; text: string }
/** Word-by-word difference for the history panel and the read-back record. */
export function diffWords(before: string, after: string): Piece[] {
  const a = before.match(/\s+|\S+/g) ?? [];
  const b = after.match(/\s+|\S+/g) ?? [];
  const n = a.length, m = b.length;
  if (n * m > 4_000_000) return [{ op: 'del', text: before }, { op: 'add', text: after }];
  const L = new Uint16Array((n + 1) * (m + 1));
  const w = m + 1;
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) {
    L[i * w + j] = a[i] === b[j] ? L[(i + 1) * w + j + 1]! + 1 : Math.max(L[(i + 1) * w + j]!, L[i * w + j + 1]!);
  }
  const out: Piece[] = [];
  const push = (op: Piece['op'], text: string) => {
    const last = out[out.length - 1];
    if (last && last.op === op) last.text += text; else out.push({ op, text });
  };
  let i = 0, j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) { push('same', a[i]!); i++; j++; } else if (L[(i + 1) * w + j]! >= L[i * w + j + 1]!) push('del', a[i++]!); else push('add', b[j++]!);
  }
  while (i < n) push('del', a[i++]!);
  while (j < m) push('add', b[j++]!);
  return tidyPieces(out);
}
/** Runs of changed words read as one change: a lone space between two changes belongs to both, and the old wording comes first. */
function tidyPieces(pieces: Piece[]): Piece[] {
  const out: Piece[] = [];
  let del = '', add = '';
  const flush = () => {
    // A space that both wordings end with is not part of the change.
    const space = /\s*$/.exec(del)![0], shared = space && add.endsWith(space) ? space : '';
    const end = (s: string) => s.slice(0, s.length - shared.length);
    if (end(del)) out.push({ op: 'del', text: end(del) });
    if (end(add)) out.push({ op: 'add', text: end(add) });
    if (shared) out.push({ op: 'same', text: shared });
    del = add = '';
  };
  const same = (text: string) => { const last = out[out.length - 1]; if (last?.op === 'same') last.text += text; else out.push({ op: 'same', text }); };
  pieces.forEach((p, i) => {
    if (p.op === 'del') del += p.text; else if (p.op === 'add') add += p.text;
    else if (!p.text.trim() && (del || add) && i < pieces.length - 1) { del += p.text; add += p.text; } else { flush(); same(p.text); }
  });
  flush();
  return out;
}
/** What saving would send. Text that nobody touched stays as it is, with its double spaces and line breaks. */
export const written = (draft: string, now: string, from: string) => (draft === now || draft === from ? draft : tidy(draft));
/** Text a person typed: single spaces, no stray line ends, but nothing else is touched. */
export const tidy = (s: string) => s.replace(/[ \t]*\n+[ \t]*/g, ' ').replace(/[ \t]{2,}/g, ' ').trim();

export type TextState = 'machine' | 'edited' | 'certified';
export const textState = (edited: boolean, certified: boolean): TextState => (certified ? 'certified' : edited ? 'edited' : 'machine');

export const blockText = (b: Pick<Block, 'type' | 'answer' | 'text'>) => (b.type === 'qa' ? b.answer ?? '' : b.text ?? '');

/** The parts, counted from 1, that rest on words of an unknown speaker. */
export const unsettled = (blocks: readonly Block[]) => blocks.flatMap((b, i) => (b.speaker_unknown ? [i + 1] : []));
/** The passages of a block that belong to no known voice; all of them when they were joined or split since. */
export function voiceless(b: Pick<Block, 'segment_ids'>, byId: ReadonlyMap<string, Segment>): string[] {
  const none = b.segment_ids.filter((i) => byId.get(i)?.speaker === null);
  return none.length ? none : b.segment_ids;
}
/** Changing the words makes a block a person's work; moving it or changing its links does not. */
export function editBlock(blocks: readonly Block[], id: string, change: Partial<Pick<Block, 'question' | 'answer' | 'text' | 'segment_ids'>>): Block[] {
  return blocks.map((b) => {
    if (b.id !== id) return b;
    const wording = (['question', 'answer', 'text'] as const).some((k) => change[k] !== undefined && change[k] !== (b[k] ?? ''));
    return { ...b, ...change, origin: wording ? 'human' : b.origin };
  });
}
export function moveBlock(blocks: readonly Block[], id: string, by: -1 | 1): Block[] {
  const out = [...blocks];
  const i = out.findIndex((b) => b.id === id);
  const j = i + by;
  if (i < 0 || j < 0 || j >= out.length) return out;
  [out[i], out[j]] = [out[j]!, out[i]!];
  return out;
}
/** What still stops a statement from going to review. */
export function missing(header: Record<string, string>, fields: readonly { key: string; label: string; required: boolean }[], blocks: readonly Block[]) {
  return {
    fields: fields.filter((f) => f.required && !(header[f.key] ?? '').trim()),
    emptyBlocks: blocks.filter((b) => !blockText(b).trim()),
    noBlocks: blocks.length === 0,
  };
}
/** Stretch of the recording that a set of segments covers. */
export function sourceRange(ids: readonly string[], byId: ReadonlyMap<string, Segment>): { start: number; end: number } | null {
  let start = Infinity, end = -Infinity;
  for (const id of ids) {
    const s = byId.get(id);
    if (!s || s.start_ms === null || s.end_ms === null) continue;
    start = Math.min(start, s.start_ms);
    end = Math.max(end, s.end_ms);
  }
  return end > start ? { start, end } : null;
}

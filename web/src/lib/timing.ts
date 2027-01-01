import { readings } from './readings';
import type { Segment, Word } from './types';

/** Index of the last segment that has started at `ms`, or -1. Segments are in time order. */
export function segmentAt(segments: readonly Segment[], ms: number): number {
  let lo = 0, hi = segments.length - 1, found = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if ((segments[mid]!.start_ms ?? Infinity) <= ms) { found = mid; lo = mid + 1; } else hi = mid - 1;
  }
  return found;
}

/** w is the position of the word it stands for, or null when the text was changed there. */
export interface Token { text: string; gap: string; at: number; s: number | null; e: number | null; d: boolean; w: number | null }

/** Index of the word being spoken at `ms`. Between two words the earlier one stays lit; after the last it goes out. */
export function tokenAt(tokens: readonly Token[], ms: number): number {
  let found = -1, lastTimed = -1;
  for (let i = 0; i < tokens.length; i++) {
    const s = tokens[i]!.s;
    if (s === null) continue;
    lastTimed = i;
    if (s <= ms) found = i;
  }
  if (found < 0) return -1;
  const e = tokens[found]!.e;
  return found === lastTimed && e !== null && ms > e + 250 ? -1 : found;
}

/** Chinese and Japanese characters stand alone; everything else is split at spaces. */
const PIECE = /[\u{3040}-\u{30ff}\u{3400}-\u{9fff}]|[^\s\u{3040}-\u{30ff}\u{3400}-\u{9fff}]+/gu;
export const plain = (s: string) => s.toLocaleLowerCase().replace(/[^\p{L}\p{N}\p{M}]+/gu, '');

/**
 * Lays the timed words over the segment text. The text is what a person reads and may have been edited, so it always
 * wins: words that still match keep their times, and words without a match get times spread over the gap around them.
 */
export function layout(text: string, words: readonly Word[], start: number | null, end: number | null): Token[] {
  const exact = layoutExact(text, words);
  if (exact) return exact;
  const pieces = [...text.matchAll(PIECE)].map((m) => ({ text: m[0], at: m.index }));
  const pairs = matchWords(pieces.map((p) => plain(p.text)), words.map((w) => plain(w.t)));
  const out: Token[] = [];
  let pos = 0;
  pieces.forEach((p, i) => {
    const j = pairs[i];
    const w = j === undefined ? undefined : words[j];
    out.push({ text: p.text, gap: text.slice(pos, p.at), at: p.at, s: w ? w.s : null, e: w ? w.e : null, d: w?.d === true, w: j ?? null });
    pos = p.at + p.text.length;
  });
  if (words.length) spread(out, start, end);
  return out;
}
function layoutExact(text: string, words: readonly Word[]): Token[] | null {
  const out: Token[] = [];
  let pos = 0;
  for (const [i, w] of words.entries()) {
    let at = pos;
    while (at < text.length && /\s/.test(text[at]!)) at++;
    if (!w.t || !text.startsWith(w.t, at)) return null;
    out.push({ text: w.t, gap: text.slice(pos, at), at, s: w.s, e: w.e, d: w.d === true, w: i });
    pos = at + w.t.length;
  }
  return text.slice(pos).trim() === '' && words.length ? out : null;
}
/** Longest common subsequence; result[i] is the word that piece i matches. */
function matchWords(a: string[], b: string[]): (number | undefined)[] {
  const n = a.length, m = b.length;
  const res: (number | undefined)[] = new Array<number | undefined>(n).fill(undefined);
  if (!n || !m || n * m > 1_000_000) return res;
  const L = new Uint16Array((n + 1) * (m + 1));
  const at = (i: number, j: number) => i * (m + 1) + j;
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) {
    L[at(i, j)] = a[i] === b[j] && a[i] !== '' ? L[at(i + 1, j + 1)]! + 1 : Math.max(L[at(i + 1, j)]!, L[at(i, j + 1)]!);
  }
  for (let i = 0, j = 0; i < n && j < m;) {
    if (a[i] === b[j] && a[i] !== '') { res[i] = j; i++; j++; } else if (L[at(i + 1, j)]! >= L[at(i, j + 1)]!) i++; else j++;
  }
  return res;
}
function spread(tokens: Token[], start: number | null, end: number | null) {
  for (let i = 0; i < tokens.length;) {
    if (tokens[i]!.s !== null) { i++; continue; }
    let j = i;
    while (j < tokens.length && tokens[j]!.s === null) j++;
    const from = i > 0 ? tokens[i - 1]!.e : start;
    const to = j < tokens.length ? tokens[j]!.s : end;
    if (from !== null && to !== null) {
      const step = Math.max(0, to - from) / (j - i);
      for (let k = i; k < j; k++) { tokens[k]!.s = Math.round(from + step * (k - i)); tokens[k]!.e = Math.round(from + step * (k - i + 1)); }
    }
    i = j;
  }
}
/** When a segment is cut at character `char`, the second half starts with the first word at or after it. */
export function splitTime(tokens: readonly Token[], char: number, start: number | null, end: number | null): number | null {
  const next = tokens.find((t) => t.at >= char && t.s !== null);
  if (next) return next.s;
  return start === null || end === null ? null : Math.round((start + end) / 2);
}

export interface Place { segment: number; token: number }
/** Next place in dispute, going round to the start when the end is reached. Words that share one other reading are one place. */
export function nextFlagged(segments: readonly Segment[], from: Place | null): Place | null {
  const search = (si: number, after: number): Place | null => {
    const seg = segments[si]!;
    if (!seg.words.some((w) => w.d)) return null;
    const ti = readings(seg, layout(seg.text, seg.words, seg.start_ms, seg.end_ms)).find((r) => r.disputed && r.from > after)?.from;
    return ti !== undefined ? { segment: si, token: ti } : null;
  };
  const start = from ? Math.min(from.segment, segments.length - 1) : 0;
  for (let step = 0; step <= segments.length; step++) {
    if (!segments.length) break;
    const hit = search((start + step) % segments.length, from && step === 0 ? from.token : -1);
    if (hit) return hit;
  }
  return null;
}
export const countFlagged = (segments: readonly Segment[]) => segments.reduce((n, s) => n + s.words.reduce((k, w) => k + (w.d ? 1 : 0), 0), 0);

/** 65 s is 1:05. Hours show once the recording is long enough to need them. */
export function clock(ms: number, hours = ms >= 3_600_000): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600), m = Math.floor((total % 3600) / 60), s = total % 60;
  const two = (n: number) => String(n).padStart(2, '0');
  return hours ? h + ':' + two(m) + ':' + two(s) : m + ':' + two(s);
}
/** Loudest peak in each of `columns` equal slices between two times. */
export function columnsOf(peaks: readonly number[], stepMs: number, fromMs: number, toMs: number, columns: number): number[] {
  const out = new Array<number>(Math.max(0, columns)).fill(0);
  const span = (toMs - fromMs) / columns;
  for (let c = 0; c < columns; c++) {
    const a = Math.floor((fromMs + c * span) / stepMs);
    const b = Math.max(a + 1, Math.ceil((fromMs + (c + 1) * span) / stepMs));
    let top = 0;
    for (let i = Math.max(0, a); i < Math.min(b, peaks.length); i++) top = Math.max(top, peaks[i]!);
    out[c] = top;
  }
  return out;
}

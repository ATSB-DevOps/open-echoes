import { describe, expect, it } from 'vitest';
import { clock, columnsOf, countFlagged, layout, nextFlagged, plain, segmentAt, splitTime, tokenAt } from '../../src/lib/timing';
import type { Segment, Word } from '../../src/lib/types';

const word = (t: string, s: number, e: number, d = false): Word => ({ t, s, e, ...(d ? { d } : {}) });
const seg = (text: string, words: Word[], start = 0, end = 1000): Segment => ({ id: text, text, words, start_ms: start, end_ms: end, flags: [] }) as unknown as Segment;

describe('which passage is playing', () => {
  const list = [seg('a', [], 0, 900), seg('b', [], 1000, 1900), seg('c', [], 5000, 6000)];
  it.each([[-1, -1], [0, 0], [999, 0], [1000, 1], [4999, 1], [5000, 2], [99_999, 2]])('at %i ms it is %i', (ms, want) => expect(segmentAt(list, ms)).toBe(want));
  it('has no answer for a document without times', () => expect(segmentAt([{ ...list[0]!, start_ms: null }], 500)).toBe(-1));
  it('copes with an empty list', () => expect(segmentAt([], 5)).toBe(-1));
});

describe('laying timed words over the text', () => {
  const words = [word('Saya', 0, 200), word('nampak', 200, 500), word('invois', 500, 900, true)];
  it('keeps every time when the text is untouched', () => {
    const t = layout('Saya nampak  invois', words, 0, 1000);
    expect(t.map((x) => [x.text, x.gap, x.at, x.s, x.e, x.d])).toEqual([['Saya', '', 0, 0, 200, false], ['nampak', ' ', 5, 200, 500, false], ['invois', '  ', 13, 500, 900, true]]);
  });
  it('always shows exactly the text of the segment', () => {
    for (const text of ['Saya nampak invois', 'Saya, nampak bil itu.', 'Tiada yang sama', '他说这个是老客户', '  Saya  ', '"Saya" (nampak) invois!']) {
      const t = layout(text, words, 0, 1000);
      expect(t.map((x) => x.gap + x.text).join('') + text.slice(t.length ? t.at(-1)!.at + t.at(-1)!.text.length : 0)).toBe(text);
    }
  });
  it('gives an inserted word the time between its neighbours', () => {
    const t = layout('Saya ada nampak invois', [word('Saya', 0, 200), word('nampak', 400, 500), word('invois', 500, 900)], 0, 1000);
    expect(t[1]).toMatchObject({ text: 'ada', s: 200, e: 400 });
    expect(t[2]).toMatchObject({ s: 400 });
  });
  it('does not lose times to capitals and punctuation', () => expect(layout('saya, nampak invois.', words, 0, 1000).map((x) => x.s)).toEqual([0, 200, 500]));
  it('times stay in order when the whole passage is rewritten', () => {
    const t = layout('satu dua tiga empat', words, 0, 1000).map((x) => x.s!);
    expect(t).toEqual([...t].sort((a, b) => a - b)); expect(t[0]).toBe(0); expect(t[3]).toBe(750);
  });
  it('treats each Chinese character as a word', () => expect(layout('他说 ok', [word('他', 0, 100), word('说', 100, 200), word('ok', 200, 300)], 0, 300)).toHaveLength(3));
  it('keeps Tamil vowel signs when words are compared', () => expect(plain('\u{0B95}\u{0BBF}!')).toBe('\u{0B95}\u{0BBF}'));
  it('makes no times up when there are none', () => expect(layout('No times here', [], 0, 1000).every((x) => x.s === null)).toBe(true));
});

describe('which word is lit', () => {
  const t = layout('a b c', [word('a', 100, 200), word('b', 400, 500), word('c', 600, 700)], 0, 1000);
  it.each([[0, -1], [100, 0], [300, 0], [400, 1], [650, 2], [940, 2], [1000, -1]])('at %i ms it is %i', (ms, want) => expect(tokenAt(t, ms)).toBe(want));
});

describe('words to check', () => {
  const list = [seg('a b', [word('a', 0, 1), word('b', 1, 2, true)]), seg('c', [word('c', 2, 3)]), seg('d e', [word('d', 3, 4, true), word('e', 4, 5, true)])];
  it('goes through all of them and round again', () => {
    const seen: string[] = []; let at = nextFlagged(list, null);
    for (let i = 0; i < 4 && at; i++) { seen.push(at.segment + '.' + at.token); at = nextFlagged(list, at); }
    expect(seen).toEqual(['0.1', '2.0', '2.1', '0.1']);
  });
  it('says so when none are left', () => { expect(nextFlagged([list[1]!], null)).toBeNull(); expect(nextFlagged([], null)).toBeNull(); });
  it('finds the only one again', () => expect(nextFlagged([list[0]!], { segment: 0, token: 1 })).toEqual({ segment: 0, token: 1 }));
  it('counts them', () => expect(countFlagged(list)).toBe(3));
});

describe('small things', () => {
  it.each([[0, '0:00'], [65_999, '1:05'], [3_599_999, '59:59'], [3_600_000, '1:00:00'], [10_800_000, '3:00:00'], [-5, '0:00']])('%i ms reads %s', (ms, s) => expect(clock(ms)).toBe(s));
  it('can show hours for a short time in a long recording', () => expect(clock(65_000, true)).toBe('0:01:05'));
  it('cuts a passage at the word after the cursor', () => {
    const t = layout('one two', [word('one', 0, 400), word('two', 450, 900)], 0, 1000);
    expect(splitTime(t, 4, 0, 1000)).toBe(450); expect(splitTime(t, 7, 0, 1000)).toBe(500); expect(splitTime([], 1, null, null)).toBeNull();
  });
  it('keeps the loudest peak of each column', () => {
    expect(columnsOf([1, 9, 2, 3], 100, 0, 400, 2)).toEqual([9, 3]);
    expect(columnsOf([5], 100, -200, 200, 4)).toEqual([0, 0, 5, 0]);
    expect(columnsOf([1, 2], 100, 0, 200, 4)).toEqual([1, 1, 2, 2]);
  });
});

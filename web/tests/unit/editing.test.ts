import { describe, expect, it } from 'vitest';
import { diffWords, editBlock, missing, moveBlock, sourceRange, textState, tidy, unsettled, voiceless, written } from '../../src/lib/editing';
import type { Block, Segment } from '../../src/lib/types';

const qa = (id: string, answer: string): Block => ({ id, type: 'qa', question: 'Q ' + id, answer, segment_ids: ['s1'], origin: 'ai' });

describe('words of an unknown speaker', () => {
  const seg = (id: string, speaker: string | null) => [id, { id, speaker } as Segment] as const, byId = new Map([seg('a', 'S1'), seg('b', null), seg('c', null)]);
  it('counts the parts that are still open', () => expect(unsettled([qa('1', 'x'), { ...qa('2', 'y'), speaker_unknown: true }, { ...qa('3', 'z'), speaker_unknown: true }])).toEqual([2, 3]));
  it('finds the passages nobody could be told for', () => { expect(voiceless({ segment_ids: ['a', 'b', 'c'] }, byId)).toEqual(['b', 'c']); });
  it('falls back to every link when they were joined or split since', () => { expect(voiceless({ segment_ids: ['a', 'gone'] }, byId)).toEqual(['a', 'gone']); });
});
describe('differences between two wordings', () => {
  const show = (a: string, b: string) => diffWords(a, b).map((p) => ({ same: '', del: '-', add: '+' })[p.op] + p.text);
  it('reads a run of changed words as one change', () => expect(show('In early March.', 'In the first week of March.')).toEqual(['In ', '-early', '+the first week of', ' March.']));
  it('shows nothing changed as one piece', () => expect(show('a b', 'a b')).toEqual(['a b']));
  it('copes with empty sides', () => { expect(show('', 'a b')).toEqual(['+a b']); expect(show('a b', '')).toEqual(['-a b']); });
  it('always gives both wordings back', () => {
    const texts = ['', 'satu', 'satu dua tiga', 'dua  tiga satu', 'satu, dua tiga empat lima', 'lima empat tiga'];
    for (const a of texts) for (const b of texts) {
      const d = diffWords(a, b);
      expect(d.filter((p) => p.op !== 'add').map((p) => p.text).join('')).toBe(a);
      expect(d.filter((p) => p.op !== 'del').map((p) => p.text).join('')).toBe(b);
    }
  });
});

describe('statement blocks', () => {
  const blocks = [qa('1', 'one'), qa('2', 'two')];
  it('new wording is a person\'s work', () => expect(editBlock(blocks, '1', { answer: 'other' })[0]!.origin).toBe('human'));
  it('the same wording, or another link, is not', () => {
    expect(editBlock(blocks, '1', { answer: 'one' })[0]!.origin).toBe('ai');
    expect(editBlock(blocks, '1', { segment_ids: ['s2'] })[0]).toMatchObject({ origin: 'ai', segment_ids: ['s2'] });
  });
  it('leaves the original list alone', () => { editBlock(blocks, '1', { answer: 'x' }); moveBlock(blocks, '1', 1); expect(blocks[0]!.answer).toBe('one'); });
  it('moves within the list only', () => { expect(moveBlock(blocks, '1', 1).map((b) => b.id)).toEqual(['2', '1']); expect(moveBlock(blocks, '1', -1).map((b) => b.id)).toEqual(['1', '2']); });
  it('says what is missing', () => {
    const m = missing({ name: ' ' }, [{ key: 'name', label: 'Name', required: true }, { key: 'addr', label: 'Address', required: false }], [qa('1', ' '), qa('2', 'x')]);
    expect(m.fields.map((f) => f.key)).toEqual(['name']); expect(m.emptyBlocks.map((b) => b.id)).toEqual(['1']); expect(m.noBlocks).toBe(false);
    expect(missing({}, [], []).noBlocks).toBe(true);
  });
  it('finds the stretch of sound behind an answer', () => {
    const by = new Map([['a', { start_ms: 500, end_ms: 900 }], ['b', { start_ms: 100, end_ms: 300 }], ['doc', { start_ms: null, end_ms: null }]]) as unknown as Map<string, Segment>;
    expect(sourceRange(['a', 'b', 'gone', 'doc'], by)).toEqual({ start: 100, end: 900 }); expect(sourceRange(['doc'], by)).toBeNull();
  });
});
it('tidies typed text without changing words', () => expect(tidy('  a \n\n b   c ')).toBe('a b c'));
it('sends text nobody touched as it is', () => { const odd = 'one  two\nthree'; expect(written(odd, odd, odd)).toBe(odd); expect(written(odd, 'somebody else changed it', odd)).toBe(odd); expect(written(odd + ' ', odd, odd)).toBe('one two three'); });
it('certified wins over edited', () => { expect(textState(true, true)).toBe('certified'); expect(textState(true, false)).toBe('edited'); expect(textState(false, false)).toBe('machine'); });

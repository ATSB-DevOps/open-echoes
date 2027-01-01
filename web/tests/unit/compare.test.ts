import { describe, expect, it } from 'vitest';
import { compareStatement, compareText, putBack, quietChange, sameWriting } from '../../src/lib/compare';
import type { Segment, Speaker, Statement } from '../../src/lib/types';

const seg = (id: string, text: string, speaker: string | null = 'Speaker 1'): Segment => ({ id, idx: 0, start_ms: 0, end_ms: 1, speaker, language: 'en', text, words: [], locator: null, revision: 1, edited: false, flags: [] });
const people: Speaker[] = [{ label: 'Speaker 1', name: null, role: null, revision: 1 }, { label: 'Speaker 2', name: 'Tan', role: 'witness', revision: 1 }];

describe('a transcript', () => {
  const old = { segments: [seg('a', 'one'), seg('b', 'two'), seg('c', 'three')], speakers: people };
  it('puts my own change into what I have read, so that it is not reported as somebody else\'s', () => {
    const list = [seg('a', 'one'), seg('b', 'two'), seg('c', 'three')], ids = (l: readonly Segment[]) => l.map((s) => s.id + ' ' + s.text).join(', ');
    expect(ids(putBack(list, ['b'], [seg('b', 'TWO')]))).toBe('a one, b TWO, c three'); expect(ids(putBack(list, ['a'], [seg('a', 'o'), seg('n', 'ne')]))).toBe('a o, n ne, b two, c three'); expect(ids(putBack(list, ['b', 'c'], [seg('b', 'two three')]))).toBe('a one, b two three'); expect(putBack(list, ['gone'], [seg('x', 'x')])).toBe(list);
  });
  it('finds nothing in the same text', () => expect(compareText(old, structuredClone(old))).toEqual([]));
  it('finds changed, added and removed passages, with their place in the newer text', () => {
    const list = compareText(old, { speakers: people, segments: [seg('n', 'new'), seg('a', 'one'), seg('b', 'two!')] });
    expect(list.map((c) => [c.key, c.segment, c.before, c.after])).toEqual([['n', 0, null, 'new'], ['b', 2, 'two', 'two!'], ['c', undefined, 'three', null]]);
  });
  it('finds another speaker, by name when there is one', () => expect(compareText(old, { speakers: people, segments: [seg('a', 'one', 'Speaker 2'), old.segments[1]!, old.segments[2]!] })).toMatchObject([{ kind: 'speaker', segment: 0, before: 'Speaker 1', after: 'Tan' }]));
  it('finds a new name and a new role', () => expect(compareText(old, { segments: old.segments, speakers: [{ label: 'Speaker 1', name: 'Badrul', role: 'officer', revision: 2 }, people[1]!] }).map((c) => [c.kind, c.before, c.after])).toEqual([['name', 'Speaker 1', 'Badrul'], ['name', '-', 'officer']]));
});

describe('a statement', () => {
  type Part = Pick<Statement, 'header' | 'blocks' | 'template'>;
  const block = (id: string, question: string, answer: string) => ({ id, type: 'qa' as const, question, answer, segment_ids: [], origin: 'human' as const });
  const template = { id: 't', name: 'T', language: 'en', style: 'qa' as const, header_fields: [{ key: 'n', label: 'Full name', required: true }], opening: '', closing: '', built_in: true, department_id: null };
  const old: Part = { template, header: { n: 'Tan' }, blocks: [block('1', 'Who?', 'Me.'), block('2', 'When?', 'Then.')] };
  it('knows its own writing again, whoever the server says wrote each part', () => {
    expect(sameWriting(old, { header: { ...old.header, empty: '' }, blocks: old.blocks.map((b) => ({ ...b, origin: 'ai' as const })) })).toBe(true);
    expect(sameWriting(old, { ...old, header: { n: 'Tan Wei' } })).toBe(false); expect(sameWriting(old, { ...old, blocks: [...old.blocks].reverse() })).toBe(false);
    expect(sameWriting(old, { ...old, blocks: old.blocks.map((b) => ({ ...b, segment_ids: ['x'] })) })).toBe(false);
  });
  it('finds nothing in the same statement', () => expect(compareStatement(old, structuredClone(old))).toEqual([]));
  it('names the particulars by their label', () => expect(compareStatement(old, { ...old, header: { n: 'Tan Wei' } })).toMatchObject([{ label: 'Full name', before: 'Tan', after: 'Tan Wei' }]));
  it('finds a changed question, a changed answer, and what was added or removed', () => {
    const list = compareStatement(old, { ...old, blocks: [block('1', 'Who is it?', 'Me!'), block('3', 'Why?', 'Because.')] });
    expect(list.map((c) => [c.key, c.block, c.before, c.after])).toEqual([['1q', 0, 'Who?', 'Who is it?'], ['1', 0, 'Me.', 'Me!'], ['3', 1, null, 'Why? Because.'], ['2', 1, 'When? Then.', null]]);
  });
  it('notices other links and another state behind the same words', () => {
    const was = { ...old, status: 'in_review' as const }, linked = { ...was, blocks: [was.blocks[0]!, { ...was.blocks[1]!, segment_ids: ['x'] }] };
    expect(compareStatement(was, linked)).toEqual([]); expect(quietChange(was, linked)).toEqual({ links: [2], settled: [], status: null }); expect(quietChange(was, { ...was, status: 'signed' })).toEqual({ links: [], settled: [], status: 'signed' }); expect(quietChange(was, structuredClone(was))).toBeNull();
    const open = { ...was, blocks: [was.blocks[0]!, { ...was.blocks[1]!, speaker_unknown: true as const }] }, done = { ...was, blocks: [was.blocks[0]!, { ...was.blocks[1]!, speaker_confirmed: { by: { id: 'u', name: 'Chong' }, at: '2026-12-26T00:00:00Z', how: 'confirmed' as const } }] };
    expect(quietChange(open, done)).toEqual({ links: [], settled: [2], status: null }); expect(quietChange(was, done)).toBeNull();
  });
  it('says so when only the order changed', () => expect(compareStatement(old, { ...old, blocks: [...old.blocks].reverse() })).toMatchObject([{ key: 'order', before: '1, 2', after: '2, 1' }]));
});

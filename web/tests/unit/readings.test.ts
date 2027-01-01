import { describe, expect, it } from 'vitest';
import { joined, readings, sideBySide, withOther } from '../../src/lib/readings';
import { layout, nextFlagged } from '../../src/lib/timing';
import type { Segment, Word } from '../../src/lib/types';

const word = (t: string, s: number | null = null, more: Partial<Word> = {}): Word => ({ t, s, e: s === null ? null : s + 90, ...more });
const TEXT = 'dia bayar RM 8,000.00 sahaja';
const WORDS = [word('dia', 0), word('bayar', 100), word('RM', 200, { d: true, alt: 'RM 3,000.00', alt_from: 'text_layer' }), word('8,000.00', 300, { d: true, alt_span: true }), word('sahaja', 400)];
const at = (text: string, words: Word[], flags: string[] = []) => { const tokens = layout(text, words, 0, 500); return { tokens, list: readings({ text, words, flags }, tokens) }; };

describe('the other reading', () => {
  it('belongs to its whole run', () => expect(at(TEXT, WORDS).list).toEqual([{ from: 2, to: 4, at: [2], kind: 'words', cut: false, text: 'RM 8,000.00', disputed: true, alt: 'RM 3,000.00', source: 'text_layer', s: 200, e: 390 }]));
  it('takes the place of the whole run', () => { const { tokens, list } = at(TEXT, WORDS); expect(withOther(TEXT, tokens, list[0]!)).toBe('dia bayar RM 3,000.00 sahaja'); });
  it('brings back what was deleted without losing the word beside it', () => {
    const words = [word('paid'), word('quickly', null, { d: true, alt: 'RM3,000 quickly', alt_from: 'tracked_change' })], { tokens, list } = at('paid quickly', words);
    expect(withOther('paid quickly', tokens, list[0]!)).toBe('paid RM3,000 quickly'); expect(sideBySide('quickly', 'RM3,000 quickly').other.filter((p) => p.differs).map((p) => p.text.trim())).toEqual(['RM3,000']); expect(sideBySide('quickly', 'RM3,000 quickly').text.some((p) => p.differs)).toBe(false);
  });
  it('can be nothing at all', () => {
    const cut = (text: string, k: number) => { const words = text.split(' ').map((t, i) => word(t, null, i === k ? { d: true, alt: '', alt_from: 'second_model' } : {})), { tokens, list } = at(text, words); return withOther(text, tokens, list[0]!); };
    expect([cut('one two three', 0), cut('one two three', 1), cut('one two three', 2), cut('one', 0)]).toEqual(['two three', 'one three', 'one two', '']);
  });
  it('may be missing for a word in dispute, which then stands for itself', () => expect(at('a b c', [word('a', null, { d: true }), word('b', null, { d: true }), word('c')]).list.map((r) => [r.from, r.to, r.alt, r.disputed])).toEqual([[0, 1, null, true], [1, 2, null, true]]));
  it('is known without a dispute', () => expect(at('0.1', [word('0.1', null, { alt: '0.125', alt_from: 'stored_value' })]).list.map((r) => [r.disputed, r.alt, r.source])).toEqual([[false, '0.125', 'stored_value']]));
  it('keeps the position in the words when the text was laid out anew', () => expect(at('Tan, dia bayar RM 8,000.00 sahaja', WORDS).list.map((r) => [r.from, r.at, r.text])).toEqual([[3, [2], 'RM 8,000.00']]));
  it('is one decision for words that one source alone has', () => {
    const words = ['paid', 'in', 'cash'].map((t) => word(t, null, { d: true })), { tokens, list } = at('paid in cash', words, ['disagreement', 'text_layer_only']);
    expect(list).toMatchObject([{ from: 0, to: 3, at: [0, 1, 2], kind: 'only', source: 'text_layer', alt: '' }]); expect(withOther('paid in cash', tokens, list[0]!)).toBe('');
    // A person corrected the middle word: what is left is still settled place by place, with every word of it.
    expect(at('paid in cash', [words[0]!, word('in'), words[2]!], ['second_model_only']).list.map((r) => [r.at, r.source])).toEqual([[[0], 'second_model'], [[2], 'second_model']]);
  });
  it('is one decision for a long deletion that comes in pieces', () => {
    const gone = (alt: string) => word('[…]', null, { d: true, alt, alt_from: 'tracked_change' }), { tokens, list } = at('[…] […]', [gone('He was paid'), gone('in cash.')], ['disagreement']);
    expect(list).toMatchObject([{ at: [0, 1], kind: 'deleted', alt: 'He was paid in cash.', source: 'tracked_change' }]); expect(withOther('[…] […]', tokens, list[0]!)).toBe('He was paid in cash.');
  });
  it('is not offered as text when only its beginning came', () => { const cut = (alt: string) => at('yes', [word('yes', null, { d: true, alt, alt_from: 'second_model' })]).list[0]!.cut; expect([cut('and then he went …'), cut('and then he went…'), cut('')]).toEqual([true, false, false]); });
  it('is one line in the history for marked words side by side', () => {
    const r = (n: number, text: string, alt: string | null = null) => ({ at: n, count: 1, text, disputed: true, alt, alt_from: null });
    expect(joined([r(0, 'paid'), r(1, 'in'), r(3, 'cash'), r(4, 'now', 'soon')]).map((x) => [x.at, x.count, x.text])).toEqual([[0, 2, 'paid in'], [3, 1, 'cash'], [4, 1, 'now']]);
  });
  it('emphasises only the words that differ', () => { const s = sideBySide('RM 8,000.00', 'RM 3,000.00'), odd = (l: typeof s.text) => l.filter((p) => p.differs).map((p) => p.text); expect([odd(s.text), odd(s.other)]).toEqual([['8,000.00'], ['3,000.00']]); expect(s.text.map((p) => p.text).join('')).toBe('RM 8,000.00'); expect(s.other.map((p) => p.text).join('')).toBe('RM 3,000.00'); });
  it('is one stop on the way through the words to check, and none when it is not in dispute', () => {
    const seg = (words: Word[]) => ({ id: 'x', text: words.map((w) => w.t).join(' '), words, start_ms: 0, end_ms: 500, flags: [] }) as unknown as Segment, list = [seg(WORDS), seg([word('0.1', null, { alt: '0.125', alt_from: 'stored_value' })]), seg([word('z', null, { d: true })])];
    const first = nextFlagged(list, null), second = nextFlagged(list, first); expect([first, second, nextFlagged(list, second)]).toEqual([{ segment: 0, token: 2 }, { segment: 2, token: 0 }, { segment: 0, token: 2 }]);
  });
});

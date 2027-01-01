import { expect, test } from 'vitest';
import { markedTokens } from '../../src/lib/findMarks';
import { build, words } from '../../src/lib/localIndex';

test('Tamil marks stay with letters and Han pairs overlap without Segmenter', () => {
  expect(words('வணக்கம் 中文字', null)).toEqual(['வணக்கம்', '中文', '文字']);
  expect(words('வணக்கம் Hello')).toEqual(['வணக்கம்', 'hello']);
});

test('exact before typo, prefix and several words, replacing corrected rows', () => {
  const find = build(['xayment March', 'March payment', 'payment']);
  expect(find('payment March').map((m) => m.index)).toEqual([1, 0]);
  expect(find('paym').map((m) => m.index)).toEqual([1, 2]);
  const updated = build(['receipt March']);
  expect(updated('payment')).toEqual([]);
  expect(updated('receipx')).toHaveLength(1);
});

test('a match across timed Han characters marks only that occurrence', () => {
  const tokens = Array.from('中文中', (text) => ({ text, gap: '' }));
  expect(markedTokens(tokens, ['中文'])).toEqual([true, true, false]);
  expect(markedTokens(tokens, [])).toBeNull();
});

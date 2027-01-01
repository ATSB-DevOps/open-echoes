import { expect, it } from 'vitest';
import { left } from '../../src/lib/typed';

interface Draft { text: string; speaker: string; revision: number }
const sent: Draft = { text: 'first', speaker: 'A', revision: 3 }, stored = { revision: 4 };
it('is finished when nothing was typed since the save began', () => { expect(left({ ...sent }, sent, ['text', 'speaker'], stored)).toBeNull(); expect(left(null, sent, ['text'], stored)).toBeNull(); });
it('keeps what was typed while the save ran, on top of what is stored now', () => {
  expect(left({ ...sent, text: 'first and more' }, sent, ['text', 'speaker'], stored)).toEqual({ text: 'first and more', speaker: 'A', revision: 4 });
  // Typed back to nothing is typed as well.
  expect(left({ ...sent, text: '' }, sent, ['text', 'speaker'], stored)).toEqual({ text: '', speaker: 'A', revision: 4 });
});
it('leaves the draft of something else alone', () => { const other = { ...sent, text: 'other' }; expect(left(other, sent, ['text'], stored, () => false)).toBe(other); });

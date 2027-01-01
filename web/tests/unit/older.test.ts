import { describe, expect, it } from 'vitest';
import { whyOld } from '../../src/lib/older';

const en = (a: string) => a, ms = (_: string, b: string) => b;
describe('why something is out of date', () => {
  it('names a change only when there was one', () => {
    expect(whyOld(en, ['missing'])).toBe('A part of the original text has no line here.');
    expect(whyOld(en, ['speakers'])).toBe('Who is speaking was changed after this was made.');
    expect(whyOld(en, ['transcript', 'speakers'])).toBe('The original has changed since this was made: its words, who is speaking, a settled word, or how it is divided.');
    expect(whyOld(en, ['transcript', 'missing'])).toBe('The original has changed since this was made: its words, who is speaking, a settled word, or how it is divided. A part of the original text has no line here.');
    expect(whyOld(ms, ['speakers', 'missing'])).toBe('Siapa yang bercakap telah diubah selepas ini dibuat. Sebahagian teks asal tiada baris di sini.');
  });
  it('still says something when the parts are not known', () => { expect(whyOld(en)).toBe('The original has changed since this was made: its words, who is speaking, a settled word, or how it is divided.'); });
});

import { expect, it } from 'vitest';
import { LANGUAGE_CODES, MAIN_TARGETS, OTHER_TARGETS, languageName, otherTargets } from '../../src/lib/format';

it('keeps translation choices separate from spoken languages and read-back', () => {
  expect(MAIN_TARGETS).toEqual(['ms', 'en', 'zh', 'ta']);
  expect(LANGUAGE_CODES).toEqual('ms en zh ta id yue bn ne my th vi hi ur ar tl ja ko'.split(' '));
  expect(new Set(OTHER_TARGETS).size).toBe(31);
  expect(OTHER_TARGETS).not.toContain('yue');
  expect(languageName('yue')).toBe('Cantonese');
  expect(languageName('tl')).toBe(languageName('fil'));
  const names = otherTargets().map(languageName);
  expect(names).toEqual([...names].sort((a, b) => a.localeCompare(b, 'en')));
});

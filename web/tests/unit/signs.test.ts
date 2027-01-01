import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { LangProvider } from '../../src/lib/i18n';
import { Signs } from '../../src/ui/signs';

const show = (text: string, lang = 'en') => { vi.stubGlobal('localStorage', { getItem: () => lang }); vi.stubGlobal('navigator', { language: 'en' }); return renderToStaticMarkup(createElement(LangProvider, null, createElement(Signs, { text }))); };
it('a ticked and an empty box have words of their own, not only a shape', () => {
  const x = show('Setuju: ☑ Tidak setuju: ☐'); expect([...x.matchAll(/aria-label="([^"]+)"/g)].map((m) => m[1])).toEqual(['ticked', 'not ticked']);
  expect([...show('☑ ☐ ☒ ✓ ✗', 'ms').matchAll(/aria-label="([^"]+)"/g)].map((m) => m[1])).toEqual(['ditanda', 'tidak ditanda', 'dipangkah', 'tanda rait', 'tanda pangkah']);
});
it('each sign looks different, and the letters stay in the text for searching and copying', () => {
  const marks = [...'☑☐☒✓✗'].map((c) => /<svg[\s\S]*<\/svg>/.exec(show(c))![0]); expect(new Set(marks).size).toBe(5);
  expect(show('Setuju: ☑ ya').replace(/<[^>]+>/g, '')).toBe('Setuju: ☑ ya'); expect(show('no box')).toBe('no box');
});

import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { LangProvider } from '../../src/lib/i18n';
import { parse, target, type Block, type Inline } from '../../src/lib/markdown';

const ROOT = new URL('../../../', import.meta.url).pathname;
const FILES = { pilot: 'docs/PILOT.md', operation: 'docs/OPERATIONS.md', developers: 'docs/DEVELOPMENT.md', contract: 'docs/CONTRACT.md' };
const read = (f: string) => readFileSync(ROOT + f, 'utf8');
/** All words, and those outside code. */
const said = (blocks: Block[]) => {
  const all: string[] = [], prose: string[] = [];
  const words = (of: Inline[]): string => of.map((x) => (x.t === 'text' ? x.text : x.t === 'code' ? '[code]' : words(x.of))).join(''), whole = (of: Inline[]): string => of.map((x) => ('text' in x ? x.text : whole(x.of))).join('');
  const line = (of: Inline[]) => { all.push(whole(of)); prose.push(words(of)); };
  const walk = (bs: Block[]) => { for (const b of bs) if (b.t === 'code') all.push(b.text); else if (b.t === 'list') b.items.forEach(walk); else if (b.t === 'table') [b.head, ...b.rows].forEach((r) => r.forEach(line)); else line(b.of); };
  walk(blocks); return { all: all.join('\n'), prose };
};
/** Letters and numbers one after the other. Whether there is a space between two of them is not looked at. */
const letters = (s: string) => (s.match(/[\p{L}\p{N}]+/gu) ?? []).join('');

describe.each(Object.entries(FILES))('%s', (id, name) => {
  const source = read(name), blocks = parse(source), { all, prose } = said(blocks);
  it('loses nothing', () => {
    // What is no text: where a link leads to, the language of a block of code, and the numbers of a list, which the browser writes.
    const lines = source.replace(/\]\([^()\s]+\)/g, ']').replace(/^( *)```\w+$/gm, '$1```').split('\n').map((l) => l.replace(/^( *)\d+[.)] +(?=\S)/, '$1'));
    const numbers = [...source.matchAll(/^ *(\d+)[.)] +(?=\S)/gm)].length; let made = 0;
    const count = (bs: Block[]) => { for (const b of bs) if (b.t === 'list') { if (b.start !== null) made += b.items.length; b.items.forEach(count); } }; count(blocks);
    expect(made).toBe(numbers); expect(letters(all) === letters(lines.join('\n'))).toBe(true);
  });
  it('leaves no signs of Markdown', () => { for (const p of prose) expect(p).not.toMatch(/\*\*|`|\]\(|^#{1,6} |^\s*\||^\s*- |\\\|/); });
  it('has one address for each heading, and every link within the documents finds its place', () => {
    const ids = (bs: Block[]) => bs.flatMap((b) => (b.t === 'heading' ? [b.id] : [])), own = ids(blocks); expect(new Set(own).size).toBe(own.length); expect(own.length).toBeGreaterThan(5);
    for (const m of source.matchAll(/\]\(([^()\s]+)\)/g)) {
      const to = target(m[1]!, id); expect(to, m[1]).not.toBeNull(); if (!to || !('page' in to)) continue;
      const u = new URL(to.page, 'https://x'), at = u.searchParams.get('at'), there = FILES[u.pathname.slice(6) as keyof typeof FILES]; expect(there, m[1]).toBeTruthy(); if (at) expect(ids(parse(read(there)))).toContain(at);
    }
  });
});
it('reads lists in lists, sentences that go on, tables with a bar in a cell, and code', () => {
  expect(parse('- one\n  goes on\n  - inner\n- two\n\nAfter')).toEqual([{ t: 'list', start: null, items: [[{ t: 'para', of: [{ t: 'text', text: 'one goes on' }] }, { t: 'list', start: null, items: [[{ t: 'para', of: [{ t: 'text', text: 'inner' }] }]] }], [{ t: 'para', of: [{ t: 'text', text: 'two' }] }]] }, { t: 'para', of: [{ t: 'text', text: 'After' }] }]);
  expect(parse('| a | b |\n|---|---|\n| `x\\|y` | |')).toEqual([{ t: 'table', head: [[{ t: 'text', text: 'a' }], [{ t: 'text', text: 'b' }]], rows: [[[{ t: 'code', text: 'x|y' }], []]] }]);
  expect(parse('3. a\n\n   ```sh\n   # no heading\n     deep\n   ```')).toEqual([{ t: 'list', start: 3, items: [[{ t: 'para', of: [{ t: 'text', text: 'a' }] }, { t: 'code', text: '# no heading\n  deep' }]] }]);
  expect(parse('Since\n16. March')).toEqual([{ t: 'para', of: [{ t: 'text', text: 'Since 16. March' }] }]);
});
it('leads to pages of the app, outside, or nowhere', () => {
  expect(target('OPERATIONS.md#behind-cloudflare-tunnel', 'pilot')).toEqual({ page: '/docs/operation?at=behind-cloudflare-tunnel' }); expect(target('#parts', 'operation')).toEqual({ page: '/docs/operation?at=parts' });
  expect(target('https://docs.astral.sh/uv/', 'developers')).toEqual({ outside: 'https://docs.astral.sh/uv/' });
  for (const x of ['audit/README.md', 'PLAN.md', '../deploy/init.sh', 'javascript:alert(1)', 'http://plain.example']) expect(target(x, 'pilot'), x).toBeNull();
});
describe('on the page', () => {
  beforeAll(() => { const none = () => {}; vi.stubGlobal('localStorage', { getItem: () => 'en' }); vi.stubGlobal('navigator', { language: 'en' }); vi.stubGlobal('location', { pathname: '/', search: '' }); vi.stubGlobal('window', { addEventListener: none, removeEventListener: none, matchMedia: () => ({ matches: false, addEventListener: none }) }); });
  it('a document never becomes HTML', async () => {
    const { Markdown } = await import('../../src/ui/markdown');
    const html = renderToStaticMarkup(createElement(LangProvider, null, createElement(Markdown, { blocks: parse('Hello <img src=x onerror=alert(1)> **<b>**\n\n[go](javascript:alert) [plan](PLAN.md)'), doc: 'pilot' })));
    expect(html).toBe('<p>Hello &lt;img src=x onerror=alert(1)&gt; <strong>&lt;b&gt;</strong></p><p>go plan</p>');
  });
});
it('nothing of the documents is in the web app, which everybody can load', () => {
  const lines = Object.values(FILES).flatMap((f) => read(f).split('\n').map((l) => l.trim()).filter((l) => l.length > 70)), web = ROOT + 'web/';
  const files = (at: string): string[] => readdirSync(at, { withFileTypes: true, recursive: true }).filter((e) => e.isFile() && /\.(tsx?|css|html|json|webmanifest|txt|md|svg)$/.test(e.name)).map((e) => join(e.parentPath, e.name));
  for (const f of [...files(web + 'src'), ...files(web + 'public'), web + 'index.html']) { const text = readFileSync(f, 'utf8'); for (const l of lines) if (text.includes(l)) throw new Error(f + ' holds: ' + l); expect(text, f).not.toMatch(/\.md\?(raw|url)/); }
});

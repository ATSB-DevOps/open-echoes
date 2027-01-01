import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';
import { asks, enters } from '../asks';
import { NOTHING_TO_LOSE, WAYS } from '../dialogs';

const all = asks('src'), key = (a: { file: string; kind: string; words: string }) => a.file + ' | ' + a.kind + ' | ' + (a.words || '-');

it('the contract lists every check box and every dialog, with what clears it', () => {
  const contract = readFileSync('../docs/CONTRACT.md', 'utf8');
  const part = ['**Every check box and dialog**', '**Masking check boxes**'].map(title => contract.split(title)[1]!.split('\n\n**')[0]!.split('\n## ')[0]!).join('\n');
  const rows = part.split('\n').filter((l) => /^\| (pages|ui)\//.test(l)).map((l) => l.split(' | ').map((x) => x.replace(/^\| | \|$/g, '').trim()));
  expect(rows.map((r) => r.slice(0, 3).join(' | ')).sort()).toEqual(all.map(key).sort());
  for (const r of rows) expect(r[3]?.length, r.join(' | ')).toBeGreaterThan(5);
});
it('a tick with which somebody vouches for something is an Agree, and an Agree has a name of its own', () => {
  const names = all.filter((a) => a.kind === 'Agree').map((a) => a.words); expect(names.sort()).toEqual(['certify', 'local-ai', 'lock', 'old-translation', 'readback', 'sign', 'speaker']); expect(new Set(names).size).toBe(names.length);
});
it('every dialog is opened and left by the browser test, or has nothing in it that could be lost', () => {
  const dialogs = all.filter((a) => a.kind === 'Dialog' || a.kind === 'Confirm' || a.kind === 'StepUp').map((a) => a.file + ' | ' + (a.words || '-'));
  expect([...Object.keys(WAYS), ...Object.keys(NOTHING_TO_LOSE)].sort()).toEqual([...new Set(dialogs)].sort());
  for (const a of enters('src')) if (NOTHING_TO_LOSE[a]) expect(NOTHING_TO_LOSE[a], a + ' has something to enter').toMatch(/^at once|^the parts of/);
});

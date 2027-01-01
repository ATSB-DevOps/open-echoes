import { expect, it } from 'vitest';
import { fromInput, levelsOf, match, sortOut, type Picked } from '../../src/lib/picked';
import type { BatchFile, FileState } from '../../src/lib/types';

const pick = (path: string, size = 5): Picked => ({ file: new File(['x'.repeat(size)], path.split('/').pop()!), path });
const row = (n: number, path: string, state: FileState = 'missing', size = 5): BatchFile => ({ id: 'f' + n, n, state, item_id: null, hidden: false, filename: path.split('/').pop()!, title: null, reference: path.includes('/') ? path : null, size, kind: 'document', classification: 'internal', language_hints: [], sha256: null, error: null, stage: null, progress: null, send_again: false });
const sent = (rows: BatchFile[], picked: Picked[]) => match(rows, picked).send.map((x) => x.row.id);

it('leaves out what cannot be read, and says why', () => {
  const { good, left } = sortOut([pick('A/one.PDF'), pick('A/two.exe'), pick('A/three.txt', 0), pick('A/.DS_Store'), pick('A/~$one.docx'), pick('A/Thumbs.db')]);
  expect(good.map((p) => p.path)).toEqual(['A/one.PDF']); expect(left).toEqual([{ path: 'A/two.exe', why: 'type' }, { path: 'A/three.txt', why: 'empty' }]);
  expect(sortOut([pick('.txt')]).good).toHaveLength(1); expect(fromInput(null)).toEqual([]);
});
it('puts a folder in the order in which people count, and leaves chosen files as they came', () => {
  const order = (...l: string[]) => sortOut(l.map((x) => pick(x))).good.map((p) => p.path);
  expect(order('A/scan 10.pdf', 'A/b/1.pdf', 'A/scan 2.pdf')).toEqual(['A/b/1.pdf', 'A/scan 2.pdf', 'A/scan 10.pdf']); expect(order('c.pdf', 'a.pdf')).toEqual(['c.pdf', 'a.pdf']);
});
it('sends only what is missing', () => {
  const m = match([row(1, 'a.txt', 'ready'), row(2, 'b.txt'), row(3, 'c.txt', 'failed')], [pick('a.txt'), pick('b.txt'), pick('c.txt'), pick('d.txt'), pick('b.txt', 6)]);
  expect(m.send.map((x) => x.row.id)).toEqual(['f2']); expect([m.there, m.others]).toEqual([2, 2]);
  expect(sent([{ ...row(1, 'a.txt', 'failed'), send_again: true }], [pick('a.txt')])).toEqual(['f1']);
});
it('sends in the order of the batch, so that interrupted files are finished first', () => {
  expect(sent([row(1, 'A/1.txt', 'ready'), row(2, 'A/2.txt'), row(3, 'A/3.txt'), row(4, 'A/4.txt')], [pick('A/4.txt'), pick('A/1.txt'), pick('A/3.txt'), pick('A/2.txt')])).toEqual(['f2', 'f3', 'f4']);
});
it('keeps files of the same name apart by their folder, and never guesses', () => {
  const rows = [row(1, 'A/x/scan.pdf', 'ready'), row(2, 'A/y/scan.pdf')];
  expect(sent(rows, [pick('A/x/scan.pdf'), pick('A/y/scan.pdf')])).toEqual(['f2']);
  // Without the folder nothing says which one it is, also when only one of them is missing.
  const m = match(rows, [pick('scan.pdf')]); expect(m.send).toEqual([]); expect(m.unsure).toEqual(['scan.pdf']);
  expect(sent([row(1, 'scan.pdf')], [pick('A/scan.pdf'), pick('B/scan.pdf')])).toEqual([]);
  // Another folder above it, and only one of that name.
  expect(sent([row(1, 'A/x/scan.pdf')], [pick('x/scan.pdf')])).toEqual(['f1']);
});
it('names every classification under which files go, the lowest first', () => {
  expect(levelsOf([{ ...row(1, 'a.txt'), classification: 'restricted' }, row(2, 'b.txt'), row(3, 'c.txt')])).toEqual(['internal', 'restricted']); expect(levelsOf([])).toEqual([]);
});
it('takes a file once', () => { expect(sent([row(1, 'A/a.txt')], [pick('A/a.txt'), pick('A/a.txt')])).toEqual(['f1']); });

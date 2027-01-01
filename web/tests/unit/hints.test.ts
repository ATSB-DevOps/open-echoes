import { describe, expect, it } from 'vitest';
import { alike, unlinked } from '../../src/lib/hints';
import type { Segment } from '../../src/lib/types';

const seg = (id: string, text = 'words') => ({ id, text }) as Segment;
const point = (...segment_ids: string[]) => ({ text: 'p', segment_ids });

describe('lines not linked', () => {
  const lines = [seg('a'), seg('b'), seg('c', '  '), seg('d')];
  it('counts the lines with words that no point names, in order', () => expect(unlinked(lines, [point('b'), point('b')])).toEqual({ list: [lines[0], lines[3]], total: 3 }));
  it('counts a line once, and not one that only looks filled', () => expect(unlinked([seg('a'), seg('a'), seg('b'), seg('c', String.fromCharCode(133))], [point('b')])).toEqual({ list: [seg('a')], total: 2 }));
  it('says nothing when one id has two texts', () => expect(unlinked([seg('a'), seg('a', ' ')], [])).toBeNull());
  it('counts all when there is no point', () => expect(unlinked(lines, [])!.list).toHaveLength(3));
  it('says nothing when a point names a line that is not there', () => expect(unlinked(lines, [point('a', 'gone')])).toBeNull());
});

const hints = (type: string, ...names: string[]) => {
  const list = names.map((text) => ({ type, text, segment_ids: [] })), found = alike(list);
  return list.map((e) => { const h = found.get(e); return h ? (h.any ? 'any ' : '') + h.others.map((o) => names.indexOf(o.text)).sort((a, b) => a - b).join() : ''; });
};
const people = (...names: string[]) => hints('person', ...names);

describe('names that may be one', () => {
  it('matches a given name with a title to the same with a parent', () => expect(people('Encik Ahmad', 'Ahmad bin Ali')).toEqual(['1', '0']));
  it('never matches the parent', () => expect(people('Ali', 'Ahmad bin Ali', 'Mani', 'Ravi a/l Mani', 'Ravi a/l Kumar')).toEqual(['', '', '', '', '']));
  it('keeps different parents apart, and says so for a short name', () => expect(people('Ahmad', 'Ahmad bin Ali', 'Ahmad bin Abu')).toEqual(['any 1,2', '0', '0']));
  it('wants the whole given name', () => expect(people('Ahmad', 'Ahmadi', 'Ahmad Faiz bin Ali')).toEqual(['', '', '']));
  it('does not mix men and women', () => { expect(people('Encik Tan', 'Puan Tan')).toEqual(['', '']); expect(people('Puan Ahmad', 'Ahmad bin Ali')).toEqual(['', '']); expect(people('Siti bin Ali', 'Siti binti Ali')).toEqual(['', '']); });
  it('lists a name that begins several, and says nothing about one', () => { expect(people('Encik Tan', 'Tan Wei', 'Tan Mei')).toEqual(['any 1,2', 'any 0', 'any 0']); expect(people('Encik Tan', 'Tan Wei')).toEqual(['', '']); });
  it('strips stacked titles', () => expect(people("Tan Sri Dr. Lim Ah Kow", 'Mr Lim Ah Kow', "Dato' Lim Ah Kow")).toEqual(['1,2', '0,2', '0,1']));
  it('compares Chinese and Tamil whole', () => { expect(people('林', '林明')).toEqual(['', '']); expect(people('林 明', '林明')).toEqual(['1', '0']); expect(people('குமார்', 'குமர்')).toEqual(['', '']); });
  it('leaves out roles, codes, numbers and doubts', () => expect(people('the manager', 'manager', '[PERSON_1]', '[PERSON_1]', 'Ali or Abu', 'Ali or Abu', 'Ali?', 'Ali?')).toEqual(['', '', '', '', '', '', '', '']));
  it('keeps the legal ending of an organisation', () => expect(hints('organisation', 'ABC Sdn. Bhd.', 'ABC Sdn Bhd', 'ABC Bhd')).toEqual(['1', '0', '']));
  it('leaves out codes and numbers in every branch', () => { expect(hints('organisation', '[PERSON_1A]', '[PERSON_1A].', '0123456789', '012 345 6789')).toEqual(['', '', '', '']); expect(people('林 [PERSON_1A]', '林[PERSON_1A]', 'Pengurus Besar', 'Encik Pengurus Besar')).toEqual(['', '', '', '']); });
  it('leaves out initials and keeps bin apart from a/l', () => { expect(people('K.', 'K bin Ali')).toEqual(['', '']); expect(people('Ali bin Abu', 'Ali a/l Abu')).toEqual(['', '']); expect(people('Ahmad', 'Ahmad bin Ali', 'Ahmad binti Ali')).toEqual(['any 1,2', '0', '0']); });
  it('reads other ways of writing the same', () => { expect(people('An Wei', 'Mr An Wei')).toEqual(['1', '0']); expect(people('Datin Seri Siti', 'Siti binti Ali')).toEqual(['1', '0']); expect(people('Ravi', 'Ravi A / L Mani')).toEqual(['1', '0']); expect(people('林。明', '林明')).toEqual(['1', '0']); expect(people('Dr. குமார்', 'குமார்', 'Dr 林明', '林明')).toEqual(['1', '0', '3', '2']); });
  it('says nothing about a very large group', () => expect(people(...Array<string>(31).fill('Ahmad')).every((h) => h === '')).toBe(true));
  it('leaves out plates, roles after another word, and initials', () => { expect(hints('organisation', 'WXY1234', 'WXY 1234')).toEqual(['', '']); expect(people('General Manager', 'Mr General Manager', 'A. B.', 'Mr A. B.')).toEqual(['', '', '', '']); expect(people('குமார் a/l மணி', 'குமார் a/p மணி')).toEqual(['', '']); });
  it('says "any of" where the titles of the others clash', () => expect(people('林明', 'Mr 林明', 'Ms 林明')).toEqual(['any 1,2', '0', '0']));
  it('leaves out a plate with a full stop and a village head', () => { expect(hints('organisation', 'WXY1234.', 'WXY 1234.')).toEqual(['', '']); expect(people('Ketua Kampung', 'Encik Ketua Kampung')).toEqual(['', '']); });
  it('says nothing about other kinds', () => { for (const type of ['date', 'time', 'amount', 'identity_number', 'vehicle', 'account', 'contact', 'place', 'document', 'other']) expect(hints(type, 'March', 'March')).toEqual(['', '']); });
});

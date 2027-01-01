import { readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeAll, expect, it, vi } from 'vitest';
import { differsText, differText, manyRecords } from '../../src/lib/differs';
import { alertText } from '../../src/lib/format';
import { LangProvider } from '../../src/lib/i18n';

const ID = '22222222-2222-4222-8222-222222222222', AT = '2026-12-26T11:00:00Z';
/** Every record that the server can name (record.rs, called), and everything that it can say of one. */
const RECORDS = ['The record of the item', 'The record of the speakers', 'The list of warnings', 'The certificate ' + ID, 'Pass 2 of the transcript with its revisions', 'The statement ' + ID, 'The model call ' + ID, 'The rendition ' + ID, 'The record brand_new'];
const STATES = [' is not what the audit log says it was after its last change.', ' is missing. The audit log names it.', ' is not in the audit log.', ' was changed between two entries of the audit log.'];
const OTHERS = ['The original file is not the one that the audit log names.', 'The original file is not the one that the record of the item names.', 'The certificate is about another text than the present one.', 'The audit log does not hold the certificate of ' + AT + '.', 'The audit log names another number of words in dispute for the certificate of ' + AT + '.', 'The report of the recording device is not the one that the audit log names.',
  'The warnings about the source are not the ones that the audit log names: media_damaged, struck_out.', 'The acknowledgement of the warning media_damaged is not the one that the audit log names.', 'The versions of the statement ' + ID + ' that were sent back are not the ones that the audit log names.', 'The locked statement ' + ID + ' was changed.', 'The signature of the locked statement ' + ID + ' is wrong.', 'The audit log does not hold the lock of the statement ' + ID + '.',
  ...['read-backs', 'signatures', 'speaker confirmations', 'removed speaker marks', 'speaker names'].map((k) => 'The ' + k + ' of the statement ' + ID + ' are not the ones that the audit log names.'),
  'The certificate of the disposal is missing. The audit log names it.', 'The signature of the certificate of the disposal is wrong.', 'The certificate of the disposal is about another item.', 'The audit log does not hold the disposal.', 'The certificate of the disposal is not the one that the audit log names.', 'The item is not the one that the certificate of the disposal describes.'];
const ALL = [...RECORDS.flatMap((r) => STATES.map((s) => r + s)), ...OTHERS];
/** The same, taken from the server itself, so that a new sentence without Malay fails here. */
const RUST = ['record.rs', 'records.rs'].map((f) => readFileSync(new URL('../../../crates/api/src/' + f, import.meta.url), 'utf8')).join('\n');
const CALLED = [...RUST.split('fn called(')[1]!.split('\n}')[0]!.matchAll(/=> \((?:format!\()?"([^"]+)"\)?(?:\.into\(\))?, "([^"]+)"\)/g)].map((m) => ({ one: m[1]!.replace(/\{(id|name)\}/, ID), many: m[2]! }));
const LITERALS = [...RUST.matchAll(/"((?:The |Pass |\{what\} )[^"]*\.)"/g)].map((m) => m[1]!).filter((x) => !x.includes(' contradict the audit log.'));
const PARTS = [...RUST.matchAll(/differ\("([a-z][^"]*)"\)/g)].map((m) => m[1]!);
const SAID = [...new Set(LITERALS.flatMap((x) => (x.startsWith('{what}') ? CALLED.map((c) => x.replace('{what}', c.one)) : x.includes('{what}') ? PARTS.map((w) => x.replace('{what}', w)) : [x])).map((x) => x.replace('{id}', ID).replace('{at}', AT).replace('{codes}', 'media_damaged, struck_out').replace('{code}', 'media_damaged')))];
beforeAll(() => { vi.stubGlobal('localStorage', { getItem: () => 'ms' }); vi.stubGlobal('navigator', { language: 'en' }); renderToStaticMarkup(createElement(LangProvider, null, null)); });

it('says each of them in Malay, and no two alike', () => {
  for (const x of ALL) { expect(differText(x), x).not.toBe(x); expect(differText(x), x).not.toMatch(/\b(the|audit log names|undefined)\b/i); }
  expect(new Set(ALL.map(differText)).size).toBe(ALL.length);
});
it('has Malay for every sentence in the source of the server, and for every kind of record', () => {
  expect(CALLED.length).toBeGreaterThanOrEqual(10); expect(LITERALS.length).toBeGreaterThanOrEqual(24); expect(PARTS.length).toBeGreaterThanOrEqual(5); expect(SAID).toContain('The item is not in the case that the audit log names.'); expect(SAID).toContain('The list of flags and word times of pass ' + ID + ' of the transcript is not in the audit log.');
  for (const x of SAID) { expect(x).not.toMatch(/[{}]/); expect(differText(x), x).not.toBe(x); expect(differText(x), x).not.toMatch(/\b(the|audit log names|undefined)\b/i); }
  for (const x of CALLED) expect(manyRecords([x.many]), x.many).not.toBe(x.many);
  expect(differsText('The records of this item contradict the audit log. ' + SAID.join(' '))).toBe('Rekod item ini bercanggah dengan log audit. ' + SAID.map(differText).join(' '));
});
it('keeps the words of the server for what is new', () => expect(differText('Something newer happened.')).toBe('Something newer happened.'));
it('takes a whole message apart and loses nothing', () => {
  const m = 'The records of this item contradict the audit log. ' + ALL.join(' ');
  expect(differsText(m)).toBe('Rekod item ini bercanggah dengan log audit. ' + ALL.map(differText).join(' '));
});
it('names the kinds that were not compared', () => { expect(manyRecords(['certificates', 'model calls'])).toBe('pengesahan, panggilan model'); expect(manyRecords(['new things'])).toBe('new things');
  // Every kind that the server and the checkers name today.
  const kinds = [...readFileSync(new URL('../../../crates/api/assets/verify.py', import.meta.url), 'utf8').split('UNCHECKED_MS = {')[1]!.split('}')[0]!.matchAll(/^ {4}"([^"]+)":/gm)].map((m) => m[1]!); expect(kinds.length).toBeGreaterThan(10);
  for (const k of [...kinds, 'all records of the item', 'the audit logs themselves']) expect(manyRecords([k]), k).not.toBe(k); });
it('has Malay for the alerts of this round', () => {
  const a = (kind: string, message: string) => alertText({ kind, message });
  expect(a('record_differs', 'The records of the item ' + ID + ' contradict the audit log. Somebody may have changed the database.')).toContain('Rekod item ' + ID);
  const all = [...readFileSync(new URL('../../../crates/api/src/measures/raise.rs', import.meta.url), 'utf8').split('let words = ')[1]!.split('other => other')[0]!.matchAll(/=> "([^"]+)"/g)].map((m) => m[1]!); expect(all.length).toBeGreaterThan(5);
  const told = a('settings_changed', 'A platform administrator changed settings of this department: ' + all.join(', ') + '. The audit log says who it was, and the old and new values.'); expect(told).toMatch(/^Pentadbir sistem telah mengubah tetapan jabatan ini: nama jabatan, penggunaan AI, /); for (const x of all) expect(told, x).not.toContain(x); expect(a('settings_changed', 'Other words.')).toContain('mengubah tetapan jabatan ini');
  for (const kind of ['storage_unwritable', 'clock_wrong']) expect(a(kind, 'The words of the server.')).not.toBe('The words of the server.');
  // The sentences of crates/api/src/measures/health.rs.
  const backups = ['No backup has been recorded.', 'The last backup failed.', 'The last backup is dated in the future, so its age is not known. Check the clock of the server and make a new backup.', 'The last backup is older than 26 hours.', 'The last backup is good, but the copy at the other place could not be confirmed. Until it is, take it that the backup would be lost together with this server.', 'The last backup is good, but 6 hours later nothing has been heard of its copy at the other place. The copying may hang, or it was cut off.', 'The last backup is good, but the older ones are not in order: one is damaged, or something unknown is among them. No old one is removed until somebody has looked. The log of the daily backup names it.'].map((m) => a('backup_old', m));
  expect(new Set(backups).size).toBe(7); expect(backups[4]).toContain('salinannya di tempat lain tidak dapat disahkan'); expect(backups[5]).toContain('6 jam kemudian masih tiada berita tentang salinannya'); for (const x of backups) expect(x).toMatch(/^(Sandaran terakhir|Tiada sandaran)/); expect(a('backup_old', 'Something new.')).toContain('Sandaran terakhir gagal, tiada');
});

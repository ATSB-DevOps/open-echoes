import { I } from '../../mock/data.ts';
import { api, NET } from './audit.ts';
import { control, need, until, Visit } from './lib.ts';
import { make } from './speakers.ts';
import { flow, gone, text, type Flow } from './steps.ts';

// D-6 of the second audit: whatever replaces the thing that an open draft belongs to asks first, or leaves a copy that can be reached.

type Seg = { id: string; revision: number; text: string };
const segsOf = async (v: Visit) => (await api(v, 'GET', '/items/' + I.interview + '/segments')).data.items as Seg[];
const kept = (v: Visit) => v.page.getByTestId('kept');
const correct = (v: Visit, n: number) => v.page.locator('.seg.two').nth(n).getByRole('button', { name: v.t('Correct this translation', 'Betulkan terjemahan ini') }).click();
const editing = async (v: Visit, n: number) => { await v.page.locator('.seg').nth(n).getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click(); await v.page.locator('.seg-area').waitFor(); };
/** Another officer or an admin of the same department, who works at the same time. */
const second = async (v: Visit, who = 'aisyah') => { const o = await new Visit(v.look).open(); await o.signIn(who); return o; };
const ok = (r: { status: number; code: string }, what: string) => need(r.status < 300, what + ': ' + r.status + ' ' + r.code);

const again = flow('A21: translating again asks first, and what was typed stays open beside the new line', async (v, tag) => {
  const p = v.page, box = p.locator('.line-edit textarea'), ask = p.locator('dialog[open]'); await v.go('/items/' + I.interview + '?tab=translation'); await p.locator('main form select').selectOption('en'); await v.button('Translate', 'Terjemah').click(); await p.locator('.seg.two').first().waitFor();
  const segs = await segsOf(v); ok(await api(v, 'PATCH', '/segments/' + segs[2]!.id, { text: 'Something else was said.', expected_revision: segs[2]!.revision }), 'the original changes'); await p.reload(); await v.button('Translate again', 'Terjemah semula').waitFor();
  await correct(v, 1); await box.fill('A correction that is not saved.'); await v.button('Translate again', 'Terjemah semula').click(); await ask.filter({ hasText: v.t('What you typed is not saved', 'Apa yang anda taip belum disimpan') }).waitFor(); await v.check('asked first'); await v.shot(tag + 'replace-asks', false);
  await ask.getByRole('button', { name: v.t('Go back and save it', 'Kembali dan simpan') }).click(); await gone(p, 'dialog[open]'); need(await box.inputValue() === 'A correction that is not saved.', 'nothing happened'); need(await v.button('Translate again', 'Terjemah semula').count() === 1, 'and nothing was sent');
  await v.button('Translate again', 'Terjemah semula').click(); await ask.getByRole('button', { name: v.t('Translate again now', 'Terjemah semula sekarang') }).click(); await kept(v).filter({ hasText: 'A correction that is not saved.' }).waitFor(); await v.check('while it is translated');
  await p.locator('.line-edit').getByText(v.t('The line as it is now:', 'Baris seperti sekarang:')).waitFor({ timeout: 15_000 }); need(await box.inputValue() === 'A correction that is not saved.', 'it is open in the new translation'); need(await kept(v).count() === 0, 'and not kept twice'); await box.scrollIntoViewIfNeeded(); await v.check('beside the new line'); await v.shot(tag + 'replace-moved', false);
  await v.button('Save mine over it', 'Simpan teks saya').click(); await gone(p, '.line-edit'); await p.locator('.seg.two').nth(1).getByText('A correction that is not saved.').waitFor();
  // Another person has it translated again.
  await correct(v, 3); await box.fill('Typed while somebody else works.'); const o = await second(v, 'aisyah'); ok(await api(o, 'POST', '/items/' + I.interview + '/renditions', { kind: 'translation', language: 'en' }), 'translated again by another person'); await o.close();
  await p.locator('.line-edit').getByText(v.t('The line as it is now:', 'Baris seperti sekarang:')).waitFor({ timeout: 15_000 }); need(await box.inputValue() === 'Typed while somebody else works.', 'it moved on by itself');
}, { as: 'badrul', widths: [1440, 360] });

const reprocessed = flow('A22: transcribing again tells what is not saved, keeps a copy, and another passage can be changed afterwards', async (v, tag) => {
  const p = v.page, ask = p.locator('dialog[open]'); await control('set', { workMs: 3000 }); await v.go('/items/' + I.interview); await editing(v, 1); await p.locator('.seg-area').fill('My words for the second passage.');
  await p.getByRole('tab', { name: v.t('Details', 'Butiran') }).click(); await v.button('Process again', 'Proses semula').click(); await ask.getByTestId('not-saved').waitFor(); await v.check('told in the question'); await v.shot(tag + 'again-not-saved', false); await ask.locator('button[type=submit]').click(); await gone(p, 'dialog[open]');
  await kept(v).filter({ hasText: 'My words for the second passage.' }).waitFor(); need(await p.getByRole('tab').count() === 0, 'the text is being made again'); await v.check('kept meanwhile');
  await p.getByRole('tab').first().waitFor({ timeout: 15_000 }); await p.getByRole('tab', { name: v.t('Transcript', 'Transkrip') }).click(); await p.locator('.seg').first().waitFor(); await kept(v).filter({ hasText: 'My words for the second passage.' }).waitFor(); await v.check('kept afterwards'); await v.shot(tag + 'again-kept', false);
  await editing(v, 0); await p.locator('.seg-area').fill('Another passage.'); await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area'); await kept(v).getByRole('button', { name: v.t('Drop them', 'Buang') }).click(); await gone(p, '[data-testid=kept]');
  // A dialog that goes away with the text it is about.
  await v.button('Name the speakers', 'Namakan penutur').click(); await ask.getByLabel(/^(Speaker|Penutur) 1$/).fill('Encik Tan Wei Kiat'); const o = await second(v); ok(await api(o, 'POST', '/items/' + I.interview + '/reprocess', { options: {} }), 'processed again by another person'); await o.close();
  await kept(v).filter({ hasText: 'Encik Tan Wei Kiat' }).waitFor(); need(await ask.count() === 0, 'the dialog is gone'); await v.check('from a dialog');
}, { as: 'badrul', widths: [1440, 360] });

const joined = flow('A23: a passage that another person joins with the one before it leaves what was typed', async (v) => {
  const p = v.page; await v.go('/items/' + I.interview); await control('voice', { id: I.interview, at: 2, speaker: 'Speaker 2' }); await control('voice', { id: I.interview, at: 3, speaker: 'Speaker 2' }); await p.reload(); await editing(v, 3); await p.locator('.seg-area').fill('Typed into a passage that goes.');
  const o = await second(v), now = await segsOf(o); ok(await api(o, 'POST', '/segments/' + now[2]!.id + '/merge-next', { expected_revision: now[2]!.revision, next_id: now[3]!.id, expected_next_revision: now[3]!.revision }), 'joined'); await o.close();
  await kept(v).filter({ hasText: 'Typed into a passage that goes.' }).waitFor(); need(await p.locator('.seg-area').count() === 0, 'the passage is gone'); await v.check('kept'); await editing(v, 1); await v.button('Cancel', 'Batal').click(); await gone(p, '.seg-area');
}, { as: 'badrul', widths: [1440, 360] });

const finished = flow('A24: a passage being changed waits while the item is certified and opened again', async (v) => {
  const p = v.page; await v.go('/items/' + I.interview); await editing(v, 1); await p.locator('.seg-area').fill('Typed before it was certified.'); v.allowed.push(NET);
  await control('item', { id: I.interview, set: { status: 'certified', certified_at: new Date().toISOString() } }); await p.locator('.legend').getByText(v.t('Certified text', 'Teks yang disahkan')).waitFor(); need(await p.locator('.seg-area').inputValue() === 'Typed before it was certified.' || await kept(v).filter({ hasText: 'Typed before it was certified.' }).count() === 1, 'the words are in sight');
  await control('item', { id: I.interview, set: { status: 'needs_review', certified_at: null } }); await gone(p, '.legend :text("' + v.t('Certified text', 'Teks yang disahkan') + '")'); await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area'); need((await segsOf(v))[1]!.text === 'Typed before it was certified.', 'and can be saved now');
}, { as: 'badrul', widths: [1440, 360] });

const statement = flow('A25: a statement that another person sends back, reads back or saves takes nothing with it', async (v, tag) => {
  const p = v.page, box = p.locator('.blocks textarea').nth(1), id = await make(v, 'in_review'), path = '/statements/' + id, version = async (o: Visit) => ((await api(o, 'GET', path)).data as { version: number }).version, o = await second(v); v.allowed.push(NET);
  // Sent back while somebody types: every word is as it was, so it is saved on the version that is there now.
  await v.go(path); await box.fill('Typed while it is sent back.'); ok(await api(o, 'POST', path + '/return', { expected_version: await version(o), expected_signatures: 0, reason: 'The second answer is not complete.' }), 'sent back'); await text(p, v.t('Sent back for changes', 'Dikembalikan untuk pembetulan')).waitFor(); need(await box.inputValue() === 'Typed while it is sent back.', 'it is still there');
  await v.button('Save', 'Simpan').click(); await v.button('Saved', 'Disimpan').waitFor(); need(((await api(v, 'GET', path)).data as { blocks: { answer: string }[] }).blocks[0]!.answer === 'Typed while it is sent back.', 'and saved');
  // Read back by somebody else while more is typed.
  ok(await api(o, 'POST', path + '/submit', { expected_version: await version(o) }), 'sent for review'); await box.fill('Typed while it is read back.'); ok(await api(o, 'POST', path + '/readback', { expected_version: await version(o), confirmed: true, language: 'en', method: 'officer_read', interpreter_name: null, corrections: [] }), 'read back');
  await kept(v).filter({ hasText: 'Typed while it is read back.' }).waitFor(); need(await p.locator('.blocks textarea').count() === 0, 'it cannot be changed any more'); await v.check('kept beside'); await v.shot(tag + 'statement-kept', false);
  // Another version is chosen instead of one's own.
  const other = await make(v, 'in_review'); let asked = 0; p.once('dialog', (d) => { asked++; void d.accept(); }); await v.go('/statements/' + other); need(asked === 1, 'leaving it is asked'); await box.waitFor(); need(await kept(v).count() === 0, 'not on another page');
  await box.fill('My version.'); await control('touch-statement', { add: 'Their version.' }); await v.button('Save', 'Simpan').click(); await v.button('Load their version', 'Muatkan versi mereka').click(); await kept(v).filter({ hasText: 'My version.' }).waitFor(); await v.check('their version'); await o.close();
}, { as: 'badrul', widths: [1440, 360] });

const reading = flow('A26: corrections of a reading stay when another person records it first', async (v) => {
  const p = v.page, id = await make(v, 'in_review'), path = '/statements/' + id; await v.go(path); await v.button('Read it back to the witness', 'Bacakan kepada saksi').click(); await p.locator('.read-block').first().getByRole('button', { name: v.t('Correct', 'Betulkan') }).click(); await p.locator('.read-block textarea').fill('As the witness wants it.');
  const o = await second(v), s = (await api(o, 'GET', path)).data as { version: number }; ok(await api(o, 'POST', path + '/readback', { expected_version: s.version, confirmed: true, language: 'en', method: 'officer_read', interpreter_name: null, corrections: [] }), 'read back'); await o.close();
  await kept(v).filter({ hasText: 'As the witness wants it.' }).waitFor(); await v.check('kept from a reading');
}, { as: 'badrul', widths: [1440, 360] });
// Found in the run against the real server, when the network of the machine changed.
const missed = flow('A27: a report that is finished while the line is down is shown when it is back', async (v) => {
  const p = v.page, line = '**/api/v1/events'; v.allowed.push(/ERR_/); await v.go('/reports'); await p.route(line, (r) => r.abort()); await control('cut-streams');
  await v.button('Make the report', 'Buat laporan').click(); await p.locator('td [role=status]').first().waitFor(); await until(async () => ((await api(v, 'GET', '/reports/runs')).data.items as { status: string }[])[0]!.status === 'done', 'the report is made'); need(await p.locator('a[href*="/reports/runs/"]').count() === 0, 'the page has not heard of it');
  await p.unroute(line); await p.locator('a[href*="/reports/runs/"]').first().waitFor({ timeout: 20_000 });
}, { as: 'aisyah', widths: [1440, 360] });
export const REPLACED: Flow[] = [again, reprocessed, joined, finished, statement, reading, missed];

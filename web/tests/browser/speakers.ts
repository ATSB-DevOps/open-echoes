import { I } from '../../mock/data.ts';
import { api, NET } from './audit.ts';
import { control, need, until, type Visit } from './lib.ts';
import { drawOn, flow, gone, PASSWORD, text, type Flow } from './steps.ts';

// Words of an unknown speaker (sections 25 and 28 of the contract): marked, never confirmed by accident, and never signed.

export const voice = (at: number, speaker: string | null = null) => control('voice', { id: I.interview, at, speaker });
/** A statement whose three answers rest on the passages 2, 4 and 6 of the interview. */
export async function make(v: Visit, upTo: 'in_review' | 'read_back') {
  const tpl = (await api(v, 'GET', '/templates')).data.items as { id: string }[], segs = (await api(v, 'GET', '/items/' + I.interview + '/segments')).data.items as { id: string; revision: number }[];
  const s = (await api(v, 'POST', '/items/' + I.interview + '/statements', { template_id: tpl[0]!.id, language: 'en', ai_draft: false })).data as { id: string; version: number };
  const n = (await api(v, 'PUT', '/statements/' + s.id, { expected_version: s.version, seen_segments: Object.fromEntries(segs.map((g) => [g.id, g.revision])), header: { field_1: 'Tan Wei Kiat', field_2: '850101-14-5555', field_3: 'Accountant' }, blocks: [2, 4, 6].map((g, i) => ({ id: 'b' + (i + 1), type: 'qa', question: 'Question ' + (i + 1) + '?', answer: 'Answer ' + (i + 1) + '.', segment_ids: [segs[g]!.id], origin: 'human' })) })).data as { version: number };
  await api(v, 'POST', '/statements/' + s.id + '/submit', { expected_version: n.version });
  if (upTo === 'read_back') await api(v, 'POST', '/statements/' + s.id + '/readback', { expected_version: n.version, confirmed: true, language: 'en', method: 'officer_read', interpreter_name: null, corrections: [] });
  return s.id;
}
const say = (v: Visit) => ({ settle: () => v.button('Confirm who said it', 'Sahkan siapa yang menuturkannya'), read: () => v.button('Read it back to the witness', 'Bacakan kepada saksi'), unknown: v.t('speaker not known', 'penutur tidak diketahui') });

const settled = flow('U1: words of an unknown speaker in a statement are settled one part at a time', async (v, tag) => {
  const p = v.page, w = say(v), mark = p.getByTestId('speaker-unknown'), done = p.getByTestId('speaker-settled'), blocks = p.locator('.blocks > li'); let sent = 0; p.on('request', (r) => { if (r.url().endsWith('/confirm-speaker')) sent++; });
  await voice(4); await voice(6); const id = await make(v, 'in_review'); await v.go('/statements/' + id); await mark.nth(1).waitFor(); need(await mark.count() === 2 && await blocks.nth(0).getByTestId('speaker-unknown').count() === 0, 'only the two parts are marked');
  await text(p, v.t('Parts 2, 3: speaker not known', 'Bahagian 2, 3: penutur tidak diketahui')).waitFor(); need(await w.read().count() === 0, 'it is not read back like this'); await v.check('unknown speaker'); await v.shot(tag + 'unknown-speaker', false);
  await mark.nth(0).getByRole('button', { name: v.t('Hear this place', 'Dengar bahagian ini') }).click(); await until(() => p.evaluate(() => { const a = document.querySelector('audio')!; return a.currentTime > 1; }), 'the recording plays from that place');
  // Typing goes first, so that what is confirmed is what is stored.
  await blocks.nth(1).locator('textarea').nth(0).fill('Another question?'); await blocks.nth(1).getByRole('button', { name: v.t('Confirm who said it', 'Sahkan siapa yang menuturkannya') }).click();
  const dialog = p.locator('dialog[open]'), ok = dialog.getByRole('button', { name: v.t('Confirm this part', 'Sahkan bahagian ini') }); await dialog.getByText('Another question?').waitFor(); await dialog.getByText('Answer 2.').waitFor(); need(await ok.isDisabled(), 'not by one click'); await dialog.getByText(v.t('somebody else has to lock it', 'orang lain perlu menguncinya')).waitFor(); await v.check('who said it'); await v.shot(tag + 'who-said-it', false);
  await dialog.locator('input[type=checkbox]').check(); await ok.click(); await gone(p, 'dialog[open]'); await done.filter({ hasText: 'Badrul Hisham' }).waitFor(); need(sent === 1 && await mark.count() === 1 && await blocks.nth(2).getByTestId('speaker-unknown').count() === 1, 'the other part is still open');
  // Another question over the same words settles nothing. Other words do.
  const save = v.button('Save', 'Simpan'), saved = v.button('Saved', 'Disimpan'); await blocks.nth(2).locator('textarea').nth(0).fill('Who approved it?'); await save.click(); await saved.waitFor(); need(await mark.count() === 1, 'the question alone changes nothing');
  await blocks.nth(2).locator('textarea').nth(1).fill('The managing director approved the payment.'); await save.click(); await gone(p, '[data-testid=speaker-unknown]'); await done.nth(1).filter({ hasText: v.t('Rewritten by', 'Ditulis semula oleh') }).waitFor();
  // Taken away while it is being read: this part has to be corrected with the witness, or settled first.
  await w.read().click(); await text(p, v.t('Read each answer aloud.', 'Bacakan setiap jawapan dengan kuat.')).waitFor(); await p.locator('form.panel input[type=checkbox]').check(); await voice(2); await mark.waitFor(); const record = v.button('Record the reading', 'Rekodkan bacaan'); await until(() => record.isDisabled(), 'the reading cannot be recorded'); need(await w.settle().count() === 0, 'nothing is confirmed while reading'); await v.check('unknown while reading');
  await blocks.nth(0).getByRole('button', { name: /Correct|Betulkan/ }).click(); await blocks.nth(0).locator('textarea').fill('I am an accountant there.'); await v.button('Done', 'Selesai').click(); need(await record.isDisabled(), 'the word was for the text before'); await p.locator('form.panel input[type=checkbox]').check(); await record.click(); await done.filter({ hasText: v.t('Corrected during the reading', 'Dibetulkan semasa bacaan') }).waitFor(); await v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').waitFor();
}, { as: 'badrul' });

const meanwhile = flow('U2: a confirmation holds only for what was on the screen', async (v) => {
  const p = v.page; let sent = 0; p.on('request', (r) => { if (r.url().endsWith('/confirm-speaker')) sent++; }); v.allowed.push(/409 \(/);
  await voice(6); const id = await make(v, 'in_review'); await v.go('/statements/' + id); await say(v).settle().click(); const dialog = p.locator('dialog[open]'), tick = dialog.locator('input[type=checkbox]'), ok = dialog.getByRole('button', { name: 'Confirm this part' }); await tick.check();
  await control('relink'); await until(async () => !(await tick.isChecked()), 'a newer version has to be agreed to again'); need(await ok.isDisabled(), 'and cannot be confirmed before');
  await p.route('**/confirm-speaker', (r) => r.fulfill({ status: 409, contentType: 'application/json', body: '{"error":{"code":"version_conflict","message":"x"}}' })); await tick.check(); await ok.click(); await dialog.getByText('Nothing was confirmed').waitFor(); need(sent === 1, 'it is not sent again by itself'); await p.unroute('**/confirm-speaker');
  await voice(6, 'Speaker 2'); await gone(p, 'dialog[open]'); await gone(p, '[data-testid=speaker-unknown]'); await say(v).read().waitFor();
}, { as: 'badrul', widths: [1440] });

const signing = flow('U3: nothing with an unknown speaker is signed, and the witness is told no details', async (v, tag) => {
  const p = v.page; v.allowed.push(NET, /409 \(/); const id = await make(v, 'read_back'), hand = v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi'), stopped = () => text(p, v.t('Part 2: speaker not known', 'Bahagian 2: penutur tidak diketahui'));
  const sign = async () => { await p.locator('.pad canvas').waitFor(); await p.getByLabel(v.t('Full name', 'Nama penuh')).fill('Tan Wei Kiat'); await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.button('Sign', 'Tandatangan').click(); };
  const giveBack = async () => { await v.field('Officer\'s password', 'Kata laluan pegawai').fill(PASSWORD); await v.button('Carry on', 'Teruskan').click(); await p.locator('.statement').waitFor(); };
  await v.go('/statements/' + id); await hand.click(); await p.locator('.pad canvas').waitFor(); await voice(4); await sign(); await text(p, v.t('This is not ready to be signed', 'Ini belum sedia untuk ditandatangani')).waitFor(); const seen = await p.locator('main').textContent() ?? ''; need(!/[Ss]peaker|[Pp]enutur|Part 2|Bahagian 2/.test(seen), 'the witness sees no internal detail: ' + seen); await v.check('not ready for the witness'); await v.shot(tag + 'not-ready', false);
  await giveBack(); await stopped().waitFor(); need(await hand.count() === 0, 'it cannot be handed over'); await v.check('stopped before signing'); await v.go('/statements/' + id + '/sign'); await text(p, v.t('This statement cannot be signed yet', 'Pernyataan ini belum boleh ditandatangani')).waitFor(); need(await p.locator('.pad').count() === 0, 'nor by the officer');
  // The speaker is named, the witness signs, and only then the speaker is taken away again.
  await voice(4, 'Speaker 2'); await v.go('/statements/' + id); await hand.click(); await sign(); await p.locator('.sign-done').waitFor(); await giveBack(); await p.locator('.signatures figure').waitFor(); await voice(4); await stopped().waitFor(); await v.shot(tag + 'signed-stopped', false);
  await v.button('Send back for changes', 'Kembalikan untuk pembetulan').click(); const dialog = p.locator('dialog[open]'); await dialog.getByText(v.t('signed by everybody again', 'ditandatangani semula oleh semua')).waitFor(); need(await dialog.locator('input[value=speaker_unclear]').isChecked(), 'the reason at hand is chosen'); await v.check('back from signed'); await dialog.locator('textarea').fill('The speaker of part 2 is not known.'); await dialog.getByRole('button', { name: v.t('Send back', 'Kembalikan'), exact: true }).click(); await gone(p, 'dialog[open]');
  await say(v).settle().waitFor(); need(await p.locator('.sheet-paper .signatures').count() === 0 && await p.getByTestId('sent-back').locator('figure').count() === 1, 'the signature stands only with the version that was sent back');
}, { as: 'badrul' });

const joined = flow('U4: passages of different people are not joined, and the page says what to do', async (v) => {
  const p = v.page; v.allowed.push(/409 \(/); await voice(4); await v.go('/items/' + I.interview); const row = p.locator('.seg'), join = async (n: number) => { await row.nth(n).getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click(); await v.button('Join with next', 'Cantum dengan seterusnya').click(); };
  await row.nth(4).locator('.seg-who', { hasText: v.t('Speaker not known', 'Penutur tidak diketahui') }).waitFor(); await join(3); await text(p, v.t('One of these two passages has no known speaker', 'Penutur salah satu daripada dua petikan ini tidak diketahui')).waitFor(); await v.check('not joined'); await v.button('Cancel', 'Batal').click(); await gone(p, '.seg-area');
  await join(1); await text(p, v.t('These two passages have different speakers', 'Dua petikan ini mempunyai penutur yang berbeza')).waitFor();
}, { as: 'badrul' });

const reader = flow('U5: a viewer sees that a speaker is not known and is offered nothing to confirm', async (v) => {
  const p = v.page; await voice(4); const id = await make(v, 'in_review'); await v.context.clearCookies(); await p.goto(p.url()); await v.signIn('chong'); await v.go('/statements/' + id); await p.getByTestId('speaker-unknown').waitFor(); need(await say(v).settle().count() === 0, 'no button that would be refused'); await p.getByTestId('speaker-unknown').getByText('See it in the transcript').waitFor();
}, { as: 'badrul', widths: [1440] });

export const SPEAKERS: Flow[] = [settled, meanwhile, signing, joined, reader];

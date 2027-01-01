import { I, W } from '../../mock/data.ts';
import { api, cover, NET, readBack, signInOver } from './audit.ts';
import { BASE, control, need, until } from './lib.ts';
import { drawOn, flow, gone, text, type Flow } from './steps.ts';

// The smaller findings of the second web audit, one flow for each.
const edit = ['Edit this passage', 'Sunting petikan ini'] as const;

const secondTab = flow('F8: what a person changes in one tab arrives in their other tab', async (v) => {
  const p = v.page; await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); const b = await v.context.newPage(); v.watch(b); await b.goto(BASE + '/items/' + I.interview); await b.locator('.seg').first().waitFor(); await b.waitForTimeout(500);  await p.bringToFront(); await p.locator('.seg').first().getByRole('button', { name: v.t(...edit) }).click(); await p.locator('.seg-area').fill('Changed in the first tab.'); await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area');
  await b.bringToFront(); await b.locator('.seg-text', { hasText: 'Changed in the first tab.' }).waitFor(); await b.close(); need(await p.getByTestId('changed').count() === 0, 'the first tab is not told about its own change');
}, { as: 'badrul', widths: [1440] });

const vanished = flow('F7: a file that the server no longer has does not hold up the others, and can be sent again', async (v) => {
  const p = v.page; v.allowed.push(/404 \(/); let first = '', gone404 = 0; await v.go('/add?workspace=' + W.case); await control('set', { checkMs: 1500 });
  await p.route(/\/api\/v1\/items\/[^/?]+$/, (r) => { const id = r.request().url().split('/').pop()!; first ||= id; if (id !== first) return r.continue(); gone404++; return r.fulfill({ status: 404, contentType: 'application/json', body: '{"error":{"code":"not_found","message":"Not found."}}' }); });
  const send = async (name: string, fill: number) => { await p.locator('input[type=file][accept]').setInputFiles({ name, mimeType: 'audio/wav', buffer: Buffer.alloc(300_000, fill) }); await p.locator('input[value=internal]').check(); await v.button('Send', 'Hantar').click(); };
  await send('first.wav', 1); await text(p, v.t('What was sent is no longer on the server', 'Apa yang dihantar tiada lagi pada pelayan')).waitFor({ timeout: 15_000 }); await v.settle(); await p.locator('h1').first().waitFor(); await v.check('file gone from the server');
  await v.button('Send again', 'Hantar semula').click(); await until(async () => await p.locator('.upload.done').count() === 1, 'sent anew, as another item', 15_000); need(gone404 === 1, 'and not asked about the old one again: ' + gone404);
}, { as: 'badrul', widths: [1440] });

const untouched = flow('F9: a passage nobody touched does not count as edited', async (v) => {
  const p = v.page, t = 'First line  with two spaces'; await control('words', { id: I.interview, at: 0, text: t, words: t.split(/\s+/).map((x, i) => ({ t: x, s: 500 + i * 400, e: 800 + i * 400 })) });
  let sent = 0; p.on('request', (r) => { if (r.method() === 'PATCH') sent++; }); await v.go('/items/' + I.interview); const row = p.locator('.seg').first(), open = () => row.getByRole('button', { name: v.t(...edit) }).click(); await row.waitFor();
  await open(); need(await v.button('Split at cursor', 'Pisah di kursor').isEnabled(), 'nothing has to be saved first'); await p.keyboard.press('Escape'); await gone(p, '.seg-area'); need(await p.locator('dialog[open]').count() === 0, 'and nothing would be lost');
  await open(); await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area'); need(sent === 0, 'saving it sends nothing');
}, { as: 'badrul', widths: [1440] });

const samewords = flow('F10, F11: a newer version with the same words is said, and "signed" counts who has signed', async (v, tag) => {
  const p = v.page, n = p.getByTestId('quiet'); v.allowed.push(NET); const id = await readBack(v); await v.go('/statements/' + id); await p.locator('.sheet-paper').waitFor(); await p.waitForTimeout(300); need(await n.count() === 0, 'nothing to say yet');
  await control('relink'); await n.filter({ hasText: v.t('Part 2 now points to other passages', 'Bahagian 2 kini merujuk kepada petikan lain') }).waitFor(); await n.filter({ hasText: 'Chong Mei Ling' }).waitFor(); await v.check('same words, other links'); await v.shot(tag + 'same-words', false); await v.button('I have seen it', 'Saya sudah maklum').click(); await gone(p, '[data-testid=quiet]');
  await v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').click(); await p.locator('.pad canvas').waitFor(); const facts = p.locator('.item-facts');
  // F12: other pages of the front door do not open while the witness has the device.
  for (const path of ['/reset#abc', '/invite#abc', '/forgot']) { await p.goto(BASE + '/check'); await p.goto(BASE + path); await p.locator('.pad canvas').waitFor(); need(await p.locator('input[type=password]').count() === 0, path + ' shows the statement and nothing else'); }
  await p.getByLabel(v.t('Full name', 'Nama penuh')).fill('Tan Wei Kiat'); await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.button('Sign', 'Tandatangan').click(); await p.locator('.sign-done').waitFor();
  await v.field('Officer\'s password', 'Kata laluan pegawai').fill('correct horse battery'); await v.button('Carry on', 'Teruskan').click(); await facts.filter({ hasText: v.t('Signed by 1 of 2', 'Ditandatangani oleh 1 daripada 2') }).waitFor(); await v.shot(tag + 'one-of-two', false);
  await p.getByRole('link', { name: v.t('Officer signs', 'Pegawai menandatangani') }).click(); await p.locator('.pad canvas').waitFor(); await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.button('Sign', 'Tandatangan').click(); await until(async () => !/\d (of|daripada) \d/.test(await facts.textContent() ?? '1 of 2'), 'then it is simply signed');
}, { as: 'badrul' });

const back = flow('F13: "sign in first" goes away once somebody has', async (v) => {
  const p = v.page; v.allowed.push(NET); await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); await p.route('**/api/v1/segments/*', (r) => (r.request().method() === 'PATCH' ? r.fulfill({ status: 401, contentType: 'application/json', body: '{"error":{"code":"unauthenticated","message":"Sign in first."}}' }) : r.continue()));
  await p.locator('.seg').nth(1).getByRole('button', { name: v.t(...edit) }).click(); await p.locator('.seg-area').fill('Kept while signing in.'); await v.button('Save passage', 'Simpan petikan').click(); await cover(v).waitFor(); await control('sign-out-all'); await p.unroute('**/api/v1/segments/*');
  await signInOver(v, 'badrul'); need(await p.locator('.seg-area').inputValue() === 'Kept while signing in.', 'the draft is there'); need(await p.locator('.seg.editing [role=alert]').count() === 0, 'without a notice that is no longer true'); await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area');
}, { as: 'badrul', widths: [1440] });

const least = flow('F14: the log and the list of AI calls are for admins', async (v, tag) => {
  const p = v.page, menu = async () => { if (v.look.width < 960) { await p.locator('.dock button').click(); await p.locator('.sheet[open]').waitFor(); } const all = await p.locator('.nav-group a:visible').evaluateAll((l) => l.map((a) => a.getAttribute('href'))); if (v.look.width < 960) { await p.keyboard.press('Escape'); await gone(p, '.sheet[open]'); } return all; };
  const links = await menu(); need(links.includes('/governance') && !links.includes('/audit') && !links.includes('/ai-use'), 'the menu of an operator: ' + links.join());
  await v.go('/audit'); await text(p, v.t('This audit log is not open to your role', 'Log audit ini tidak terbuka untuk peranan anda')).waitFor(); await v.check('audit log refused'); await v.go('/ai-use'); await text(p, v.t('Only department admins see every AI call', 'Hanya pentadbir jabatan melihat setiap panggilan AI')).waitFor(); await v.check('AI use refused'); await v.shot(tag + 'ai-use-refused', false);
  await v.go('/governance'); await text(p, v.t('AI register', 'Daftar AI')).waitFor(); need(await p.getByRole('heading', { name: v.t('Audit logs', 'Log audit') }).count() === 0 && await p.locator('a[href^="/ai-use"]').count() === 0, 'governance leaves out what it was not given');
  await v.go('/reports'); await p.locator('main select').first().waitFor(); need(await p.locator('option[value=audit_activity]').count() === 0, 'no report about the log');
  await v.go('/items/' + I.interview + '?tab=evidence'); await text(p, v.t('The original', 'Yang asal')).waitFor(); need(await p.getByText(v.t('AI calls for this item', 'Panggilan AI untuk item ini')).count() === 0 && await p.locator('a[href^="/audit"]').count() === 0, 'nor on the evidence page'); need((await api(v, 'GET', '/model-calls?item_id=' + I.interview)).status === 403, 'which the server would refuse'); v.allowed.push(/403 \(/); v.problems = v.problems.filter((x) => !/403 \(/.test(x));
}, { as: 'badrul' });

const words = flow('the newer warnings and marks are explained', async (v, tag) => {
  const p = v.page, line = (at: number, t: string, flags: string[], speaker: string | null) => control('words', { id: I.interview, at, text: t, flags, speaker, words: t.split(' ').map((x, i) => ({ t: x, s: at * 9000 + i * 400, e: at * 9000 + i * 400 + 300 })) });
  await line(0, 'Heard by one model only.', ['disagreement', 'second_model_only'], null); await line(1, 'From a hidden sheet.', ['hidden_in_file', 'compare_with_original'], 'S1'); await control('warn', { id: I.interview, code: 'faint_words_unsure', serious: true, params: { ranges: [[24_500, 46_000]] } });
  await v.go('/items/' + I.interview); const row = p.locator('.seg'); await row.nth(1).getByText(v.t('Compare this with the original file.', 'Bandingkan ini dengan fail asal.')).waitFor(); await row.first().locator('.seg-who', { hasText: v.t('Speaker not known', 'Penutur tidak diketahui') }).waitFor(); await row.nth(1).getByText(v.t('This is hidden in the file', 'Ini tersembunyi dala')).waitFor(); await p.getByTestId('warnings').getByText(v.t('a model can make up words', 'model boleh mereka-reka perkataan')).waitFor(); need(await p.getByText(v.t('this version cannot explain', 'tidak dapat diterangkan')).count() === 0, 'nothing is left unexplained'); await v.check('newer marks'); await v.shot(tag + 'newer-marks', false);
  // Words that could not be given to anybody are never shown under the name before them, and an editor can say who it was.
  await line(2, 'Nobody could be told.', [], null); await p.reload(); const none = row.nth(2); await none.locator('.seg-who', { hasText: v.t('Speaker not known', 'Penutur tidak diketahui') }).waitFor(); await none.getByRole('button', { name: v.t(...edit) }).click(); const pick = p.locator('.seg.editing select'); need(await pick.inputValue() === '', 'nobody is chosen for them'); await pick.selectOption({ index: 1 }); const name = await pick.locator('option:checked').textContent(); await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area'); await none.locator('.seg-who', { hasText: name! }).waitFor();
}, { as: 'badrul' });

export const FINDINGS: Flow[] = [vanished, secondTab, untouched, samewords, back, least, words];

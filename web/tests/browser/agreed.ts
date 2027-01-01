import { D, I, U } from '../../mock/data.ts';
import { asks } from '../asks.ts';
import { WAYS, type Way } from '../dialogs.ts';
import { api, NET, readBack } from './audit.ts';
import { BASE, control, need, until, type Visit } from './lib.ts';
import { make, voice } from './speakers.ts';
import { drawOn, flow, gone, PASSWORD, text, type Flow } from './steps.ts';

// D-10 to D-13 of the fourth audit: older files, files that were not found, words that are taken back, and dialogs that ask before they drop anything.

const SRC = new URL('../../src', import.meta.url).pathname;
const locked = async (v: Visit, id: string) => { await control('sign-all', { id }); await control('signature', { id, role: 'witness', drop: true, set: {} }); await v.go('/account'); await v.go('/statements/' + id); };
/** Situations that a dialog needs first. */
const BEFORE: Record<string, (v: Visit) => Promise<void>> = {
  system: async (v) => { if (!((await api(v, 'GET', '/service-accounts')).data.items as unknown[]).length) await api(v, 'POST', '/service-accounts', { name: 'Case system', description: '' }); },
  mail: async () => { await control('mail', { confirmed: false, may_confirm: true }); },
  proposal: async (v) => { await control('propose', { user: U.chong, department: D.enforcement }); await v.page.reload(); await v.settle(); },
};
const PLACE: Record<string, (v: Visit) => Promise<void>> = {
  in_review: async (v) => { await v.go('/statements/' + await make(v, 'in_review')); },
  read_back: async (v) => { await v.go('/statements/' + await make(v, 'read_back')); },
  'unknown speaker': async (v) => { await voice(4); await v.go('/statements/' + await make(v, 'in_review')); },
  'to lock': async (v) => { await api(v, 'PATCH', '/departments/' + D.enforcement, { settings: { allow_self_certify: true } }); await locked(v, await make(v, 'read_back')); },
  'given back': async (v) => { await v.go('/statements/' + await make(v, 'read_back')); await v.button('Hand the device to the witness', '').click(); await v.page.locator('.pad canvas').waitFor(); await v.button('Give it back to the officer', '').click(); await v.field("Officer's password", '').fill(PASSWORD); await v.button('Carry on', '').click(); await v.page.locator('dialog[open]').waitFor(); },
};
const open = async (v: Visit, w: Way) => {
  await v.page.goto(BASE + '/check'); await v.settle(); if (w.before) await BEFORE[w.before]!(v); if (PLACE[w.at]) await PLACE[w.at]!(v); else await v.go(w.at);
  for (const s of w.steps) { if (typeof s === 'string') { await v.page.locator(s).first().click(); continue; } const c = v.page.locator(s[0]).first(); if (await c.evaluate((e) => e.tagName === 'SELECT')) await c.selectOption(s[1]); else await c.fill(s[1]); }
  await v.page.locator('dialog[open]').first().waitFor(); await v.settle();
};
/** Types or chooses something in the first control that takes it, as a person would, and says what stands there now. */
async function enter(v: Visit) {
  const d = v.page.locator('dialog[open]').first(), c = d.locator('textarea:enabled, input:enabled:not([type=search]):not([type=file]), select:enabled').filter({ hasNot: v.page.locator('option:only-child') }).first(); await c.waitFor();
  const kind = await c.evaluate((e) => (e instanceof HTMLInputElement ? e.type : e.tagName.toLowerCase())), more = kind === 'radio' ? d.locator('input[type=radio]:not(:checked)').first() : c;
  if (kind === 'radio' || kind === 'checkbox') await more.click(); else if (kind === 'select') await c.selectOption({ index: await c.evaluate((e: HTMLSelectElement) => (e.selectedIndex ? 0 : 1)) }); else if (kind === 'date') await c.fill('2031-05-05'); else await c.pressSequentially(await c.evaluate((e: HTMLInputElement) => e.name === 'code' || e.type === 'number') ? '12' : 'xy');
}
const whole = (v: Visit) => v.page.locator('dialog[open]').first().evaluate((d) => JSON.stringify([...d.querySelectorAll<HTMLInputElement>('input, textarea, select')].filter((e) => !e.closest('dialog dialog')).map((e) => [e.value, e.checked])));
const walk = (as: Way['as']): Flow => flow('D-13: no dialog throws away what was entered without asking (' + as + ')', async (v) => {
  const p = v.page, top = p.locator('dialog[open]'), ask = p.locator('dialog[open] dialog[open]'); let asked = 0; v.allowed.push(NET); p.on('dialog', (d) => { if (d.type() === 'beforeunload') { void d.accept(); return; } asked++; void d.dismiss(); });
  // Written into the page by the source itself: a dialog that is in no list is found by the unit test.
  need(asks(SRC).length > 80, 'the source was read');
  for (const [name, ways] of Object.entries(WAYS)) for (const w of ways.filter((x) => x.as === as)) {
    const bad = (what: string) => name + ': ' + what;
    try {
      await open(v, w); await enter(v); const was = await whole(v), same = async (how: string) => { need(await top.first().isVisible() && await whole(v) === was, bad(how + ' changed or closed it')); }, keep = async (how: string) => { await ask.waitFor({ timeout: 3000 }).catch(() => { throw new Error(bad(how + ' did not ask')); }); await ask.getByRole('button', { name: 'Keep editing' }).click(); await ask.waitFor({ state: 'detached' }); await same(how); };
      await p.keyboard.press('Escape'); await keep('Escape'); await top.first().locator('.dialog-head button').first().click(); await keep('Close');
      const outs = top.first().locator('.dialog-actions button:enabled:not([type=submit]):not([data-goes])'); for (let i = 0; i < await outs.count(); i++) { const how = await outs.nth(i).innerText(); await outs.nth(i).click(); await keep(how); }
      await p.mouse.click(3, 3); await p.waitForTimeout(80); need(await ask.count() === 0, bad('a click outside asks')); await same('a click outside');
      const before = asked; await p.evaluate(() => { history.back(); }); await until(() => Promise.resolve(asked > before), bad('Back did not ask'), 3000); await same('Back');
      // Twice in a row, as somebody who wants out: the question closes, the dialog stays.
      await p.keyboard.press('Escape'); await ask.waitFor(); await p.keyboard.press('Escape'); await ask.waitFor({ state: 'detached' }); await same('Escape twice');
      await p.keyboard.press('Escape'); await ask.getByRole('button', { name: 'Drop it' }).click(); await until(async () => await top.count() === 0, bad('it closes when that is wanted'), 3000);
    } catch (e) { throw new Error(bad(e instanceof Error ? e.message : String(e)), { cause: e }); }
  }
}, { as, widths: [1440] });

const again = (v: Visit) => v.page.getByTestId('agree-again');
const tick = (v: Visit, name: string) => v.page.locator('[data-agree=' + name + '] input[type=checkbox]');
/** The tick is there, something changes, and it is gone, with a word that says so. */
const cleared = async (v: Visit, name: string, how: string, change: () => Promise<unknown>) => { await tick(v, name).check(); need(await again(v).count() === 0, name + ': no word before ' + how); await change(); await until(async () => !await tick(v, name).isChecked(), name + ': ' + how + ' takes the tick back'); await again(v).first().waitFor(); };

const reading = flow('D-12: the word about the reading goes when what it speaks of changes', async (v, tag) => {
  const p = v.page; await v.go('/statements/' + await make(v, 'in_review')); await v.button('Read it back to the witness', 'Bacakan kepada saksi').click(); const box = p.locator('[data-agree=readback]'), record = v.button('Record the reading', 'Rekodkan bacaan'); await box.waitFor();
  await cleared(v, 'readback', 'another way of reading', () => p.locator('input[value=self_read]').check()); await box.filter({ hasText: v.t('The witness read the whole statement', 'Saksi telah membaca seluruh pernyataan') }).waitFor(); need(await record.isDisabled(), 'nothing is recorded without it'); await v.check('taken back'); await box.scrollIntoViewIfNeeded(); await v.shot(tag + 'taken-back', false);
  await cleared(v, 'readback', 'another language', () => p.locator('form.panel select').selectOption('ta')); await box.filter({ hasText: 'Tamil' }).waitFor();
  await cleared(v, 'readback', 'an interpreter', () => p.locator('input[value=interpreter]').check()); await v.field('Name of the interpreter', 'Nama jurubahasa').fill('Lim'); await cleared(v, 'readback', 'another interpreter', () => v.field('Name of the interpreter', 'Nama jurubahasa').fill('Lim Ah Hock')); await box.filter({ hasText: 'Lim Ah Hock' }).waitFor();
  await cleared(v, 'readback', 'a correction', async () => { await p.locator('.read-block').nth(1).getByRole('button', { name: v.t('Correct 2', 'Betulkan 2') }).click(); await p.locator('.read-block textarea').fill('Another answer.'); await v.button('Done', 'Selesai').click(); }); await box.filter({ hasText: v.t('with the correction above', 'bersama pembetulan di atas') }).waitFor();
  await tick(v, 'readback').check(); await record.click(); await v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').waitFor();
}, { as: 'badrul', widths: [1440, 360] });

const signing = flow('D-12: a signature and its consent belong to one name and one way of signing', async (v, tag) => {
  const p = v.page, id = await readBack(v); await v.go('/statements/' + id + '/sign'); await p.locator('.pad canvas').waitFor(); const name = p.getByLabel(v.t('Full name', 'Nama penuh')), sign = v.button('Sign', 'Tandatangan'), lost = p.getByTestId('signature-again');
  await name.fill('Badrul'); await drawOn(p); await cleared(v, 'sign', 'another name', () => name.fill('Somebody Else')); await lost.waitFor(); need(await sign.isDisabled(), 'neither counts any more'); await v.check('sign again'); await v.shot(tag + 'sign-again', false);
  await drawOn(p); await cleared(v, 'sign', 'another way of signing', () => p.locator('input[value=thumbprint]').check()); await lost.waitFor(); await p.locator('input[value=drawn]').check(); await drawOn(p); await tick(v, 'sign').check(); await sign.click(); await p.locator('.signatures img').first().waitFor();
}, { as: 'badrul', widths: [1440, 360] });

const others = flow('D-12: every other word is taken back as well when its matter changes', async (v) => {
  const p = v.page; v.allowed.push(NET);
  // Certifying with marked words: somebody settles or adds one.
  await v.go('/items/' + I.interview); await v.button('Certify', 'Sahkan').click(); await tick(v, 'certify').waitFor(); await cleared(v, 'certify', 'another number of marked words', async () => { const list = (await api(v, 'GET', '/items/' + I.interview + '/segments')).data.items as { text: string; words: { t: string; s: number; e: number }[] }[]; await control('words', { id: I.interview, at: 0, text: list[0]!.text, words: list[0]!.words.map((w, i) => (i === 1 ? { ...w, d: true, alt: 'petang', alt_from: 'second_model' } : w)), flags: ['disagreement'] }); await control('item', { id: I.interview, set: {} }); }); await p.keyboard.press('Escape'); await p.getByRole('button', { name: v.t('Drop it', 'Buang') }).click({ timeout: 1500 }).catch(() => {}); await until(async () => await p.locator('dialog[open]').count() === 0, 'closed');
  // Disposing: the second step goes back to the first.
  await v.go('/items/' + I.scan + '?tab=details'); await v.button('Dispose', 'Lupuskan').click(); await p.locator('dialog textarea').fill('No longer needed for the case.'); await p.locator('dialog button[type=submit]').click(); await p.locator('dialog input[name=code]').waitFor(); await control('item', { id: I.scan, set: { title: 'Another title' } }); await again(v).waitFor(); await p.locator('dialog[open]').filter({ hasText: 'Another title' }).waitFor(); need(await p.locator('dialog textarea').inputValue() === 'No longer needed for the case.', 'the reason stays'); await p.keyboard.press('Escape'); await v.button('Drop it', 'Buang').click(); await gone(p, 'dialog[open]');
  // A question whose button is the word waits until somebody has looked again.
  await v.go('/items/' + I.damaged + '?tab=details'); await v.button('Place hold', 'Kenakan pegangan').click(); await p.locator('dialog textarea').fill('A court has asked for it.'); const yes = p.locator('dialog button[type=submit]'); need(await yes.isEnabled(), 'ready'); await control('item', { id: I.damaged, set: { legal_hold: true } }); await p.getByTestId('look-again').waitFor(); need(await yes.isDisabled(), 'it waits'); await v.button('I have looked again', 'Saya telah menyemak semula').click(); need(await yes.isEnabled(), 'and goes on'); await p.keyboard.press('Escape'); await v.button('Drop it', 'Buang').click(); await gone(p, 'dialog[open]');
  // Who said a part, and what stands before the lock.
  await voice(4); const id = await make(v, 'in_review'); await v.go('/statements/' + id); await v.button('Confirm who said it', 'Sahkan siapa yang menuturkannya').click(); await cleared(v, 'speaker', 'another version', () => control('touch-statement', { add: 'And more.', tell: true })); await p.keyboard.press('Escape'); await p.getByRole('button', { name: v.t('Drop it', 'Buang') }).click({ timeout: 1500 }).catch(() => {}); await until(async () => await p.locator('dialog[open]').count() === 0, 'closed');
}, { as: 'aisyah', widths: [1440] });
const locking = flow('D-12: what was seen before the lock has to be seen again when there is more', async (v) => {
  const p = v.page; v.allowed.push(NET); const id = await make(v, 'read_back'); await v.context.clearCookies(); await p.goto(p.url()); await v.signIn('aisyah'); await locked(v, id); await v.button('Lock the statement', 'Kunci pernyataan').click(); const tpl = (await api(v, 'GET', '/templates')).data.items as { id: string }[];
  await cleared(v, 'lock', 'another open statement', async () => { await api(v, 'POST', '/items/' + I.interview + '/statements', { template_id: tpl[0]!.id, language: 'en', ai_draft: false }); await control('statement', { id, set: {}, tell: true }); });
}, { as: 'badrul', widths: [1440] });

const older = flow('D-10: a file that is older than what it was made from says so wherever it can be downloaded', async (v, tag) => {
  const p = v.page, mark = p.getByTestId('older'), at = '/items/' + I.interview, edit = async (n: number, words: string) => { const s = ((await api(v, 'GET', at + '/segments')).data.items as { id: string; revision: number }[])[n]!; await api(v, 'PATCH', '/segments/' + s.id, { text: words, expected_revision: s.revision }); }; v.allowed.push(NET);
  await v.go(at + '?tab=evidence'); await p.getByRole('button', { name: 'Word', exact: true }).click(); const get = v.link('Download', 'Muat turun'); await get.waitFor({ timeout: 15_000 }); need(await mark.count() === 0, 'nothing has changed'); const first = await get.getAttribute('href');
  await voice(2, 'Speaker 3'); await mark.filter({ hasText: v.t('Changed since: who is speaking', 'Berubah sejak itu: siapa yang bercakap') }).waitFor(); need(await get.count() === 1, 'it can still be had as it was'); await v.check('an older file'); await v.shot(tag + 'older', false);
  await v.button('Make a new one', 'Buat yang baharu').click(); await until(async () => await get.count() === 1 && await get.getAttribute('href') !== first, 'a new file', 15_000); need(await p.locator('section [data-testid=older]').filter({ hasText: v.t('Make a new one', 'Buat yang baharu') }).count() === 0, 'which is not older');
  // One's own change, made in this very page, counts as soon as the files are looked at again.
  await edit(5, 'Something else was said.'); await v.go(at + '?tab=details'); await v.go(at + '?tab=evidence'); await until(async () => await mark.count() === 2, 'both are older now');
  // In the list of earlier files, also after the page is loaded again.
  await p.reload(); const list = p.locator('table, .table').filter({ hasText: v.t('Files made earlier', 'Fail yang dibuat dahulu') }); await list.waitFor(); await until(async () => await mark.count() === 2, 'both are marked'); await p.getByTestId('older-hint').waitFor(); await v.check('older files in the list'); await p.getByTestId('older-hint').scrollIntoViewIfNeeded(); await v.shot(tag + 'older-list', false);
  await control('forget-made', {}); await p.reload(); await p.getByTestId('age-unknown').first().waitFor(); need(await mark.count() === 0, 'what was not recorded is not called older');
  // The paper of a statement.
  const id = await make(v, 'read_back'); await control('sign-all', { id }); await control('lock', { id }); await v.go('/statements/' + id); await v.button('Statement as PDF', 'Pernyataan sebagai PDF').click(); await get.first().waitFor({ timeout: 15_000 }); need(await mark.count() === 0, 'fresh'); await control('item', { id: I.interview, set: { title: 'Another title' } }); await mark.filter({ hasText: v.t('the title', 'tajuk') }).waitFor();
  // A translated file: a corrected line makes it old, and it is not given out without a word.
  await v.go('/items/' + I.doc + '?tab=translation'); await p.locator('main form select').first().selectOption('ms'); await v.button('Translate', 'Terjemah').click(); await v.button('Make translated file', 'Buat fail terjemahan').click(); const file = v.link('Download translated file', 'Muat turun fail terjemahan'); await file.waitFor({ timeout: 15_000 });
  await p.locator('.seg').first().getByRole('button', { name: v.t('Correct this translation', 'Betulkan terjemahan ini') }).click(); await p.locator('.line-edit textarea').fill('Notis siasatan'); await v.button('Save translation', 'Simpan terjemahan').click(); const old = p.getByTestId('old-file'); await old.waitFor(); need(await file.count() === 0 && (await old.locator('a').getAttribute('href'))!.endsWith('allow_stale=true'), 'only when asked for as it is'); need(/dibetulkan|corrected/.test(await old.textContent() ?? ''), 'and it says that a line was corrected');
}, { as: 'badrul', widths: [1440, 360] });

const missing = flow('D-11: a file that was not found is not called false', async (v, tag) => {
  const p = v.page, none = p.getByTestId('no-match'); await v.go('/check'); const body: string[] = []; p.on('request', (r) => { if (r.url().endsWith('/verify-file')) body.push(r.postData() ?? ''); });
  await p.locator('main input[type=file]').setInputFiles({ name: 'other.bin', mimeType: 'application/octet-stream', buffer: Buffer.from('from elsewhere') }); await none.filter({ hasText: v.t('That alone does not show that it is false or was changed', 'Itu sahaja tidak menunjukkan bahawa ia palsu atau telah diubah') }).waitFor(); need(await none.locator('li').count() === 5, 'five things that can explain it'); need(Object.keys(JSON.parse(body[0]!) as object).sort().join() === 'sha256,size', 'nothing else is sent than the page says'); await v.check('no match'); await v.shot(tag + 'no-match', false);
}, { as: 'badrul', widths: [1440, 360] });

const boxes = flow('the boxes of a form are drawn, have words, and are found with what stands beside them', async (v, tag) => {
  const p = v.page; await control('words', { id: I.doc, at: 1, text: 'Setuju: ☑ Tidak setuju: ☐', words: [] }); await v.go('/items/' + I.doc); const seg = p.locator('.seg').nth(1); await seg.getByRole('img', { name: v.t('ticked', 'ditanda'), exact: true }).waitFor(); await seg.getByRole('img', { name: v.t('not ticked', 'tidak ditanda'), exact: true }).waitFor(); await v.check('boxes'); await v.shot(tag + 'boxes', false);
  await v.go('/search'); const find = p.locator('main input[type=search]'); await find.fill('Tidak setuju'); await p.keyboard.press('Enter'); await p.locator('mark').first().waitFor(); need((await p.locator('main').textContent())!.includes('☑'), 'and what stands beside the words'); await p.getByRole('img', { name: v.t('ticked', 'ditanda'), exact: true }).first().waitFor(); await text(p, 'setuju').waitFor();
}, { as: 'badrul', widths: [1440, 360] });

export const AGREED: Flow[] = [walk('aisyah'), walk('badrul'), walk('admin'), reading, signing, others, locking, older, missing, boxes];

import type { Page, Request } from 'playwright-core';
import { D, I, U, W } from '../../mock/data.ts';
import { BASE, control, need, SHOTS, until, Visit } from './lib.ts';
import { bytes, code, drawOn, flow, gone, now, PASSWORD, prove, state, takeBack, text, type Flow } from './steps.ts';

// One flow for each finding of the web audit. They were written first and failed on the build that was audited.
export const cover = (v: Visit) => v.page.locator('dialog.cover');
/** Signs in on the sheet that covers the page after a session has ended. */
export const signInOver = async (v: Visit, who: string) => {
  const c = cover(v); await c.locator('input[type=email]').fill(who + '@example.test'); await c.locator('input[type=password]').fill(PASSWORD); await c.locator('form button[type=submit]').click(); await c.locator('input[name=code]').fill('123456'); await gone(v.page, 'dialog.cover');
};
export const NET = /40[0-9] \(|429 \(|503 \(|ERR_/;
export const api = (v: Visit, method: string, path: string, body?: object) => v.page.evaluate(async ([m, p, b]) => { const r = await fetch('/api/v1' + p, { method: m, headers: { 'Content-Type': 'application/json', 'X-Echoes': '1' }, ...(b ? { body: b } : {}) }); const t = await r.text(); return { status: r.status, code: r.ok ? '' : (JSON.parse(t) as { error: { code: string } }).error.code, data: r.ok && t ? JSON.parse(t) as Record<string, unknown> : {} }; }, [method, path, body ? JSON.stringify(body) : ''] as const);
/** A statement that has been read back and waits for its signatures. */
export const readBack = async (v: Visit, method: 'officer_read' | 'interpreter' = 'officer_read') => {
  const tpl = (await api(v, 'GET', '/templates')).data.items as { id: string }[];
  const s = (await api(v, 'POST', '/items/' + I.interview + '/statements', { template_id: tpl[0]!.id, language: 'en', ai_draft: false })).data as { id: string; version: number };
  const saved = (await api(v, 'PUT', '/statements/' + s.id, { expected_version: s.version, seen_segments: {}, header: { field_1: 'Tan Wei Kiat', field_2: '850101-14-5555', field_3: 'Accountant' }, blocks: [1, 2].map((n) => ({ id: 'b' + n, type: 'qa', question: 'Question ' + n + '?', answer: 'Answer ' + n + '.', segment_ids: [], origin: 'human' })) })).data as { version: number };
  await api(v, 'POST', '/statements/' + s.id + '/submit', { expected_version: saved.version });
  await api(v, 'POST', '/statements/' + s.id + '/readback', { expected_version: saved.version, confirmed: true, language: 'en', method, interpreter_name: method === 'interpreter' ? 'Lim Ah Hock' : null, corrections: [] });
  return s.id;
};
/** Records until a piece is safely on the device. */
const recordSome = async (v: Visit) => {
  await v.go('/add?how=record&workspace=' + W.case); await v.button('Start recording', 'Mula merakam').click();
  await until(async () => /0:0[4-9]/.test(await v.page.locator('.rec-time').textContent() ?? ''), 'a piece is saved', 15_000);
};

const twoTabs = flow('C1: a recording in one tab is left alone by the other', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); await recordSome(v);
  const b = await v.context.newPage(); v.watch(b); await b.goto(BASE + '/'); await b.locator('h1').first().waitFor(); await b.waitForTimeout(700);
  const send = b.getByRole('link', { name: v.t('Send it', 'Hantar'), exact: true });
  need(await send.count() === 0, 'the other tab does not offer to send a recording that is still being made');
  await b.getByText(v.t('Being recorded in another tab', 'Sedang dirakam di tab lain')).waitFor(); await b.screenshot({ path: SHOTS + '/' + tag + 'other-tab.png' });
  await v.button('Stop and save', 'Berhenti dan simpan').click(); await send.waitFor(); await b.close();
  need(await p.locator('.rec-dot').count() === 0, 'the first tab has stopped');
}, { as: 'badrul' });

const typed = flow('H1, M2: what was typed is still there after the session ends', async (v, tag) => {
  const p = v.page; v.allowed.push(NET);
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor();
  await p.locator('.seg').nth(2).getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click(); await p.locator('.seg-area').fill('Ayat yang belum disimpan.');
  await control('sign-out-all'); await cover(v).waitFor({ timeout: 15_000 });
  need(!await p.locator('.shell').isVisible() && !(await p.locator('h1').allInnerTexts()).join().includes('Tan'), 'nothing of the page can be seen'); need(!(await p.title()).includes('Tan'), 'not in the title either');
  await p.evaluate(() => { const d = document.querySelector('dialog.cover')!; new MutationObserver(() => { if (!d.hasAttribute('open')) d.setAttribute('data-opened', ''); }).observe(d, { attributeFilter: ['open'] }); }); for (let i = 0; i < 4; i++) await p.keyboard.press('Escape'); await p.waitForTimeout(100); need(await cover(v).isVisible() && await p.locator('[data-opened]').count() === 0, 'Escape does not open the page, not even for a moment');
  await v.check('session ended'); await v.shot(tag + 'session-ended', false);
  await signInOver(v, 'badrul'); need(await p.locator('.seg-area').inputValue() === 'Ayat yang belum disimpan.', 'the words are still there');
  await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area');
  // The sign-in service ended the session: the way back goes through its own page, in a tab beside this one.
  await p.locator('.seg').nth(3).getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click(); await p.locator('.seg-area').fill('Taip separuh jalan.'); await control('sign-out-all'); await cover(v).waitFor({ timeout: 15_000 });
  const opens = v.context.waitForEvent('page'); await cover(v).getByRole('link', { name: v.t('Sign in with your work account', 'Log masuk dengan akaun kerja') }).click(); const other = await opens;
  await other.goto(BASE + '/'); await other.locator('input[type=email]').fill('badrul@example.test'); await other.locator('input[type=password]').fill(PASSWORD); await other.locator('button[type=submit]').click(); await other.locator('input[name=code]').fill('123456'); await other.locator('.shell').waitFor(); await other.close();
  await p.bringToFront(); await p.evaluate(() => document.dispatchEvent(new Event('visibilitychange'))); await gone(p, 'dialog.cover'); need(await p.locator('.seg-area').inputValue() === 'Taip separuh jalan.', 'the words are still there after single sign-on'); await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area');
  // Another person starts clean.
  await v.go('/add?workspace=' + W.case); await p.locator('input[type=file][accept]').setInputFiles({ name: 'secret-name.wav', mimeType: 'audio/wav', buffer: bytes(3_000_000) }); await p.locator('input[value=internal]').check(); await control('set', { partDelay: 1500 }); await v.button('Send', 'Hantar').click(); await p.locator('.upload').waitFor();
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); await control('sign-out-all'); await cover(v).waitFor({ timeout: 15_000 });
  await signInOver(v, 'chong'); await p.locator('h1').filter({ hasText: v.t('My work', 'Kerja saya') }).waitFor(); need(new URL(p.url()).pathname === '/', 'the next person starts at the beginning');
  need(await p.locator('.upload').count() === 0 && await p.getByText('secret-name').count() === 0, 'and does not see what the other one was sending');
}, { as: 'badrul' });

const idle = flow('H1: a session lasts while it is used', async (v) => {
  const p = v.page; v.allowed.push(NET);
  await v.context.clearCookies(); await p.clock.install(); await v.signIn('badrul'); await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor();
  const from = (await state()).actives; await p.clock.runFor(6 * 60_000); need((await state()).actives === from, 'no use, no sign of life');
  await p.keyboard.press('Shift'); await until(async () => (await state()).actives === from + 1, 'a key press counts'); await p.keyboard.press('Shift'); await p.clock.runFor(60_000); need((await state()).actives === from + 1, 'but at most every five minutes: ' + ((await state()).actives - from));
  await p.clock.runFor(4.5 * 60_000); await until(async () => (await state()).actives === from + 2, 'the rest is told once the five minutes are over');
  // The server ends it and closes the stream; the page finds out without a click.
  await control('set', { idleMs: 400 }); await until(async () => { await p.clock.runFor(3000); return await cover(v).count() > 0; }, 'the end of the session is noticed', 15_000);
}, { widths: [1440] });

const marked = flow('H2: certifying with words still marked takes a tick and a reason', async (v, tag) => {
  const p = v.page; v.allowed.push(NET);
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); await v.button('Certify', 'Sahkan').click();
  const d = p.locator('dialog'), go = d.getByRole('button', { name: v.t('Certify', 'Sahkan'), exact: true });
  need(await go.isDisabled(), 'the marked words come first'); await v.check('open marks'); await v.shot(tag + 'open-marks', false);
  await d.getByRole('button', { name: v.t('Go to the words', 'Pergi ke perkataan') }).click(); await p.locator('.w.mark').first().waitFor();
  await v.button('Certify', 'Sahkan').click(); await d.locator('input[type=checkbox]').check(); need(await go.isDisabled(), 'and a reason'); await d.locator('textarea').fill('The witness confirmed the amount.'); await go.click(); await p.locator('.seg.certified').first().waitFor();
  const first = ((await api(v, 'GET', '/items/' + I.interview + '/segments')).data.items as { id: string }[])[0]!.id; need(((await api(v, 'GET', '/segments/' + first + '/lineage')).data.certified as { open_marks: number }).open_marks === 3, 'the count is kept with the certificate');
});

const pinned = flow('H3: a change by someone else is read before anything is certified', async (v, tag) => {
  const p = v.page; v.allowed.push(NET);
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); await v.button('Certify', 'Sahkan').waitFor();
  await control('touch-item', { id: I.interview, add: 'Sila jawab.', tell: true }); const n = p.getByTestId('changed'); await n.filter({ hasText: 'Badrul Hisham' }).waitFor();
  need(await v.button('Certify', 'Sahkan').count() === 0, 'nothing is certified over a change nobody read'); await v.check('changed by someone'); await v.shot(tag + 'changed-notice', false);
  await n.getByRole('button').first().click(); await p.locator('dialog .changes ins').filter({ hasText: 'Sila jawab.' }).waitFor(); await v.check('the change'); await v.button('I have read the change', 'Saya telah membaca perubahan ini').click(); await gone(p, '[data-testid=changed]'); await v.button('Certify', 'Sahkan').waitFor();
});

const handed = flow('H4: the device in the hands of a witness opens nothing else', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); const name = () => p.getByLabel(v.t('Full name', 'Nama penuh'));
  const id = await readBack(v, 'interpreter'); await v.go('/statements/' + id); await v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').click(); await p.locator('.pad canvas').waitFor(); await v.check('witness'); await v.shot(tag + 'handed', false);
  for (const path of ['/items', '/statements/' + id, '/me/sessions']) { const r = await api(v, 'GET', path); need(r.code === 'handed_over', path + ' is closed: ' + r.status + ' ' + r.code); }
  await p.goto(BASE + '/workspaces'); await p.locator('.pad canvas').waitFor(); need(await p.locator('nav').count() === 0, 'another address shows the same screen');
  const b = await v.context.newPage(); v.watch(b); await b.goto(BASE + '/items/' + I.interview); await b.locator('.pad canvas').waitFor(); need(await b.getByText('Interview with').count() === 0, 'a new tab as well'); await b.close();
  await name().fill('Tan Wei Kiat'); await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.button('Sign', 'Tandatangan').click(); await p.locator('.sign-done').waitFor(); await p.reload(); await p.locator('.sign-done').waitFor();
  const word = v.field('Officer\'s password', 'Kata laluan pegawai'), on = v.button('Carry on', 'Teruskan'); await word.fill('a guess'); await on.click(); await p.getByRole('alert').first().waitFor(); await v.check('hand back'); await v.shot(tag + 'hand-back', false); need((await api(v, 'GET', '/items')).code === 'handed_over', 'a guess opens nothing');
  await word.fill(PASSWORD); await on.click(); await v.button('Hand the device to the interpreter', 'Serahkan peranti kepada jurubahasa').click(); await p.locator('.pad canvas').waitFor(); need(await name().inputValue() === 'Lim Ah Hock', 'the interpreter does not find the name of the witness');
  // Back with a fresh code instead of the password.
  await v.button('Give it back to the officer', 'Kembalikan kepada pegawai').click(); await v.button('Use a code instead', 'Guna kod').click(); await code(p).fill('123456'); await on.click(); await v.button('Hand the device to the interpreter', 'Serahkan peranti kepada jurubahasa').waitFor();
}, { as: 'badrul' });

const stay = flow('H5, H6: signing out that fails, and signing out while recording', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); const running = v.t('A recording is running', 'Rakaman sedang berjalan');
  const out = async () => { await v.go('/account'); await p.locator('main').getByRole('button', { name: v.t('Sign out', 'Log keluar'), exact: true }).first().click(); };
  await control('set', { failLogout: true }); await out(); await p.locator('dialog').getByText(v.t('You are still signed in', 'Anda masih log masuk')).waitFor(); await v.check('still signed in'); await v.shot(tag + 'still-in', false); await p.keyboard.press('Escape'); await gone(p, 'dialog[open]');
  await control('set', { failLogout: false }); await recordSome(v);
  await out(); await p.locator('dialog').getByText(running).waitFor(); await v.check('recording while signing out'); await v.shot(tag + 'out-recording', false); await v.button('Stop, keep it and sign out', 'Berhenti, simpan dan log keluar').click();
  await p.locator('input[type=email]').waitFor(); await v.signIn('badrul'); await text(p, v.t('Not sent yet', 'Belum dihantar')).waitFor(); await v.link('Send it', 'Hantar').waitFor();
  // Ended by the server while recording: it goes on, and it can be seen and stopped.
  await recordSome(v); await control('sign-out-all'); await cover(v).waitFor({ timeout: 15_000 }); await cover(v).getByText(running).waitFor(); await v.check('ended while recording'); await v.shot(tag + 'ended-recording', false);
  await cover(v).getByRole('button', { name: v.t('Stop and save', 'Berhenti dan simpan') }).click(); await cover(v).getByText(v.t('The recording is saved on this device', 'Rakaman disimpan pada peranti ini')).waitFor();
}, { as: 'badrul' });

const lines = flow('H7, H8, M5: drafts survive scrolling, other tabs and other people', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); const mine = p.locator('.line-edit textarea'), over = v.button('Save mine over it', 'Simpan teks saya');
  await v.go('/items/' + I.long + '?tab=translation'); await p.locator('main form select').selectOption('en'); await v.button('Translate', 'Terjemah').click(); await p.locator('.seg.two').first().waitFor();
  await p.locator('.seg.two').first().getByRole('button', { name: v.t('Correct this translation', 'Betulkan terjemahan ini') }).click(); await mine.fill('My own wording.');
  await p.evaluate(() => { window.scrollTo(0, 60_000); }); await until(async () => await mine.count() === 0, 'the line has gone from the page'); await p.evaluate(() => { window.scrollTo(0, 0); }); await mine.waitFor(); need(await mine.inputValue() === 'My own wording.', 'scrolling away does not lose it');
  await p.getByRole('tab').nth(2).click(); await p.getByRole('tab').nth(1).click(); await mine.waitFor(); need(await mine.inputValue() === 'My own wording.', 'another tab does not lose it');
  await control('touch-line', { at: 0, text: 'Wording of a colleague.' }); await v.button('Save translation', 'Simpan terjemahan').click(); await text(p, 'Wording of a colleague.').waitFor(); await v.check('line conflict'); await v.shot(tag + 'line-conflict', false); need(await mine.inputValue() === 'My own wording.', 'mine is kept');
  await over.click(); await gone(p, '.line-edit');
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); const area = p.locator('.seg-area');
  await p.locator('.seg').nth(1).getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click(); await area.fill('Teks saya.');
  await p.getByRole('tab').nth(2).click(); await p.getByRole('tab').nth(0).click(); await area.waitFor(); need(await area.inputValue() === 'Teks saya.', 'the passage is still being edited');
  // Two changes by someone else, one after the other.
  for (const [w, b] of [['Pertama.', v.button('Save passage', 'Simpan petikan')], ['Kedua.', over]] as const) { await control('touch-item', { id: I.interview, add: w }); await b.click(); await p.locator('.theirs').filter({ hasText: w }).waitFor(); }
  await over.click(); await gone(p, '.seg-area');
}, { as: 'badrul' });

const writing = flow('M1, M4: corrections and saves are not dropped', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); const read = v.button('Read it back to the witness', 'Bacakan kepada saksi');
  await v.go('/items/' + I.interview + '?tab=statements'); await v.button('Write the draft', 'Tulis draf').click(); await p.locator('.block').first().waitFor({ timeout: 15_000 }); await v.settle();
  const f = p.locator('.sheet-fields input'); await f.nth(1).fill('850101-14-5555'); await f.nth(2).fill('Akauntan');
  await control('set', { failSaves: 1 }); await v.button('Save', 'Simpan').click(); await p.getByRole('alert').first().waitFor(); await v.button('Saved', 'Disimpan').waitFor({ timeout: 25_000 });
  // Send to review while a save is still running.
  await control('set', { saveDelay: 1500 }); await f.nth(2).fill('Akauntan kanan'); await v.button('Save', 'Simpan').click(); await v.button('Send to review', 'Hantar untuk semakan').click(); await read.waitFor({ timeout: 10_000 }); await control('set', { saveDelay: 0 });
  await read.click(); await p.locator('.read-block').first().waitFor(); await p.locator('.read-block').first().getByRole('button', { name: v.t('Correct 1', 'Betulkan 1') }).click(); await p.locator('.read-block textarea').fill('Nama saya Tan sahaja.'); await v.button('Done', 'Selesai').click();
  await v.button('Back to review', 'Kembali ke semakan').first().click(); await text(p, v.t('1 correction from the reading is kept', '1 pembetulan daripada bacaan disimpan')).waitFor(); await v.check('corrections kept'); await v.shot(tag + 'corrections-kept', false);
  await read.click(); await p.locator('.read-block .diff ins').first().waitFor(); need((await p.locator('.read-block .diff ins').allTextContents()).join(' ').includes('sahaja.'), 'the correction is still there');
}, { as: 'badrul' });

const once = flow('M3: a lost answer does not make a second item', async (v) => {
  const p = v.page; v.allowed.push(NET);
  await v.go('/add?workspace=' + W.case); await p.locator('input[type=file][accept]').setInputFiles({ name: 'call.wav', mimeType: 'audio/wav', buffer: bytes(1_300_000) }); await p.locator('input[value=internal]').check();
  const before = (await state()).items; await control('set', { loseComplete: true }); await v.button('Send', 'Hantar').click(); await p.locator('.upload.done').waitFor({ timeout: 25_000 });
  need((await state()).items === before + 1, 'one file, one item: ' + ((await state()).items - before));
}, { as: 'badrul', widths: [1440] });

const account = flow('M6: a wrong code from the new app', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); const go = async (c: string) => { await code(p).fill(c); await v.button('Continue', 'Teruskan').click(); await text(p, v.t('Confirm with your old method', 'Sahkan dengan cara lama anda')).waitFor(); await prove(p); };
  await v.go('/account'); await v.button('Use an authenticator app', 'Guna aplikasi pengesah').click(); await p.locator('dialog .qr').waitFor(); await go('111111');
  await p.locator('dialog .qr').waitFor(); await p.locator('dialog').getByText(v.t('The code from the new app was not right', 'Kod daripada aplikasi baharu tidak betul')).waitFor(); await v.check('wrong app code'); await v.shot(tag + 'wrong-app-code', false);
  await go('654321'); await gone(p, 'dialog[open]'); await text(p, v.t('You use an authenticator app', 'Anda menggunakan aplikasi pengesah')).waitFor();
});

const levels = flow('M7, M11: levels are chosen, raised at any time and lowered with a reason', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); const change = p.locator('main').getByRole('button', { name: v.t('Change', 'Ubah'), exact: true }).first(), level = p.locator('dialog select').first(), save = p.locator('dialog button[type=submit]');
  await v.go('/items/' + I.certified + '?tab=details'); await change.click(); await v.check('change a certified item'); await v.shot(tag + 'certified-details', false);
  await level.selectOption('restricted'); need(await level.locator('option:checked').textContent() === v.t('Highly confidential', 'Sangat sulit'), 'the name of the highest level'); await save.click(); await gone(p, 'dialog[open]'); await p.locator('.class-badge.restricted').first().waitFor();
  await change.click(); await level.selectOption('internal'); need(await save.isDisabled(), 'lowering needs a reason'); await p.locator('dialog textarea').fill('The names were already public.'); await save.click(); await gone(p, 'dialog[open]'); await p.locator('.class-badge.internal').first().waitFor();
  // Nothing is chosen for the person who adds a file, unless the department says so.
  const chosen = async () => { await v.go('/account'); await v.go('/add?workspace=' + W.case); await p.locator('input[type=file][accept]').setInputFiles({ name: 'a.wav', mimeType: 'audio/wav', buffer: bytes(9000) }); return p.locator('input[type=radio]:checked').evaluateAll((l) => l.map((x) => (x as HTMLInputElement).value).filter((x) => ['public', 'internal', 'confidential', 'restricted'].includes(x)).join()); };
  need(await chosen() === '', 'no level is chosen beforehand'); await v.button('Send', 'Hantar').click(); await p.locator('.field-error').first().waitFor(); need((await state()).uploads === 0, 'and nothing is sent without one'); await v.check('no level yet'); await v.shot(tag + 'no-level');
  // The chosen file is not thrown away without a question.
  let asked = 0; p.once('dialog', (d) => { asked++; void d.accept(); }); await v.go('/departments?open=' + D.enforcement); need(asked === 1, 'leaving with a chosen file asks'); await v.field('Level already chosen for new material', 'Tahap yang dipilih awal untuk bahan baharu').first().selectOption('confidential'); await v.button('Save the rules', 'Simpan peraturan').first().click(); await p.locator('.toasts p').first().waitFor(); need(await chosen() === 'confidential', 'the choice of the department');
});

const webhook = flow('M8: the signing secret of a notice is shown once', async (v, tag) => {
  const p = v.page; v.allowed.push(NET);
  await v.go('/integrations?tab=webhooks'); await v.field('Address', 'Alamat').fill('https://cases.example.test/in'); await p.locator('main form button[type=submit]').last().click(); await p.locator('dialog .secret').filter({ hasText: 'whsec_' }).waitFor(); await v.check('webhook secret'); await v.shot(tag + 'webhook-secret', false);
  await p.locator('dialog .dialog-actions button').click(); await gone(p, 'dialog[open]'); need(!(await p.content()).includes('whsec_4'), 'and then never again');
});

const quiet = flow('M9: nothing of a case stays in the browser history', async (v) => {
  const p = v.page; v.allowed.push(NET); const titles: string[] = [], asked: string[] = []; v.context.on('request', (r) => asked.push(decodeURIComponent(r.url())));
  for (const x of ['/items/' + I.interview, '/workspaces/' + W.case]) { await v.go(x); await p.locator('h1').first().waitFor(); titles.push(await p.title()); }
  need(!/Tan|Seri Bayu/.test(titles.join()), 'titles name nobody: ' + titles.join(' | '));
  const by = v.field('Title contains', 'Tajuk mengandungi'); await by.fill('Notice'); await by.press('Enter'); await until(async () => await p.locator('.ledger > li, .items > li').count() === 1, 'the list is filtered');
  const words = v.field('Words to find', 'Perkataan yang dicari'), find = async (x: string) => { await words.fill(x); await p.locator('.search-form button').click(); await p.locator('.hits').first().waitFor(); };
  await v.go('/search'); await find('Kavitha'); need(!/Kavitha|q=/.test(p.url()) && !/Kavitha|Notice/.test(asked.join()), 'the words are in no address');
  await p.locator('.hits a').first().click(); await p.locator('.seg').first().waitFor(); await p.goBack(); await p.locator('.hits').first().waitFor(); need(await words.inputValue() === 'Kavitha', 'going back finds the results again');
  await find('Delivery note, sc'); await p.locator('.hits').filter({ hasText: v.t('Only the title matches', 'Hanya tajuk yang sepadan') }).waitFor();
});

const mail = flow('21: mail settings wait for a second administrator', async (v, tag, look) => {
  const p = v.page; v.allowed.push(NET); await control('orphan', { second: true });
  await v.go('/settings'); await v.button('Change', 'Ubah').click(); await p.locator('input[value=smtp]').check(); await v.field('Mail server', 'Pelayan e-mel').fill('smtp.example.test'); await v.button('Continue', 'Teruskan').click(); await code(p).waitFor(); await prove(p); await gone(p, 'dialog[open]');
  const n = p.getByTestId('mail-unconfirmed'); await n.waitFor(); need(await n.getByRole('button').count() === 0, 'nobody approves their own change'); need((await n.textContent())!.includes('echoes-api confirm-mail-settings'), 'and the other way is named'); await v.check('mail unconfirmed'); await v.shot(tag + 'mail-unconfirmed', false);
  const w = await new Visit(look).open(); w.allowed.push(NET); await w.signIn('chong'); await w.go('/settings'); const m = w.page.getByTestId('mail-unconfirmed'); await m.filter({ hasText: 'Farid Osman' }).waitFor(); await m.getByRole('button').click(); await code(w.page).waitFor(); await w.check('approve mail'); await w.shot(tag + 'mail-approve', false); await code(w.page).fill('123456'); await w.page.locator('dialog button[type=submit]').click(); await gone(w.page, '[data-testid=mail-unconfirmed]'); v.problems.push(...w.problems); await w.close();
}, { as: 'admin' });

const seen = flow('21: who saw an invitation link, and what a proposal waits for', async (v, tag, look) => {
  const p = v.page; v.allowed.push(NET); const saw = v.t('Farid Osman saw the invitation link', 'Farid Osman telah melihat pautan jemputan');
  await v.go('/people'); await v.button('Invite someone', 'Jemput seseorang').first().click(); await v.field('Full name', 'Nama penuh').fill('Elena Tan'); await v.field('Work email', 'E-mel kerja').fill('elena@example.test'); await p.locator('dialog').getByRole('button', { name: v.t('Invite', 'Jemput'), exact: true }).click();
  await p.locator('dialog').getByText(v.t('The invitation was sent to', 'Jemputan telah dihantar ke')).first().waitFor(); need(await p.locator('dialog .secret').count() === 0, 'a mailed link is shown to nobody'); await v.shot(tag + 'invite-mailed', false); await p.keyboard.press('Escape');
  await control('invite-seen', { user: U.devi }); await v.go('/account'); await v.go('/people'); await text(p, saw).waitFor(); await v.check('link seen'); await v.shot(tag + 'link-seen', false);
  const w = await new Visit(look).open(); w.allowed.push(NET); await w.signIn('aisyah'); await w.go('/people?access=' + D.enforcement); await w.field('Give access to (email)', 'Beri akses kepada (e-mel)').fill('devi@example.test'); await w.button('Give access', 'Beri akses').click();
  // To the department it is only an address; what the platform knows about it is not told.
  await w.page.getByTestId('offered').waitFor(); need(!/Devi|Farid Osman/.test(await w.page.locator('main').innerText()), 'nothing about the account');
  await control('invite-seen', { user: U.badrul }); await w.field('Give access to (email)', 'Beri akses kepada (e-mel)').fill('badrul@example.test'); await w.button('Give access', 'Beri akses').click();
  await w.page.locator('.notice.warn').filter({ hasText: w.t('Farid Osman saw the invitation link of Badrul', 'Farid Osman telah melihat pautan jemputan Badrul') }).waitFor(); await w.check('told when giving access'); await w.shot(tag + 'grant-link-seen', false); v.problems.push(...w.problems); await w.close();
  await control('orphan', { removed: true }); await v.go('/account'); await v.go('/people?access=' + D.enforcement); const none = p.getByTestId('no-admin'); await none.locator('input').fill('badrul@example.test'); await none.locator('textarea').fill('Aisyah left the Commission on Friday.'); await none.locator('button[type=submit]').click(); await text(p, 'echoes-api approve-admin-proposal').waitFor(); await v.check('needs the server'); await v.shot(tag + 'needs-server', false);
}, { as: 'admin' });

const leaving = flow('LOW: closing the tab during an upload', async (v) => {
  const p = v.page; v.allowed.push(NET);
  await v.go('/add?workspace=' + W.case); await p.locator('input[type=file][accept]').setInputFiles({ name: 'big.wav', mimeType: 'audio/wav', buffer: bytes(3_000_000) }); await p.locator('input[value=internal]').check(); await control('set', { partDelay: 1500 }); await v.button('Send', 'Hantar').click(); await p.locator('.upload.sending').waitFor(); await v.go('/account'); await p.locator('h1').click();
  let asked = false; p.once('dialog', (d) => { asked = d.type() === 'beforeunload'; void d.accept(); }); await p.goto(BASE + '/'); need(asked, 'the browser asks before it leaves');
}, { widths: [1440] });
const small = flow('LOW: ids, template fields and words without a time', async (v, tag) => {
  const p = v.page; v.allowed.push(NET);
  await v.go('/governance'); const table = p.locator('table', { hasText: 'Notice of inquiry' }); await table.waitFor(); need(!/[0-9a-f]{8}/.test(await table.innerText()), 'the disposal table names items, not ids'); await v.shot(tag + 'disposal');
  await v.go('/templates'); await p.locator('main').getByRole('button', { name: v.t('Copy', 'Salin') }).first().click(); await p.locator('dialog button[type=submit]').click(); await gone(p, 'dialog[open]'); await p.locator('main').getByRole('button', { name: v.t('Change ', 'Ubah ') }).first().click(); await p.locator('dialog input').first().fill('Witness statement, new'); await v.check('change a form'); await p.locator('dialog button[type=submit]').click(); await gone(p, 'dialog[open]');
  await v.go('/items/' + I.damaged); await p.locator('.seg').nth(1).locator('.w').nth(2).click(); await until(async () => await now(p) > 0, 'a word without a time plays from the start of its passage');
});
const chains = flow('LOW: an audit log that was not checked is not one that failed', async (v, tag) => {
  await v.go('/dashboard?view=platform'); await text(v.page, v.t('1 not checked yet', '1 belum disemak')).waitFor(); await v.shot(tag + 'chains', false);
}, { as: 'admin' });

const left = flow('22: a page left open does not keep the session alive', async (v) => {
  const p = v.page; v.allowed.push(NET);
  // The health page asks again every 20 seconds, and an item loads again whenever someone else changes it.
  await v.context.clearCookies(); await p.clock.install(); await v.signIn('admin'); await v.go('/monitoring'); await p.locator('h1').first().waitFor(); await v.settle();
  await control('set', { idleMs: 2500 }); await until(async () => { await p.clock.runFor(20_000); return await cover(v).count() > 0; }, 'the health page does not count as use', 12_000);
  // Badrul made the change in another tab; to Aisyah it is the change of a colleague.
  for (const name of ['aisyah', 'badrul'] as const) {
    await control('reset'); await v.context.clearCookies(); await p.goto(BASE + '/'); await v.signIn(name); await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); await v.settle(); let named = 0; const count = (r: Request) => { if (r.url().endsWith('/lineage')) named++; }; p.on('request', count);
    await control('set', { idleMs: 2500 }); await until(async () => { await control('touch-item', { id: I.interview, add: 'Ya.', tell: true }); await p.clock.runFor(2000); return await cover(v).count() > 0; }, 'what others do does not count as use, ' + name, 12_000); need(named === 0, 'who made the change comes with the passages, without another question'); p.off('request', count);
  }
}, { as: 'admin', widths: [1440] });
const actors = flow('22: work on the server itself, and a sign-in service that did not ask', async (v, tag) => {
  const p = v.page; v.allowed.push(NET);
  await v.go('/audit'); await text(p, v.t('Server operator (root)', 'Pengendali pelayan (root)')).waitFor(); await v.shot(tag + 'server-operator', false);
  await v.context.clearCookies(); await p.goto(BASE + '/?signin_error=sso_not_fresh'); await text(p, v.t('let you through without asking who you are', 'tanpa bertanya siapa anda')).waitFor(); await v.check('sign-in service did not ask'); await v.shot(tag + 'sso-not-fresh', false);
  await p.goto(BASE + '/?signin_error=sso_email_unverified'); await text(p, v.t('does not say that your e-mail address is confirmed', 'tidak menyatakan bahawa alamat e-mel anda telah disahkan')).waitFor(); await v.check('address not confirmed');
  // Setting up the app went well: that is news, not a fault.
  await p.goto(BASE + '/?signin_error=sso_again'); const again = p.locator('.notice', { hasText: v.t('Your authenticator app is set up. Please sign in once more.', 'Aplikasi pengesah anda telah disediakan. Sila log masuk sekali lagi.') }); await again.waitFor(); need(!/danger|warn/.test(await again.getAttribute('class') ?? ''), 'shown as information'); await v.link('Sign in with your work account', 'Log masuk dengan akaun kerja').waitFor(); await v.check('sign in once more');
});

const outside = flow('23: what an outsider can verify, and who answers for a failed check', async (v, tag, look) => {
  const p = v.page; v.allowed.push(NET);
  await v.go('/governance'); const key = p.getByTestId('signing-key'); await key.waitFor(); need((await key.textContent())!.includes('9f2c41d7'), 'the fingerprint is there'); need(await p.locator('[data-testid=checkers] a[href="/verify/"]').count() === 1, 'and where the checkers are'); await key.getByRole('button', { name: v.t('Copy the fingerprint', 'Salin cap jari digital') }).waitFor(); await v.check('signing key'); await key.scrollIntoViewIfNeeded(); await v.shot(tag + 'signing-key', false);
  await v.go('/check'); const v3 = p.getByTestId('verdicts'); await v3.waitFor(); need(await v3.locator('dt').count() === 7, 'seven answers'); need(await p.locator('[data-testid=checkers] a[href="/verify/"]').count() === 1, 'the page of the checkers'); need((await v3.textContent())!.includes('Not signed by this Echoes'), 'one for another key'); need((await v3.textContent())!.includes('the signer is NOT confirmed'), 'in the words of the page inside the pack'); need((await v3.textContent())!.includes('Genuine, but not fully checked'), 'one for what could not be checked'); await v.check('the seven answers'); await v.shot(tag + 'verdicts');
  // Platform roles see that a call was made, not what it was about.
  await v.go('/ai-use'); await p.locator('.log summary').first().click(); await text(p, v.t('shown only to people who may open it', 'hanya ditunjukkan kepada orang yang boleh membukanya')).waitFor(); const row = await p.locator('.log details[open]').textContent(); need(!/[0-9a-f]{16}|null|undefined/.test(row!), 'nothing that leads to the item: ' + row); await v.check('AI use without items'); await v.shot(tag + 'ai-use-platform', false);
  await control('set', { schedules: [{ id: 's1', kind: 'usage_and_cost', params: {}, scope_name: 'Whole system', cadence: 'weekly', format: 'pdf', next_run_at: new Date(Date.now() + 9e8).toISOString(), created_by: { id: U.admin, name: 'Farid Osman' }, last_run_at: new Date(Date.now() - 9e7).toISOString(), last_error: 'There was no room for the file.' }] });
  await v.go('/reports'); await text(p, 'There was no room for the file.').waitFor(); await v.check('schedule with an error'); await v.shot(tag + 'schedule-error');
  await control('set', { heads: { ok: false, message: 'The signed heads of the audit logs are not kept outside the database.', folder: false, mail: false, last_saved_at: null, last_compared_at: null }, alerts: [{ id: 'al9', kind: 'chain_broken', severity: 'critical', message: 'The audit log failed its check at entry 12.', department_id: null, raised_at: new Date(Date.now() - 6e5).toISOString(), resolved_at: null, acknowledged_at: null, acknowledged_by: null, note: null, can_acknowledge: true }] });
  await v.go('/monitoring'); await p.reload(); await p.locator('.part.bad').filter({ hasText: v.t('do not leave this server', 'tidak keluar dari pelayan ini') }).waitFor(); await v.check('snapshots stay here'); await v.shot(tag + 'snapshots');
  await p.locator('.alert button').first().click(); const save = p.locator('dialog button[type=submit]'); await p.locator('dialog').getByText(v.t('The alert closes only after this note, and only once the check passes again', 'Amaran ini ditutup hanya selepas catatan ini, dan hanya apabila semakan lulus semula')).waitFor(); need(await save.isDisabled(), 'a failed check is not waved away without a note'); await v.check('note on a failed check'); await v.shot(tag + 'chain-note', false);
  await p.locator('dialog textarea').fill('Compared with the copy of last night.'); await save.click(); await gone(p, 'dialog[open]'); await p.locator('.alert.critical').filter({ hasText: 'Compared with the copy of last night.' }).waitFor(); need(await p.locator('.alert button').count() === 0, 'it stays open, with the note, until the check passes');
  await control('set', { heads: { ok: false, message: 'The audit logs do not match the heads that were saved: platform.', folder: true, mail: false, last_saved_at: new Date().toISOString(), last_compared_at: new Date().toISOString() } }); await p.reload();
  const mismatch = p.locator('.part.bad').filter({ hasText: v.t('do not match', 'tidak sepadan') }); await mismatch.waitFor(); need(!(await mismatch.textContent())!.includes('ECHOES_HEADS_DIR'), 'a log that was changed is not explained as a missing setting'); await v.shot(tag + 'heads-differ'); void look;
}, { as: 'admin' });
const silent = flow('24: a recording that cannot be played, and sound without words', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); const box = p.getByTestId('warnings');
  await control('warn', { id: I.interview, code: 'speech_without_words', serious: true, params: { ranges: [[24_500, 46_000]] } }); await v.go('/items/' + I.interview); await box.filter({ hasText: v.t('no words could be made out', 'tiada perkataan dapat dikenal pasti') }).waitFor();
  await box.locator('.source').first().click(); await until(async () => (await now(p)) >= 22, 'it plays from just before the place'); await v.button('Pause', 'Jeda').click(); await v.check('sound without words'); await v.shot(tag + 'no-words', false);
  await control('warn', { id: I.interview, code: 'playback_missing', serious: false, params: {} }); await v.go('/account'); await v.go('/items/' + I.interview); await p.getByTestId('no-playback').waitFor(); await p.locator('.seg').first().waitFor();
  need(await p.locator('audio, .play, .seg-time').count() === 0, 'nothing offers to play'); need((await p.locator('.seg').nth(2).textContent())!.includes('0:14'), 'the times are still there'); await p.evaluate(() => { window.scrollTo(0, 0); }); await v.check('no playback'); await v.shot(tag + 'no-playback', false);
  await box.locator('.source').first().click(); await p.locator('.seg .mark, .seg').nth(3).waitFor();
  await v.go('/items/' + I.interview + '?tab=statements'); await v.button('Write the draft', 'Tulis draf').click(); await p.locator('.block').first().waitFor({ timeout: 15_000 }); await p.locator('.block .source').first().click(); await p.locator('.said').waitFor(); need(await p.locator('audio').count() === 0, 'nor under a statement');
  await control('warn', { id: I.scan, code: 'text_layer_from_scan', serious: true, params: { pages: [1, 2] } }); await v.go('/items/' + I.scan); await box.filter({ hasText: v.t('Stamps and handwriting', 'Cop dan tulisan tangan') }).waitFor(); await v.check('scan with hidden text'); await v.shot(tag + 'scan-layer', false);
}, {});

const drop = flow('Escape asks before it drops changed text', async (v, tag) => {
  const p = v.page, area = p.locator('.seg-area'), line = p.locator('.line-edit textarea'), ask = p.locator('dialog[open]'), keep = () => ask.getByRole('button', { name: v.t('Keep editing', 'Terus menyunting') }).click(), away = () => ask.getByRole('button', { name: v.t('Drop it', 'Buang') }).click();
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); const edit = () => p.locator('.seg').nth(2).getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click();
  await edit(); await p.keyboard.press('Escape'); await gone(p, '.seg-area'); need(await ask.count() === 0, 'nothing was changed, so nothing is asked');
  await edit(); await area.fill('Ayat baharu.'); await area.press('Escape'); await ask.waitFor(); await v.check('drop the change?'); await v.shot(tag + 'drop', false); await keep(); await gone(p, 'dialog[open]'); need(await area.inputValue() === 'Ayat baharu.', 'the words are kept');
  await area.press('Escape'); await ask.waitFor(); await p.keyboard.press('Escape'); await gone(p, 'dialog[open]'); need(await area.inputValue() === 'Ayat baharu.', 'a second Escape does not drop them either');
  await area.press('Escape'); await away(); await gone(p, '.seg-area'); need(!(await p.locator('.seg').nth(2).textContent())!.includes('Ayat baharu.'), 'dropped only when asked to');
  await v.go('/items/' + I.interview + '?tab=translation'); await p.locator('main form select').selectOption('en'); await v.button('Translate', 'Terjemah').click(); await p.locator('.seg.two').first().getByRole('button', { name: v.t('Correct this translation', 'Betulkan terjemahan ini') }).click();
  await line.fill('Other words.'); await line.press('Escape'); await ask.waitFor(); await keep(); need(await line.inputValue() === 'Other words.', 'the same for a translation'); await line.press('Escape'); await away(); await gone(p, '.line-edit');
}, {});
const sending = flow('a device is not handed over while it sends a file', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); const id = await readBack(v); const hand = v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi');
  // A file on its way would be cut off by it.
  await v.go('/add?workspace=' + W.case); await p.locator('input[type=file][accept]').setInputFiles({ name: 'big.wav', mimeType: 'audio/wav', buffer: bytes(3_000_000) }); await p.locator('input[value=internal]').check(); await control('set', { partDelay: 1200 }); await v.button('Send', 'Hantar').click(); await p.locator('.upload.sending').waitFor();
  await v.go('/statements/' + id); await hand.click(); await text(p, v.t('A file is still being sent', 'Fail masih sedang dihantar')).waitFor(); await v.check('still sending'); await v.shot(tag + 'hand-sending', false); need(await p.locator('.pad canvas').count() === 0, 'the officer still has the device');
  await control('set', { partDelay: 0 }); await until(async () => { await hand.click({ timeout: 1000 }).catch(() => {}); return await p.locator('.pad canvas').count() > 0; }, 'once it is sent, the device can be handed over', 20_000);
}, { as: 'badrul' });
const nothing = flow('nothing of the page of the officer stays when the device is handed over', async (v) => {
  const p = v.page; v.allowed.push(NET); const id = await readBack(v); const hand = v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi'); await v.go('/statements/' + id); await hand.waitFor();
  const marks = (x: Page) => x.evaluate(() => { (window as unknown as { officer?: number }).officer = 1; }), left = (x: Page) => x.evaluate(() => (window as unknown as { officer?: number }).officer ?? document.querySelectorAll('.shell, .covered').length);
  const other = await v.context.newPage(); v.watch(other); await other.goto(BASE + '/items/' + I.interview); await other.locator('.seg').first().waitFor(); await marks(other); await marks(p);
  await hand.click(); await p.locator('.pad canvas').waitFor(); need(await left(p) === 0, 'the page was loaded anew');
  await other.locator('.pad canvas').waitFor({ timeout: 15_000 }); need(await left(other) === 0, 'in the other tab as well'); await other.close(); await v.button('Give it back to the officer', 'Kembalikan kepada pegawai').click(); await takeBack(v); await hand.waitFor(); need(new URL(p.url()).pathname === '/statements/' + id, 'the officer is back where they were');
}, { as: 'badrul' });
const lastFour = flow('a key without its last characters', async (v) => {
  await control('set', { ai: { configured: true, source: 'environment', last4: null, tier: 'paid', enabled: true, webhooks_enabled: true, webhook_hosts: [] } });
  await v.go('/settings'); await v.field('Google key', 'Kunci Google').waitFor(); const s = (await v.page.locator('main').textContent())!; need(!/ends in|berakhir dengan/.test(s) && /In use, |Digunakan, /.test(s), 'nothing is said about its end');
}, { as: 'admin', widths: [1440] });

const which = flow('25: which of two readings is right', async (v, tag) => {
  const p = v.page, wide = tag.includes('1440'); v.allowed.push(NET); /* What lies half under the bar at the top is not in reach at that moment. */ const see = async (name: string) => { await p.evaluate(() => window.scrollTo(0, 0)); await v.check(name); };
  const box = p.getByTestId('reading'), marks = () => p.locator('.w.mark').allTextContents().then((x) => x.join(' ')), press = async (key: string, en: string, ms: string) => { if (wide) await p.keyboard.press(key); else await v.button(en, ms).click(); };
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); if (wide) await p.keyboard.press('n'); else await p.locator('.flag-btn').click(); await box.waitFor();
  need(await marks() === 'four hundred', 'both words are one place: ' + await marks()); const said = await box.textContent(); need(/four hundred/.test(said!) && /five hundred/.test(said!) && said!.includes(v.t('The second model heard', 'Model kedua mendengar')), 'both readings, and where the other one comes from');
  need((await box.locator('b').allTextContents()).join() === 'four,five', 'only the words that differ stand out'); need(!/five/.test((await p.locator('.seg-text').allTextContents()).join(' ')), 'the other reading is not in the text'); need(await box.evaluate((e) => e.contains(document.activeElement)), 'the focus is there');
  await until(async () => (await p.locator('.play').getAttribute('aria-label')) === v.t('Pause', 'Jeda'), 'the moment is played'); await until(async () => (await p.locator('.play').getAttribute('aria-label')) === v.t('Play', 'Main'), 'and only that moment', 15_000); await v.shot(tag + 'reading', false); await see('two readings');
  // A key that is held down settles nothing.
  if (wide) { await p.evaluate(() => window.dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyU', key: 'u', repeat: true, bubbles: true }))).catch(() => null); need(await marks() === 'four hundred', 'nothing happened'); }
  await press('u', 'Use this instead', 'Guna bacaan lain'); await until(async () => await marks() === 'Kavitha', 'the next one opens by itself'); need(/five hundred and twenty/.test((await p.locator('.seg-text').allTextContents()).join(' ')), 'the other reading was taken'); need((await p.locator('.flag-btn .tnum').textContent()) === '(1)', 'both words are settled');
  await press('y', 'Keep', 'Kekalkan'); await gone(p, '[data-testid=reading]'); await until(async () => await p.locator('.seg .w.d').count() === 0, 'nothing is left to check'); need(await p.evaluate(() => document.activeElement?.id) === 'next-step', 'the focus is on what comes next');
  const kavitha = p.locator('.seg').filter({ hasText: 'Kavitha' }).first(); await kavitha.getByRole('button', { name: v.t('Where did this come from?', 'Dari mana datangnya ini?') }).click(); await p.locator('.trace .noted').filter({ hasText: /Kavita(?!h)/ }).waitFor(); await v.shot(tag + 'reading-history', false); await see('all settled, with the history');
  // Several places in one passage: keeping one leaves the others, and one reading has nothing there.
  const t = 'We paid him RM 8,000.00 in cash very quickly', w = t.split(' ').map((x, k) => ({ t: x, s: k * 200, e: k * 200 + 150, ...({ 2: { d: true, alt: '', alt_from: 'second_model' }, 3: { d: true, alt: 'RM 3,000.00', alt_from: 'text_layer' }, 4: { d: true, alt_span: true }, 6: { d: true }, 7: { alt: 'most', alt_from: 'something_new' } } as Record<number, object>)[k] }));
  await control('words', { id: I.interview, at: 0, text: t, words: w, flags: ['disagreement', 'second_request', 'strange_flag'] }); await p.reload(); const first = p.locator('.seg').first(); await first.filter({ hasText: 'strange_flag' }).waitFor(); need(/first pass|Pusingan pertama/.test((await first.textContent())!), 'the second pass is told'); await see('a reading without a dispute');
  await first.locator('.w', { hasText: 'him' }).press('Enter'); await box.filter({ hasText: v.t('nothing at this place', 'tiada apa-apa di sini') }).waitFor(); await see('nothing there'); await p.keyboard.press('Tab'); await p.keyboard.press('Tab'); await p.keyboard.press('Tab'); await p.keyboard.press('Enter'); await until(async () => await marks() === 'RM 8,000.00', 'kept with the keyboard, and on to the next'); need(await first.locator('.w.d').count() === 3, 'the others are still to check');
  await v.button('Use this instead', 'Guna bacaan lain').click(); await until(async () => await marks() === 'cash', 'then the word without another reading'); need(/him RM 3,000\.00 in cash/.test((await first.locator('.seg-text').textContent())!), 'the amount'); need(await v.button('Use this instead', 'Guna bacaan lain').count() === 0, 'there is nothing else to use'); await see('no other reading'); await v.shot(tag + 'reading-none', false); await v.button('Keep', 'Kekalkan').click(); await gone(p, '[data-testid=reading]');
  await first.locator('.w.r').click(); await box.filter({ hasText: v.t('Another source says', 'Sumber lain') }).waitFor(); need(await v.button('Keep', 'Kekalkan').count() === 0, 'nothing is in dispute'); await p.keyboard.press('Escape'); await gone(p, '[data-testid=reading]');
  // A document has nothing to hear, and a deletion comes back with the word beside it.
  await control('words', { id: I.doc, at: 1, text: 'He was paid quickly', words: 'He was paid quickly'.split(' ').map((x, k) => ({ t: x, s: null, e: null, ...(k === 3 ? { d: true, alt: 'RM3,000 quickly', alt_from: 'tracked_change' } : {}) })), flags: ['disagreement'] });
  await v.go('/items/' + I.doc); await v.button('Go to the next word', 'Pergi ke perkataan seterusnya').click(); await box.waitFor(); need((await box.locator('b').allTextContents()).map((x) => x.trim()).join() === 'RM3,000', 'only what was deleted stands out'); need(await v.button('Hear it again', 'Dengar semula').count() === 0, 'nothing to hear'); await see('a tracked change'); await v.shot(tag + 'reading-document', false); await v.button('Use this instead', 'Guna bacaan lain').click(); await text(p, 'He was paid RM3,000 quickly').waitFor();
  // Words that one source alone has are one decision, and so is a long deletion that comes in pieces.
  const only = async (flag: string, about: RegExp) => { await control('words', { id: I.doc, at: 1, text: 'Paid in cash', words: ['Paid', 'in', 'cash'].map((x) => ({ t: x, s: null, e: null, d: true })), flags: ['disagreement', flag] }); await p.reload(); await v.button('Go to the next word', 'Pergi ke perkataan seterusnya').click(); await box.filter({ hasText: about }).waitFor(); };
  await only('second_model_only', /Only the second model|Hanya model kedua/); await v.button('Keep', 'Kekalkan').click(); await gone(p, '[data-testid=reading]'); need(await p.locator('.seg .w.d').count() === 0, 'all of it is kept at once');
  await only('text_layer_only', /Only the text stored|Hanya teks yang disimpan/); await see('words of one source'); await v.shot(tag + 'reading-only', false); await v.button('Take these words out', 'Keluarkan perkataan ini').click(); await p.getByText(/The words were taken out|Perkataan telah dikeluarkan/).waitFor();
  await control('words', { id: I.doc, at: 1, text: '[…] […]', words: ['He was paid', 'in cash.'].map((alt) => ({ t: '[…]', s: null, e: null, d: true, alt, alt_from: 'tracked_change' })), flags: ['disagreement'] });
  await p.reload(); await v.button('Go to the next word', 'Pergi ke perkataan seterusnya').click(); await box.filter({ hasText: 'He was paid in cash.' }).waitFor(); await see('a long deletion'); await v.shot(tag + 'reading-deleted', false); await v.button('Put it back', 'Masukkan semula').click(); await p.locator('.seg-text', { hasText: 'He was paid in cash.' }).waitFor();
  // Certified text can be looked at, not changed.
  await control('words', { id: I.certified, at: 0, text: 'Kept as it is', words: ['Kept', 'as', 'it', 'is'].map((x, k) => ({ t: x, s: k * 200, e: k * 200 + 150, ...(k === 1 ? { d: true, alt: 'like', alt_from: 'second_model' } : {}) })), flags: ['disagreement'] });
  await v.go('/items/' + I.certified); await p.locator('.seg .w.d').first().click(); await box.waitFor(); need(await box.locator('.reading-actions .btn').count() === 1, 'only hearing is left');
}, { as: 'badrul', widths: [360, 1440] });

const glassEnds = flow('emergency access leaves nothing behind when it ends', async (v) => {
  const p = v.page, item = '/items/' + I.interview; v.allowed.push(NET); const strip = p.locator('.strip');
  const open = (ms: number) => control('set', { breakGlass: [{ id: 'g' + ms, department_id: D.enforcement, department_name: 'Enforcement', user: { id: U.admin, name: 'Admin' }, reason: 'The case officer is in hospital.', started_at: new Date().toISOString(), expires_at: new Date(Date.now() + ms).toISOString(), ended_at: null }] });
  const empty = async (what: string) => { await until(async () => new URL(p.url()).pathname === '/emergency' && await p.locator('h1').count() > 0, what, 15_000); need(await p.locator('.seg').count() === 0 && await strip.count() === 0, 'no content is left'); need(await p.evaluate(() => (window as unknown as { old?: number }).old) === undefined, 'the page was loaded anew'); await v.check(what); };
  const read = async () => { await p.goto(BASE + item); await p.locator('.seg').first().waitFor(); await p.evaluate(() => { (window as unknown as { old?: number }).old = 1; }); };
  await open(600_000); await read(); await strip.getByRole('button').click(); await empty('ended by hand');
  await p.goBack(); await p.locator('h1').first().waitFor(); need(await p.locator('.seg').count() === 0, 'going back shows nothing');
  await open(6000); await read(); await empty('ended by the clock');
}, { as: 'admin', widths: [360, 1440] });

const who = flow('who may certify is named, also while words are still marked', async (v) => {
  const p = v.page, line = p.getByTestId('certifiers'), step = p.locator('#next-step'), item = '/items/' + I.interview; await v.go(item); await p.locator('.seg').first().waitFor();
  const g = (await api(v, 'GET', '/items/' + I.interview + '/segments')).data as { items: { id: string; revision: number; text: string }[] };
  await api(v, 'PATCH', '/segments/' + g.items[0]!.id, { text: 'Corrected by an admin.', expected_revision: g.items[0]!.revision }); await p.reload();
  // Words are marked, the admin worked on the text, and there is nobody else.
  await step.filter({ hasText: v.t('someone else must certify it afterwards', 'orang lain perlu mengesahkannya selepas itu') }).waitFor(); await line.filter({ hasText: v.t('Nobody else may do that now', 'Tiada orang lain dibenarkan melakukannya sekarang') }).waitFor();
  // A server that does not say it itself: the page works it out from who has access.
  await control('set', { oldServer: true }); await p.reload(); await line.filter({ hasText: v.t('Nobody else is an admin of this case', 'Tiada orang lain menjadi pentadbir kes ini') }).waitFor(); await control('set', { oldServer: false }); await p.reload(); await p.locator('.seg').first().waitFor(); need(await v.button('Certify', 'Sahkan').count() === 0, 'no button that would be refused'); await v.check('nobody else');
  await api(v, 'POST', '/grants', { user_id: U.chong, scope: 'workspace', scope_id: W.case, role: 'admin' }); await p.reload(); await line.filter({ hasText: 'Chong Mei Ling' }).waitFor(); need(!/Aisyah|Badrul/.test((await line.textContent())!), 'only who can do it is named: ' + await line.textContent()); await v.shot('flow-' + v.look.width + '-' + v.look.lang + '-certifiers', false);
}, { widths: [360, 1440] });

/** The server does what it was asked, and its answer never arrives. */
const unanswered = flow('a save whose answer is lost is not blamed on somebody else', async (v) => {
  const p = v.page; v.allowed.push(NET);
  const tpl = (await api(v, 'GET', '/templates')).data.items as { id: string }[];
  const s = (await api(v, 'POST', '/items/' + I.interview + '/statements', { template_id: tpl[0]!.id, language: 'en', ai_draft: false })).data as { id: string };
  const blamed = async () => { need(await p.getByText(/Someone else|Orang lain|The statement changed|Pernyataan telah berubah/).count() === 0, 'nobody else is named'); };
  let lose = 0, blind = false, puts = 0;
  await p.route('**/api/v1/statements/' + s.id, async (r) => {
    if (r.request().method() === 'PUT') { puts++; if (lose > 0) { lose--; await r.fetch(); await r.abort('connectionreset'); return; } blind = false; }
    else if (blind) { await r.abort('connectionreset'); return; }
    await r.continue();
  });
  await v.go('/statements/' + s.id); const f = p.locator('.sheet-fields input'); await f.first().waitFor();
  // The page hears of its own save by the stream, or by asking again.
  lose = 1; await f.nth(0).fill('Tan Wei Kiat'); await v.button('Save', 'Simpan').click(); await v.button('Saved', 'Disimpan').waitFor({ timeout: 20_000 }); await blamed();
  // It hears nothing, more is typed, and the next save is refused because of the first.
  lose = 1; blind = true; puts = 0; await f.nth(1).fill('850101-14-5555'); await v.button('Save', 'Simpan').click(); await until(async () => puts === 1, 'the first save'); await f.nth(2).fill('Accountant');
  await v.button('Saved', 'Disimpan').waitFor({ timeout: 25_000 }); await blamed(); need(puts >= 3, 'refused once, then saved: ' + puts);
  const now = (await api(v, 'GET', '/statements/' + s.id)).data as { header: Record<string, string> }; need(Object.values(now.header).join() === 'Tan Wei Kiat,850101-14-5555,Accountant', 'everything is with the server: ' + JSON.stringify(now.header));
  // Another person's save is still told.
  await p.unroute('**/api/v1/statements/' + s.id); await f.nth(2).fill('Clerk'); const x = (await api(v, 'GET', '/statements/' + s.id)).data as { version: number; header: object; blocks: object[] };
  await api(v, 'PUT', '/statements/' + s.id, { expected_version: x.version, seen_segments: {}, header: { ...x.header, field_3: 'Director' }, blocks: x.blocks }); await v.button('Save', 'Simpan').click(); await p.getByText(/Someone else saved|Orang lain telah menyimpan/).first().waitFor();
  await v.button('Load their version', 'Muatkan versi mereka').click(); await v.button('Saved', 'Disimpan').waitFor(); need(await f.nth(2).inputValue() === 'Director', 'their version is there');
  // The same for a passage of the transcript.
  // What was typed is kept beside their version, so leaving it is asked.
  let asked = 0; p.once('dialog', (d) => { asked++; void d.accept(); }); await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); need(asked === 1, 'leaving the kept text is asked'); let once = true;
  await p.route('**/api/v1/segments/*', async (r) => { if (once && r.request().method() === 'PATCH') { once = false; await r.fetch(); await r.abort('connectionreset'); return; } await r.continue(); });
  await p.locator('.seg').first().getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click(); await p.locator('.seg-area').fill('Said again, slowly.'); await v.button('Save passage', 'Simpan petikan').click();
  await gone(p, '.seg-area'); await p.locator('.seg-text', { hasText: 'Said again, slowly.' }).waitFor(); await blamed();
}, { as: 'badrul', widths: [1440] });

export const AUDIT: Flow[] = [who, unanswered, glassEnds, which, twoTabs, typed, idle, marked, pinned, handed, stay, lines, writing, once, account, levels, webhook, quiet, mail, seen, leaving, small, chains, left, actors, outside, silent, drop, sending, nothing, lastFour];

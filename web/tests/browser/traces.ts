import { D, I, U } from '../../mock/data.ts';
import { api, NET } from './audit.ts';
import { control, need, Visit } from './lib.ts';
import { make, voice } from './speakers.ts';
import { flow, gone, type Flow } from './steps.ts';

// What leaves a trace (section 31 of the contract): marks that go, speakers that are named, and what nobody may overlook before a lock.

const trail = flow('T1: a mark that goes and a speaker that is named stay on record, and naming has its price', async (v, tag) => {
  const p = v.page; await voice(4); await voice(6); const id = await make(v, 'in_review'); await v.go('/statements/' + id); await p.getByTestId('speaker-unknown').nth(1).waitFor(); need(await p.getByTestId('mark-trail').count() === 0, 'nothing has happened yet');
  await p.locator('.blocks > li').nth(1).getByRole('button', { name: /Remove|Delete|Buang|Padam/ }).click(); const save = v.button('Save', 'Simpan'); if (await save.count()) await save.click(); const list = p.getByTestId('mark-trail').locator('li');
  await list.filter({ hasText: v.t('was taken out', 'telah dibuang') }).filter({ hasText: v.t('No other part has these words.', 'Tiada bahagian lain mengandungi kata-kata ini.') }).filter({ hasText: 'Badrul Hisham' }).waitFor(); await v.check('a mark that went');
  // An admin who has not worked on it is told before she names the speaker, and it is so afterwards.
  const boss = await new Visit(v.look).open(), q = boss.page; await boss.signIn('aisyah'); await boss.go('/items/' + I.interview); const row = q.locator('.seg'), open = async (n: number) => { await row.nth(n).getByRole('button', { name: boss.t('Edit this passage', 'Sunting petikan ini') }).click(); await q.locator('.seg-area').waitFor(); };
  await open(3); await boss.settle(); need(await q.getByTestId('naming-costs').count() === 0, 'not where the speaker is known'); await boss.button('Cancel', 'Batal').click(); await gone(q, '.seg-area');
  await open(6); await q.getByTestId('naming-costs').filter({ hasText: boss.t('you count as having worked on it and cannot lock it', 'anda dikira telah mengerjakannya dan tidak boleh menguncinya') }).waitFor(); await boss.check('what naming costs'); await boss.shot(tag + 'naming-costs', false);
  await q.locator('.seg.editing select').selectOption({ index: 1 }); await boss.button('Save passage', 'Simpan petikan').click(); await gone(q, '.seg-area'); const s = (await api(boss, 'GET', '/statements/' + id)).data as { worked_on_by_me: boolean; speaker_named: unknown[] }; need(s.worked_on_by_me && s.speaker_named.length === 1, 'the server says so as well'); v.problems.push(...boss.problems); await boss.close();
  await v.go('/statements/' + id); await list.filter({ hasText: v.t('The speaker was named', 'Penutur telah dinamakan') }).filter({ hasText: 'Aisyah' }).waitFor(); await list.last().scrollIntoViewIfNeeded(); await v.check('the trail'); await v.shot(tag + 'mark-trail', false);
}, { as: 'badrul' });

const moved = flow('T6: words that went into another part keep their mark, and the page says where they are', async (v) => {
  const p = v.page; await voice(4); const id = await make(v, 'in_review'), s = (await api(v, 'GET', '/statements/' + id)).data as { version: number; header: object; blocks: { id: string; type: string; question: string; answer: string; segment_ids: string[]; origin: string }[] };
  const [one, two, three] = s.blocks as [typeof s.blocks[0], typeof s.blocks[0], typeof s.blocks[0]]; const segs = (await api(v, 'GET', '/items/' + I.interview + '/segments')).data.items as { id: string; revision: number }[], r = await api(v, 'PUT', '/statements/' + id, { expected_version: s.version, seen_segments: Object.fromEntries(segs.map((g) => [g.id, g.revision])), header: s.header, blocks: [{ ...one, question: one.question + ' ' + two.question, answer: one.answer + ' ' + two.answer }, three] }); need(!r.code, 'saved: ' + r.code);
  await v.go('/statements/' + id); await p.getByTestId('mark-trail').locator('li').filter({ hasText: v.t('The words are now in: Part 1.', 'Kata-kata ini kini berada dalam: Bahagian 1.') }).waitFor(); await p.getByTestId('speaker-unknown').first().waitFor(); await v.check('a mark that moved');
}, { as: 'badrul', widths: [1440, 360] });

const before = flow('T2: whoever locks has seen the dropped interpreter, what was sent back and what else is open', async (v, tag) => {
  const p = v.page; const id = await make(v, 'in_review'), path = '/statements/' + id, version = async () => (await api(v, 'GET', path)).data.version as number;
  const read = async (method: string) => { const r = await api(v, 'POST', path + '/readback', { expected_version: await version(), confirmed: true, language: 'en', method, interpreter_name: method === 'interpreter' ? 'Lim Ah Hock' : null, corrections: [] }); need(!r.code, method + ': ' + r.code); };
  await read('interpreter'); const old = await version(); await api(v, 'POST', path + '/return', { code: 'text_wrong', expected_version: old, expected_signatures: 0 }); await api(v, 'POST', path + '/submit', { expected_version: await version() }); await read('officer_read'); await make(v, 'in_review');
  await v.go(path); const list = p.getByTestId('before'); await list.filter({ hasText: v.t('Version ' + old + ' was read back through an interpreter', 'Versi ' + old + ' dibacakan melalui jurubahasa') }).filter({ hasText: v.t('sent back', 'telah dikembalikan') }).filter({ hasText: v.t('is not locked', 'belum dikunci') }).waitFor(); need(await list.locator('a').count() === 1, 'with the way to the other one'); if (v.look.width < 600) need(await list.locator('a').evaluate((e) => e.getClientRects()[0]!.height) >= 44, 'large enough for a finger, also when it is one line'); await v.check('before signing'); await v.shot(tag + 'before-signing', false);
  await control('sign-all', { id }); const boss = await new Visit(v.look).open(), q = boss.page; await boss.signIn('aisyah'); await boss.go(path); await boss.button('Lock the statement', 'Kunci pernyataan').click(); const d = q.locator('dialog[open]'), lock = d.getByRole('button', { name: boss.t('Lock for good', 'Kunci selamanya') });
  await d.getByTestId('before').locator('li').nth(2).waitFor(); need(await lock.isDisabled(), 'not before it was seen'); await boss.check('before the lock'); await boss.shot(tag + 'before-lock', false); await d.locator('input[type=checkbox]').check(); await lock.click(); await q.locator('.sheet-paper.sealed').waitFor(); need(await q.getByTestId('before').count() === 0, 'afterwards there is nothing left to do'); v.problems.push(...boss.problems); await boss.close();
}, { as: 'badrul' });

const address = flow('T3: an address that nobody has confirmed is shown, and gets no access', async (v, tag) => {
  const p = v.page; v.allowed.push(NET); await control('unverified', { user: U.chong }); await v.go('/people'); await p.getByText(v.t('Address not confirmed', 'Alamat belum disahkan')).first().waitFor(); await v.check('people'); await v.shot(tag + 'address', false);
  await v.context.clearCookies(); await p.goto(p.url()); await v.signIn('aisyah'); await v.go('/people?access=' + D.enforcement); await p.locator('td').filter({ hasText: 'chong@example.test' }).getByText(v.t('Address not confirmed', 'Alamat belum disahkan')).waitFor(); await v.field('Give access to (email)', 'Beri akses kepada (e-mel)').fill('chong@example.test'); await v.button('Give access', 'Beri akses').click(); await p.getByRole('alert').filter({ hasText: v.t('Nobody has shown yet that the e-mail address of this account is theirs', 'Belum ada bukti bahawa alamat e-mel akaun ini milik mereka') }).waitFor(); await v.check('no access yet');
}, { as: 'admin' });

const differs = flow('T4: records that differ from the log, a report that came before, a length that is not right', async (v, tag) => {
  const p = v.page, box = p.getByTestId('warnings');
  await control('set', { packDiffers: 'The warnings about the source are not the ones that the audit log names: media_damaged. The removed speaker marks of the statement 11111111-1111-4111-8111-111111111111 are not the ones that the audit log names.' });
  await v.go('/items/' + I.interview + '?tab=evidence'); await v.button('Make the evidence pack', 'Buat pakej bukti').click(); await p.getByTestId('pack-result').filter({ hasText: v.t('Damaged sound', 'Bunyi rosak') }).filter({ hasText: v.t('The removed speaker marks', 'Tanda penutur yang dibuang') }).waitFor({ timeout: 15_000 }); await v.check('a pack that contradicts'); await v.shot(tag + 'pack-differs', false);
  await control('warn', { id: I.interview, code: 'earlier_interruption_reported', serious: true, params: { earlier: 1, missing: 2, missing_ms: 5000, ended_by_itself: true, report_given: false } }); await control('warn', { id: I.interview, code: 'recording_length_differs', serious: true, params: { reported_ms: 600_000, measured_ms: 723_000, pauses_known: true } });
  await v.go('/items/' + I.interview); await p.reload(); await box.filter({ hasText: v.t('An earlier upload of this recording came with a report of an interruption', 'Muat naik terdahulu bagi rakaman ini disertai laporan gangguan') }).filter({ hasText: v.t('it lasts 12 min 3 s, and by the report it should last 10 min 0 s', 'tempohnya 12 min 3 s, sedangkan mengikut laporan ia sepatutnya 10 min 0 s') }).waitFor(); await v.check('warnings of the server'); await v.shot(tag + 'server-warnings', false);
}, { as: 'badrul' });

const restored = flow('T5: a restored installation says so until somebody has answered for it', async (v, tag) => {
  const p = v.page; await control('set', { alerts: [{ id: 'al9', kind: 'restored', severity: 'warning', message: 'Echoes was restored from a backup at 2026-12-25T18:00:00Z. What was done after that backup is not here any more. Acknowledge this if you know about it, and call your security team if you do not.', department_id: null, raised_at: new Date().toISOString(), resolved_at: null, acknowledged_at: null, acknowledged_by: null, note: null, can_acknowledge: true }] });
  await v.go('/monitoring'); await p.reload(); const alert = p.locator('.alert').filter({ hasText: v.t('restored from a backup of 26 Dec 2026, 2:00 am', 'dipulihkan daripada sandaran pada 26 Dis 2026') }); await alert.waitFor(); await v.check('restored'); await v.shot(tag + 'restored', false);
  await v.button('I know about this', 'Saya mengetahui perkara ini').click(); await p.locator('dialog[open] textarea').fill('Planned test of the backup.'); await p.locator('dialog[open] button[type=submit]').click(); await gone(p, 'dialog[open]'); await p.locator('details.again').getByText('Planned test of the backup.').waitFor({ state: 'attached' }); need(await v.button('I know about this', 'Saya mengetahui perkara ini').count() === 0, 'somebody has answered for it');
}, { as: 'admin' });

export const TRACES: Flow[] = [trail, moved, before, address, differs, restored];

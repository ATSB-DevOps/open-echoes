import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { W } from '../../mock/data.ts';
import { api, NET } from './audit.ts';
import { BASE, control, need, until, Visit } from './lib.ts';
import { flow, gone, state, type Flow } from './steps.ts';

// Section 40 of the contract: many files at once, followed on one page, and carried on after an interruption.

type Counts = Record<'missing' | 'received' | 'working' | 'ready' | 'failed' | 'stopped' | 'disposed', number>;
type B = { id: string; name: string; files: number; counts: Counts; urgent: boolean; stopped_at: string | null };
const batches = async (v: Visit) => (await api(v, 'GET', '/batches')).data.items as B[];
/** A folder as an officer has it: two folders in it, and names that come twice. */
function folder(n: number, bad: readonly number[] = []) {
  const at = mkdtempSync(join(tmpdir(), 'echoes-batch-')), root = join(at, 'Search of 3 March'); mkdirSync(join(root, 'invoices'), { recursive: true }); mkdirSync(join(root, 'letters'));
  for (let i = 1; i <= n; i++) writeFileSync(join(root, i % 2 ? 'invoices' : 'letters', (bad.includes(i) ? 'locked ' : 'scan ') + String(i).padStart(3, '0') + '.txt'), 'File ' + i);
  return { at, root, drop: () => rmSync(at, { recursive: true, force: true }) };
}
const add = async (v: Visit, root: string) => { const p = v.page; await v.go('/add?workspace=' + W.case); await p.locator('input[webkitdirectory]').setInputFiles(root); await p.locator('input[value=internal]').check(); };
const send = (v: Visit) => v.button('Send', 'Hantar').click();
const opened = async (v: Visit) => { await v.page.waitForURL(/\/batches\/[^/]+$/); await v.page.getByTestId('files').waitFor(); };
const posts = (v: Visit, end: RegExp) => { const all: string[] = []; v.page.on('request', (r) => { const u = new URL(r.url()).pathname; if (r.method() === 'POST' && end.test(u)) all.push(u); }); return all; };

const many = flow('Batch: 500 files are sent as one, and the three that failed are found and tried again', async (v, tag) => {
  const p = v.page, f = folder(500, [77, 240, 411]), arrived = p.locator('.upload'); await control('set', { batchBad: 'locked', workMs: 300 }); const before = (await state()).parts.length;
  try {
    await add(v, f.root); await p.locator('.picked').getByText(v.t('and 495 more', 'dan 495 lagi')).waitFor(); need(await v.field('Name of this batch', 'Nama kelompok ini').inputValue() === 'Search of 3 March', 'the name of the folder'); await v.check('500 chosen'); await v.shot(tag + 'batch-chosen');
    await send(v); await opened(v); await arrived.first().waitFor(); await v.check('on the way'); await v.shot(tag + 'batch-sending', false);
    await arrived.getByText(v.t('500 files have arrived.', '500 fail telah sampai.')).waitFor({ timeout: 120_000 });
    const failed = p.getByTestId('failed'); await until(async () => await failed.locator('li').count() === 3, 'three failed are listed', 15_000); need((await failed.innerText()).includes('locked 077') && (await failed.innerText()).includes(v.t('password', 'kata laluan')), 'which ones, and why');
    need(await failed.evaluate((e) => e.getBoundingClientRect().top + scrollY) < 1500, 'without looking for them'); await v.check('three failed'); await v.shot(tag + 'batch-failed', false);
    await p.getByRole('button', { name: v.t('Failed 3', 'Gagal 3'), exact: true }).click(); await until(async () => await p.getByTestId('files').locator('li').count() === 3, 'the list can be narrowed'); await p.getByRole('button', { name: v.t('All 500', 'Semua 500'), exact: true }).click();
    await v.button('Show all', 'Papar semua').click(); await until(async () => await p.getByTestId('files').locator('li').count() === 500, 'all of them');
    await control('set', { batchBad: '' }); await v.button('Try all of them again', 'Cuba semula semuanya').click(); await p.getByTestId('told').getByText(v.t('3 files were changed.', '3 fail diubah.')).waitFor(); await failed.waitFor({ state: 'detached', timeout: 15_000 });
    await until(async () => (await batches(v))[0]!.counts.ready === 500, 'all are read', 15_000); const n = (await state()).parts.length - before; need(n === 500, 'each was sent once: ' + n);
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440, 360] });

const back = flow('Batch: after a closed browser the same files sent again bring only what is missing', async (v, tag) => {
  const p = v.page, f = folder(30), tries = posts(v, /\/files\/[^/]+\/upload$/); v.allowed.push(NET); p.on('dialog', (d) => void d.accept());
  try {
    await control('set', { partDelay: 250 }); await add(v, f.root); await send(v); await opened(v); await until(async () => (await batches(v))[0]!.counts.missing < 24, 'some have arrived'); await p.goto('about:blank');
    await control('set', { partDelay: 0 }); await p.waitForTimeout(600); await p.goto(BASE + '/'); await v.link('Open the batch', 'Buka kelompok').waitFor(); const missing = (await batches(v))[0]!.counts.missing; need(missing > 0 && missing < 30, 'interrupted: ' + missing); await v.check('it is said on the first page'); await v.link('Open the batch', 'Buka kelompok').click();
    const box = p.getByTestId('choose'); await box.waitFor(); await v.check('what is missing'); await v.shot(tag + 'batch-missing', false); tries.length = 0;
    // Somebody who does not open the batch, but adds the files anew, is told as well.
    await add(v, f.root); await p.getByTestId('known').waitFor(); await v.check('known on the page to add'); await v.shot(tag + 'batch-known', false); await v.go('/batches/' + (await batches(v))[0]!.id);
    await box.locator('input[webkitdirectory]').setInputFiles(f.root); await p.getByTestId('told').waitFor(); await until(async () => (await batches(v))[0]!.counts.missing === 0, 'all have arrived', 20_000); await gone(p, '[data-testid=choose]');
    need(tries.length === missing && (await batches(v)).length === 1 && (await batches(v))[0]!.counts.failed === 0, 'only what was missing: ' + tries.length + ' of ' + missing);
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440, 360] });

const line = flow('Batch: a lost line and a lost answer make no second batch and lose no file', async (v) => {
  const p = v.page, f = folder(12); v.allowed.push(NET);
  try {
    let lose = true; await p.route('**/api/v1/batches', async (r) => { if (!lose || r.request().method() !== 'POST') return r.fallback(); await r.fetch(); return r.abort('connectionreset'); });
    await add(v, f.root); await send(v); await p.locator('main form .notice.danger').waitFor(); lose = false; need((await batches(v)).length === 1, 'it was made, only the answer is missing'); await control('set', { partDelay: 400 }); await send(v); await opened(v); need((await batches(v)).length === 1, 'one batch');
    await v.context.setOffline(true); await p.locator('.upload.waiting').waitFor({ timeout: 15_000 }); await v.context.setOffline(false); await control('set', { partDelay: 0 });
    await p.locator('.upload').getByText(v.t('12 files have arrived.', '12 fail telah sampai.')).waitFor({ timeout: 30_000 }); need((await batches(v))[0]!.counts.missing === 0, 'nothing is missing');
    // It is closed while it is sent only after a question.
    await control('set', { partDelay: 3000 }); await add(v, f.root); await v.field('Name of this batch', 'Nama kelompok ini').fill('Another'); await send(v); await opened(v); await p.locator('.upload.sending').waitFor();
    await v.button('Sign out', 'Log keluar').first().click(); await p.locator('dialog[open]').getByText(v.t('A file is still being sent', 'Fail masih sedang dihantar')).waitFor();
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440] });

const steer = flow('Batch: stop and carry on, urgent, waiting for the limit, the list as a file, and the items of one batch', async (v, tag) => {
  const p = v.page, f = folder(14); await control('set', { batchHold: true });
  try {
    await add(v, f.root); await send(v); await opened(v); await p.locator('.upload').getByText(v.t('14 files have arrived.', '14 fail telah sampai.')).waitFor(); await v.button('Hide', 'Sembunyi').click();
    const [b] = await batches(v), path = '/batches/' + b!.id; await v.button('Stop what has not begun', 'Hentikan yang belum bermula').click(); await p.getByTestId('told').waitFor(); need((await batches(v))[0]!.counts.stopped === 14, 'stopped'); await v.check('stopped');
    await v.button('Carry on with the stopped files', 'Teruskan fail yang dihentikan').click(); await v.button('Stop what has not begun', 'Hentikan yang belum bermula').waitFor(); need((await batches(v))[0]!.counts.received === 14, 'they wait again');
    await v.button('Urgent: before other batches', 'Segera: sebelum kelompok lain').click(); await v.button('No longer urgent', 'Tidak lagi segera').waitFor(); need((await batches(v))[0]!.urgent, 'urgent');
    await control('set', { batchWaits: { reason: 'cost_cap', until: '2027-01-02T16:00:00.000Z' } }); await v.go('/workspaces'); await p.reload(); await v.go(path); await p.getByTestId('waits').waitFor(); await v.check('it waits'); await v.shot(tag + 'batch-waits', false);
    const [file] = await Promise.all([p.waitForEvent('download'), v.link('List as CSV', 'Senarai CSV').click()]); need(readFileSync(await file.path()).toString().split('\r\n').length === 15, 'every file is in it');
    await v.link('Show its items', 'Papar itemnya').click(); await p.getByTestId('of-batch').waitFor(); await until(async () => await p.locator('.items li').count() === 14, 'only those of the batch'); await v.check('narrowed'); await v.button('Show all items', 'Papar semua item').click(); await p.getByTestId('batches').getByText('Search of 3 March').waitFor(); await until(async () => await p.locator('.items li').count() > 15, 'all again'); await v.check('the case'); await v.shot(tag + 'batch-case', false);
    await control('batch-go'); await until(async () => (await batches(v))[0]!.counts.ready === 14, 'read', 20_000);
    // Who only works here may stop, but not go before others; who only reads sees it.
    const o = await new Visit(v.look).open(); await o.signIn('badrul'); await o.go(path); await o.page.getByTestId('files').waitFor(); need(await o.button('Urgent: before other batches', 'Segera: sebelum kelompok lain').count() === 0, 'not for an operator'); await o.close();
  } finally { f.drop(); }
}, { as: 'aisyah', widths: [1440, 360] });

const limits = flow('Batch: what cannot be sent is said before, and a refusal names the file', async (v, tag) => {
  const p = v.page, f = folder(12), at = (n: string) => join(f.root, n); writeFileSync(at('tool.exe'), 'x'); writeFileSync(at('nothing.txt'), ''); v.allowed.push(/413/);
  try {
    await add(v, f.root); const left = p.getByTestId('left-out'); await left.locator('summary').click(); need((await left.innerText()).includes('tool.exe') && (await left.innerText()).includes('nothing.txt'), 'both, with the reason'); await v.check('left out'); await v.shot(tag + 'batch-left', false);
    writeFileSync(at('large.txt'), 'x'.repeat(5000)); await control('set', { batchMost: 4000 }); await p.locator('input[webkitdirectory]').setInputFiles(f.root); await send(v); await p.locator('.field-error').filter({ hasText: 'large.txt' }).waitFor(); need((await batches(v)).length === 0, 'nothing was begun');
    // A few files are sent one by one, as before.
    await p.locator('input[type=file][accept]').setInputFiles([at('invoices/scan 001.txt'), at('letters/scan 002.txt')]); need(await v.field('Name of this batch', 'Nama kelompok ini').count() === 0, 'no batch'); await send(v); await p.locator('.upload.done').nth(1).waitFor({ timeout: 15_000 }); need((await batches(v)).length === 0, 'still none');
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440, 360] });
const oldest = flow('F-4: the oldest interrupted batch is found among many others', async (v, tag) => {
  const p = v.page, f = folder(12), make = (name: string, files: object[]) => api(v, 'POST', '/batches', { workspace_id: W.case, name, files });
  try {
    await make('The oldest', Array.from({ length: 12 }, (_, k) => ({ filename: 'scan ' + String(k + 1).padStart(3, '0') + '.txt', size: ('File ' + (k + 1)).length, classification: 'internal' })));
    for (let i = 1; i <= 55; i++) await make('Other ' + i, [{ filename: 'other ' + i + '.txt', size: 9, classification: 'internal' }]);
    await v.go('/workspaces'); await v.go('/'); await v.button('Show all batches that were interrupted', 'Papar semua kelompok yang terganggu').click(); await p.getByText('The oldest', { exact: true }).waitFor(); await v.check('all interrupted batches');
    await add(v, f.root); const known = p.getByTestId('known'); await known.waitFor({ timeout: 20_000 }); need((await known.innerText()).includes('The oldest'), 'the one that these files belong to'); await v.shot(tag + 'batch-oldest', false);
    await v.button('Send only what is missing', 'Hantar yang belum sampai sahaja').click(); await opened(v); await until(async () => { const { data } = await api(v, 'GET', p.url().replace(/^.*(?=\/batches\/)/, '')); return (data as B).name === 'The oldest' && (data as B).counts.missing === 0; }, 'they went into the old one', 20_000);
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440, 360] });

const damaged = flow('F-5: a damaged file behind a hundred other failures can be chosen again', async (v) => {
  const p = v.page, f = folder(130, Array.from({ length: 110 }, (_, k) => k + 1)); await control('set', { batchBad: 'locked', batchDamage: 'scan 120', workMs: 100 });
  try {
    await add(v, f.root); await send(v); await opened(v); await until(async () => { const n = (await batches(v))[0]!.counts; return n.failed === 111 && n.ready === 19; }, 'one damaged, 110 locked', 60_000);
    const box = p.getByTestId('choose'); await box.getByText(v.t('1 file has to be sent again', '1 fail perlu dihantar semula')).waitFor(); await control('set', { batchDamage: '' }); const tries = posts(v, /\/files\/[^/]+\/upload$/);
    await box.locator('input[webkitdirectory]').setInputFiles(f.root); await until(async () => (await batches(v))[0]!.counts.ready === 20, 'it has arrived', 20_000); await gone(p, '[data-testid=choose]'); need(tries.length === 1, 'and only that one: ' + tries.length);
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440] });

const stopped = flow('F-6: a stopped batch in which only a damaged file is left can carry on', async (v, tag) => {
  const p = v.page, f = folder(12); await control('set', { batchDamage: 'scan 012', workMs: 100 });
  try {
    await add(v, f.root); await send(v); await opened(v); await until(async () => { const n = (await batches(v))[0]!.counts; return n.failed === 1 && n.ready === 11; }, 'one damaged', 20_000); await control('set', { batchDamage: '' });
    const id = (await batches(v))[0]!.id; await api(v, 'POST', '/batches/' + id + '/stop'); await v.go('/workspaces'); await v.go('/batches/' + id);
    await p.getByTestId('held').waitFor(); need(await p.getByTestId('choose').count() === 0, 'nothing is offered that would be refused'); await v.check('stopped with one to send'); await v.shot(tag + 'batch-held', false);
    await v.button('Carry on with this batch', 'Teruskan kelompok ini').click(); await p.getByTestId('told').getByText(v.t('The batch carries on.', 'Kelompok ini diteruskan.')).waitFor(); await p.getByTestId('choose').locator('input[webkitdirectory]').setInputFiles(f.root);
    await until(async () => (await batches(v))[0]!.counts.ready === 12, 'it has arrived', 20_000);
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440, 360] });

const twoTabs = flow('F-1: two tabs with the same batch: one sends, the other watches and takes over', async (v, tag) => {
  const p = v.page, f = folder(30), files = Array.from({ length: 30 }, (_, k) => ({ filename: 'scan ' + String(k + 1).padStart(3, '0') + '.txt', size: ('File ' + (k + 1)).length, classification: 'internal' })); v.allowed.push(NET); const before = (await state()).parts.length;
  const counts = async () => (await batches(v))[0]!.counts, watches = v.t('Another tab on this device is sending this batch.', 'Tab lain pada peranti ini sedang menghantar kelompok ini.');
  try {
    await control('set', { partDelay: 1500 }); const { data } = await api(v, 'POST', '/batches', { workspace_id: W.case, name: 'Two tabs', files }); const path = '/batches/' + (data as B).id; await v.go(path); await p.getByTestId('choose').waitFor();
    const b = await v.context.newPage(); v.watch(b); b.on('dialog', (d) => void d.accept()); await b.goto(BASE + path); await b.bringToFront(); await b.getByTestId('choose').waitFor();
    await b.getByTestId('choose').locator('input[webkitdirectory]').setInputFiles(f.root); await b.locator('.upload.sending').waitFor();
    // A tab that only looks is told so, and is not asked for the files. One that got them already waits.
    await p.getByTestId('elsewhere').waitFor(); need(await p.getByTestId('choose').count() === 0, 'it does not ask for the files'); await v.check('sent by another tab');
    const c = await v.context.newPage(); v.watch(c); await c.goto(BASE + path); await c.getByTestId('elsewhere').waitFor(); await c.close();
    await p.evaluate(() => { const q = navigator.locks.query.bind(navigator.locks); navigator.locks.query = async () => ({ held: [], pending: (await q()).pending ?? [] }); }); await p.bringToFront(); await p.getByTestId('choose').waitFor(); await p.getByTestId('choose').locator('input[webkitdirectory]').setInputFiles(f.root);
    await p.locator('.upload.elsewhere').getByText(watches).waitFor(); await v.check('it waits'); await v.shot(tag + 'batch-two-tabs', false); need((await counts()).missing > 0, 'the first is still sending'); await b.close({ runBeforeUnload: false }); await control('set', { partDelay: 100 });
    await p.locator('.upload.sending').waitFor(); await until(async () => (await counts()).missing === 0, 'the other has sent the rest', 40_000); need((await counts()).failed === 0, 'nothing failed');
    const n = (await state()).parts.length - before; need(n >= 30 && n <= 33, 'nothing was sent twice, except what was on its way when the tab closed: ' + n);
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440, 360] });

const quicker = flow('F-1: another device that sends the same file: it counts as sent, and another version is not thrown out', async (v) => {
  const p = v.page, f = folder(11), sums: string[] = []; v.allowed.push(/404/);
  try {
    // The answers of the server to a part when somebody else was quicker with it, and when somebody sends another version.
    let n = 0; await p.route('**/api/v1/uploads/*/parts/0', async (r) => { n++; sums.push(r.request().url()); if (n === 1) { await r.fetch(); return r.fallback(); } if (n === 2) return r.fulfill({ status: 404, contentType: 'application/json', body: JSON.stringify({ error: { code: 'not_found', message: 'Not found.' } }) }); return r.fallback(); });
    await add(v, f.root); await send(v); await opened(v); const up = p.locator('.upload'); await up.getByText(v.t('10 files have arrived.', '10 fail telah sampai.')).waitFor({ timeout: 20_000 }); await up.getByText(v.t('Another version of this file is being sent from elsewhere', 'Versi lain bagi fail ini sedang dihantar dari tempat lain')).waitFor();
    await p.waitForTimeout(1500); need(sums.length === 11, 'it does not begin again by itself: ' + sums.length); need((await batches(v))[0]!.counts.missing === 1, 'and the others went on');
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440] });
const full = flow('Batch: when the unfinished uploads of the department take up their space, the page says so', async (v, tag) => {
  const p = v.page, f = folder(12), up = p.locator('.upload'), why = v.t('The unfinished uploads of your department take up all the space they may have.', 'Muat naik jabatan anda yang belum selesai telah menggunakan semua ruang yang dibenarkan.'); v.allowed.push(/409/); await control('set', { batchFull: true });
  try {
    await add(v, f.root); await send(v); await opened(v); await up.getByText(why).waitFor(); await v.check('no space for more uploads'); await v.shot(tag + 'batch-full', false);
    // It is tried again every few seconds. The reason stays, and nothing promises that it goes on by itself.
    for (let i = 0; i < 40; i++) { const said = await up.innerText(); need(said.includes(why) && !said.includes(v.t('by itself', 'bersambung sendiri')), 'the reason stays: ' + said); await p.waitForTimeout(200); }
    await control('set', { batchFull: false }); await up.getByText(v.t('12 files have arrived.', '12 fail telah sampai.')).waitFor({ timeout: 20_000 }); need((await batches(v))[0]!.counts.missing === 0, 'all have arrived');
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440, 360] });
/** What the folder holds, as a list for the server. */
const listed = (n: number, classification = 'internal') => Array.from({ length: n }, (_, k) => ({ filename: 'scan ' + String(k + 1).padStart(3, '0') + '.txt', size: ('File ' + (k + 1)).length, classification, reference: 'Search of 3 March/' + (k % 2 ? 'letters' : 'invoices') + '/scan ' + String(k + 1).padStart(3, '0') + '.txt' }));
const places = flow('F-9: files chosen again go only to the case that is chosen, and the page says where before it sends', async (v, tag) => {
  const p = v.page, f = folder(12), known = p.getByTestId('known'), of = async (id: string) => (await api(v, 'GET', '/batches/' + id)).data as B;
  const make = async (workspace_id: string, name: string, classification: string) => ((await api(v, 'POST', '/batches', { workspace_id, name, files: listed(12, classification) })).data as B).id;
  try {
    const { data } = await api(v, 'GET', '/workspaces'), names = Object.fromEntries((data.items as { id: string; name: string }[]).map((w) => [w.id, w.name])), east = await make(W.case, 'Scans', 'confidential'), west = await make(W.project, 'Scans', 'internal');
    // The newer list is that of the other case, and has the same names and sizes.
    await v.go('/add'); await p.locator('main select').first().selectOption(''); await p.locator('input[webkitdirectory]').setInputFiles(f.root); await p.locator('input[value=internal]').check(); await p.locator('.picked').waitFor(); await p.waitForTimeout(1500); need(await known.count() === 0, 'nothing is offered without a case');
    await p.locator('main select').first().selectOption(W.case); await known.waitFor(); const said = await known.innerText(); need(await known.locator('.notice').count() === 1 && said.includes(names[W.case]!) && !said.includes(names[W.project]!) && said.includes(v.t('Confidential', 'Sulit')), 'the case and the classification are named: ' + said);
    const other = known.getByText(v.t('This is not the classification that you have chosen above.', 'Ini bukan pengelasan yang anda pilih di atas.')); await other.waitFor(); await v.check('where they go'); await v.shot(tag + 'batch-where', false); await p.locator('input[value=confidential]').check(); await other.waitFor({ state: 'detached' });
    await p.locator('main select').first().selectOption(W.project); await known.getByText(names[W.project]!).waitFor(); need(!(await known.innerText()).includes(names[W.case]!), 'and now only the other'); await p.locator('main select').first().selectOption(W.case); await known.getByText(names[W.case]!).waitFor();
    await v.button('Send only what is missing', 'Hantar yang belum sampai sahaja').click(); await opened(v); await until(async () => (await of(east)).counts.missing === 0, 'they went to the case that was chosen', 20_000); need((await of(west)).counts.missing === 12, 'and none to the other');
    // Two of one case: the person says which. The first page and the page of the batch name the place as well.
    const older = await make(W.case, 'Morning', 'internal'), newer = await make(W.case, 'Evening', 'internal'); await v.go('/workspaces'); await add(v, f.root); await known.locator('.notice').nth(1).waitFor(); await v.check('two that fit'); await v.shot(tag + 'batch-which', false);
    await known.locator('.notice').filter({ hasText: 'Morning' }).getByRole('button').click(); await opened(v); await until(async () => (await of(older)).counts.missing === 0, 'the one that was chosen', 20_000); need((await of(newer)).counts.missing === 12, 'and not the newest');
    await v.go('/'); await p.locator('.notice').filter({ hasText: 'Evening' }).getByText(names[W.case]!).waitFor(); await v.go('/batches/' + west); const box = p.getByTestId('choose'); await box.locator('input[webkitdirectory]').waitFor({ state: 'attached' }); need((await box.innerText()).includes(names[W.project]!) && (await box.innerText()).includes(v.t('Internal', 'Dalaman')), 'before anything is chosen'); await v.check('where the missing ones go'); await v.shot(tag + 'batch-where-page', false);
  } finally { f.drop(); }
}, { as: 'aisyah', widths: [1440, 360] });

const begun = flow('F-13: files that are refused for space do not keep back one that has its space already', async (v) => {
  const p = v.page, f = folder(12), tries = posts(v, /\/files\/[^/]+\/upload$/); v.allowed.push(/409/);
  try {
    const { data } = await api(v, 'POST', '/batches', { workspace_id: W.case, name: 'Begun', files: listed(12) }), path = '/batches/' + (data as B).id, last = ((await api(v, 'GET', path + '/files?limit=1000')).data.items as { id: string }[])[11]!.id;
    const missing = async () => ((await api(v, 'GET', path)).data as B).counts.missing;
    await api(v, 'POST', path + '/files/' + last + '/upload', { sha256: createHash('sha256').update('File 12').digest('hex') }); await control('set', { batchFull: true }); tries.length = 0;
    await v.go(path); await p.getByTestId('choose').locator('input[webkitdirectory]').setInputFiles(f.root); await until(async () => await missing() === 11, 'the last one has its space and is sent', 5000);
    // Once round, again because one has arrived, and then it waits.
    await p.locator('.upload.waiting').waitFor(); const n = tries.length; need(n >= 12 && n <= 26, 'each is tried once in a round: ' + n); await p.waitForTimeout(3000); need(tries.length === n, 'and it waits when nothing moves');
    await control('set', { batchFull: false }); await until(async () => await missing() === 0, 'all have arrived', 20_000); need(new Set(tries).size === 12, 'every one was tried');
  } finally { f.drop(); }
}, { as: 'badrul', widths: [1440, 360] });
export const BATCHES: Flow[] = [places, begun, full, many, back, line, steer, limits, oldest, damaged, stopped, twoTabs, quicker];

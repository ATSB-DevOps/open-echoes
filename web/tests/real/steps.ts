import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { chromium, type Browser } from 'playwright-core';
import { need, started, until, type Look } from '../browser/lib.ts';
import { SoundLength } from '../../src/lib/sound.ts';
import { drawOn, gone, INK, lit, now, readChange, takeBack, text } from '../browser/steps.ts';
import { CAST, CODE, mailed, mailOf, mails, PASSWORD, stackOf, type Person, type Who } from './people.ts';
import { form, letters, put, tones } from './things.ts';

const secondsIn = (x: string) => { const [, m, s] = /(\d+):(\d\d)/.exec(x)!; return Number(m) * 60 + Number(s); };
/** What one step leaves for the next: only identifiers. */
export interface Known { /** Set when this run works beside what others left on the stack. */ tag?: string; second?: string; workspace?: string; recording?: string; interview?: string; letter?: string; scan?: string; form?: string; statement?: string; pack?: string }
export interface Stage { browser: Browser; shots: string; root: string; folder: string; known: Known; found: string[]; notes: string[]; at: (who: Who, look?: Partial<Look>) => Promise<Person> }
export interface Step { name: string; about: string; run: (s: Stage) => Promise<void> }

const CASE = 'Syarikat Seri Bayu';
let DEPARTMENT = 'Enforcement';
export const setDepartment = (name: string) => { DEPARTMENT = name; };
const idOf = (p: Person) => new URL(p.page.url()).pathname.split('/')[2]!;
/** Opens a page as someone who types its address. */
const visit = async (p: Person, path: string) => {
  p.lost = []; await p.page.goto(p.base + path); await p.settle();
  // The browser gave up the script itself: the page is empty and somebody would load it again. It is printed, never hidden.
  for (let i = 0; i < 3 && p.lost.length && await p.page.locator('.not-started').count() > 0; i++) { console.log('     loaded again, the network of this machine changed under it: ' + path + ' without ' + p.lost.join(', ')); p.lost = []; await p.page.waitForTimeout(1000); await p.page.goto(p.base + path); await p.settle(); }
};
/** Notes a mark in the page, to prove later that it was never loaded again. */
const mark = (p: Person) => p.page.evaluate(() => { (window as unknown as { still: boolean }).still = true; });
const still = async (p: Person, what: string) => need(await p.page.evaluate(() => (window as unknown as { still?: boolean }).still === true), 'the page was loaded again: ' + what);

const setup: Step = { name: 'setup', about: 'the first start, by someone who only looks after the system', run: async (s) => {
  const v = await s.at('farid'), p = v.page;
  await visit(v, '/'); await p.getByRole('heading', { name: 'Set up Echoes' }).waitFor(); await v.check('setup');
  await v.field('Setup code', '').fill(readFileSync(s.root + 'secrets-test/setup_token', 'utf8').trim());
  await v.field('Organisation', '').fill('Example Commission'); await v.field('Your name', '').fill(CAST.farid); await v.field('Your email', '').fill(mailOf('farid'));
  await v.field('New password', '').fill(PASSWORD); await v.field('Same password again', '').fill(PASSWORD);
  await v.field('First department', '').fill(DEPARTMENT); await p.locator('input[value=no]').check();
  await v.withCode(() => v.button('Create administrator', '').click());
  await v.home(); await v.check('first home'); await v.shot('real-01-home');
  await visit(v, '/workspaces'); need(await v.button('New case or project', '').count() === 0, 'who runs the system opens no cases');
} };

/** An account that others use as well may have had all the codes it gets in an hour. That is no fault of the app: the run waits and says so. */
const patiently = async (v: Person) => {
  const code = v.page.locator('input[name=code]'); let refused = false; v.page.on('response', (r) => { if (r.status() === 429 && r.url().endsWith('/auth/login')) refused = true; }); v.expected.push(/^429 POST \/auth\/login/);
  for (const end = Date.now() + 65 * 60_000; ;) {
    const since = (await mails()).length; refused = false; await v.page.locator('input[type=email]').fill(mailOf(v.who)); await v.page.locator('input[type=password]').fill(PASSWORD); await v.page.locator('button[type=submit]').click(); await until(async () => refused || await code.count() > 0, 'an answer to the sign-in', 15_000);
    if (!refused) { await code.fill(await mailed(v.who, CODE, since)); break; }
    need(Date.now() < end, mailOf(v.who) + ' has had too many codes for more than an hour'); console.log('     ' + mailOf(v.who) + ' has had too many codes in this hour, waiting five minutes'); await v.page.waitForTimeout(300_000); await v.page.reload(); await v.page.locator('input[type=email]').waitFor();
  }
  v.expected.splice(0);
};
const signOutHere = async (v: Person) => { await v.go('/account'); await v.page.locator('main').getByRole('button', { name: 'Sign out', exact: true }).first().click(); await v.page.locator('input[type=email]').waitFor(); };

const join: Step = { name: 'join', about: 'an installation that is in use gets a department and an administrator of its own', run: async (s) => {
  const v = await s.at('root'), p = v.page; await visit(v, '/'); await p.locator('input[type=email]').waitFor(); await patiently(v); await v.home();
  await v.go('/departments'); await v.button('Add a department', '').first().click(); await v.dialog().getByLabel('Name', { exact: true }).fill(DEPARTMENT); await v.dialog().getByRole('button', { name: 'Add', exact: true }).click(); await gone(p, 'dialog[open]'); await p.locator('summary').filter({ hasText: DEPARTMENT }).waitFor(); await v.check('departments');
  await v.go('/people'); const since = (await mails()).length; await v.button('Invite someone', '').click(); await v.dialog().getByLabel('Full name').fill(CAST.farid); await v.dialog().getByLabel('Work email').fill(mailOf('farid')); await v.dialog().getByRole('button', { name: 'Invite', exact: true }).click(); await v.dialog().getByText('The invitation was sent to').waitFor(); await v.dialog().getByRole('button', { name: 'Close' }).last().click(); await gone(p, 'dialog[open]');
  await v.field('Access to', '').selectOption('platform'); await v.field('Give access to (email)', '').fill(mailOf('farid')); await p.locator('form.form-row').getByLabel('Role').selectOption('admin'); await v.button('Give access', '').click(); await p.getByRole('cell', { name: mailOf('farid'), exact: true }).first().waitFor();
  const w = await s.at('farid'), token = await mailed('farid', /\/invite#([A-Za-z0-9_\-=.]+)/, since); await visit(w, '/invite#' + token); const pair = w.page.locator('input[type=password]'); await pair.nth(0).fill(PASSWORD); await pair.nth(1).fill(PASSWORD); await w.withCode(() => w.page.locator('button[type=submit]').click()); await w.home(); await w.check('first home');
  await visit(w, '/workspaces'); need(await w.button('New case or project', '').count() === 0, 'who runs the system opens no cases');
  await signOutHere(v);
} };

const people: Step = { name: 'people', about: 'invitations by mail, and access given by the department itself', run: async (s) => {
  const v = await s.at('farid'), p = v.page;
  await visit(v, '/people');
  const since = (await mails()).length;
  for (const who of ['aisyah', 'badrul', 'chong'] as const) {
    await v.button('Invite someone', '').click(); const d = v.dialog();
    await d.getByLabel('Full name').fill(CAST[who]); await d.getByLabel('Work email').fill(mailOf(who));
    if (who === 'aisyah') { await d.getByLabel('Give access to').selectOption({ label: DEPARTMENT }); await d.getByText('They become the first admin').waitFor(); }
    if (who === 'badrul') await v.check('invite');
    await d.getByRole('button', { name: 'Invite', exact: true }).click();
    await v.dialog().getByText('The invitation was sent to').waitFor(); await v.dialog().getByRole('button', { name: 'Close' }).last().click();
    await p.locator('dialog[open]').waitFor({ state: 'detached' });
  }
  await v.check('people'); await v.shot('real-02-people');
  for (const who of ['aisyah', 'badrul', 'chong'] as const) {
    const w = await s.at(who, who === 'chong' ? { width: 768, theme: 'dark' } : {}), token = await mailed(who, /\/invite#([A-Za-z0-9_\-=.]+)/, since);
    await visit(w, '/invite#' + token); await w.check('invitation'); const pair = w.page.locator('input[type=password]');
    await pair.nth(0).fill(PASSWORD); await pair.nth(1).fill(PASSWORD);
    await w.withCode(() => w.page.locator('button[type=submit]').click()); await w.home();
    need(!w.page.url().includes(token), 'the invitation does not stay in the address');
  }
  const a = await s.at('aisyah'); await a.go('/people');
  for (const [who, role] of [['badrul', 'operator'], ['chong', 'admin']] as const) {
    await a.field('Give access to (email)', '').fill(mailOf(who)); await a.page.locator('form.form-row').getByLabel('Role').selectOption(role); await a.button('Give access', '').click();
    // Beside the address stands the button that takes the offer back, which names it too.
    await a.page.getByRole('cell', { name: mailOf(who), exact: true }).waitFor(); await a.button('Take back ' + mailOf(who), '').waitFor();
  }
  await a.check('access'); await a.shot('real-03-access');
  // Whether there is an account is not told to the department, so the access begins when the person signs in the next time.
  for (const [who, role] of [['badrul', 'operator'], ['chong', 'admin']] as const) {
    const w = await s.at(who, who === 'chong' ? { width: 768, theme: 'dark' } : {}), mine = async () => ((await fetchFrom(w, 'GET', '/me')).data.grants as { scope: string; role: string }[]).filter((g) => g.scope === 'department').map((g) => g.role).join(); need(await mine() === '', 'an offer is not access yet');
    await signOutHere(w); await w.signInHere(); await w.home(); need(await mine() === role, who + ' has the offered role after signing in: ' + await mine());
  }
  await a.page.reload(); await a.settle(); for (const who of ['badrul', 'chong'] as const) await a.page.getByRole('cell', { name: CAST[who] }).first().waitFor(); need(await a.page.getByRole('button', { name: /^Take back/ }).count() === 0, 'no offer is left');
} };

const openCase: Step = { name: 'case', about: 'the officer opens a case', run: async (s) => {
  const v = await s.at('badrul'), p = v.page;
  await visit(v, '/workspaces'); await v.button('New case or project', '').first().click(); await v.check('new case');
  await v.dialog().getByLabel('Name', { exact: true }).fill(CASE); await v.dialog().getByLabel('Reference number (optional)').fill('EC/2024/017'); await v.button('Create', '').click();
  await p.locator('h1').filter({ hasText: CASE }).waitFor(); s.known.workspace = idOf(v); await v.check('empty case');
} };

/** Waits on the page of the case until everything there can be checked, without loading it again. */
const ready = async (v: Person, titles: string[], ms = 240_000) => {
  let moved = 0; const seen = new Set<string>();
  await until(async () => {
    const rows = await v.page.locator('.ledger.items li').allInnerTexts(), mine = rows.filter((r) => titles.some((t) => r.includes(t)));
    for (const r of await v.page.locator('.item-progress').allInnerTexts()) if (!seen.has(r)) { seen.add(r); moved++; }
    if (mine.some((r) => /Failed|did not work/i.test(r))) throw new Error('an item failed: ' + mine.join(' | '));
    return titles.every((t) => mine.some((r) => r.includes(t))) && mine.every((r) => /Needs review/.test(r));
  }, 'ready to be checked: ' + titles.join(', '), ms);
  return moved;
};

const recording: Step = { name: 'recording', about: 'recording with the microphone, offline for a part, then sent and heard', run: async (s) => {
  const v = await s.at('badrul'), p = v.page;
  await visit(v, '/add?how=record&workspace=' + s.known.workspace); await mark(v);
  await v.button('Start recording', '').click(); await p.locator('.rec-dot').waitFor(); await v.check('recording');
  const saved = async (n: number) => until(async () => { const [m, x] = (await p.locator('.rec-time').textContent() ?? '0:00').split(':'); return Number(m) * 60 + Number(x) >= n; }, n + ' seconds are kept on the device', 60_000);
  await saved(5);
  await v.line(true); await p.locator('.strip.offline').waitFor(); await saved(12); await v.check('recording offline'); await v.shot('real-04-offline', false);
  await v.line(false); await v.button('Try now', '').click({ timeout: 1500 }).catch(() => {}); await p.locator('.strip.offline').waitFor({ state: 'detached', timeout: 40_000 });
  // A pause is no sound that is missing: it is counted by itself.
  await saved(20); await v.button('Pause', '').click(); await v.button('Carry on', '').waitFor(); await v.check('paused'); await p.waitForTimeout(4000); await v.button('Carry on', '').click(); await saved(24);
  await v.button('Stop and save', '').click(); await text(p, 'Recording kept on this device').waitFor();
  await v.field('Title', '').fill('Interview at the counter'); await p.locator('input[value=internal]').check();
  await v.button('Send', '').click(); await p.locator('.upload.done a').first().waitFor({ timeout: 60_000 });
  const moved = await ready(v, ['Interview at the counter']); s.notes.push('states of progress seen without a reload: ' + moved);
  await still(v, 'while the recording was worked on');
  await p.getByRole('link', { name: 'Interview at the counter' }).first().click(); await p.locator('.seg').first().waitFor(); s.known.recording = idOf(v);
  s.notes.push('heard: ' + (await p.locator('.seg').allInnerTexts()).join(' / ').replace(/\s+/g, ' ').slice(0, 200));
  await v.check('transcript'); await v.shot('real-05-recording');
  const made = (await fetchFrom(v, 'GET', '/items/' + s.known.recording)).data as { duration_ms: number; capture: { started_at: string; ended_at: string; ended_by: string; missing_ms: number; paused_ms: number | null } | null; warnings: { id: string; code: string }[] }, paused = made.capture?.paused_ms ?? 0;
  need(paused >= 3900 && paused < 12_000, 'the pause of about four seconds is on record: ' + JSON.stringify(made.capture)); need(made.capture!.ended_by === 'person' && !made.warnings.some((w) => w.code === 'recording_length_differs'), 'and is no difference in length: ' + JSON.stringify([made.capture, made.warnings]));
  // The microphone of a browser under test loses sound when the machine is busy. Then the report has to say so, and only then: the packets in the file tell.
  const b64 = await p.evaluate(async (id) => { const a = new Uint8Array(await (await fetch('/api/v1/items/' + id + '/original', { headers: { 'X-Echoes': '1' } })).arrayBuffer()); let x = ''; for (const b of a) x += String.fromCharCode(b); return btoa(x); }, s.known.recording), there = new SoundLength(); there.add(new Uint8Array(Buffer.from(b64, 'base64')), 0);
  const gone_ms = Date.parse(made.capture!.ended_at) - Date.parse(made.capture!.started_at) - paused - there.ms, told_ms = made.capture!.missing_ms; s.notes.push('sound in the file: ' + there.ms + ' ms, lost: ' + gone_ms + ' ms, reported as missing: ' + told_ms + ' ms');
  need(told_ms <= Math.max(0, gone_ms) + 300 && gone_ms - told_ms < 2500, 'what the device calls missing is missing, and not much more');
  const said = made.warnings.find((w) => w.code === 'recording_interrupted'); need(!!said === told_ms > 0, 'a warning when something is missing');
  if (said) need((await fetchFrom(v, 'POST', '/items/' + s.known.recording + '/warnings/' + said.id + '/acknowledge', { note: 'The test machine was busy.' })).status < 300, 'it is acknowledged'); s.notes.push('paused for ' + paused + ' ms, ' + made.duration_ms + ' ms of sound');
  await visit(v, '/items/' + s.known.recording + '?tab=details'); await p.getByTestId('device-report').filter({ hasText: /Paused by a person\s*\d+(\.\d+)? s in all/ }).waitFor(); await v.check('the pause'); await p.getByTestId('device-report').scrollIntoViewIfNeeded(); await v.shot('real-05-paused', false);
} };

interface Recs { recs: MediaRecorder[] }
/** The microphone goes away in the middle of an interview, as when its cable is pulled. */
const stopped: Step = { name: 'stopped', about: 'a recording that ends by itself is announced until somebody has seen it, and what was kept is sent', run: async (s) => {
  const v = await s.at('badrul'), p = v.page, alarm = p.getByTestId('alarm-stopped'); await own(v);
  await p.addInitScript(() => { const w = window as unknown as Recs; w.recs = []; const Real = window.MediaRecorder; window.MediaRecorder = class extends Real { constructor(a: MediaStream, o?: MediaRecorderOptions) { super(a, o); w.recs.push(this); } }; });
  await visit(v, '/add?how=record&workspace=' + s.known.workspace); await v.button('Start recording', '').click(); await p.locator('.rec-dot').waitFor(); await until(async () => secondsIn((await p.locator('.rec-time').textContent())!) >= 9, 'some seconds are kept', 40_000); need(await p.locator('.alarm').count() === 0, 'nothing is wrong so far');
  const turn = (what: 'mute' | 'unmute') => p.evaluate((w) => { (window as unknown as Recs).recs.at(-1)!.stream.getAudioTracks()[0]!.dispatchEvent(new Event(w)); }, what); await turn('mute'); await p.getByTestId('alarm-muted').waitFor(); await p.waitForTimeout(1500); await turn('unmute'); await gone(p, '[data-testid=alarm-muted]');
  await v.go('/workspaces'); await p.evaluate(() => { const k = (window as unknown as Recs).recs.at(-1)!.stream.getAudioTracks()[0]!; k.stop(); k.dispatchEvent(new Event('ended')); });
  await alarm.filter({ hasText: 'stopped by itself at' }).filter({ hasText: 'unplugged' }).waitFor(); const kept = secondsIn((await alarm.textContent())!.split('phone call.')[1]!); await v.check('stopped by itself'); await v.shot('real-05-stopped', false);
  await p.reload(); await alarm.waitFor(); await visit(v, '/'); await alarm.waitFor(); await v.link('Send it', '').first().click(); await text(p, 'This recording stopped by itself').waitFor(); need(await p.locator('form .notice.good').count() === 0, 'it is not shown as a success'); await v.check('what was kept');
  await alarm.getByRole('button', { name: 'I have seen it' }).click(); await gone(p, '[data-testid=alarm-stopped]');
  const space = p.locator('form select[required]'); if (await space.count() && !await space.first().inputValue()) await space.first().selectOption(s.known.workspace!);
  await v.field('Title', '').fill('Interview that broke off'); await p.locator('input[value=internal]').check(); await v.button('Send', '').click(); await p.locator('.upload.done a').first().waitFor({ timeout: 60_000 }); const id = /items\/([0-9a-f-]+)/.exec((await p.locator('.upload.done a').first().getAttribute('href'))!)![1]!;
  const read = () => fetchFrom(v, 'GET', '/items/' + id); await until(async () => ['needs_review', 'failed'].includes((await read()).data.status as string), 'the server has read it', 120_000); const item = (await read()).data as { status: string; duration_ms: number; capture: { reported_by: string; ended_by: string; reason: string | null; missing: { reason: string }[]; paused_ms: number | null } | null; warnings: { code: string; serious: boolean; params: { ended_by_itself?: boolean } }[] }; need(item.status === 'needs_review', 'it was read'); need(Math.abs(item.duration_ms / 1000 - kept) < 1.6, 'the page said ' + kept + ' s, the server has ' + item.duration_ms + ' ms'); s.notes.push('the page said ' + kept + ' s were kept, the server has ' + (item.duration_ms / 1000).toFixed(1) + ' s');
  // The device's own word goes with it: the muted stretch, and that nobody stopped it.
  need(item.capture?.reported_by === 'device' && item.capture.ended_by === 'itself' && item.capture.reason === 'microphone_lost' && item.capture.missing.some((m) => m.reason === 'microphone_muted'), 'the server has what the device knows: ' + JSON.stringify(item.capture)); need(item.capture.paused_ms === 0 && !item.warnings.some((w) => w.code === 'recording_length_differs'), 'it was never paused, and the length fits the report: ' + JSON.stringify(item)); need(item.warnings.some((w) => w.code === 'recording_interrupted' && w.serious && w.params.ended_by_itself === true), 'and warns: ' + JSON.stringify(item.warnings));
  await visit(v, '/items/' + id + '?tab=details'); await p.getByTestId('warnings').filter({ hasText: 'The recording device reported' }).waitFor(); await p.getByTestId('device-report').filter({ hasText: 'The microphone was off for' }).waitFor(); await v.check('what the device reported'); await v.shot('real-05-device-report', false);
  await p.reload(); await v.settle(); need(await alarm.count() === 0, 'it was seen, so it does not come back');
} };
/** Asks the server as the page would, for what the page has no button for. */
const fetchFrom = (v: Person, method: string, path: string, body?: object) => v.page.evaluate(async ([m, x, b]) => { const r = await fetch('/api/v1' + x, { method: m, headers: { 'X-Echoes': '1', ...(b ? { 'Content-Type': 'application/json' } : {}) }, body: b ?? null }); const w = await r.text(); return { status: r.status, data: (w ? JSON.parse(w) : {}) as Record<string, unknown> & { error?: { code: string; blocks?: string[] } } }; }, [method, path, body ? JSON.stringify(body) : null] as const);

const files: Step = { name: 'files', about: 'an interview, a letter, its scan and a filled form are sent and read', run: async (s) => {
  const v = await s.at('badrul'), p = v.page, { typed, scan } = await letters(s.browser);
  const send = async (title: string, name: string, mimeType: string, buffer: Buffer, second = false) => {
    await v.go('/add?workspace=' + s.known.workspace); await p.locator('.drop input[type=file][accept]').setInputFiles({ name, mimeType, buffer });
    await v.field('Title', '').fill(title); await p.locator('input[value=internal]').check();
    if (second) { await p.getByText('More choices').click(); await p.getByLabel('Have a second model check the first').check(); await v.check('more choices'); }
    await v.button('Send', '').click(); await p.locator('h1').filter({ hasText: CASE }).waitFor();
  };
  await visit(v, '/'); await mark(v);
  await send('Interview with the accountant', 'interview.wav', 'audio/wav', tones(), true);
  await send('Letter of the company', 'letter.pdf', 'application/pdf', typed);
  await send('Scan of the letter', 'scan.pdf', 'application/pdf', scan);
  await send('Declaration', 'declaration.pdf', 'application/pdf', form());
  const moved = await ready(v, ['Interview with the accountant', 'Letter of the company', 'Scan of the letter', 'Declaration']); s.notes.push('states of progress seen without a reload: ' + moved);
  await still(v, 'while four files were worked on'); await v.check('case with items'); await v.shot('real-06-case');
  for (const [title, key, words] of [['Letter of the company', 'letter', /INV-0042/], ['Scan of the letter', 'scan', /read from a picture/i], ['Declaration', 'form', /Lim Wei Ming/], ['Interview with the accountant', 'interview', /invoice/]] as const) {
    await v.go('/workspaces/' + s.known.workspace); await p.getByRole('link', { name: title, exact: true }).first().click(); await p.locator('.seg').first().waitFor(); s.known[key] = idOf(v);
    const all = (await p.locator('.seg').allInnerTexts()).join('\n'); need(words.test(all), title + ' has the words that were in it: ' + all.slice(0, 300));
    const warned = await p.getByTestId('warnings').allInnerTexts(); if (warned.length) s.notes.push(title + ', warnings: ' + warned.join(' ').replace(/\s+/g, ' ').slice(0, 260));
    await v.check(title); await v.shot('real-07-' + key);
  }
  need(await p.locator('.speakers li').count() === 2, 'two people are heard in the interview'); need(await p.locator('.seg .w.d').count() > 0, 'words that the two models heard differently are marked');
} };

/** Opens an item, or one of its tabs, and waits until it can be read. */
/** Signs in again, or ends a handover, when an earlier run left it like that. */
/** When there is something to know before the lock, it takes a tick. */
const lockIt = async (p: Person) => { const seen = p.page.locator('dialog[open]').getByLabel('I have seen this'); if (await seen.count()) await seen.check(); await p.button('Lock for good', '').click(); };
const own = async (v: Person) => { await visit(v, '/'); const back = v.button('Give it back to the officer', ''); const out = v.page.locator('input[type=email]'); await back.or(v.page.locator('.give-back')).or(v.page.locator('nav')).or(out).first().waitFor(); if (await out.count()) { await v.signInHere(); await v.home(); } if (await back.count()) await back.click(); if (await v.page.locator('.give-back').count()) await takeBack(v, PASSWORD); };
const openItem = async (v: Person, id: string | undefined, tab = '') => { await visit(v, '/items/' + id + (tab ? '?tab=' + tab : '')); await v.page.locator(tab ? '.item-panel' : '.seg').first().waitFor(); };

/** Of the two readings of a place in dispute one is kept and, when there are enough, one is taken. At least one place stays open for the step that certifies. */
const reading: Step = { name: 'reading', about: 'what the second model heard, and which of the two shall stand', run: async (s) => {
  const v = await s.at('badrul'), p = v.page, box = p.getByTestId('reading'), id = s.known.interview; await openItem(v, id); await p.locator('h1').click();
  const answer = () => p.evaluate(async (x) => await (await fetch('/api/v1/items/' + x + '/segments', { headers: { 'X-Echoes': '1' } })).json() as { open_marks: number; items: { id: string; text: string; words: { t: string; d?: boolean; alt?: string; alt_from?: string; alt_span?: boolean }[] }[] }, id);
  const start = await answer(), places = start.items.flatMap((g) => g.words.filter((w) => w.d && !w.alt_span).map((w) => ({ passage: g.id, word: w.t, alt: w.alt, from: w.alt_from })));
  s.notes.push('places in dispute: ' + JSON.stringify(places.map((x) => [x.word, x.alt, x.from]))); need(places.length > 0, 'there is something to check'); need(places.some((x) => x.alt !== undefined), 'the server says what the other reading is'); need(places.every((x) => x.alt === undefined || x.from === 'second_model'), 'and where it comes from');
  await p.keyboard.press('n'); await box.waitFor(); const seen = (await box.textContent())!; const one = places[0]!; need(seen.includes(one.word) && (one.alt === undefined || seen.includes('The second model heard')), 'both readings are shown: ' + seen); need(!one.alt || seen.includes(one.alt), 'the other one word for word: ' + seen);
  await until(async () => await now(p) >= 0 && await v.button('Pause', '').count() > 0, 'the moment is played'); await v.button('Play', '').waitFor({ timeout: 20_000 }); await v.shot('real-08-reading', false); await p.evaluate(() => scrollTo(0, 0)); await v.check('two readings');
  if (places.length > 1) {
    await p.keyboard.press('y'); await until(async () => (await answer()).open_marks < start.open_marks, 'keeping the text settles it'); const kept = await answer(); need(kept.items.map((g) => g.text).join() === start.items.map((g) => g.text).join(), 'no word was changed'); need(kept.open_marks > 0, 'the other places stay open');
    const past = await p.evaluate(async (x) => await (await fetch('/api/v1/segments/' + x + '/lineage', { headers: { 'X-Echoes': '1' } })).json() as { revisions: { source: string; other_readings?: { alt: string | null }[] }[] }, one.passage); need((past.revisions[0]!.other_readings ?? []).some((r) => r.alt === (one.alt ?? null)), 'the history keeps what was heard'); await box.waitFor();
  }
  const rest = (await answer()).items.flatMap((g) => g.words.filter((w) => w.d && !w.alt_span).map((w) => ({ text: g.text, id: g.id, ...w })));
  if (rest.length) { need(rest[0]!.alt !== undefined, 'its other reading is there'); await p.keyboard.press('u'); await until(async () => (await answer()).items.find((g) => g.id === rest[0]!.id)!.text !== rest[0]!.text, 'the other reading was taken'); const after = (await answer()).items.find((g) => g.id === rest[0]!.id)!; need(!rest[0]!.alt || after.text.includes(rest[0]!.alt), 'word for word: ' + after.text); s.notes.push('taken: ' + rest[0]!.text + ' -> ' + after.text); }
  if (await box.count()) await box.press('Escape'); await v.check('after checking');
} };

const playback: Step = { name: 'playback', about: 'the spoken word is lit, a click on a word plays from it', run: async (s) => {
  const v = await s.at('badrul'), p = v.page; await openItem(v, s.known.interview);
  await v.button('Play', '').click(); await until(async () => await now(p) >= 1, 'the time moves', 15_000); const first = await lit(p);
  await until(async () => await lit(p).catch(() => first) !== first, 'the lit word moves on'); await v.button('Pause', '').click();
  const third = p.locator('.seg').nth(2), at = await third.locator('.seg-time').first().textContent(); await third.locator('.w').nth(2).click();
  await until(async () => await third.locator('.w.on').count() === 1, 'the clicked word is lit in its passage'); const [m, x] = at!.trim().split(':').map(Number); need(await now(p) >= m! * 60 + x!, 'it plays from the passage at ' + at);
  await v.shot('real-08-playing', false); await v.button('Pause', '').click();
  // The recording of the microphone is an odd file (WebM without a length): it has to play and seek as well.
  await openItem(v, s.known.recording); await p.locator('.seg').last().locator('.w').first().click(); await until(async () => await now(p) >= 5, 'the recording plays from its last passage', 15_000); await v.button('Pause', '').click();
} };

const together: Step = { name: 'together', about: 'two people change the same passage at the same time', run: async (s) => {
  const b = await s.at('badrul'), a = await s.at('aisyah'), seg = (v: Person, n = 0) => v.page.locator('.seg').nth(n), edit = async (v: Person, n = 0) => { await seg(v, n).getByRole('button', { name: 'Edit this passage' }).click(); await v.page.locator('.seg-area').waitFor(); };
  await openItem(b, s.known.interview); await openItem(a, s.known.interview); await mark(a);
  const when = 'at ' + new Date().toISOString().slice(11, 19), his = 'I saw the invoice after the meeting ' + when + '.', hers = 'I saw that invoice after the meeting ' + when + '.';
  await edit(b, 1); await edit(a, 1);
  await b.page.locator('.seg-area').fill(his); await b.button('Save passage', '').click(); await gone(b.page, '.seg-area');
  await a.page.locator('.seg-area').fill(hers);
  // She hears of his change while she still writes, before she could save over it.
  await a.page.locator('.theirs').filter({ hasText: his }).waitFor(); await a.check('conflict'); await a.shot('real-09-conflict', false);
  need(await a.page.locator('.seg-area').inputValue() === hers, 'her own words are kept');
  await a.button('Save mine over it', '').click(); await gone(a.page, '.seg-area');
  await until(async () => (await seg(b, 1).textContent())!.includes(hers), 'the change shows for the other by itself', 15_000);
  await edit(b, 2); await b.page.locator('.seg-area').fill('The director signed the letter without approval, ' + when + '.'); await b.page.keyboard.press('Control+Enter'); await gone(b.page, '.seg-area');
  await until(async () => (await seg(a, 2).textContent())!.includes('without approval, ' + when), 'and the other way round', 15_000); await still(a, 'while two people worked');
  // Both press Save at the same moment: one of them is told, and nothing is lost.
  await edit(a, 3); await edit(b, 3); for (const v of [a, b]) { v.expected.push(/^409 PATCH \/segments\//); await v.page.locator('.seg-area').fill('Yes sir, I saw it yesterday ' + when + ', says ' + v.who + '.'); }
  await Promise.all([a, b].map((v) => v.button('Save passage', '').click()));
  const theirs = async () => (await Promise.all([a, b].map((v) => v.page.locator('.theirs').count()))).reduce((n, x) => n + x, 0); await until(async () => await theirs() === 1, 'exactly one of them is told');
  const late = await a.page.locator('.theirs').count() ? a : b, soon = late === a ? b : a; need((await late.page.locator('.theirs').textContent())!.includes('says ' + soon.who), 'with the words of the other'); await late.button('Save mine over it', '').click(); await gone(late.page, '.seg-area');
  await until(async () => (await seg(soon, 3).textContent())!.includes('says ' + late.who), 'both read the same in the end', 15_000); for (const v of [a, b]) v.expected.splice(0);
  // Who made it, and what it was before.
  await seg(a, 1).getByRole('button', { name: 'Where did this come from?' }).click(); await a.page.locator('.trace .diff').first().waitFor(); const trace = (await a.page.locator('.trace').textContent())!; need(trace.includes(CAST.badrul) && trace.includes(CAST.aisyah), 'both are named in the history of the passage'); await a.page.evaluate(() => window.scrollTo(0, 0)); await a.check('history of a passage'); await a.shot('real-10-history', false);
} };

const speakers: Step = { name: 'speakers', about: 'speakers get their names everywhere', run: async (s) => {
  const v = await s.at('badrul'), p = v.page; await openItem(v, s.known.interview);
  await v.button('Name the speakers', '').or(v.button('Change names', '')).click(); const d = v.dialog();
  await d.locator('input').nth(0).fill(CAST.badrul); await d.locator('select').nth(0).selectOption('officer'); await d.locator('input').nth(1).fill('Tan Wei Kiat'); await d.locator('select').nth(1).selectOption('witness'); await v.check('names');
  await v.button('Save names', '').click(); await gone(p, 'dialog[open]'); await p.locator('.seg-who', { hasText: 'Tan Wei Kiat' }).first().waitFor(); need(await p.locator('.seg-who', { hasText: 'Tan Wei Kiat' }).count() > 1, 'the name is on each of his passages');
} };

const helpers: Step = { name: 'ai', about: 'translation, summary and facts, each tied to its source', run: async (s) => {
  const v = await s.at('badrul'), p = v.page; await openItem(v, s.known.interview, 'translation'); await mark(v);
  if (!await p.locator('.seg.two').count()) { await p.locator('main form select').first().selectOption('ms'); await v.button('Translate', '').click(); }
  await p.locator('.seg.two').first().waitFor({ timeout: 60_000 }); await v.check('translation'); await v.shot('real-11-translation');
  await p.locator('.seg.two').first().getByRole('button', { name: 'Correct this translation' }).click(); await p.locator('.line-edit textarea').fill('Pada bulan Mac syarikat itu didaftarkan.'); await v.button('Save translation', '').click(); await p.locator('.line .rule.edited').first().waitFor();
  await v.go('/items/' + s.known.interview + '?tab=summary'); await p.locator('.item-panel .btn.primary').first().click(); await p.locator('.points li').first().waitFor({ timeout: 60_000 }); await v.check('summary');
  await p.locator('.points .source').first().click(); await p.locator('.seg.active').waitFor(); await v.button('Pause', '').click();
  await v.go('/items/' + s.known.interview + '?tab=facts'); await p.locator('.item-panel .btn.primary').first().click(); await p.locator('.fact-groups').waitFor({ timeout: 60_000 }); await v.check('facts'); await v.shot('real-12-facts');
  // A letter has places instead of times, and names in it that a fact list has to find.
  await v.go('/items/' + s.known.letter + '?tab=facts'); await p.locator('.item-panel .btn.primary').first().click(); await p.locator('.fact-groups').filter({ hasText: 'Pembekal Utama' }).waitFor({ timeout: 60_000 }); await still(v, 'while the machine worked');
} };

const particulars = async (p: Person['page']) => {
  const fields = p.locator('.sheet-fields input'); for (let i = 0; i < await fields.count(); i++) if (!await fields.nth(i).inputValue()) { const label = (await fields.nth(i).evaluate((e) => (e as HTMLInputElement).labels?.[0]?.textContent)) ?? ''; const say = ([[/reference/, 'EC/2024/017'], [/witness/, 'Tan Wei Kiat'], [/Identity/, '850101-14-5555'], [/^Date/, '26 December 2026'], [/started/, '9.30 am'], [/ended/, '10.15 am'], [/Language/, 'English'], [/officer/, CAST.badrul], [/Interpreter/, '']] as const).find(([x]) => x.test(label)); await fields.nth(i).fill(say ? say[1] : 'Kuala Lumpur'); }
};
/** The words of a PDF, read in the worker of the test stack with its own library, so that this machine needs none. */
const pdfWords = (path: string) => execFileSync('docker', ['exec', '-i', stackOf('worker'), 'python', '-I', '-B', '-c', 'import sys, pypdfium2 as p\nd = p.PdfDocument(sys.stdin.buffer.read())\nprint(" ".join(" ".join(x.get_textpage().get_text_bounded().split()) for x in d))'], { input: readFileSync(path), encoding: 'utf8' }).replace(/\s+/g, ' ');
/** A picture of a single point. */
const NOTHING = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==';
const statement: Step = { name: 'statement', about: 'draft, read-back, the witness signs on a phone, the second person locks', run: async (s) => {
  let v = await s.at('badrul'), p = v.page; await own(v);
  await openItem(v, s.known.interview, 'statements'); const another = v.button('Prepare another statement', ''); if (await another.count()) await another.click();
  await v.button('Write the draft', '').click(); await p.locator('.block').first().waitFor({ timeout: 60_000 }); await v.settle(); s.known.statement = idOf(v); await v.check('draft'); await v.shot('real-13-draft');
  await p.locator('.block .source').first().click(); await p.locator('.said').waitFor();
  await particulars(p);
  const answer = p.locator('.block textarea:not(.q)').first(); await answer.fill(await answer.inputValue() + ' I report to the managing director.');
  await v.button('Send to review', '').click(); await v.button('Read it back to the witness', '').click(); await p.locator('.read-block').first().waitFor();
  await p.locator('.read-block').nth(1).getByRole('button', { name: 'Correct 2' }).click(); await p.locator('.read-block textarea').fill('Yes. I saw the invoice in the first week of March.'); await v.button('Done', '').click(); await p.locator('.read-block .diff ins').first().waitFor();
  await v.page.locator('[data-agree=readback] input').check(); await v.check('read-back'); await v.shot('real-14-read-back'); await v.button('Record the reading', '').click(); await v.button('Hand the device to the witness', '').waitFor();
  // From here on a phone, which goes from hand to hand.
  v = await s.at('badrul', { width: 390 }); p = v.page; v.allowed.push(/ERR_INCOMPLETE_CHUNKED_ENCODING/); // the server closes the stream of events at the handover
  await visit(v, '/statements/' + s.known.statement); await v.button('Hand the device to the witness', '').click(); await p.locator('.pad canvas').waitFor(); await v.check('witness'); await v.shot('real-15-witness');
  const shut = async (what: string) => { await p.locator('.pad canvas').waitFor(); need(await p.locator('nav').count() === 0 && await p.getByText(CASE).count() === 0, 'the witness gets nowhere by ' + what); };
  await p.goto(v.base + '/workspaces/' + s.known.workspace); await shut('another address'); await p.goBack(); await shut('going back'); await p.reload(); await shut('loading again');
  const b = await v.context.newPage(); v.watch(b); await b.goto(v.base + '/items/' + s.known.interview); await b.locator('.pad canvas').waitFor(); need(await b.locator('nav').count() === 0, 'a new tab opens the same page'); await b.close();
  for (const path of ['/items/' + s.known.interview, '/workspaces', '/me/sessions', '/statements/' + s.known.statement]) { v.expected.push(/^403 GET /); const r = await p.evaluate(async (x) => { const q = await fetch('/api/v1' + x, { headers: { 'X-Echoes': '1' } }); return q.status + ' ' + await q.text(); }, path); need(r.includes('handed_over'), path + ' is closed for the witness: ' + r.slice(0, 200)); }
  v.expected.splice(0);
  await p.getByLabel('Full name').fill('Tan Wei Kiat'); need(await v.button('Sign', '').isDisabled(), 'an empty pad cannot be sent'); await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.button('Sign', '').click(); await p.locator('.sign-done').waitFor(); await v.check('signed'); await v.shot('real-16-signed', false);
  const back = v.button('Give it back to the officer', ''); if (await back.count()) await back.click();
  v.expected.push(/^4\d\d POST \/auth\/(handover|step-up)/, /^4\d\d POST .*handover/); await v.field("Officer's password", '').fill('a guess of the witness'); await v.button('Carry on', '').click(); await p.getByRole('alert').first().waitFor(); need(await p.locator('nav').count() === 0, 'a guess opens nothing'); await v.check('a wrong password'); v.expected.splice(0);
  await takeBack(v, PASSWORD);
  const hand = p.getByTestId('handed'), said = 'Signed on a device that was handed over.'; await hand.filter({ hasText: said }).waitFor(); need(await hand.count() === 1 && await v.dialog().count() === 0, 'the page says on whose device the witness signed, and asks nothing');
  // In the session of the officer nobody signs as the witness, and nobody signs twice.
  const doc = async () => (await fetchFrom(v, 'GET', '/statements/' + s.known.statement)).data as unknown as { version: number; signatures: { signer_role: string; handed_over: boolean | null }[]; signed_without_handover: unknown[]; other_unlocked_at_lock: unknown[] | null }, forged = { expected_version: (await doc()).version, signer_name: 'Somebody', method: 'drawn', image_png_base64: INK, consent_text: 'x' };
  // The picture is looked at first: one that shows nothing is refused whoever is said to have signed.
  v.expected.push(/^400 POST .*sign$/); const empty = await fetchFrom(v, 'POST', '/statements/' + s.known.statement + '/sign', { ...forged, image_png_base64: NOTHING, signer_role: 'officer' }); await v.keep(); v.expected.splice(0); need(empty.status === 400 && empty.data.error?.code === 'signature_not_visible' && (await doc()).signatures.length === 1, 'an empty picture is no signature: ' + JSON.stringify(empty));
  v.expected.push(/^409 POST /); const no = await fetchFrom(v, 'POST', '/statements/' + s.known.statement + '/sign', { ...forged, signer_role: 'witness' }), needless = await fetchFrom(v, 'POST', '/statements/' + s.known.statement + '/sign', { ...forged, signer_role: 'interpreter' }), twice = await fetchFrom(v, 'POST', '/me/handover', { statement_id: s.known.statement, expected_version: forged.expected_version, role: 'witness' }); await v.keep(); v.expected.splice(0); need(no.data.error?.code === 'handover_needed' && needless.data.error?.code === 'signer_not_needed' && twice.data.error?.code === 'already_signed', 'refused: ' + JSON.stringify([no, needless, twice]));
  await v.link('Officer signs', '').click(); await p.locator('.pad canvas').waitFor(); await p.getByLabel('Full name').fill(CAST.badrul); await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.button('Sign', '').click(); await p.locator('.signatures img').nth(1).waitFor();
  need(await v.button('Lock the statement', '').count() === 0, 'who wrote it does not lock it'); await v.check('signed by two');
  const c = await s.at('chong', { width: 768, theme: 'dark' }); await visit(c, '/statements/' + s.known.statement); await c.button('Lock the statement', '').click(); await c.check('locking'); await lockIt(c); await c.page.locator('.sheet-paper.sealed').waitFor(); await c.check('locked'); await c.shot('real-17-locked');
  await c.page.getByTestId('handed').filter({ hasText: said }).waitFor(); const end = await doc(); need(end.signatures.length === 2 && end.signatures.find((x) => x.signer_role === 'witness')?.handed_over === true && end.signed_without_handover.length === 0 && Array.isArray(end.other_unlocked_at_lock), 'the record of the server: ' + JSON.stringify({ ...end, signatures: end.signatures.map((x) => [x.signer_role, x.handed_over]) }).slice(0, 600));
  await c.button('Statement as PDF', '').click(); const file = await fetched(c, c.page.locator('.ready').getByRole('link', { name: 'Download' })), words = pdfWords(put(s.folder + '/statement.pdf', file.bytes)); need(words.includes('Signed on a device handed over for this signature.') && !/Not known whether the device was handed over|not on a device handed over/.test(words), 'the PDF says it too: ' + words.slice(-1500)); s.notes.push('the PDF says: Signed on a device handed over for this signature.');
  await p.locator('.sheet-paper.sealed').waitFor({ timeout: 15_000 });
} };

const certify: Step = { name: 'certify', about: 'refused for whoever changed it last, done by a colleague', run: async (s) => {
  const b = await s.at('badrul'), c = await s.at('chong', { width: 768, theme: 'dark' }), p = c.page; await own(b);
  await openItem(b, s.known.recording); await b.page.locator('.seg').first().getByRole('button', { name: 'Edit this passage' }).click(); await b.page.locator('.seg-area').fill('Good morning, checked at ' + new Date().toISOString().slice(11, 19)); await b.button('Save passage', '').click(); await gone(b.page, '.seg-area');
  await text(b.page, 'Someone else must certify this').waitFor(); await b.check('refused'); await openItem(b, s.known.interview); need(await b.button('Certify', '').count() === 0, 'the last editor is not offered it');
  b.expected.push(/^403 POST \/items\/.*certify/); const r = await b.page.evaluate(async (id) => { const h = { 'X-Echoes': '1', 'Content-Type': 'application/json' }, l = await (await fetch('/api/v1/items/' + id + '/segments', { headers: h })).json() as { transcript_version: number; open_marks: number }, i = await (await fetch('/api/v1/items/' + id, { headers: h })).json() as { warnings: { id: string; acknowledged_at: string | null }[] }; const q = await fetch('/api/v1/items/' + id + '/certify', { method: 'POST', headers: h, body: JSON.stringify({ expected_transcript_version: l.transcript_version, accept_open_marks: l.open_marks, warnings_read: i.warnings.filter((w) => w.acknowledged_at).map((w) => w.id), note: 'I wrote it myself' }) }); return q.status + ' ' + await q.text(); }, s.known.interview); need(r.startsWith('403'), 'the server refuses it as well: ' + r.slice(0, 300)); s.notes.push('answer to the last editor: ' + r.slice(0, 200)); b.expected.splice(0);
  await openItem(c, s.known.interview); if (await p.getByTestId('changed').count()) await readChange(c);
  await c.button('Certify', '').click(); const d = c.dialog(), go = d.getByRole('button', { name: 'Certify', exact: true });
  if (await d.locator('input[type=checkbox]').count()) { need(await go.isDisabled(), 'the marked words come first'); await d.locator('input[type=checkbox]').check(); await d.locator('textarea').fill('Heard each of them twice.'); s.notes.push('words were still marked, so a reason was asked for'); }
  await c.check('certifying'); await c.shot('real-18-certify', false); await go.click(); await p.locator('.seg.certified').first().waitFor(); need(await p.getByRole('button', { name: 'Edit this passage' }).count() === 0, 'certified text cannot be changed');
  await b.page.locator('.seg.certified').first().waitFor({ timeout: 15_000 }); await c.check('certified');
} };

/** The worker gives a passage no speaker when only the second model heard it and nothing says whose voice it is. Nothing is changed behind the back of the system: its records would no longer agree with the audit log, and it would refuse to go on. */
const unknown: Step = { name: 'unknown', about: 'words of an unknown speaker: not joined, refused in a statement until settled, locked by a second person', run: async (s) => {
  const v = await s.at('badrul'), p = v.page; await own(v); await v.go('/add?workspace=' + s.known.workspace); await p.locator('.drop input[type=file][accept]').setInputFiles({ name: 'second.wav', mimeType: 'audio/wav', buffer: tones(true) }); await v.field('Title', '').fill('Second interview'); await p.locator('input[value=internal]').check(); await p.getByText('More choices').click(); await p.getByLabel('Have a second model check the first').check(); await v.button('Send', '').click(); await p.locator('h1').filter({ hasText: CASE }).waitFor(); await ready(v, ['Second interview']);
  await p.getByRole('link', { name: 'Second interview', exact: true }).first().click(); await p.locator('.seg').first().waitFor(); const id = s.known.second = idOf(v), row = p.locator('.seg');
  // Two people are never joined into one.
  const join = async (n: number, says: string) => { v.expected.push(/^409 POST \/segments\/.*merge-next/); await row.nth(n).getByRole('button', { name: 'Edit this passage' }).click(); await v.button('Join with next', '').click(); await text(p, says).waitFor(); await v.check('not joined'); await v.button('Cancel', '').click(); await gone(p, '.seg-area'); v.expected.splice(0); };
  const before = await row.count(); await join(0, 'These two passages have different speakers'); await v.shot('real-41-not-joined', false);
  await visit(v, '/items/' + id + '?tab=statements'); await v.button('Write the draft', '').click(); await p.locator('.block').first().waitFor({ timeout: 60_000 }); await v.settle(); const st = idOf(v), path = '/statements/' + st;
  type Doc = { version: number; signatures: unknown[]; status: string; blocks: { id: string; segment_ids: string[]; speaker_unknown?: true; speaker_confirmed?: { how: string } }[] }; const doc = async () => (await fetchFrom(v, 'GET', path)).data as unknown as Doc, open = async () => (await doc()).blocks.flatMap((b, i) => (b.speaker_unknown ? [i] : []));
  const drafted = await doc(), cited = [...new Set(drafted.blocks.flatMap((b) => b.segment_ids))]; need(cited.length >= 3, 'the draft names its sources: ' + cited.length); const passages = async () => (await fetchFrom(v, 'GET', '/items/' + id + '/segments')).data.items as { id: string; speaker: string | null }[], nobody = (await passages()).flatMap((g) => (g.speaker === null ? [g.id] : [])); need(nobody.length === 2 && nobody.every((g) => cited.includes(g)), 'two passages have no speaker, and the draft rests on them: ' + nobody.length);
  await visit(v, path); const marks = p.getByTestId('speaker-unknown'), marked = await open(); need(marked.length === 2, 'the server marks what rests on them'); await marks.nth(marked.length - 1).waitFor(); need(await marks.count() === marked.length, 'the page marks the same parts: ' + marked.map((n) => n + 1).join()); s.notes.push('parts of the statement marked: ' + marked.map((n) => n + 1).join(', ') + ' of ' + drafted.blocks.length);
  await particulars(p); await v.button('Send to review', '').click(); await v.button('Send back for changes', '').waitFor(); need(await v.button('Read it back to the witness', '').count() === 0, 'reading back is not offered'); await v.check('speaker not known'); await v.shot('real-42-unknown', true);
  const refused = async (what: string, method: string, to: string, body: object) => { v.expected.push(/^409 /); const r = await fetchFrom(v, method, to, body), now = await open(), all = (await doc()).blocks; v.expected.splice(0); need(r.status === 409 && r.data.error?.code === 'speaker_unconfirmed', what + ' is refused: ' + JSON.stringify(r)); need(JSON.stringify(r.data.error?.blocks) === JSON.stringify(now.map((n) => all[n]!.id)), what + ' names the parts: ' + JSON.stringify(r.data.error)); };
  await refused('the reading', 'POST', path + '/readback', { language: 'en', method: 'officer_read', confirmed: true, corrections: [], expected_version: (await doc()).version });
  await v.link('Name the speaker in the transcript', '').first().click(); await p.locator('.seg').first().waitFor(); need(new URL(p.url()).searchParams.get('at') === drafted.blocks[marked[0]!]!.segment_ids.find((g) => nobody.includes(g)), 'the link names the passage'); const none = p.locator('.seg-who', { hasText: 'Speaker not known' }); await none.nth(1).waitFor(); need(await none.count() === 2, 'two passages belong to nobody');
  const who = await p.locator('.seg').evaluateAll((l) => l.map((x) => x.querySelector('.seg-who')?.textContent ?? '')), edge = who.findIndex((x, i) => i + 1 < who.length && (x === 'Speaker not known') !== (who[i + 1] === 'Speaker not known')); await join(edge, 'One of these two passages has no known speaker'); need(await row.count() === before, 'every passage is still there');
  // The first part is confirmed, after what it costs was said. The others are rewritten.
  await visit(v, path); const blocks = p.locator('.blocks > li'), first = marked[0]!; await blocks.nth(first).getByRole('button', { name: 'Confirm who said it' }).click(); const d = v.dialog(), yes = d.getByRole('button', { name: 'Confirm this part' }); await d.getByText('somebody else has to lock it').waitFor(); need(await yes.isDisabled(), 'not by one click'); await v.check('who said it'); await v.shot('real-43-who-said-it', false); await d.locator('input[type=checkbox]').check(); await yes.click(); await gone(p, 'dialog[open]');
  await blocks.nth(first).getByTestId('speaker-settled').filter({ hasText: CAST.badrul }).waitFor(); need(JSON.stringify(await open()) === JSON.stringify(marked.slice(1)), 'only that part is settled');
  for (const n of marked.slice(1)) await blocks.nth(n).locator('textarea:not(.q)').fill('The witness explained part ' + (n + 1) + ' again in other words.');
  await v.button('Save', '').click(); await gone(p, '[data-testid=speaker-unknown]'); s.notes.push('settled: ' + (await doc()).blocks.flatMap((b, i) => (b.speaker_confirmed ? [i + 1 + ' ' + b.speaker_confirmed.how] : [])).join(', '));
  await v.button('Read it back to the witness', '').click(); await v.page.locator('[data-agree=readback] input').check(); await v.button('Record the reading', '').click(); const hand = v.button('Hand the device to the witness', ''); await hand.waitFor();
  // After the reading a colleague corrects the words of the passage that was confirmed, so the confirmation is worth nothing. The page hears of it by itself, and the server refuses whoever asks all the same.
  const c = await s.at('chong', { width: 768, theme: 'dark' }), place = drafted.blocks[first]!.segment_ids.find((g) => nobody.includes(g))!, at = (await passages()).findIndex((g) => g.id === place); await openItem(c, id); const theirs = c.page.locator('.seg').nth(at); await theirs.getByRole('button', { name: 'Edit this passage' }).click(); await c.page.locator('.seg-area').fill('yes tuan betul sekali'); await c.button('Save passage', '').click(); await gone(c.page, '.seg-area');
  need((await passages())[at]!.speaker === null && JSON.stringify(await open()) === JSON.stringify([first]), 'that part is open again'); await text(p, 'This cannot go on yet').waitFor(); need(await hand.count() === 0, 'and the page no longer offers it'); await v.check('cannot go on'); await v.shot('real-44-cannot-go-on', false);
  await refused('the handover', 'POST', '/me/handover', { statement_id: st, expected_version: (await doc()).version, role: 'witness' });
  await refused('the signature', 'POST', path + '/sign', { expected_version: (await doc()).version, signer_name: CAST.badrul, signer_role: 'officer', method: 'drawn', image_png_base64: INK, consent_text: 'True.' });
  await v.link('Name the speaker in the transcript', '').first().click(); await none.nth(1).waitFor(); need(await none.count() === 2, 'the same two passages belong to nobody');
  await row.nth(at).getByRole('button', { name: 'Edit this passage' }).click(); await p.locator('.seg.editing select').selectOption({ index: 1 }); await v.button('Save passage', '').click(); await gone(p, '.seg-area'); await visit(v, path); await hand.waitFor(); need((await open()).length === 0, 'naming the speaker is enough');
  v.allowed.push(/ERR_INCOMPLETE_CHUNKED_ENCODING/); await hand.click(); const sign = async (name: string) => { await p.locator('.pad canvas').waitFor(); await p.getByLabel('Full name').fill(name); await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.button('Sign', '').click(); };
  await sign('Tan Wei Kiat'); await p.locator('.sign-done').waitFor(); await takeBack(v, PASSWORD); await text(p, 'Signed by 1 of 2').waitFor(); await v.link('Officer signs', '').click(); await sign(CAST.badrul); await p.locator('.signatures img').nth(1).waitFor();
  need(await v.button('Lock the statement', '').count() === 0, 'whoever confirmed it does not lock it'); v.expected.push(/^403 POST .*lock/); const own1 = await fetchFrom(v, 'POST', path + '/lock', { expected_version: (await doc()).version, expected_signatures: (await doc()).signatures.length }); v.expected.splice(0); need(own1.status === 403, 'nor by asking the server: ' + JSON.stringify(own1));
  const a = await s.at('aisyah'); await visit(a, path); await a.button('Lock the statement', '').click(); await lockIt(a); await a.page.locator('.sheet-paper.sealed').waitFor(); await a.page.getByTestId('speaker-settled').first().waitFor(); await a.check('locked with a settled part'); await a.shot('real-45-locked', true);
  await visit(a, '/audit'); await a.page.getByText('Confirmed a part of a statement whose speaker is not known').first().waitFor(); need((await doc()).status === 'locked', 'it is locked');
} };

const sentBack: Step = { name: 'sent-back', about: 'a statement read through an interpreter is not locked without that signature, and is sent back with what was signed', run: async (s) => {
  const v = await s.at('badrul'), p = v.page; await own(v); await openItem(v, s.known.interview, 'statements'); const another = v.button('Prepare another statement', ''); if (await another.count()) await another.click();
  await v.button('Write the draft', '').click(); await p.locator('.block').first().waitFor({ timeout: 60_000 }); await v.settle(); const path = '/statements/' + idOf(v), doc = async () => (await fetchFrom(v, 'GET', path)).data as unknown as { version: number; status: string; signatures: unknown[]; sent_back: { version: number; code: string; signer: string | null; readback: { method: string } | null; signatures: { signer_name: string }[] }[] };
  await particulars(p); await v.button('Send to review', '').click(); await v.button('Read it back to the witness', '').click(); await p.locator('.read-block').first().waitFor(); await p.locator('input[value=interpreter]').check(); await v.field('Name of the interpreter', '').fill('Lim Ah Hock'); await v.page.locator('[data-agree=readback] input').check(); await v.button('Record the reading', '').click();
  v.allowed.push(/ERR_INCOMPLETE_CHUNKED_ENCODING/); await v.button('Hand the device to the witness', '').click(); await p.locator('.pad canvas').waitFor(); await p.getByLabel('Full name').fill('Tan Wei Kiat'); await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.button('Sign', '').click(); await p.locator('.sign-done').waitFor(); await takeBack(v, PASSWORD); await p.locator('.needs li').filter({ hasText: 'Interpreter not signed yet' }).waitFor(); await v.check('interpreter missing');
  const a = await s.at('aisyah'); await visit(a, path); a.expected.push(/^409 POST .*lock/); const no = await fetchFrom(a, 'POST', path + '/lock', { expected_version: (await doc()).version, expected_signatures: (await doc()).signatures.length }); a.expected.splice(0); need(no.data.error?.code === 'signatures_missing' && JSON.stringify((no.data.error as { signers?: string[] }).signers) === '["interpreter","officer"]', 'the lock names who is missing: ' + JSON.stringify(no.data));
  v.expected.push(/^400 POST .*return/); const bare = await fetchFrom(v, 'POST', path + '/return', { reason: 'No code given', expected_version: (await doc()).version, expected_signatures: (await doc()).signatures.length }); v.expected.splice(0); need(bare.status === 400, 'a signed statement needs a code: ' + JSON.stringify(bare)); const was = await doc();
  await v.button('Send back for changes', '').click(); const d = v.dialog(); await d.locator('input[value=signer_unavailable]').check(); await d.locator('input[value=interpreter]').check(); await d.getByText('somebody else has to lock it').waitFor(); await v.check('send back'); await d.getByRole('button', { name: 'Send back', exact: true }).click(); await gone(p, 'dialog[open]');
  const old = p.getByTestId('sent-back'); await old.filter({ hasText: 'The interpreter had left or could not be reached.' }).filter({ hasText: 'Tan Wei Kiat' }).waitFor(); await old.scrollIntoViewIfNeeded(); await v.check('sent back'); await v.shot('real-46-sent-back', false);
  const now = await doc(), [x] = now.sent_back; need(now.status === 'draft' && now.version > was.version && now.signatures.length === 0, 'a new version begins: ' + now.status + ' ' + now.version); need(now.sent_back.length === 1 && x!.version === was.version && x!.code === 'signer_unavailable' && x!.signer === 'interpreter' && x!.readback?.method === 'interpreter' && x!.signatures.length === 1, 'and the old one is on record: ' + JSON.stringify({ ...x, signatures: x?.signatures.length }));
  await visit(v, '/items/' + s.known.interview + '?tab=statements'); await text(p, 'Sent back once').waitFor();
  // Read again, this time without the interpreter. The witness gives the device back and has not signed: the officer is asked, and it is on record.
  await visit(v, path); await v.button('Send to review', '').click(); await v.button('Read it back to the witness', '').click(); await p.locator('.read-block').first().waitFor(); await v.page.locator('[data-agree=readback] input').check(); await v.button('Record the reading', '').click();
  await p.getByTestId('before').filter({ hasText: 'read back through an interpreter' }).waitFor(); await v.button('Hand the device to the witness', '').click(); await p.locator('.pad canvas').waitFor(); await v.button('Give it back to the officer', '').click(); await takeBack(v, PASSWORD);
  const asks = v.dialog(); await asks.getByText('The witness did not sign').waitFor(); need(await asks.getByRole('button', { name: 'Continue' }).isDisabled(), 'nothing is chosen for the officer'); await v.check('not signed'); await v.shot('real-47-not-signed', false);
  await asks.locator('input[value=refused]').check(); await asks.getByRole('button', { name: 'Continue' }).click(); const send = v.dialog().getByRole('button', { name: 'Send back', exact: true }); await send.waitFor(); need(await v.dialog().locator('input[value=signer_refused]').isChecked() && await v.dialog().locator('input[value=witness]').isChecked(), 'the reason and the person are filled in'); await v.check('refusal'); await send.click(); await gone(p, 'dialog[open]');
  await old.filter({ hasText: 'The witness did not want to sign' }).waitFor(); await v.check('refusal on record'); await v.shot('real-48-refused', false);
  const after = await doc(), last = after.sent_back.at(-1)!; need(after.status === 'draft' && after.sent_back.length === 2 && last.code === 'signer_refused' && last.signer === 'witness' && last.signatures.length === 0, 'the refusal is on record: ' + JSON.stringify(after.sent_back.map((b) => [b.version, b.code, b.signer, b.signatures.length])));
  await p.reload(); await v.settle(); need(await v.dialog().count() === 0 && await p.evaluate(() => sessionStorage.getItem('echoes.awaited')) === null, 'and nobody is asked again'); await visit(v, '/items/' + s.known.interview + '?tab=statements'); await text(p, 'Sent back 2 times').waitFor();
} };

/** Asks the database of the test stack, to compare what a page says with what is there. */
const ask = (q: string) => execFileSync('docker', ['exec', stackOf('postgres'), 'psql', '-U', 'postgres', '-d', 'echoes', '-Atc', q], { encoding: 'utf8' }).trim();
/** Presses a download link and hands back what arrived. */
const fetched = async (v: Person, link: ReturnType<Person['link']>) => { const wait = v.page.waitForEvent('download'); await link.click(); const d = await wait, path = await d.path(); return { name: d.suggestedFilename(), bytes: readFileSync(path) }; };

const pack: Step = { name: 'pack', about: 'the evidence pack, opened with its own page and without any network', run: async (s) => {
  const v = await s.at('chong', { width: 768, theme: 'dark' }), p = v.page; await openItem(v, s.known.interview, 'evidence');
  await v.button('Make the evidence pack', '').click(); await p.locator('.ready').waitFor({ timeout: 60_000 }); await v.check('evidence'); await v.shot('real-19-evidence');
  const got = await fetched(v, p.locator('.ready').getByRole('link', { name: 'Download' })); need(got.name.endsWith('.zip'), 'a ZIP: ' + got.name);
  const zip = put(s.folder + '/pack.zip', got.bytes), dir = s.folder + '/pack'; s.known.pack = zip; rmSync(dir, { recursive: true, force: true }); mkdirSync(dir);
  execFileSync('python3', ['-I', '-c', 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])', zip, dir]); s.notes.push('in the pack: ' + readdirSync(dir).join(', ')); need(existsSync(dir + '/VERIFY.html'), 'the pack holds its own page for checking');
  // The fingerprint as anyone reads it off the page.
  await visit(v, '/check'); const print = (await p.locator('main section').filter({ hasText: 'Fingerprint of this Echoes' }).textContent())!.replace(/\s/g, '').match(/[0-9a-f]{64}/)?.[0]; need(print, 'the fingerprint of this Echoes is shown');
  const c = await s.browser.newContext({ offline: true, colorScheme: 'light' }), q = await c.newPage();
  q.on('console', (m) => { if (m.type() === 'error') s.found.push('VERIFY.html: ' + m.text()); }); q.on('pageerror', (e) => s.found.push('VERIFY.html: ' + e.message)); q.on('request', (r) => { if (!/^(file|blob|data):/.test(r.url())) s.found.push('VERIFY.html asks the network: ' + r.url()); });
  await q.goto('file://' + dir + '/VERIFY.html'); const says = async (file: string, key: string, want: RegExp, name: string) => {
    await q.reload(); if (key) await q.locator('#print').fill(key); await q.locator('#file').setInputFiles(file); await until(async () => /Changed|Complete|Not signed/.test(await q.locator('#verdict').textContent() ?? ''), 'a verdict: ' + name, 30_000);
    const said = (await q.locator('#verdict').textContent())!; need(want.test(said), name + ': ' + said); s.notes.push(name + ': ' + said); await q.screenshot({ path: s.shots + '/real-20-verify-' + name.replaceAll(' ', '-') + '.png', fullPage: true });
  };
  await says(zip, '', /NOT confirmed/, 'without the fingerprint'); await says(zip, print, /signed by this Echoes/, 'with the fingerprint'); await says(zip, '0'.repeat(64), /Not signed by this Echoes/, 'with another fingerprint');
  const bad = Buffer.from(got.bytes); bad[Math.floor(bad.length / 3)]! ^= 1; await says(put(s.folder + '/changed.zip', bad), print, /Changed or damaged/, 'one bit changed'); await c.close();
  // Echoes itself knows its files again.
  const input = p.locator('main input[type=file]'); await input.setInputFiles({ name: 'interview.wav', mimeType: 'audio/wav', buffer: tones() }); await p.getByText('It matches').waitFor(); await input.setInputFiles(zip); await p.locator('.matches').filter({ hasText: 'exported file' }).waitFor(); await input.setInputFiles(s.folder + '/changed.zip'); await p.getByText('No match').waitFor(); await v.check('check a file');
} };

const files2: Step = { name: 'exports', about: 'every format, with and without the translation', run: async (s) => {
  const v = await s.at('chong', { width: 768, theme: 'dark' }), p = v.page; await openItem(v, s.known.interview, 'evidence');
  const start: Record<string, RegExp> = { Word: /^PK/, PDF: /^%PDF/, 'Plain text': /invoice/, 'Subtitles (SRT)': /-->/, 'Subtitles (VTT)': /^WEBVTT/, 'Data (JSON)': /^\s*\{/ };
  const others = p.locator('main section').filter({ has: p.getByRole('heading', { name: 'Other files' }) });
  const make = async (name: string, what: string) => {
    const old = await others.locator('.ready p').first().textContent().catch(() => null) ?? ''; await v.button(name, '').click();
    await others.locator('.ready').waitFor({ timeout: 60_000 }); await until(async () => (await others.locator('.ready').textContent() ?? '') !== old, 'a new file', 30_000); await p.waitForTimeout(300); await others.locator('.ready').waitFor({ timeout: 60_000 });
    const got = await fetched(v, others.locator('.ready').getByRole('link', { name: 'Download' })); need(start[name]!.test(got.bytes.toString('latin1')), name + ' ' + what + ' looks right: ' + got.bytes.subarray(0, 80).toString('latin1')); return got.name + ' ' + got.bytes.length;
  };
  const made: string[] = []; await others.locator('.ready').count();
  for (const name of Object.keys(start)) made.push(await make(name, ''));
  await p.getByLabel('What to include').selectOption({ index: 1 }); made.push(await make('Plain text', 'with the translation')); s.notes.push('files: ' + made.join(', '));
  await v.button('Make the sheet', '').click(); const sheet = p.locator('main section').filter({ has: p.getByRole('heading', { name: 'Section 90A sheet' }) }); await sheet.locator('.ready').waitFor({ timeout: 60_000 });
  const got = await fetched(v, sheet.getByRole('link', { name: 'Download' })); need(got.bytes.toString('latin1').startsWith('%PDF'), 'the sheet is a PDF'); writeFileSync(s.folder + '/' + got.name.replace(/[^\w.-]/g, '_'), got.bytes);
  const orig = await fetched(v, v.link('Download original', '')); need(orig.bytes.equals(tones()), 'the original comes back byte for byte'); await p.evaluate(() => scrollTo(0, 0)); await v.check('files made');
} };

const search: Step = { name: 'search', about: 'words in passages, documents and forms are found, and lead to the place', run: async (s) => {
  const v = await s.at('aisyah'), p = v.page; await visit(v, '/search');
  const find = async (words: string) => { await v.field('Words to find', '').fill(words); await p.locator('.search-form button').click(); await p.locator('.search-form button[aria-busy=true]').waitFor({ state: 'detached' }); await p.getByRole('status').filter({ hasText: /Found|Nothing/ }).first().waitFor(); await p.waitForTimeout(300); return (await p.locator('.hits h2').allInnerTexts()).join(', '); };
  for (const [words, title] of [['INV-0042', 'Letter of the company'], ['Lim Wei Ming', 'Declaration'], ['that invoice after', 'Interview with the accountant']] as const) { const hits = await find(words); need(hits.includes(title), words + ' is found in ' + title + ': ' + hits); }
  need(!p.url().includes('invoice'), 'the words never enter the address'); await v.check('search'); await v.shot('real-21-search');
  await p.locator('.hits li a').first().click(); await p.locator('.seg.active').waitFor(); need((await p.locator('.seg.active').textContent())!.includes('invoice'), 'the hit leads to its passage');
  await visit(v, '/search'); need(await find('zzqx nothing') === '', 'nothing is found where nothing is');
} };

const numbers: Step = { name: 'numbers', about: 'dashboards, reports and AI use agree with the database', run: async (s) => {
  const v = await s.at('aisyah'), p = v.page, bars = async (title: string) => { const f = p.locator('figure').filter({ hasText: title }).first(); await f.waitFor(); const out: Record<string, string> = {}; for (const x of await f.locator('.bars > div').all()) out[(await x.locator('dt').textContent())!] = (await x.locator('.bar-value').textContent())!; return out; };
  await visit(v, '/dashboard'); await p.locator('.readings').first().waitFor();
  const mine = "department_id = (select department_id from workspaces where id = '" + s.known.workspace + "')", count = (q: string) => Number(ask(q)), same = (what: string, shown: string | number | null | undefined, there: number) => need(String(shown ?? 0) === String(there), what + ': the page says ' + shown + ', the database ' + there);
  const kinds = await bars('Items by kind'), states = await bars('Items by state'), papers = await bars('Statements by state');
  same('recordings', kinds.Audio, count("select count(*) from items where kind='audio' and " + mine)); same('documents', kinds.Document, count("select count(*) from items where kind='document' and " + mine));
  same('certified items', states.Certified, count("select count(*) from items where status='certified' and " + mine)); same('items to review', states['Needs review'], count("select count(*) from items where status='needs_review' and " + mine)); same('locked statements', papers.Locked, count("select count(*) from statements where status='locked' and " + mine));
  const today = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', timeZone: 'Asia/Kuala_Lumpur' }).format(new Date()), sound = p.locator('figure').filter({ hasText: 'sound by day' }).first(); await sound.locator('summary').click(); need((await sound.locator('tbody tr').allInnerTexts()).length === 1 && (await sound.locator('tbody').innerText()).startsWith(today), 'all sound came in today: ' + await sound.locator('tbody').innerText());
  const cost = (await p.locator('.readings > div').filter({ hasText: 'AI cost in the period' }).locator('dd').first().textContent())!; await v.check('dashboard'); await v.shot('real-22-dashboard'); s.notes.push('dashboard: ' + JSON.stringify({ kinds, states, papers, cost }));
  await visit(v, '/ai-use'); await p.locator('.log li').first().waitFor(); for (let more = p.getByRole('button', { name: /Show more|More/ }); await more.count(); ) { await more.first().click(); await v.settle(); }
  same('AI calls', await p.locator('.log > li').count(), count('select count(*) from model_calls where ' + mine)); const paid = (await p.locator('.log > li summary > span:last-child').allInnerTexts()).join(' '); s.notes.push('AI use lists ' + await p.locator('.log > li').count() + ' calls, costs ' + paid.slice(0, 120)); await p.locator('.log summary').first().click(); await v.check('AI use'); await v.shot('real-23-ai-use', false);
  await visit(v, '/reports'); const types = await v.field('Report', '').locator('option').allInnerTexts(); s.notes.push('reports: ' + types.join(', '));
  for (const [i, kind] of types.entries()) {
    const before = await p.locator('a[href*="/reports/runs/"]').count(); await v.field('Report', '').selectOption(kind); const formats = await v.field('File', '').locator('option').allInnerTexts(); await v.field('File', '').selectOption(formats.includes('CSV') && i % 2 ? 'CSV' : formats[0]!);
    await v.button('Make the report', '').click(); await until(async () => await p.locator('a[href*="/reports/runs/"]').count() > before, 'the report ' + kind, 60_000);
    const got = await fetched(v, p.locator('a[href*="/reports/runs/"]').first()); need(got.bytes.length > 100, kind + ' has something in it'); writeFileSync(s.folder + '/report-' + i + '-' + got.name.replace(/[^\w.-]/g, '_'), got.bytes);
  }
  for (const row of await p.locator('table tbody tr').filter({ hasText: DEPARTMENT }).allInnerTexts()) need(row.includes('- ' + today), 'the period ends today: ' + row);
  await v.check('reports'); await v.shot('real-24-reports');
  const f = await s.at('farid'), q = f.page; await visit(f, '/dashboard?view=platform'); await q.locator('.readings').first().waitFor();
  const one = async (label: string) => (await q.locator('.readings > div').filter({ hasText: label }).locator('dd').first().textContent())!; same('departments', await one('Departments'), count('select count(*) from departments')); same('people', await one('People active'), count('select count(*) from users where last_sign_in_at is not null')); same('emergency access', await one('Emergency access open'), 0);
  const work = await q.getByRole('table', { name: 'Jobs' }).locator('tbody').innerText(); need(!/_|ingest/i.test(work), 'every kind of work has a name: ' + work);
  s.notes.push('whole system: audit logs intact ' + await one('Audit logs intact') + ', storage ' + await one('Storage used')); need(await q.getByText('failed the check').count() === 0, 'no audit log is broken'); await f.check('platform dashboard'); await f.shot('real-25-platform'); need(await q.getByText(CASE).count() === 0, 'no case is named to who runs the system');
} };

const emergency: Step = { name: 'emergency', about: 'who runs the system opens a department in an emergency, and everyone hears of it', run: async (s) => {
  const v = await s.at('farid'), p = v.page, item = '/items/' + s.known.interview; v.expected.push(/^404 GET \/items\//);
  await visit(v, '/'); if (await strip(v).count()) await endGlass(v); await visit(v, item); await p.getByText('does not exist, or you do not have access').first().waitFor(); need(await p.locator('.seg').count() === 0, 'nothing shows before'); await v.check('no access');
  await breakGlass(v); await v.check('emergency open'); await v.shot('real-26-emergency');
  v.expected.splice(0); await v.go(item); await p.locator('.seg').first().waitFor(); need(await p.getByRole('button', { name: 'Edit this passage' }).count() === 0, 'it can be read, not changed'); await v.check('item in an emergency');
  // The admins of the department hear of it by themselves.
  const a = await s.at('aisyah'); await visit(a, '/monitoring'); await a.page.locator('.alert').filter({ hasText: 'emergency access to this department' }).first().waitFor({ timeout: 90_000 }); await a.shot('real-27-told'); await a.check('told of the emergency');
  await endGlass(v); v.expected.push(/^404 GET \//); await visit(v, item); await p.getByText('does not exist, or you do not have access').first().waitFor(); v.expected.splice(0);
  await visit(a, '/audit'); await a.page.getByText(/[Ee]mergency/).first().waitFor(); await a.check('audit log'); await a.shot('real-28-audit', false);
} };
const breakGlass = async (v: Person) => {
  const p = v.page; await v.go('/emergency'); await v.field('Department', '').selectOption({ label: DEPARTMENT }); await v.field('What is the emergency?', '').fill('The case officer is in hospital and the court needs the file today.');
  const since = (await mails()).length; await v.button('Open emergency access', '').click(); const code = p.locator('dialog[open] input[name=code]'); await code.waitFor(); await v.check('emergency code');
  await code.fill(await mailed('farid', /\b(\d{6})\b/, since)); await p.locator('dialog[open] button[type=submit]').click(); await strip(v).waitFor();
};
const strip = (v: Person) => v.page.locator('.strip').filter({ hasText: 'Emergency access to ' + DEPARTMENT });
const endGlass = async (v: Person) => { await strip(v).getByRole('button', { name: 'End now' }).click(); await strip(v).waitFor({ state: 'detached' }); await v.page.waitForURL('**/emergency'); await v.page.locator('h1').filter({ hasText: 'Emergency access' }).waitFor(); need(await v.page.locator('.seg').count() === 0, 'nothing of the department stays on the screen'); };

const shortEmergency: Step = { name: 'short-emergency', about: 'the department also hears of an emergency access that was over within seconds', run: async (s) => {
  const v = await s.at('farid'); await visit(v, '/'); await breakGlass(v); await v.go('/items/' + s.known.interview); await v.page.locator('.seg').first().waitFor(); await endGlass(v);
  const times = Number(ask('select count(*) from break_glass')), told = () => Number(ask("select count(*) from alerts where kind = 'break_glass_opened'"));
  await until(async () => told() >= times, 'an alert for each of the ' + times + ' times it was opened, of which there are ' + told(), 80_000);
  // It stays after the access has ended, says how long it lasted and how much was opened, and closes only when an admin of the department has looked at it.
  const a = await s.at('aisyah'), said = a.page.locator('.alert').filter({ hasText: /had emergency access to this department for (less than a minute|\d+ minutes?) and opened 1 item\./ });
  await visit(a, '/monitoring'); await until(async () => await said.count() > 0, 'its length and the number of items opened, after it has ended', 80_000); await a.page.waitForTimeout(65_000); need(await said.count() > 0, 'the alert is still there after the next look');
  s.notes.push('alert: ' + await said.first().locator('p').first().textContent()); await a.check('alert after the emergency'); await a.shot('real-28-told-after');
  const left = await said.count(); await said.first().getByRole('button').first().click(); await a.dialog().locator('textarea').fill('The case officer confirmed the request.'); await a.check('acknowledge'); await a.dialog().locator('button[type=submit], .btn.primary').last().click(); await gone(a.page, 'dialog[open]');
  await until(async () => Number(ask("select count(*) from alerts where kind = 'break_glass_opened' and acknowledged_at is not null")) > 0, 'an admin has taken it on, of ' + left);
} };

const expiry: Step = { name: 'expiry', about: 'the session ends while a changed passage is not saved yet', run: async (s) => {
  const v = await s.at('badrul'), p = v.page; await own(v); await openItem(v, s.known.recording); await mark(v); const words = 'Typed before the session ended, ' + new Date().toISOString().slice(11, 19);
  await p.locator('.seg').first().getByRole('button', { name: 'Edit this passage' }).click(); await p.locator('.seg-area').fill(words);
  ask("update sessions set expires_at = now() - interval '1 second' where user_id = (select id from users where email = '" + mailOf('badrul') + "')");
  v.expected.push(/^401 /); await v.button('Save passage', '').click(); await v.dialog().locator('input[type=password]').waitFor(); await v.check('session ended'); await v.shot('real-29-expired', false); need(!(await v.dialog().textContent())!.includes(CASE), 'the cover names no case');
  await v.withCode(async () => { const mail = v.dialog().locator('input[type=email]'); if (await mail.count() && await mail.isEditable()) await mail.fill(mailOf('badrul')); await v.dialog().locator('input[type=password]').fill(PASSWORD); await v.dialog().locator('button[type=submit]').click(); });
  await p.locator('dialog[open]').waitFor({ state: 'detached' }); v.expected.splice(0); await still(v, 'after signing in again'); need(await p.locator('.seg-area').inputValue() === words, 'what was typed is still there'); await v.button('Save passage', '').click(); await gone(p, '.seg-area'); await p.locator('.seg').first().filter({ hasText: words }).waitFor();
} };

const phone: Step = { name: 'phone', about: 'Malay on a phone: every page of a department admin, and a letter certified there', run: async (s) => {
  const v = await s.at('chong', { width: 360, lang: 'ms', theme: 'dark' }), p = v.page; await visit(v, '/'); await v.home();
  await p.locator('.dock').getByRole('link', { name: 'Kes' }).click(); await p.getByRole('link', { name: CASE }).first().click(); await p.getByRole('link', { name: 'Letter of the company' }).first().click(); await p.locator('.seg').first().waitFor(); await v.check('surat'); await v.shot('real-30-surat');
  const sah = v.button('', 'Sahkan'); if (await sah.count()) { await sah.click(); await v.check('sahkan'); await v.dialog().getByRole('button', { name: 'Sahkan', exact: true }).click(); } await p.locator('.seg.certified').first().waitFor();
  for (const tab of ['translation', 'summary', 'facts', 'statements', 'evidence', 'details']) { await v.go('/items/' + s.known.interview + '?tab=' + tab); await v.check('tab ' + tab); if (tab === 'evidence') await v.shot('real-31-bukti'); }
  await v.go('/workspaces'); await p.locator('.dock button').click(); await p.locator('.sheet').waitFor(); await v.check('menu'); const links = await p.locator('.sheet nav a').evaluateAll((all) => all.map((a) => a.getAttribute('href')!)); await v.shot('real-32-menu', false); await p.locator('.sheet .sheet-head button').click();
  for (const path of [...new Set([...links, '/account', '/statements/' + s.known.statement, '/dashboard?workspace=' + s.known.workspace])]) { await v.go(path); await v.check(path); await v.shot('real-33' + path.replace(/[^a-z]+/g, '-').slice(0, 24)); need(await p.locator('h1').count() > 0, path + ' has a heading'); }
  s.notes.push('pages: ' + links.join(' '));
} };

const signOut: Step = { name: 'sign-out', about: 'after signing out no session is open and going back shows nothing; a recording that was not sent is named before', run: async (s) => {
  const v = await s.at('badrul'), p = v.page; await own(v);
  // With a recording that was not sent it asks first.
  await visit(v, '/add?how=record&workspace=' + s.known.workspace); await v.button('Start recording', '').click(); await p.locator('.rec-dot').waitFor(); await until(async () => secondsIn((await p.locator('.rec-time').textContent())!) >= 2, 'something is kept', 30_000); await v.button('Stop and save', '').click(); await text(p, 'Recording kept on this device').waitFor();
  await openItem(v, s.known.interview); await v.go('/account'); await p.locator('main').getByRole('button', { name: 'Sign out', exact: true }).first().click();
  const asks = p.locator('dialog[open]'); await asks.getByText('A recording has not been sent').waitFor(); await v.check('before signing out'); await v.shot('real-41-before-sign-out', false); await asks.getByRole('button', { name: 'Sign out', exact: true }).click(); await p.locator('input[type=email]').waitFor(); await v.check('signed out');
  await p.goBack().catch(() => null); await p.waitForTimeout(500); need(await p.locator('.seg').count() === 0 && await p.getByText('invoice').count() === 0, 'going back shows nothing'); await p.goto(v.base + '/items/' + s.known.interview); await p.locator('input[type=email]').waitFor();
  const left = await p.evaluate(async () => ({ local: Object.keys(localStorage), session: Object.keys(sessionStorage), caches: (await Promise.all((await caches.keys()).map(async (k) => (await (await caches.open(k)).keys()).map((r) => new URL(r.url).pathname)))).flat().filter((x) => x.startsWith('/api')) }));
  need(!left.caches.length, 'no answers of the server are kept: ' + left.caches.join()); need(!left.session.includes('echoes.awaited'), 'nor whom the device was given to'); s.notes.push('left in the browser: ' + JSON.stringify(left));
  const m = ask("select count(*) from sessions where revoked_at is null and expires_at > now() and user_id = (select id from users where email = '" + mailOf('badrul') + "')"); need(m === '0', 'no session of his is open on the server: ' + m);
} };

const crash: Step = { name: 'crash', about: 'the whole browser is killed while recording, as when the power fails', run: async (s) => {
  const v = await s.at('badrul'); await visit(v, '/'); if (await v.page.locator('input[type=email]').count()) { await v.signInHere(); await v.home(); }
  await v.keep(); const cookies = await v.context.cookies(), device = s.folder + '/device'; rmSync(device, { recursive: true, force: true });
  // A browser with a profile of its own on the disk: only what is on the disk survives.
  const start = async () => { const c = await chromium.launchPersistentContext(device, { ...started(s.folder + '/speech.wav'), ignoreHTTPSErrors: true, permissions: ['microphone'], locale: 'en-MY', viewport: { width: 1440, height: 900 } }); await c.addCookies(cookies); const p = c.pages()[0] ?? await c.newPage(); p.setDefaultTimeout(15_000); return p; };
  let p = await start(); try {
    await p.goto(v.base + '/add?how=record&workspace=' + s.known.workspace); await p.getByRole('button', { name: 'Start recording' }).click(); await p.locator('.rec-dot').waitFor(); const began = Date.now(), kept = async () => secondsIn((await p.locator('.rec-time').textContent())!);
    await until(async () => await kept() >= 16, 'a quarter of a minute is kept', 40_000); const at = await kept(); await until(async () => await kept() > at, 'the next piece'); await p.waitForTimeout(900);
    const all = execFileSync('pgrep', ['-f', '--', '--user-data-dir=' + device]).toString().trim().split('\n').map(Number); for (const pid of all) try { process.kill(pid, 'SIGKILL'); } catch { /* it went with its parent */ } const spoken = (Date.now() - began) / 1000; await p.waitForTimeout(500).catch(() => {});
    p = await start();
    await p.goto(v.base + '/'); await p.getByText('Not sent yet').first().waitFor(); await p.screenshot({ path: s.shots + '/real-40-after-crash.png' }); await p.getByRole('link', { name: 'Send it' }).click(); const note = p.locator('form .notice').first(); await note.waitFor(); const safe = secondsIn((await note.textContent())!);
    await p.locator('select[required]').selectOption(s.known.workspace!); await p.getByLabel('Title', { exact: true }).fill('Interview cut short by a power cut'); await p.locator('input[value=internal]').check(); await p.getByRole('button', { name: 'Send', exact: true }).click(); await p.locator('.upload.done a').first().waitFor({ timeout: 60_000 });
    const id = /items\/([0-9a-f-]+)/.exec((await p.locator('.upload.done a').first().getAttribute('href'))!)![1]!, read = async () => await p.evaluate(async (x) => await (await fetch('/api/v1/items/' + x, { headers: { 'X-Echoes': '1' } })).json() as { id: string; status: string; duration_ms: number | null }, id);
    await until(async () => ['needs_review', 'failed'].includes((await read()).status), 'the server has read it', 90_000); const item = await read(), server = (item.duration_ms ?? 0) / 1000;
    s.notes.push(spoken.toFixed(1) + ' s were spoken, the device kept ' + safe + ' s, the server read ' + server.toFixed(1) + ' s: ' + (spoken - server).toFixed(1) + ' s are lost'); need(item.status === 'needs_review', 'it was read'); need(spoken - server < 3, 'about two seconds at most');
    await p.goto(v.base + '/items/' + item.id); await p.locator('.seg').first().waitFor();
  } finally { await p.context().close().catch(() => {}); rmSync(device, { recursive: true, force: true }); }
} };

const batch: Step = { name: 'batch', about: 'a folder sent as one: interrupted, sent again, and the file that failed is found', run: async (s) => {
  const v = await s.at('badrul'), p = v.page, root = s.folder + '/Search of 3 March', bad = root + '/letters/damaged.pdf', name = 'Seized files'; rmSync(root, { recursive: true, force: true }); mkdirSync(root + '/letters', { recursive: true });
  for (let i = 1; i <= 14; i++) writeFileSync(root + (i % 2 ? '/letters' : '') + '/note ' + i + '.txt', 'Note ' + i + '. The delivery of ' + (i * 250) + ' ringgit was signed for.\n'); writeFileSync(bad, '%PDF-1.7\nthis is not a document');
  await own(v); await v.go('/workspaces'); await v.button('New case or project', '').first().click(); await v.dialog().getByLabel('Name', { exact: true }).fill(name); await v.button('Create', '').click(); await p.locator('h1').filter({ hasText: name }).waitFor(); const space = idOf(v);
  const pick = async () => { await v.go('/add?workspace=' + space); await p.locator('input[webkitdirectory]').setInputFiles(root); await p.locator('input[value=internal]').check(); };
  // After six files the line is gone, and then the browser is closed.
  let begun = 0; v.offline = true; const line = /\/files\/[^/]+\/upload$/; v.allowed.push(/ERR_FAILED|ERR_INTERNET_DISCONNECTED/); await p.route(line, (r) => (++begun > 6 ? r.abort() : r.fallback()));
  await pick(); await v.check('a folder is chosen'); await v.button('Send', '').click(); await p.waitForURL(/\/batches\//); const path = '/batches/' + idOf(v), now = async () => (await fetchFrom(v, 'GET', path)).data as { files: number; finished_at: string | null; counts: Record<string, number>; cost_usd: number };
  await p.locator('.upload.waiting').waitFor({ timeout: 60_000 }); p.once('dialog', (d) => void d.accept()); await p.goto('about:blank'); await p.unroute(line); v.offline = false;
  await visit(v, '/'); await v.link('Open the batch', '').waitFor(); const missing = (await now()).counts.missing!; need(missing > 0 && missing < 15, 'some have arrived: ' + missing); await v.link('Open the batch', '').click();
  let sent = 0; p.on('request', (r) => { if (line.test(new URL(r.url()).pathname)) sent++; }); await p.getByTestId('choose').locator('input[webkitdirectory]').setInputFiles(root); await until(async () => (await now()).counts.missing === 0, 'the rest has arrived', 120_000); need(sent === missing, 'only what was missing was sent: ' + sent + ' of ' + missing);
  await until(async () => !!(await now()).finished_at, 'all of it is worked on', 300_000); const end = await now(); need(end.counts.ready === 14 && end.counts.failed === 1, 'one failed: ' + JSON.stringify(end.counts));
  const failed = p.getByTestId('failed'); await failed.getByRole('link', { name: 'damaged' }).waitFor({ timeout: 20_000 }); s.notes.push('the reason: ' + (await failed.innerText()).replace(/\s+/g, ' ').slice(0, 200)); await v.check('a batch with one that failed'); await v.shot('real-24-batch');
  await p.getByRole('button', { name: /^Try (it|all of them) again$/ }).click(); await p.getByTestId('told').waitFor(); await until(async () => { const c = (await now()).counts; return c.failed === 1 && c.ready === 14; }, 'tried again, and it fails again', 120_000);
  const list = await fetched(v, v.link('List as CSV', '')); need(list.bytes.toString().trim().split('\n').length === 16, 'every file is in the list');
  await v.link('Show its items', '').click(); await p.getByTestId('of-batch').waitFor(); await until(async () => await p.locator('.ledger.items li').count() >= 15, 'its items'); await v.check('the items of a batch');
  const c = await s.at('chong', { width: 360, lang: 'ms', theme: 'dark' }); await visit(c, path); await c.page.getByTestId('failed').waitFor(); await c.check('a batch on a phone'); await c.shot('real-24-batch-phone', false);
} };

const large: Step = { name: 'large', about: '500 files as one batch: stopped on the way, carried on, before others, and all of them read', run: async (s) => {
  const v = await s.at('aisyah'), p = v.page, root = s.folder + '/Intake of 500', name = 'Large intake'; rmSync(root, { recursive: true, force: true });
  for (let i = 1; i <= 500; i++) { const at = root + '/box ' + Math.ceil(i / 50); mkdirSync(at, { recursive: true }); writeFileSync(at + '/slip ' + i + '.txt', 'Slip ' + i + '. ' + (i * 10) + ' ringgit were paid.\n'); }
  await own(v); await v.go('/workspaces'); await v.button('New case or project', '').first().click(); await v.dialog().getByLabel('Name', { exact: true }).fill(name); await v.button('Create', '').click(); await p.locator('h1').filter({ hasText: name }).waitFor(); const space = idOf(v);
  await v.go('/add?workspace=' + space); await p.locator('input[webkitdirectory]').setInputFiles(root); await p.locator('input[value=internal]').check(); await v.button('Send', '').click(); await p.waitForURL(/\/batches\//); const began = Date.now(), path = '/batches/' + idOf(v);
  const now = async () => (await fetchFrom(v, 'GET', path)).data as { files: number; urgent: boolean; stopped_at: string | null; finished_at: string | null; counts: Record<string, number> };
  await until(async () => (await now()).counts.missing! < 400, 'a hundred have arrived', 300_000);
  // A file that is on its way at that moment is refused. That is what stopping means.
  v.expected.push(/^409 (POST|PUT) /); await v.button('Stop what has not begun', '').click(); await p.getByTestId('told').waitFor(); const halted = await now(); need(!!halted.stopped_at && halted.counts.stopped! > 300, 'stopped: ' + JSON.stringify(halted.counts)); await v.check('a stopped batch'); await v.shot('real-25-stopped', false);
  await v.button('Carry on with the stopped files', '').click(); await p.getByTestId('choose').waitFor(); await until(async () => (await now()).counts.stopped === 0, 'the server takes them up one after the other', 60_000); const again = await now(); need(!again.stopped_at && again.counts.stopped === 0 && again.counts.missing! > 0, 'it goes on: ' + JSON.stringify(again.counts)); v.expected.splice(0);
  await v.button('Urgent: before other batches', '').click(); await v.button('No longer urgent', '').waitFor(); need((await now()).urgent, 'before others');
  await p.getByTestId('choose').locator('input[webkitdirectory]').setInputFiles(root); await until(async () => (await now()).counts.missing === 0, 'all have arrived', 900_000); const there = Date.now();
  await until(async () => !!(await now()).finished_at, 'all have been worked on', 3_600_000); const end = await now(); s.notes.push('500 files: here after ' + Math.round((there - began) / 1000) + ' s, read after ' + Math.round((Date.now() - began) / 1000) + ' s, ' + JSON.stringify(end.counts)); need(end.counts.ready === 500, 'every one was read');
  const list = await fetched(v, v.link('List as CSV', '')), rows = list.bytes.toString().trim().split('\n'); need(rows.length === 501, 'every file is in the list: ' + rows.length);
  const items = new Set<string>(); for (let next: string | null = ''; next !== null;) { const page = (await fetchFrom(v, 'GET', '/items?workspace_id=' + space + '&limit=100' + (next && '&cursor=' + encodeURIComponent(next)))).data as { items: { id: string }[]; next: string | null }; page.items.forEach((x) => items.add(x.id)); next = page.next; }
  need(items.size === 500, 'and each is one item: ' + items.size); await v.check('500 files are read'); await v.shot('real-25-large', false);
} };

export const STEPS: Step[] = [setup, join, people, openCase, recording, stopped, files, playback, reading, together, speakers, helpers, statement, sentBack, unknown, certify, pack, files2, search, numbers, emergency, shortEmergency, batch, large, crash, expiry, phone, signOut];

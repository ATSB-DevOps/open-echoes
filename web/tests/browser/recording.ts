import type { Page } from 'playwright-core';
import { W } from '../../mock/data.ts';
import { BASE, control, need, until, type Visit } from './lib.ts';
import { flow, gone, PASSWORD, text, type Flow } from './steps.ts';

// One flow for each way in which a recording can go wrong without anybody noticing. All of them failed on the build that was audited.

interface Odd { gum?: (() => Promise<MediaStream>) | null; give?: () => void; closed?: number; noLock?: boolean; full?: boolean; recs: MediaRecorder[] }
/** Runs in the page before the app: lets a test take the microphone, the recorder, the locks and the storage away. */
export function breakable() {
  /* eslint-disable @typescript-eslint/unbound-method -- each is called with its own object below */
  const odd: Odd = { recs: [] }; (window as unknown as { odd: Odd }).odd = odd;
  const media = navigator.mediaDevices, ask = media.getUserMedia.bind(media); media.getUserMedia = (c) => (odd.gum ? odd.gum() : ask(c));
  const locks = navigator.locks, request = locks.request.bind(locks) as (...a: unknown[]) => Promise<unknown>;
  (locks as unknown as { request: unknown }).request = (name: string, o: { signal?: AbortSignal; mode?: string }, ...rest: unknown[]) => (odd.noLock && name.startsWith('echoes-recording-') ? new Promise((_, no) => { o.signal?.addEventListener('abort', () => no(o.signal!.reason as Error)); }) : request(name, o, ...rest));
  const Real = window.MediaRecorder; class Kept extends Real { constructor(s: MediaStream, o?: MediaRecorderOptions) { super(s, o); odd.recs.push(this); } } window.MediaRecorder = Kept;
  const put = IDBObjectStore.prototype.put;
  IDBObjectStore.prototype.put = function (v: { state?: string }, k?: IDBValidKey) { if (odd.full && v.state === 'ready') throw new DOMException('full', 'QuotaExceededError'); return k === undefined ? put.call(this, v) : put.call(this, v, k); };
}
/** The native recorder stands still and tells nobody; "go on" wakes it up again. */
export const freeze = (p: Page, on = true) => p.evaluate((x) => { const r = (window as unknown as { odd: Odd }).odd.recs.at(-1)!, f = Object.getPrototypeOf(Object.getPrototypeOf(r)) as MediaRecorder; if (x) f.pause.call(r); else f.resume.call(r); }, on);
export const track = (p: Page, what: 'mute' | 'unmute' | 'ended') => p.evaluate((w) => { const t = (window as unknown as { odd: Odd }).odd.recs.at(-1)!.stream.getAudioTracks()[0]!; if (w === 'ended') t.stop(); t.dispatchEvent(new Event(w)); }, what);
export const seconds = async (p: Page, sel: string) => ((await p.locator(sel).first().textContent()) ?? '0:00').split(':').reduce((n, x) => n * 60 + Number(x), 0);
export const rows = (p: Page) => p.evaluate(async () => { const db = await new Promise<IDBDatabase>((r) => { const q = indexedDB.open('echoes-recordings'); q.onsuccess = () => r(q.result); }); try { return await new Promise<{ id: string; state: string; chunks: number; duration_ms: number; gaps?: { ms: number }[]; stopped?: { why: string; seen: boolean } | null }[]>((r) => { const q = db.transaction('recordings').objectStore('recordings').getAll(); q.onsuccess = () => r(q.result as never); }); } finally { db.close(); } });
export const open = async (v: Visit) => { await v.page.addInitScript(breakable); await v.page.goto(BASE + '/add?how=record&workspace=' + W.case); await v.button('Start recording', 'Mula merakam').waitFor(); };
export const begin = async (v: Visit, s = 3) => { await v.button('Start recording', 'Mula merakam').click(); await v.page.locator('.rec-dot').waitFor(); await until(async () => await seconds(v.page, '.rec-time') >= s, s + ' seconds are kept', 20_000); };
const stop = (v: Visit) => v.button('Stop and save', 'Berhenti dan simpan').click();
/** Nothing of this kind is shown. */
const quiet = async (p: Page) => need(await p.locator('.alarm').count() === 0, 'no alarm: ' + (await p.locator('.alarm').allTextContents()).join(' | '));

const stalled = flow('R1: a recorder that stands still is announced on every page, and only stored sound is counted', async (v, tag) => {
  const p = v.page; await open(v); await begin(v, 5); await quiet(p); await freeze(p); const alarm = p.getByTestId('alarm-stalled'), from = Date.now();
  await alarm.waitFor({ timeout: 7000 }); need(Date.now() - from < 6500, 'within a few seconds'); need(await p.locator('.rec-dot').count() === 0, 'the panel no longer shows a recording that runs'); await text(p, v.t('No sound is being stored.', 'Tiada bunyi disimpan.')).waitFor();
  const shown = await seconds(p, '.rec-time'); await v.check('stalled'); await v.shot(tag + 'stalled', false); need((await p.title()).startsWith('(!)'), 'the title of the tab says so');
  await v.go('/workspaces'); await alarm.waitFor(); await p.evaluate(() => scrollTo(0, 9999)); need(await alarm.evaluate((e) => { const r = e.getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight; }), 'it stays in sight'); await v.check('stalled elsewhere'); await v.shot(tag + 'stalled-elsewhere', false);
  await p.waitForTimeout(2500); await v.go('/add?how=record'); need(await seconds(p, '.rec-time') === shown, 'the time does not go on without sound');
  await stop(v); const n = p.locator('form .notice').first(); await n.waitFor(); const [r] = await rows(p); need(Math.abs(r!.duration_ms / 1000 - shown) < 1.6, 'the length is that of the sound: ' + JSON.stringify(r)); need(r!.gaps?.length === 1 && r!.gaps[0]!.ms > 4000, 'what is missing is written down: ' + JSON.stringify(r)); need(await p.locator('form .notice.good').count() === 0, 'and not shown as a success');
}, { as: 'badrul' });

const gap = flow('R1: a gap that closes by itself is recorded and shown', async (v, tag) => {
  const p = v.page; await open(v); await begin(v); await freeze(p); await p.getByTestId('alarm-stalled').waitFor(); await freeze(p, false); await p.getByTestId('alarm-gap').waitFor({ timeout: 10_000 }); need(await p.getByTestId('alarm-stalled').count() === 0, 'it runs again'); await v.shot(tag + 'gap', false);
  await v.button('I have seen it', 'Saya sudah maklum').click(); await quiet(p); const at = await seconds(p, '.rec-time'); await until(async () => await seconds(p, '.rec-time') >= at + 4, 'it goes on'); await quiet(p);
  await stop(v); await p.locator('form .flaws').waitFor(); const [r] = await rows(p); need(r!.gaps?.length === 1, 'one gap: ' + JSON.stringify(r)); await v.check('gap'); await v.shot(tag + 'gap-kept', false);
  await v.go('/'); await v.settle();
}, { as: 'badrul', widths: [1440] });

const stutter = flow('R1: sound that is lost in many short pieces is noticed, and nobody is told that all of it is in one place', async (v, tag) => {
  const p = v.page; await open(v); await begin(v);
  await p.evaluate(async () => { const r = (window as unknown as { odd: Odd }).odd.recs.at(-1)!, f = Object.getPrototypeOf(Object.getPrototypeOf(r)) as MediaRecorder; for (let i = 0; i < 16; i++) { f.pause.call(r); await new Promise((ok) => setTimeout(ok, 250)); f.resume.call(r); await new Promise((ok) => setTimeout(ok, 250)); } });
  const alarm = p.getByTestId('alarm-gap'); await alarm.waitFor({ timeout: 10_000 }); await alarm.filter({ hasText: v.t('It can be missing in short pieces, spread over the time before that.', 'Ia mungkin hilang sedikit demi sedikit dalam tempoh sebelum itu.') }).waitFor(); await v.check('stutter'); await v.shot(tag + 'stutter', false);
  await stop(v); await p.locator('form .flaws').waitFor(); const [r] = await rows(p), all = r!.gaps!.reduce((n, g) => n + g.ms, 0); need(all > 1500 && all < 5500, 'about four seconds are missing: ' + JSON.stringify(r));
}, { as: 'badrul', widths: [1440, 360] });

const hidden = flow('R1: a page that was busy for six seconds raises no alarm and loses nothing', async (v) => {
  const p = v.page; await open(v); await begin(v); await p.evaluate(() => { let n = 0; const w = window as unknown as { alarms: number; what: string | null }; w.alarms = 0; w.what = null; new MutationObserver(() => { n = document.querySelectorAll('.alarm').length; if (n) { w.alarms++; w.what = document.querySelector('.alarm')!.textContent; } }).observe(document.body, { childList: true, subtree: true }); const end = performance.now() + 6000; while (performance.now() < end) { /* the page answers nobody */ } });
  const at = Date.now(); await until(async () => await seconds(p, '.rec-time') >= 9, 'the sound of that time is there', 6000); await p.waitForTimeout(Math.max(0, 4000 - (Date.now() - at))); const said = await p.evaluate(() => (window as unknown as { what: string | null }).what); need(said === null, 'no false alarm: ' + said); await stop(v); await p.locator('form .notice.good').waitFor(); need(!(await rows(p))[0]!.gaps?.length, 'and no gap');
}, { as: 'badrul', widths: [1440] });

const muted = flow('R1: a microphone that is switched off, or silent, is said on every page', async (v, tag) => {
  const p = v.page; await open(v); await begin(v); await v.go('/workspaces'); await track(p, 'mute'); await p.getByTestId('alarm-muted').waitFor(); await v.check('muted'); await p.waitForTimeout(1200); await track(p, 'unmute'); await gone(p, '[data-testid=alarm-muted]');
  await v.go('/add?how=record'); await stop(v); await p.locator('form .flaws').filter({ hasText: v.t('The microphone was off for', 'Mikrofon dimatikan selama') }).waitFor(); await v.check('a muted stretch is kept'); await v.button('Record another', 'Rakam lagi').click();
  // A microphone that gives nothing but silence.
  await p.evaluate(() => { const c = new AudioContext(), o = c.createGain(), d = c.createMediaStreamDestination(); o.connect(d); (window as unknown as { odd: Odd }).odd.gum = () => Promise.resolve(d.stream); });
  await begin(v, 1); await v.go('/workspaces'); await p.getByTestId('alarm-quiet').waitFor({ timeout: 14_000 }); await v.check('silence'); await v.shot(tag + 'silence', false); await v.go('/add?how=record'); await stop(v); await p.locator('form .notice.good').waitFor();
}, { as: 'badrul' });

const ended = flow('R2: a recording that ends by itself is announced until somebody has seen it', async (v, tag) => {
  const p = v.page, alarm = p.getByTestId('alarm-stopped'); v.allowed.push(/401 \(/); await open(v); await begin(v); await v.go('/workspaces'); await track(p, 'ended'); await alarm.filter({ hasText: v.t('stopped by itself at', 'terhenti sendiri pada') }).waitFor(); await alarm.filter({ hasText: v.t('unplugged', 'dicabut') }).waitFor(); await v.check('stopped by itself'); await v.shot(tag + 'stopped-by-itself', false);
  // It stays: on the next page, over a dialog, after a reload and after the next sign-in.
  await v.go('/check'); await alarm.waitFor(); await p.reload(); await alarm.waitFor(); await control('sign-out-all'); await p.locator('dialog.cover').waitFor({ timeout: 15_000 }); await p.locator('dialog.cover').getByTestId('alarm-stopped').waitFor(); 
  await p.locator('dialog.cover input[type=email]').fill('badrul@example.test'); await p.locator('dialog.cover input[type=password]').fill(PASSWORD); await p.locator('dialog.cover form button[type=submit]').click(); await p.locator('dialog.cover input[name=code]').fill('123456'); await gone(p, 'dialog.cover');
  await p.evaluate(() => { const o = (window as unknown as { odd: Odd }).odd; o.recs.length = 0; }); await alarm.getByRole('button', { name: v.t('Continue with a new recording', 'Teruskan dengan rakaman baharu') }).click(); await p.locator('.rec-dot').waitFor(); need(await alarm.count() === 0, 'continuing is an answer too'); await until(async () => await seconds(p, '.rec-time') >= 2, 'the new one runs');
  await track(p, 'ended'); await alarm.waitFor(); await v.settle(); need(await p.locator('form .notice.good').count() === 0, 'not shown as if somebody had stopped it'); await p.locator('form .flaws').waitFor(); await v.shot(tag + 'stopped-kept', false);
  // On a slow device: the notice stays until the answer is stored, so a reload right after it goes cannot bring it back.
  await p.evaluate(async () => { const db = await new Promise<IDBDatabase>((r) => { const q = indexedDB.open('echoes-recordings'); q.onsuccess = () => r(q.result); }), end = performance.now() + 1500, s = db.transaction('recordings', 'readwrite').objectStore('recordings'); const more = () => { if (performance.now() < end) s.count().onsuccess = more; else db.close(); }; more(); });
  await alarm.getByRole('button', { name: v.t('I have seen it', 'Saya sudah maklum') }).click(); await p.waitForTimeout(400); need(await alarm.count() === 1, 'it does not go before that is stored'); await gone(p, '[data-testid=alarm-stopped]');
  await p.reload(); await p.locator('.rec-start').waitFor(); await p.waitForTimeout(600); await quiet(p); await p.locator('.ledger .flaws').nth(1).waitFor(); need((await rows(p)).every((r) => r.state === 'ready' && r.stopped?.why === 'microphone' && r.stopped.seen), 'both are kept, with the reason: ' + JSON.stringify(await rows(p)));
}, { as: 'badrul' });

const waiting = flow('R3: a microphone that does not answer is named at once, and a late one is let go', async (v, tag) => {
  const p = v.page; await open(v); await p.evaluate(() => { const o = (window as unknown as { odd: Odd }).odd, real = navigator.mediaDevices; void real; o.gum = () => new Promise((r) => { o.give = () => { const c = new AudioContext(), s = c.createMediaStreamDestination().stream; const t = s.getAudioTracks()[0]!, stop = t.stop.bind(t); t.stop = () => { o.closed = (o.closed ?? 0) + 1; stop(); }; r(s); }; }); });
  await v.button('Start recording', 'Mula merakam').click(); await text(p, v.t('Waiting for the microphone', 'Menunggu mikrofon')).waitFor({ timeout: 1000 }); need(await v.button('Cancel', 'Batal').count() === 0, 'no advice before it is due'); await v.button('Cancel', 'Batal').waitFor({ timeout: 6500 }); await v.check('waiting for the microphone'); await v.shot(tag + 'waiting-microphone', false);
  await v.button('Cancel', 'Batal').click(); need(await v.button('Start recording', 'Mula merakam').isEnabled(), 'it can be started again'); await p.evaluate(() => (window as unknown as { odd: Odd }).odd.give!()); await until(() => p.evaluate(() => (window as unknown as { odd: Odd }).odd.closed === 1), 'the late microphone is given back'); await p.waitForTimeout(400); need(await p.locator('.rec-dot').count() === 0 && (await rows(p)).length === 0, 'and nothing records');
  await p.evaluate(() => { (window as unknown as { odd: Odd }).odd.gum = null; }); await begin(v, 1); await stop(v); await p.locator('form .notice.good').waitFor();
}, { as: 'badrul' });

const refused = flow('R4: each reason why a microphone does not open has its own advice', async (v) => {
  const p = v.page, seen = new Set<string>(); await open(v);
  for (const [name, en, ms] of [['NotAllowedError', 'may not use the microphone', 'tidak dibenarkan menggunakan mikrofon'], ['NotReadableError', 'in use by another program', 'digunakan oleh program lain'], ['OverconstrainedError', 'no longer there', 'tiada lagi'], ['AbortError', 'did not start', 'tidak dapat dimulakan'], ['NotFoundError', 'No microphone was found', 'Tiada mikrofon ditemui']] as const) {
    await p.evaluate((n) => { (window as unknown as { odd: Odd }).odd.gum = () => Promise.reject(n === 'OverconstrainedError' ? new OverconstrainedError('deviceId') : new DOMException('x', n)); }, name); await v.button('Start recording', 'Mula merakam').click(); const n = p.locator('.recorder .notice').filter({ hasText: v.t(en, ms) }); await n.waitFor(); seen.add((await n.textContent())!);
  }
  need(seen.size === 5, 'five different answers'); await v.check('microphone problems');
}, { as: 'badrul' });

const unheld = flow('R5: nothing is recorded without the hold on it, and another tab leaves a new one alone', async (v) => {
  const p = v.page; await open(v); await p.evaluate(() => { const o = (window as unknown as { odd: Odd }).odd, ask = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices); void ask; o.noLock = true; const c = new AudioContext(), s = c.createMediaStreamDestination().stream, t = s.getAudioTracks()[0]!, end = t.stop.bind(t); t.stop = () => { o.closed = 1; end(); }; o.gum = () => Promise.resolve(s); });
  await v.button('Start recording', 'Mula merakam').click(); await p.locator('.recorder .notice').filter({ hasText: v.t('could not reserve it', 'tidak dapat mengkhaskannya') }).waitFor(); need(await p.evaluate(() => (window as unknown as { odd: Odd }).odd.closed === 1), 'the microphone is given back'); need((await rows(p)).length === 0 && await p.locator('.rec-dot').count() === 0, 'nothing was begun');
  await p.evaluate(() => { const o = (window as unknown as { odd: Odd }).odd; o.noLock = false; o.gum = null; }); await begin(v, 1);
  const b = await v.context.newPage(); v.watch(b); await b.goto(BASE + '/'); await b.getByText(v.t('Being recorded in another tab', 'Sedang dirakam di tab lain')).waitFor(); need(await b.getByRole('link', { name: v.t('Send it', 'Hantar'), exact: true }).count() === 0 && await b.getByRole('button', { name: v.t('Delete this recording', 'Padam rakaman ini') }).count() === 0, 'it can be neither sent nor deleted there'); await b.close();
  await until(async () => await seconds(p, '.rec-time') >= 4, 'it goes on'); await stop(v); await p.locator('form .notice.good').waitFor();
}, { as: 'badrul', widths: [1440] });

const unfinished = flow('R6: a recording that cannot be closed says so, and can be tried again', async (v, tag) => {
  const p = v.page; v.allowed.push(/page error: full/); await open(v); await begin(v); await p.evaluate(() => { (window as unknown as { odd: Odd }).odd.full = true; }); await stop(v); const again = p.locator('.recorder').getByRole('button', { name: v.t('Try saving again', 'Cuba simpan semula') }); await again.waitFor(); await p.getByTestId('alarm-finish').waitFor(); await v.check('not closed'); await v.shot(tag + 'not-closed', false);
  await again.click(); await p.waitForTimeout(500); await again.waitFor(); await p.evaluate(() => { (window as unknown as { odd: Odd }).odd.full = false; }); await again.click(); await p.locator('form .notice.good').waitFor(); need((await rows(p))[0]!.state === 'ready', 'it is whole'); await quiet(p);
}, { as: 'badrul' });

export const RECORDING: Flow[] = [stalled, gap, stutter, hidden, muted, ended, waiting, refused, unheld, unfinished];

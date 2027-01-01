import type { Page } from 'playwright-core';
import { I, W } from '../../mock/data.ts';
import { BASE, memory, need, pageProcess, until, type Memory } from './lib.ts';
import { cover, signInOver } from './audit.ts';
import { flow, gone, state, text, type Flow } from './steps.ts';

// What an interview of three hours costs the device, and what a crash in the middle of it costs the officer.

/**
 * Runs in the page before the app: a microphone that is faster than time. The app's own recorder, encryption, storage and page are the real
 * ones; only the browser's encoder is replaced. Each piece is as large as a second of real sound, and the clock moves on by one second.
 */
export function fastMicrophone() {
  const real = performance.now.bind(performance), every = window.setInterval.bind(window), w = window as unknown as Record<string, unknown>; let ahead = 0, clock: (() => void) | null = null, stored = 0;
  performance.now = () => real() + ahead;
  // The page draws the time four times a second: it has to do so as often as in three real hours.
  window.setInterval = ((f: () => void, ms?: number, ...a: unknown[]) => { if (ms === 250) clock = f; return every(f, ms, ...a); }) as typeof window.setInterval;
  // eslint-disable-next-line @typescript-eslint/unbound-method -- called with its own database below
  const open = IDBDatabase.prototype.transaction;
  IDBDatabase.prototype.transaction = function (this: IDBDatabase, s: string | Iterable<string>, m?: IDBTransactionMode, o?: IDBTransactionOptions) { const t = open.call(this, s, m, o); if (m === 'readwrite' && [...s].includes('chunks')) t.addEventListener('complete', () => { stored++; }); return t; };
  let give = () => { /* nothing records yet */ };
  class Fast extends EventTarget {
    static isTypeSupported = () => true; state = 'inactive'; ondataavailable: ((e: { data: Blob }) => void) | null = null; onstop: (() => void) | null = null;
    start() { this.state = 'recording'; give = () => this.give(); } pause() { this.state = 'paused'; } resume() { this.state = 'recording'; } requestData() { /* nothing is waiting */ }
    give() { const b = new Uint8Array(12_000); crypto.getRandomValues(b); this.ondataavailable?.({ data: new Blob([b]) }); }
    stop() { this.give(); this.state = 'inactive'; setTimeout(() => this.onstop?.(), 0); }
  }
  w.MediaRecorder = Fast;
  w.record = async (pieces: number) => { for (let i = 0; i < pieces; i++) { for (let k = 0; k < 4; k++) { ahead += 250; clock?.(); } const want = stored + 1; give(); while (stored < want) await new Promise((r) => setTimeout(r, 1)); } };
}
const TEN_MINUTES = 600;
const line = (at: string, m: Memory) => '     ' + at.padEnd(22) + ' page ' + m.page + ' MB, scripts ' + m.heap + ' MB, drawing ' + m.drawing + ' MB, browser ' + m.browser + ' MB, ' + m.nodes + ' nodes, ' + m.listeners + ' listeners';

const threeHours = flow('three hours of recording take no more memory than ten minutes', async (v) => {
  const p = v.page; await p.addInitScript(fastMicrophone); await p.goto(BASE + '/add?how=record&workspace=' + W.case);
  await v.button('Start recording', 'Mula merakam').click(); await p.locator('.rec-dot').waitFor();
  /** Whether the page had closed itself: its cover adds about 125 nodes, once, so nodes are compared between samples of the same screen only. */
  const curve: (Memory & { covered: boolean })[] = [], record = async (at: number) => { await p.evaluate((n) => (window as unknown as { record: (n: number) => Promise<void> }).record(n), TEN_MINUTES); const m = { ...await memory(p), covered: await cover(v).isVisible() }; curve.push(m); console.log(line(at + ' min', m) + (m.covered ? ', closed' : '')); };
  for (let at = 10; at <= 90; at += 10) await record(at);
  need(/1:3\d:\d\d/.test(await p.locator('.rec-time').textContent() ?? ''), 'an hour and a half is on the device');
  // Nobody used the page for so long that it closed itself. The officer signs in again and reads an earlier interview. The recording goes on.
  await cover(v).waitFor(); await signInOver(v, 'badrul'); await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor(); for (let at = 100; at <= 180; at += 10) await record(at);
  const most = (f: (m: Memory) => number, from: number, to: number) => Math.max(...curve.slice(from, to).map(f)), grown = (f: (m: Memory) => number) => [most(f, 6, 9) - most(f, 0, 3), most(f, 15, 18) - most(f, 9, 12)];
  for (const [what, f, limit] of [['the page', (m: Memory) => m.page, 40], ['scripts', (m: Memory) => m.heap, 2], ['listeners', (m: Memory) => m.listeners, 20], ['drawing', (m: Memory) => m.drawing, 40], ['the browser', (m: Memory) => m.browser, 40]] as const) { const g = grown(f); need(g.every((x) => x <= limit), what + ' do not grow with the length: ' + g.join(' and ') + ' in an hour, at most ' + limit); }
  for (const hour of [curve.slice(0, 9), curve.slice(9)]) for (const covered of [false, true]) { const n = hour.filter((m) => m.covered === covered).map((m) => m.nodes); if (n.length > 1) need(Math.max(...n.slice(1)) - n[0]! <= 100, 'nodes do not grow with the length while the page is ' + (covered ? 'closed: ' : 'open: ') + n.join(', ')); }
  need(curve.some((m) => m.covered) && curve.filter((m, i) => i > 0 && m.covered && !curve[i - 1]!.covered && i !== 9).every((m) => m.nodes - curve[curve.indexOf(m) - 1]!.nodes < 200), 'the cover itself is small, and there once');
  await cover(v).waitFor(); await signInOver(v, 'badrul'); await v.go('/add?how=record&workspace=' + W.case); await v.button('Stop and save', 'Berhenti dan simpan').click(); await p.locator('.notice.good').waitFor(); console.log(line('stopped', await memory(p)));
  await v.field('Title', 'Tajuk').fill('Three hours'); await p.locator('input[value=internal]').check(); await v.button('Send', 'Hantar').click();
  let top = { page: 0, browser: 0 }; for (let done = false; !done;) { done = await p.locator('.upload.done').count() > 0; const m = await memory(p); top = { page: Math.max(top.page, m.page), browser: Math.max(top.browser, m.browser) }; await p.waitForTimeout(200); }
  console.log('     while 130 MB were read, sent and compared: page ' + top.page + ' MB, browser ' + top.browser + ' MB'); const after = await memory(p); console.log(line('sent', after));
  need(after.heap < curve[0]!.heap + 4 && after.listeners < curve[0]!.listeners + 150, 'nothing of the recording stays in memory: ' + JSON.stringify(after)); // 130 MB, and the browser holds what was sent until it tidies up. It held the recording three times before it was read in slices.
  need(top.browser < curve[0]!.browser + 220 && top.page < curve[0]!.page + 150, 'sending reads slices, not the whole recording again and again: ' + JSON.stringify(top)); need((await state()).items > 0, 'the server has it');
}, { as: 'badrul', widths: [1440], disk: true });

const reading = flow('three hours of text take no more memory the longer they are read', async (v) => {
  const p = v.page; await v.go('/items/' + I.long); await p.locator('.seg').first().waitFor(); const curve: Memory[] = [];
  for (let at = 10; at <= 180; at += 10) {
    await p.evaluate(async (to) => { const e = document.documentElement, from = scrollY, end = (e.scrollHeight - innerHeight) * to; for (let k = 1; k <= 40; k++) { scrollTo(0, from + ((end - from) * k) / 40); await new Promise(requestAnimationFrame); } }, at / 180);
    const m = await memory(p); curve.push(m); if (at % 30 === 0) console.log(line(at + ' min read', m));
  }
  // Playing on from one place after another, as someone who checks what was said.
  for (let i = 0; i < 12; i++) { await p.evaluate((to) => scrollTo(0, document.documentElement.scrollHeight * to), (i + 1) / 14); await p.waitForTimeout(150); await p.locator('.seg .seg-time').nth(6).click(); await p.locator('.seg.active .w.on').waitFor(); }
  const played = await memory(p); console.log(line('12 places played', played));
  const first = Math.max(...curve.slice(0, 3).map((m) => m.heap)), last = Math.max(...curve.slice(-3).map((m) => m.heap));
  need(last - first < 12 && played.heap - first < 16, 'scripts do not grow with reading: ' + first + ', ' + last + ', ' + played.heap + ' MB'); need(Math.max(...curve.map((m) => m.page), played.page) < 700, 'the page stays under 700 MB'); need(Math.max(...curve.map((m) => m.nodes)) < 4 * curve[0]!.nodes, 'what has been read leaves the page');
}, { as: 'badrul', widths: [1440] });

/** Seconds that are safe on the device, as the page shows them. */
const kept = async (p: Page) => ((await p.locator('.rec-time').textContent()) ?? '0:00').split(':').reduce((n, x) => n * 60 + Number(x), 0);
const stored = (p: Page) => p.evaluate(async () => { for (const { name } of await indexedDB.databases()) { const db = await new Promise<IDBDatabase>((r) => { const q = indexedDB.open(name!); q.onsuccess = () => r(q.result); }); try { if (db.objectStoreNames.contains('recordings')) return await new Promise<number>((r) => { const q = db.transaction('recordings').objectStore('recordings').getAll() as IDBRequest<{ duration_ms: number }[]>; q.onsuccess = () => r(Math.max(0, ...q.result.map((x) => x.duration_ms)) / 1000); }); } finally { db.close(); } } return 0; });
const crash = flow('a page that dies while recording loses no more than about two seconds', async (v, tag) => {
  const p = v.page; v.allowed.push(/ERR_/); await v.go('/add?how=record&workspace=' + W.case); await v.button('Start recording', 'Mula merakam').click(); await p.locator('.rec-dot').waitFor(); const began = Date.now();
  // Killed at the worst moment: just before the next piece is due.
  await until(async () => await kept(p) >= 8, 'some of it is kept', 20_000); const at = await kept(p); await until(async () => await kept(p) > at, 'the next piece', 8000); await p.waitForTimeout(900);
  const pid = await pageProcess(p), died = new Promise((r) => p.once('crash', r)); process.kill(pid, 'SIGKILL'); const spoken = (Date.now() - began) / 1000; await died;
  // Opened again. What was said before is offered where the officer records, and on the first page.
  const q = await v.context.newPage(); v.watch(q); v.page = q; await q.goto(BASE + '/add?how=record&workspace=' + W.case); await q.locator('form .notice.warn').filter({ hasText: v.t('This recording stopped by itself', 'Rakaman ini terhenti sendiri') }).waitFor(); await q.getByTestId('alarm-stopped').waitFor(); await v.check('recording kept'); await q.goto(BASE + '/'); await text(q, v.t('Not sent yet', 'Belum dihantar')).waitFor(); await v.shot(tag + 'after-crash', false);
  await v.link('Send it', 'Hantar').click(); const n = q.locator('form .notice').first(); await n.waitFor(); need((await n.textContent())!.includes(v.t('stopped by itself', 'terhenti sendiri')), 'not shown as if somebody had stopped it'); need(/0:(0[89]|1\d)/.test(await n.textContent() ?? ''), 'the length is named'); const safe = await stored(q), lost = spoken - safe; console.log('     ' + spoken.toFixed(1) + ' s were spoken, ' + safe.toFixed(1) + ' s are safe, ' + lost.toFixed(1) + ' s are lost');
  need(lost < 2.5, 'about two seconds at most: ' + lost); await q.locator('select[required]').selectOption(W.case); await v.field('Title', 'Tajuk').fill('Before the crash'); await q.locator('input[value=internal]').check(); await v.button('Send', 'Hantar').click(); await q.locator('.upload.done').waitFor({ timeout: 20_000 });
  // The interview goes on in a second recording.
  await v.go('/add?how=record&workspace=' + W.case); await v.button('Start recording', 'Mula merakam').click(); await q.locator('.rec-dot').waitFor(); await until(async () => await kept(q) >= 3, 'recording again', 15_000); await v.button('Stop and save', 'Berhenti dan simpan').click(); await gone(q, '.rec-dot');
}, { as: 'badrul', widths: [1440], disk: true });

export const ENDURANCE: Flow[] = [crash, reading, threeHours];

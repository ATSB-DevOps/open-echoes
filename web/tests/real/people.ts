import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import type { Page, Request } from 'playwright-core';
import { Visit, type Look } from '../browser/lib.ts';

/** The compose project behind the address. At another address it has to be named, or a step would look into the database of the wrong one. */
export const stackOf = (part: string) => { const name = process.env.ECHOES_REAL_STACK ?? (process.env.ECHOES_REAL_URL ? null : 'echoes-test'); if (!name) throw new Error('ECHOES_REAL_URL is set. Say with ECHOES_REAL_STACK which compose project that is.'); return name + '-' + part + '-1'; };
export const BASE = process.env.ECHOES_REAL_URL ?? 'https://localhost:18443', MAIL = process.env.ECHOES_REAL_MAIL ?? 'http://127.0.0.1:18498/messages';
export const PASSWORD = 'correct horse battery staple';
export const CAST = { root: 'Root Admin', farid: 'Farid Osman', aisyah: 'Aisyah Rahman', badrul: 'Badrul Hisham', chong: 'Chong Mei Ling' } as const;
export type Who = keyof typeof CAST;
let tag = '';
/** On an installation that others use as well, each run has people of its own. The administrator who was there before keeps the address. */
export const setTag = (t: string) => { tag = t; };
export const mailOf = (who: Who) => who + (who !== 'root' && tag ? '.' + tag : '') + '@example.test';
export const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

interface Mail { To: string; Subject: string; TextBody: string }
export const mails = async () => await (await fetch(MAIL)).json() as Mail[];
/** The newest mail to this person after the first `since` ones. */
export async function mailed(who: Who, what: RegExp, since: number) {
  for (let i = 0; i < 80; i++) {
    for (const m of (await mails()).slice(since).reverse()) { const hit = m.To.includes(mailOf(who)) && what.exec(m.TextBody); if (hit) return hit[1]!; }
    await wait(250);
  }
  throw new Error('No mail to ' + mailOf(who) + ' with ' + what);
}
export const CODE = /\b(\d{6})\b/;

/** Someone at their own device. Every failed answer of the server counts as a fault unless the step names it beforehand. */
export class Person extends Visit {
  who: Who;
  /** Answers a step provokes on purpose, as "409 PATCH /segments". */
  expected: RegExp[] = [];
  offline = false;
  /** Files of the app that were lost because something else on this machine added or removed a network. */
  lost: string[] = [];
  private reading: Promise<void>[] = [];
  private folder: string;
  constructor(who: Who, look: Look, folder: string) { super(look, BASE); this.who = who; this.folder = folder; this.allowed.push(/Failed to load resource/); }
  private get file() { return this.folder + '/' + this.who + '.json'; }
  async arrive() {
    // Only the cookie is kept between runs: the page itself starts as on a new device.
    const cookies = existsSync(this.file) ? (JSON.parse(readFileSync(this.file, 'utf8')) as { cookies: [] }).cookies : [];
    await this.open({ more: { ignoreHTTPSErrors: true, storageState: { cookies, origins: [] } } });
    return this;
  }
  override watch(p: Page) {
    super.watch(p);
    p.setDefaultTimeout(15_000);
    const path = (r: Request) => new URL(r.url()).pathname.replace('/api/v1', '');
    p.on('response', (r) => {
      if (r.status() < 400) return;
      const what = r.status() + ' ' + r.request().method() + ' ' + path(r.request());
      if (this.expected.some((e) => e.test(what)) || what === '401 GET /me') return;
      this.reading.push(r.text().catch(() => '').then((answer) => { this.problems.push('failed request: ' + what + new URL(r.url()).search + '\n  sent: ' + (r.request().postData() ?? '').slice(0, 600) + '\n  answer: ' + answer.slice(0, 600)); }));
    });
    // NETWORK_CHANGED, SOCKET_NOT_CONNECTED: something else on this machine added or removed a network; the page asks again by itself.
    p.on('requestfailed', (r) => { const why = r.failure()?.errorText ?? ''; if (/ERR_NETWORK_CHANGED/.test(why) && path(r).startsWith('/assets/')) this.lost.push(path(r)); if (!this.offline && !/ERR_ABORTED|ERR_NETWORK_CHANGED/.test(why) && !(r.method() === 'GET' && /ERR_SOCKET_NOT_CONNECTED/.test(why))) this.problems.push('request without an answer: ' + r.method() + ' ' + path(r) + ' ' + why); });
  }
  async line(off: boolean) { this.offline = off || this.offline; await this.context.setOffline(off); if (!off) { await wait(1500); this.offline = false; } }
  async keep() { await Promise.all(this.reading); const s = await this.context.storageState(); writeFileSync(this.file, JSON.stringify({ cookies: s.cookies }), { mode: 0o600 }); }
  /** Types the code that arrives by mail after `act`; it goes by itself at the sixth digit. */
  async withCode(act: () => Promise<unknown>) {
    const since = (await mails()).length; await act(); const c = await mailed(this.who, CODE, since);
    await this.page.locator('input[name=code]').fill(c);
  }
  async home() { await this.page.locator('h1').filter({ hasText: this.t('My work', 'Kerja saya') }).waitFor(); }
  async signInHere() {
    await this.withCode(async () => { await this.page.locator('input[type=email]').fill(mailOf(this.who)); await this.page.locator('input[type=password]').fill(PASSWORD); await this.page.locator('button[type=submit]').click(); });
  }
  dialog() { return this.page.locator('dialog[open]'); }
}

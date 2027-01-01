import type { Page } from 'playwright-core';
import { control, Visit, type Look } from './lib.ts';

export interface Flow { name: string; run: (look: Look) => Promise<string[]>; widths?: number[] }
export interface State { lastEventIds: string[]; parts: string[]; uploads: number; items: number; actives: number; sessions: number; streams: number }
export const state = async () => await control('state') as unknown as State;
export const PASSWORD = 'correct horse battery';

/** Runs the steps with a fresh server and hands back what the page did wrong on the way. */
export const flow = (name: string, steps: (v: Visit, tag: string, look: Look) => Promise<void>, o: { as?: string | null; widths?: number[]; touch?: boolean; disk?: boolean } = {}): Flow => ({
  name, ...(o.widths ? { widths: o.widths } : {}),
  run: async (look) => {
    await control('reset');
    const v = await new Visit(look).open({ ...(o.touch === undefined ? {} : { touch: o.touch }), ...(o.disk ? { disk: true } : {}) });
    try {
      if (o.as !== null) await v.signIn(o.as ?? 'aisyah');
      await steps(v, 'flow-' + look.width + '-' + look.lang + '-' + look.theme + '-', look);
      return v.problems;
    } catch (e) {
      await v.shot('failed-' + name.replace(/\W+/g, '-') + '-' + look.width + '-' + look.lang).catch(() => {});
      throw new Error((e instanceof Error ? e.message : String(e)) + (v.problems.length ? '\nalso: ' + v.problems.join('\n') : ''), { cause: e });
    } finally { await v.close(); }
  },
});
export const gone = async (p: Page, sel: string) => p.locator(sel).first().waitFor({ state: 'detached' });
export const text = (p: Page, s: string) => p.getByText(s, { exact: false }).first();
export const code = (p: Page) => p.locator('input[name=code]');
export const lit = (p: Page) => p.locator('.w.on').first().textContent();
export const now = async (p: Page) => (await p.getByTestId('time').textContent())!.split(':').reduce((n, x) => n * 60 + Number(x), 0);
/** A stable stand-in for a file someone picks. */
export function bytes(size: number, seed = 7) { const b = Buffer.alloc(size); let x = seed; for (let i = 0; i < size; i++) { x = (x * 1103515245 + 12345) & 0x7fffffff; b[i] = x >> 16; } return b; }
/** Types a code into the open dialog and presses its main button: serious actions never go by themselves. */
export const prove = async (p: Page, c = '123456') => { await code(p).fill(c); await p.locator('dialog button[type=submit]').click(); };
/** Certifies, with the tick and the reason that words still marked ask for. */
export const certifyMarked = async (v: Visit) => {
  const d = v.page.locator('dialog'); await v.button('Certify', 'Sahkan').click(); await d.locator('input[type=checkbox]').check(); await d.locator('textarea').fill('Listened to each of them.'); await d.getByRole('button', { name: v.t('Certify', 'Sahkan'), exact: true }).click();
};
/** Reads what someone else changed, which has to come before certifying. */
export const readChange = async (v: Visit) => {
  const n = v.page.getByTestId('changed'); await n.getByRole('button').first().click(); await v.page.locator('dialog .changes').first().waitFor(); await v.button('I have read the change', 'Saya telah membaca perubahan ini').click(); await gone(v.page, '[data-testid=changed]');
};
/** Signs on the page that is open. */
export const signAs = async (v: Visit, name: string) => {
  const p = v.page; await p.locator('.pad canvas').waitFor(); await p.getByLabel(v.t('Full name', 'Nama penuh')).fill(name); await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.button('Sign', 'Tandatangan').click();
};
/** The officer takes the device back from a witness. */
export const takeBack = async (v: Visit, password = PASSWORD) => { await v.field("Officer's password", 'Kata laluan pegawai').fill(password); await v.button('Carry on', 'Teruskan').click(); await gone(v.page, '.give-back'); };
/** A picture in which a stroke can be seen, for what is sent past the page. */
export const INK = 'iVBORw0KGgoAAAANSUhEUgAAADwAAAAoCAIAAAAt2Q6oAAAAzUlEQVR42u3Yyw3AIAwDUEZghC7E/uO0t6pqEZ+QOE4FE7yDgcTpDHjSH9D5KPkoIdHk9Baa1l3J9MtNSK9fxK+bit56PWjd/SePkD70TrOlZeJz4XFP/4gMdMk37p4W+ezh6F4dmFzoClMePi1qoynSrTxPY+j6SwAgLVabi6nbdt0yopvviBZpAS22um7oNq5FR1cIKmnx6T0W3Z5ljZju3DDJ0kJRi826ibq8cTpXATmYFsbWtOvmrXpDop/uSOibHg8d4yJu9EavnAvDSipn99UI8gAAAABJRU5ErkJggg==';
export const drawOn = async (p: Page) => {
  const c = p.locator('.pad canvas'); await c.scrollIntoViewIfNeeded(); const b = (await c.boundingBox())!;
  await p.mouse.move(b.x + 40, b.y + b.height * 0.6); await p.mouse.down();
  for (let i = 0; i <= 24; i++) await p.mouse.move(b.x + 40 + i * Math.min(9, (b.width - 80) / 24), b.y + b.height * (0.55 + 0.25 * Math.sin(i / 2)));
  await p.mouse.up();
};


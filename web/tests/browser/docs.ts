import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Page } from 'playwright-core';
import { BASE, need, until, Visit } from './lib.ts';
import { flow, PASSWORD, type Flow } from './steps.ts';

const FILES = ['docs/OPERATIONS.md', 'docs/PILOT.md', 'docs/DEVELOPMENT.md', 'docs/CONTRACT.md'];
const read = (f: string) => readFileSync(new URL('../../../' + f, import.meta.url), 'utf8');
/** Whether the heading stands where one begins to read, below the bar at the top. */
const atTop = async (h: { evaluate: (f: (e: Element) => number) => Promise<number> }) => { const y = await h.evaluate((e) => e.getBoundingClientRect().top); return y >= 0 && y < 260; };

const docs = flow('Documents: only after signing in, from the menu, with contents and links between them', async (v, tag, look) => {
  const p = v.page, wide = look.width >= 960; v.allowed.push(/401/);
  await p.goto(BASE + '/docs'); await p.locator('input[type=email]').waitFor(); need(!(await p.content()).includes('Before the first recording'), 'nothing of it before'); need((await p.request.get(BASE + '/api/v1/docs/pilot')).status() === 401, 'nor from the server');
  await p.locator('input[type=email]').fill('badrul@example.test'); await p.locator('input[type=password]').fill(PASSWORD); await p.locator('button[type=submit]').click(); await p.locator('input[name=code]').fill('123456');
  // The page that was asked for is there afterwards.
  await p.getByTestId('docs').waitFor(); need(await p.getByTestId('docs').locator('li').count() === 4, 'four documents'); await v.check('the documents'); await v.shot(tag + 'docs');
  await v.go('/'); if (!wide) await p.getByRole('button', { name: 'Menu' }).last().click(); await p.getByRole('link', { name: v.t('Documentation', 'Dokumentasi'), exact: true }).first().click(); await p.getByTestId('docs').waitFor();
  await v.link('Guide for the pilot', 'Panduan projek rintis').click(); const doc = p.locator('article.doc'); await doc.waitFor(); await v.check('the guide for the pilot'); await v.shot(tag + 'doc-pilot', false);
  await doc.getByRole('link', { name: 'operations guide, section 1' }).or(doc.locator('a[href^="/docs/operation"]')).first().click(); await p.waitForURL(/\/docs\/operation\?at=behind-cloudflare-tunnel$/); const h = doc.locator('#behind-cloudflare-tunnel'); await h.waitFor(); await until(() => atTop(h), 'it opens at the place'); await v.check('installation and operation'); await v.shot(tag + 'doc-place', false);
  // "Back" returns to where the person was, and the same entry works a second time.
  const backups = doc.locator('#backups'), entry = p.locator('nav').getByRole('link', { name: 'Backups', exact: true });
  await entry.click(); await until(() => atTop(backups), 'the contents lead there'); await entry.click(); await until(() => atTop(backups), 'and once more'); await p.goBack(); await p.waitForURL(/at=behind-cloudflare-tunnel$/); await until(async () => !(await atTop(backups)), 'and back');
  await v.go('/docs/contract'); await doc.locator('table').first().waitFor(); await v.check('the contract'); await p.locator('details.again summary').click(); await p.locator('.doc-parts li').first().waitFor(); await v.shot(tag + 'doc-contract', false);
  const table = doc.locator('.table-wrap').first(); await table.scrollIntoViewIfNeeded(); await v.shot(tag + 'doc-table', false); need(await p.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth), 'only the table moves');
  v.allowed.push(/404/); await v.go('/docs/none'); await p.getByRole('heading', { name: v.t('Nothing to open here', 'Tiada apa-apa untuk dibuka di sini') }).waitFor();
}, { as: null, widths: [1440, 360] });

const admins = flow('Documents: there is one link in the menu, and no public file holds them', async (v) => {
  const p = v.page; await p.locator('nav').getByRole('link', { name: 'Documentation', exact: true }).click(); await p.getByTestId('docs').waitFor(); need(await p.locator('nav').getByRole('link', { name: 'Documentation', exact: true }).count() === 1, 'one link'); await v.link('Contract of the API', '').click(); await p.locator('article.doc').waitFor();
  const dist = process.env.ECHOES_DIST ?? 'dist', files = readdirSync(dist, { recursive: true, withFileTypes: true }).filter((e) => e.isFile()).map((e) => readFileSync(join(e.parentPath, e.name), 'utf8'));
  for (const f of FILES) for (const l of read(f).split('\n').map((x) => x.trim()).filter((x) => x.length > 60)) need(!files.some((x) => x.includes(l)), 'not in a public file: ' + l);
}, { as: 'aisyah', widths: [1440] });
/** The link can be read and pressed without moving or opening anything: it lies whole on the screen, and nothing covers it. */
const inSight = async (p: Page, name: string) => {
  const link = p.locator('nav.help:visible a'); need(await link.count() === 1 && (await link.innerText()).trim() === name, 'one entry with its name');
  need(await p.locator('nav:visible a[href="/docs"]').count() === 1, 'and no second one in the menu');
  need(await link.evaluate((e) => { const r = e.getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth && [r.top + 3, r.bottom - 3].every((y) => e.contains(document.elementFromPoint(r.left + r.width / 2, y))); }), 'in sight without moving anything');
  need(await link.evaluate((e) => { const f = e.closest('nav')!, who = f.nextElementSibling!; return who.classList.contains('who') && getComputedStyle(f).position === 'sticky'; }), 'directly above the name');
  need(await link.evaluate((e) => { const x = e.getBoundingClientRect(); for (let y = x.bottom; y < innerHeight; y += 4) if (document.elementFromPoint(x.left + 60, y)?.closest('.nav-group')) return false; return true; }), 'nothing of the menu shows below it'); return link;
};
const inMenu = flow('Documents: the link is in sight for everybody, on a desk, a low screen, a tablet and a phone', async (v0, tag, look) => {
  const wide = look.width >= 960, name = v0.t('Documentation', 'Dokumentasi');
  for (const who of ['admin', 'aisyah', 'badrul', 'chong']) {
    const v = await new Visit(look).open(), p = v.page;
    try {
      await v.signIn(who); if (!wide) await p.getByRole('button', { name: 'Menu' }).last().click();
      await inSight(p, name); await v.shot(tag + 'menu-' + who, false);
      if (wide) { await p.setViewportSize({ width: 1280, height: 720 }); await inSight(p, name); await v.shot(tag + 'menu-' + who + '-1280x720', false); }
      // Whoever goes through the menu with the keyboard sees every entry, also the last one above the link.
      const last = p.locator('.nav-group:visible a').last(); await last.focus(); need(await last.evaluate((e) => { const r = e.getBoundingClientRect(); return e.contains(document.elementFromPoint(r.left + r.width / 2, r.bottom - 3)); }), 'the last entry is not under it');
      await (await inSight(p, name)).click(); await p.getByTestId('docs').waitFor(); if (!wide) await p.getByRole('button', { name: 'Menu' }).last().click(); need(await (await inSight(p, name)).getAttribute('aria-current') === 'page', 'marked as open'); await v.shot(tag + 'menu-' + who + '-open', false);
      if (who === 'admin') { await v.go('/settings'); if (!wide) await p.keyboard.press('Escape'); await p.locator('main a[href="/docs"]').getByText(name).waitFor(); await v.check('settings'); await v.shot(tag + 'docs-settings', false); await p.locator('main a[href="/docs"]').click(); await p.getByTestId('docs').waitFor(); }
      need(v.problems.length === 0, who + ': ' + v.problems.join(' '));
    } finally { await v.close(); }
  }
}, { as: null, widths: [1440, 360, 768] });
export const DOCS: Flow[] = [docs, admins, inMenu];

import { spawn, type ChildProcess } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { chromium, type Browser, type BrowserContext, type BrowserContextOptions, type Page } from 'playwright-core';

export const BASE = 'http://127.0.0.1:8411';
export const SHOTS = process.env.ECHOES_SHOTS ?? '/tmp/echoes-web-shots';
const AXE = readFileSync(new URL('../../node_modules/axe-core/axe.min.js', import.meta.url), 'utf8');
export type Lang = 'en' | 'ms';
export interface Look { lang: Lang; theme: 'light' | 'dark'; width: number }

let server: ChildProcess | null = null;
let browser: Browser | null = null;
/** How the browser is started. */
export const started = (microphone?: string) => ({ executablePath: '/usr/bin/chromium', args: ['--no-sandbox', '--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', ...(microphone ? ['--use-file-for-fake-audio-capture=' + microphone, '--ignore-certificate-errors'] : []), '--autoplay-policy=no-user-gesture-required', '--mute-audio', '--disable-component-update', '--disable-background-networking'] });
/** One browser for all visitors. A sound file, when given, is what its microphone hears. */
export async function launch(microphone?: string) {
  mkdirSync(SHOTS, { recursive: true });
  browser = await chromium.launch(started(microphone));
  return browser;
}
export async function start() {
  server = spawn(process.execPath, ['mock/server.ts'], { env: { ...process.env, MOCK_DIST: process.env.ECHOES_DIST ?? 'dist', MOCK_PORT: '8411' }, stdio: ['ignore', 'inherit', 'inherit'] });
  for (let i = 0; ; i++) { try { if ((await fetch(BASE + '/api/v1/status')).ok) break; } catch { if (i > 50) throw new Error('The mock server did not start'); } await new Promise((r) => setTimeout(r, 100)); }
  await launch();
}
export interface Memory { /** Megabytes of the page's own process, of the one that draws, and of the browser itself, which holds the files. */ page: number; drawing: number; browser: number; /** Megabytes of JavaScript that is still in use after tidying up. */ heap: number; nodes: number; listeners: number }
/** The process of the page. Chromium keeps an empty one in reserve; the page is the largest. */
export async function pageProcess(p: Page): Promise<number> {
  const all = await p.context().browser()!.newBrowserCDPSession();
  try { return (await all.send('SystemInfo.getProcessInfo')).processInfo.filter((x) => x.type === 'renderer').map((x) => ({ id: x.id, size: resident(x.id) })).sort((a, b) => b.size - a.size)[0]!.id; } finally { await all.detach(); }
}
const resident = (pid: number) => { try { return Number(/VmRSS:\s+(\d+)/.exec(readFileSync('/proc/' + pid + '/status', 'utf8'))![1]) / 1024; } catch { return 0; } };
/** What the page takes now, measured by the operating system and by the browser. */
export async function memory(p: Page): Promise<Memory> {
  const all = await p.context().browser()!.newBrowserCDPSession(), here = await p.context().newCDPSession(p);
  try {
    await here.send('Performance.enable'); await here.send('HeapProfiler.collectGarbage');
    const { metrics } = await here.send('Performance.getMetrics'), m = (n: string) => metrics.find((x) => x.name === n)?.value ?? 0;
    const { processInfo } = await all.send('SystemInfo.getProcessInfo');
    const top = (type: string) => Math.max(0, ...processInfo.filter((x) => x.type === type).map((x) => resident(x.id)));
    return { page: Math.round(top('renderer')), drawing: Math.round(top('GPU')), browser: Math.round(top('browser')), heap: Math.round(m('JSHeapUsedSize') / 104_857.6) / 10, nodes: m('Nodes'), listeners: m('JSEventListeners') };
  } finally { await here.detach(); await all.detach(); }
}
export async function stop() { await browser?.close(); server?.kill('SIGTERM'); }
export const control = async (path: string, body: object = {}) => { const r = await fetch(BASE + '/_mock/' + path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }); return r.status === 204 ? null : await r.json() as Record<string, unknown>; };

/** Runs in the page: what a finger could miss. 44 px each way, and 24 px high for links and words inside a line of text. */
function tooSmall() {
  const out = new Set<string>(), open = document.querySelector('dialog[open]:last-of-type') ?? document;
  for (const e of open.querySelectorAll<HTMLElement>('a[href], button, input, select, textarea, summary, [role=tab], [role=slider]')) {
    if (e.closest('[inert], [aria-hidden=true]') || (e as HTMLButtonElement).disabled || !e.checkVisibility({ visibilityProperty: true })) continue;
    const label = e.matches('input[type=checkbox], input[type=radio], input[type=file]') ? (e as HTMLInputElement).labels?.[0] : null, r = (label ?? e).getBoundingClientRect();
    if (r.width < 2 || r.height < 2 || r.bottom < 0 || r.right < 0) continue;
    const inText = e.matches('.w') || (e.matches('a, button') && getComputedStyle(e).display === 'inline' && [...e.parentElement!.childNodes].some((n) => n.nodeType === 3 && n.textContent!.trim().length > 1));
    if (inText ? r.height < 23.5 : r.height < 43.5 || r.width < 43.5) out.add(e.tagName.toLowerCase() + '.' + e.className + ' in ' + (e.parentElement?.className ?? '') + ' "' + (e.textContent ?? '').trim().slice(0, 30) + '" ' + Math.round(r.width) + ' x ' + Math.round(r.height));
  }
  return [...out];
}
/** Runs in the page: ordinary words that are broken in the middle, because their place is too narrow. */
function broken() {
  const out = new Set<string>(); if (getComputedStyle(document.documentElement).fontSize !== '16px') return [];
  const all = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT), range = document.createRange(); let n = all.nextNode() as Text | null;
  for (let left = 3000; n && left > 0; left--, n = all.nextNode() as Text | null) {
    const e = n.parentElement!; if (/[^ -~\s\u{2010}-\u{2026}]/u.test(n.data) || !e.checkVisibility({ visibilityProperty: true }) || e.closest('.sr, .hash, code, .secret, .ref, svg, script, style, textarea, select')) continue;
    for (const m of n.data.matchAll(/(?<!\S)[^\s@._/:=?&W-]{2,16}(?!\S)/g)) { range.setStart(n, m.index); range.setEnd(n, m.index + m[0].length); if (new Set([...range.getClientRects()].filter((r) => r.width > 0.5).map((r) => Math.round(r.top))).size > 1) out.add(m[0] + ' in ' + e.tagName.toLowerCase() + '.' + e.className); }
  }
  return [...out].slice(0, 6);
}
/** One visitor, watched for anything a careful site must never do. */
export class Visit {
  problems: string[] = [];
  /** Messages a test provokes on purpose. */
  allowed: RegExp[] = [];
  context!: BrowserContext;
  page!: Page;
  look: Look;
  base: string;
  private profile: string | null = null;
  constructor(look: Look, base = BASE) { this.look = look; this.base = base; }
  t(en: string, ms: string) { return this.look.lang === 'ms' ? ms : en; }
  /** `disk`: a browser with a profile on the disk, as people have. The others keep in memory what a page stores, as a private window does. */
  async open(extra: { touch?: boolean; disk?: boolean; more?: BrowserContextOptions; /** The size of letters that the person chose in the settings of the browser; 16 unless somebody changed it. */ letters?: number } = {}) {
    const { width, theme, lang } = this.look;
    const o: BrowserContextOptions = { viewport: { width, height: width < 600 ? 780 : width < 1000 ? 1024 : 900 }, deviceScaleFactor: 1, colorScheme: theme, permissions: ['microphone'], hasTouch: extra.touch ?? width < 600, reducedMotion: 'reduce', locale: 'en-MY', timezoneId: 'Asia/Kuala_Lumpur', acceptDownloads: true, ...extra.more };
    if (extra.disk || extra.letters) this.profile = mkdtempSync(tmpdir() + '/echoes-web-profile-');
    if (extra.letters) { mkdirSync(this.profile + '/Default'); writeFileSync(this.profile + '/Default/Preferences', JSON.stringify({ webkit: { webprefs: { default_font_size: extra.letters } } })); }
    this.context = this.profile ? await chromium.launchPersistentContext(this.profile, { ...started(), ...o }) : await browser!.newContext(o);
    await this.context.addInitScript((l) => { try { if (!localStorage.getItem('echoes.lang')) localStorage.setItem('echoes.lang', l); } catch { /* storage is closed */ } document.addEventListener('securitypolicyviolation', (e) => console.error('CSP ' + e.violatedDirective + ' ' + e.blockedURI)); }, lang);
    this.context.on('request', (r) => { const u = r.url(); if (!u.startsWith(this.base + '/') && !u.startsWith('blob:' + this.base) && !u.startsWith('data:')) this.problems.push('request left the origin: ' + u); });
    this.page = await this.context.newPage();
    this.watch(this.page);
    return this;
  }
  watch(p: Page) {
    const note = (x: string) => { if (!this.allowed.some((a) => a.test(x))) this.problems.push(x); };
    p.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') note('console: ' + m.text() + ' ' + m.location().url); });
    p.on('pageerror', (e) => note('page error: ' + e.message));
    p.setDefaultTimeout(8000);
  }
  /** Signs in through the page itself. */
  async signIn(who = 'aisyah') {
    this.allowed.push(/401 \(Unauthorized\).*\/api\/v1\/me$/);
    const p = this.page;
    await p.goto(BASE + '/');
    await p.locator('input[type=email]').fill(who + '@example.test');
    await p.locator('input[type=password]').fill('correct horse battery');
    await p.locator('button[type=submit]').click();
    await p.locator('input[name=code]').fill('123456');
    await p.locator('h1').filter({ hasText: this.t('My work', 'Kerja saya') }).waitFor();
  }
  /** Moves inside the app, as a link does, so that nothing is loaded again. */
  async go(path: string) { await this.page.evaluate((x) => { history.pushState(null, '', x); dispatchEvent(new PopStateEvent('popstate')); }, path); await this.settle(); }
  async settle() { await this.page.locator('.loading').first().waitFor({ state: 'detached' }).catch(() => {}); await this.page.waitForTimeout(150); }
  button(en: string, ms: string) { return this.page.getByRole('button', { name: this.t(en, ms), exact: true }); }
  link(en: string, ms: string) { return this.page.getByRole('link', { name: this.t(en, ms), exact: true }); }
  field(en: string, ms: string) { return this.page.getByLabel(this.t(en, ms), { exact: true }); }
  /**
   * A picture of the whole page, unless the page is very long: a picture of a three-hour transcript is 140,000 pixels high, for which the
   * browser took more than 3 GB, and that once filled this machine until the system killed it.
   */
  async shot(name: string, full = true) { await this.page.screenshot({ path: SHOTS + '/' + name + '.png', fullPage: full && await this.page.evaluate(() => document.documentElement.scrollHeight) < 12_000 }); }
  /** Accessibility rules, and nothing wider than the screen. */
  async check(where: string) {
    const p = this.page;
    const wide = await p.evaluate(() => { const w = document.documentElement.clientWidth; if (document.documentElement.scrollWidth <= w) return null; const e = [...document.querySelectorAll('body *')].filter((x) => x.getBoundingClientRect().right > w + 1).slice(0, 3); return e.map((x) => x.tagName + '.' + x.className).join(' | '); });
    if (wide !== null) this.problems.push(where + ': wider than the screen: ' + wide);
    for (const x of await p.evaluate(() => [...document.querySelectorAll('dialog[open]')].filter((d) => d.scrollWidth > d.clientWidth + 1).map((d) => d.className))) this.problems.push(where + ': wider than its dialog: ' + x);
    for (const x of await p.evaluate(broken)) this.problems.push(where + ': a word is broken: ' + x);
    if (this.look.width < 600) for (const x of await p.evaluate(tooSmall)) this.problems.push(where + ': too small to touch: ' + x);
    if (!await p.evaluate('typeof axe !== "undefined"')) await p.evaluate(AXE);
    const found = await p.evaluate(async () => {
      type Node = { target: string[]; html: string; failureSummary: string }; const { axe } = window as unknown as { axe: { run: (d: Document, o: object) => Promise<{ violations: { id: string; nodes: Node[] }[] }> } }, r = await axe.run(document, { runOnly: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa', 'best-practice'] });
      // A button that happens to lie half under a bar at the edge of the screen is measured again where it can be seen.
      const small = r.violations.find((x) => x.id === 'target-size'), y = scrollY; if (small) { const left: Node[] = []; for (const n of small.nodes) { document.querySelector(n.target[0]!)?.scrollIntoView({ block: 'center' }); const again = (await axe.run(document, { runOnly: { type: 'rule', values: ['target-size'] } })).violations[0]; if (again?.nodes.some((x) => x.target[0] === n.target[0])) left.push(n); } scrollTo(0, y); small.nodes = left; }
      return r.violations.filter((x) => x.nodes.length).map((v) => v.id + ' x' + v.nodes.length + ': ' + v.nodes[0]!.html.slice(0, 160) + ' :: ' + v.nodes[0]!.failureSummary.slice(0, 260)); });
    for (const f of found) this.problems.push(where + ': ' + f);
  }
  async close() { await this.context.close(); if (this.profile) rmSync(this.profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); }
}
export function need(ok: unknown, what: string): asserts ok { if (!ok) throw new Error(what); }
export async function until(f: () => Promise<boolean>, what: string, ms = 8000) { const end = Date.now() + ms; while (!await f()) { if (Date.now() > end) throw new Error('Waited too long: ' + what); await new Promise((r) => setTimeout(r, 60)); } }

import { D, I, U, W } from '../../mock/data.ts';
import type { Page } from 'playwright-core';
import { control, Visit, type Look } from './lib.ts';
import { api } from './audit.ts';
import { make } from './speakers.ts';

/** Every page, for the person it is made for. */
const PAGES: Record<string, [string, string][]> = {
  aisyah: [['home', '/'], ['add', '/add'], ['record', '/add?how=record'], ['web', '/add?how=web'], ['workspaces', '/workspaces'], ['workspace', '/workspaces/' + W.case], ['item', '/items/' + I.interview], ['document', '/items/' + I.doc], ['pictures', '/items/' + I.doc + '?tab=pictures'], ['failed', '/items/' + I.failed], ['certified', '/items/' + I.certified],
    ['statements', '/items/' + I.interview + '?tab=statements'], ['evidence', '/items/' + I.interview + '?tab=evidence'], ['details', '/items/' + I.interview + '?tab=details'], ['search', '/search?q=invois'], ['check', '/check'], ['dashboard', '/dashboard'], ['reports', '/reports'], ['governance', '/governance'], ['ai-use', '/ai-use'], ['audit', '/audit'], ['people', '/people?access=' + D.enforcement], ['glossary', '/glossary'], ['templates', '/templates'], ['departments', '/departments'], ['integrations', '/integrations'], ['docs', '/docs'], ['doc', '/docs/operation'], ['account', '/account'], ['missing', '/nowhere']],
  admin: [['admin-home', '/'], ['admin-dashboard', '/dashboard?view=platform'], ['admin-people', '/people'], ['settings', '/settings'], ['monitoring', '/monitoring'], ['system-log', '/system-log'], ['emergency', '/emergency'], ['webhooks', '/integrations?tab=webhooks'], ['api-reference', '/integrations?tab=api']],
};
/** Runs in the page: what is cut off cannot be read. */
function cutOff() {
  const out = new Set<string>();
  for (const e of document.querySelectorAll<HTMLElement>('main *, dialog[open] *, header *')) {
    if (!e.checkVisibility({ visibilityProperty: true }) || e.closest('.sr, svg, canvas, audio') || e.clientWidth <= 1 || !e.textContent?.trim()) continue;
    const s = getComputedStyle(e), hides = (x: string) => x === 'hidden' || x === 'clip';
    if ((hides(s.overflowX) && s.textOverflow !== 'ellipsis' && e.scrollWidth > e.clientWidth + 2) || (hides(s.overflowY) && e.scrollHeight > e.clientHeight + 2)) out.add(e.tagName.toLowerCase() + '.' + e.className + ' "' + e.textContent.trim().slice(0, 30) + '"');
  }
  return [...out].slice(0, 5);
}
/** What has the focus now: whether one sees it, and whether something lies over it. */
function focused() {
  const e = document.activeElement as HTMLElement | null;
  if (!e || e === document.body) return null;
  const w = window as unknown as { ids?: WeakMap<Element, number>; count?: number }, ids = (w.ids ??= new WeakMap()); if (!ids.has(e)) ids.set(e, w.count = (w.count ?? 0) + 1);
  const n = ids.get(e)!, shown = e.matches('input[type=checkbox], input[type=radio], input[type=file]') ? (e as HTMLInputElement).labels?.[0] ?? e : e, r = shown.getBoundingClientRect(), what = e.tagName.toLowerCase() + '.' + e.className + ' "' + (e.getAttribute('aria-label') ?? e.textContent ?? '').trim().slice(0, 30) + '"';
  const ring = [e, shown, e.parentElement!, e.nextElementSibling].some((x) => { if (!x) return false; const s = getComputedStyle(x); return (s.outlineStyle !== 'none' && parseFloat(s.outlineWidth) >= 2) || s.boxShadow !== 'none'; });
  // Of something high it is enough that one can see where it is.
  const x = Math.min(innerWidth - 1, Math.max(0, r.left + Math.min(r.width / 2, 40))), over = [.5, .1, .9].map((part) => document.elementFromPoint(x, Math.min(innerHeight - 1, Math.max(0, r.top + r.height * part)))), at = over[0] ?? null;
  const covered = r.width > 1 && !over.some((o) => o && (shown.contains(o) || o.contains(shown) || o.closest('label') === shown || shown.closest('label')?.contains(o)));
  return { n, what, ring, covered: covered ? (at?.tagName.toLowerCase() ?? '') + '.' + (at?.className ?? '') : null };
}
/** How many things on the page one can get to with the Tab key. A group of radio buttons or tabs is one. */
function reachable() {
  const seen = new Set<string>();
  return [...document.querySelectorAll<HTMLElement>('a[href], button, input, select, textarea, summary, audio[controls], [tabindex]')].filter((e) => {
    if (e.tabIndex < 0 || (e as HTMLButtonElement).disabled || e.closest('[inert]') || !e.checkVisibility({ visibilityProperty: true })) return false;
    if (e.matches('input[type=radio]')) { const k = (e as HTMLInputElement).name; if (seen.has(k)) return false; seen.add(k); }
    return true;
  }).length;
}
const WIDE = 'W'.repeat(86), NAMED = new Set(['name', 'display_name', 'title', 'filename', 'reference', 'template_name', 'item_title', 'department', 'department_name', 'workspace_name', 'scope_name', 'organisation', 'actor_name', 'term', 'translation', 'signer_name', 'interpreter_name', 'suggested_name']);
/** Names, titles, files, terms and places without a space in them, as the server lets people write them. Marks and labels that the page looks up stay. */
function widen(x: unknown, key = ''): unknown {
  if (typeof x === 'string') return NAMED.has(key) ? WIDE : key === 'email' ? 'w'.repeat(60) + '@' + 'w'.repeat(50) + '.test' : key === 'url' ? 'https://' + 'w'.repeat(60) + '.test/' + 'w'.repeat(60) : x;
  if (Array.isArray(x)) return x.map((y) => widen(y, key));
  if (x === null || typeof x !== 'object') return x;
  return Object.fromEntries(Object.entries(x).map(([k, v]) => [k, key === 'header' || (key === 'header_fields' && k === 'label') || (key === 'entities' && k === 'text') ? (typeof v === 'string' ? WIDE : v) : k === 'model' ? v : widen(v, k)]));
}
const longNames = (p: Page) => p.route(/\/api\/v1\/(?!events|items\/[^/]+\/(media|original|waveform))/, async (r) => { if (r.request().method() !== 'GET') { await r.fallback(); return; } const a = await r.fetch(); if ((a.headers()['content-type'] ?? '').includes('json')) await r.fulfill({ response: a, json: widen(await a.json()) }); else await r.fulfill({ response: a }); });
/** What opens on these pages and shows names again, by the Malay and the English word on the button. */
const OPENS: Record<string, RegExp[]> = {
  item: [/^(Tukar nama|Namakan penutur|Change names|Name the speakers)$/, /^(Sunting petikan ini|Edit this passage)$/, /^(Dari mana datangnya ini\?|Where did this come from\?)$/], details: [/^(Ubah|Change)$/, /^(Proses semula|Process again)$/], workspace: [/^(Ubah|Change)$/, /^(Buang|Remove)/], workspaces: [/^(Kes atau projek baharu|New case or project)$/], people: [/^(Buang|Remove)/],
  glossary: [/^(Tambah istilah|Add a term)$/, /^(Buang|Remove)/], templates: [/^(Borang baharu|New form)$/, /^(Ubah|Change)/], integrations: [/^(Beri akses|Give access)/, /^(Sekat|Block)/], 'admin-people': [/^(Jemput seseorang|Invite someone)$/],
};
/** Every page by keyboard alone (how "keys"), or with letters twice as large, as somebody sets them in the browser who sees badly (how "zoom"), or with names that have no place to break (how "names"). */
export async function sceptic(look: Look, how: 'keys' | 'zoom' | 'names', only?: string): Promise<string[]> {
  const out: string[] = []; await control('reset');
  for (const [who, pages] of Object.entries(PAGES)) {
    const v = await new Visit(look).open({ touch: false, ...(how === 'zoom' ? { letters: 32 } : {}) }), p = v.page; if (how === 'zoom' && await p.evaluate(() => getComputedStyle(document.documentElement).fontSize) !== '32px') return ['the browser did not take the size of the letters']; v.allowed.push(/40[14] \(/); await v.signIn(who); const list = [...pages];
    if (who === 'aisyah') { const read = await make(v, 'read_back'), review = await make(v, 'in_review'); list.push(['statement-review', '/statements/' + review], ['statement-signing', '/statements/' + read], ['statement-sign', '/statements/' + read + '/sign'], ['translation', '/items/' + I.interview + '?tab=translation'], ['facts', '/items/' + I.interview + '?tab=facts']); }
    if (how === 'names' && who === 'aisyah') {
      const post = async (path: string, body: object) => { const a = await api(v, 'POST', path, body); if (a.status >= 300) v.problems.push('not made: ' + path + ' ' + a.status + ' ' + a.code); return a.data as { id: string }; };
      await post('/glossary', { department_id: D.enforcement, term: 'x', language: 'ms', translations: { en: 'x' }, note: null, classification: 'internal' }); await post('/templates', { department_id: D.enforcement, name: 'x', language: 'ms', style: 'qa', opening: '', closing: '', header_fields: [{ key: 'field_1', label: 'x', required: false }] });
      const system = await post('/service-accounts', { name: 'x', description: 'x' }); await post('/grants', { user_id: system.id, scope: 'department', scope_id: D.enforcement, role: 'operator' }); await post('/grants', { user_id: U.badrul, scope: 'workspace', scope_id: W.case, role: 'viewer' });
      await post('/webhooks', { department_id: D.enforcement, url: 'https://cases.example.test/x', events: ['item.certified'], description: 'x' });
    }
    if (how === 'names') { await longNames(p); await p.reload(); await v.settle(); }
    for (const [name, path] of list.filter(([n]) => !only || only.split(',').includes(n))) {
      await v.go(path);
      if (how === 'names') {
        await p.waitForTimeout(150); await p.evaluate(() => { for (const d of document.querySelectorAll('main details')) (d as HTMLDetailsElement).open = true; }); await p.waitForTimeout(150); await v.check(name); for (const x of await p.evaluate(cutOff)) v.problems.push(name + ': cut off: ' + x);
        // On a desk every column of a table is in sight, with the buttons in the last one.
        for (const x of await p.evaluate(() => [...document.querySelectorAll('.table-wrap')].filter((e) => e.scrollWidth > e.clientWidth + 1 && e.querySelector('td:last-child button')).map((e) => e.querySelector('caption')?.textContent + ' ' + e.scrollWidth))) if (look.width >= 1200) v.problems.push(name + ': a table is wider than its place: ' + x);
        await v.shot('names-' + look.width + '-' + name);
        for (const [n, o] of (OPENS[name] ?? []).entries()) { const b = p.getByRole('button', { name: o }).first(); if (!await b.count()) { v.problems.push(name + ': nothing opens with ' + String(o)); continue; } await b.click(); await p.waitForTimeout(250); await v.check(name + ' ' + n); await v.shot('names-' + look.width + '-' + name + '-' + n, false); await p.keyboard.press('Escape'); await p.waitForTimeout(150); }
        continue;
      }
      if (how === 'zoom') { await p.waitForTimeout(150); await v.check(name); for (const x of await p.evaluate(cutOff)) v.problems.push(name + ': cut off: ' + x); await v.shot('zoom-' + look.width + '-' + look.lang + '-' + name); continue; }
      await p.evaluate(() => { (document.activeElement as HTMLElement | null)?.blur(); scrollTo(0, 0); }); const all = await p.evaluate(reachable), been = new Set<number>();
      // A date takes several steps of the key, and what is reached can bring more into the page. Back again, the bars above must not cover it either.
      for (const key of ['Tab', 'Shift+Tab']) {
        let last = 0; const now = new Set<number>();
        for (let i = 0; i < 300; i++) {
          await p.keyboard.press(key); const f = await p.evaluate(focused); if (!f || (now.has(f.n) && f.n !== last)) break;
          if (f.n === last) continue;
          last = f.n; now.add(f.n); been.add(f.n); if (!f.ring) v.problems.push(name + ': no mark of the focus: ' + f.what); if (f.covered) v.problems.push(name + ': the focus is under ' + f.covered + ' with ' + key + ': ' + f.what);
        }
      }
      if (been.size < Math.min(all, 250)) v.problems.push(name + ': the Tab key reaches ' + been.size + ' of ' + all);
    }
    out.push(...v.problems.map((x) => look.width + '-' + look.lang + '-' + how + '- ' + who + ' ' + x)); await v.close();
  }
  return out;
}
export async function tour(look: Look, only?: string): Promise<string[]> {
  const out: string[] = [];
  const tag = look.width + '-' + look.lang + '-' + look.theme + '-';
  await control('reset');
  for (const [who, pages] of Object.entries(PAGES)) {
    const wanted = pages.filter(([n]) => !only || only.split(',').includes(n));
    if (!wanted.length && !(only ?? 'sign-in').split(',').includes('sign-in')) continue;
    const v = await new Visit(look).open();
    v.allowed.push(/404 \(Not Found\)/);
    if (who === 'aisyah') { v.allowed.push(/401/); await v.page.goto('http://127.0.0.1:8411/'); await v.page.locator('input[type=email]').waitFor(); await v.check('sign-in'); await v.shot(tag + 'sign-in'); }
    await v.signIn(who);
    for (const [name, path] of wanted) { await v.go(path); await v.check(name); await v.shot(tag + name); }
    out.push(...v.problems.map((p) => tag + who + ' ' + p));
    await v.close();
  }
  return out;
}

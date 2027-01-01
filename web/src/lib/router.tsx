import { useCallback, useEffect, useSyncExternalStore, type AnchorHTMLAttributes, type MouseEvent } from 'react';
import { say } from './i18n';

const listeners = new Set<() => void>();
/** Who has something that is not saved, and whether it is lost as well when only the part behind the question mark changes. */
const blockers = new Map<() => boolean, () => boolean>();
let here = location.pathname + location.search;
let held = false;
/** Whose the entries of the browser's history are. "Back" must not lead one person to where another one was. */
let whose: string | null = null;
const mark = () => (whose ? { o: whose } : null);
const foreign = () => { const o = (history.state as { o?: unknown } | null)?.o; return !!whose && typeof o === 'string' && o !== whose; };
export function ownEntries(id: string | null) {
  whose = id;
  if (foreign()) { history.replaceState(mark(), '', '/'); here = '/'; listeners.forEach((f) => f()); } else if (id) history.replaceState(mark(), '', location.href);
}
/** While a sign-in or a witness covers the page, the back button must not change what lies beneath. */
export function holdPage(on: boolean) { held = on; }
/** The page that is open, without what stands behind the question mark. */
export const pathNow = () => here.split('?')[0]!;
export const hasUnsaved = () => [...blockers.keys()].some((b) => b());

/** `here`: the page stays and only a part of it, a tab for example, goes away. */
export function mayLeave(here = false): boolean {
  if (![...blockers].some(([b, part]) => b() && (!here || part()))) return true;
  return window.confirm(say('You have changes that are not saved. Leave without saving?', 'Ada perubahan yang belum disimpan. Tinggalkan tanpa menyimpan?'));
}
window.addEventListener('popstate', () => {
  if (foreign()) history.replaceState(mark(), '', '/');
  const next = location.pathname + location.search;
  if (held) { history.pushState(mark(), '', here); return; }
  if (!mayLeave(next.split('?')[0] === here.split('?')[0])) { history.pushState(mark(), '', here); return; }
  here = next;
  listeners.forEach((f) => f());
});
export function navigate(to: string, opts: { replace?: boolean; force?: boolean } = {}) {
  if (to === here) return;
  const samePage = to.split('?')[0] === here.split('?')[0];
  if (!opts.force && !samePage && !mayLeave()) return;
  if (opts.replace) history.replaceState(mark(), '', to); else history.pushState(mark(), '', to);
  here = to;
  if (!samePage) window.scrollTo(0, 0);
  listeners.forEach((f) => f());
}
const sub = (f: () => void) => { listeners.add(f); return () => { listeners.delete(f); }; };
export function useLocation() {
  const url = useSyncExternalStore(sub, () => here);
  const [path = '/', query = ''] = url.split('?');
  return { path, query: new URLSearchParams(query) };
}
/** Reads and writes one value in the address, so a filtered page can be shared or reloaded. */
export function useParam(name: string, fallback = ''): [string, (v: string) => void] {
  const { path, query } = useLocation();
  const set = useCallback((v: string) => {
    const q = new URLSearchParams(location.search);
    if (v && v !== fallback) q.set(name, v); else q.delete(name);
    const s = q.toString();
    navigate(path + (s ? '?' + s : ''), { replace: true });
  }, [name, path, fallback]);
  return [query.get(name) ?? fallback, set];
}
const no = () => false;
/** Warns before leaving while `dirty` is true. */
export function useUnsaved(dirty: boolean | (() => boolean), part: () => boolean = no) {
  useEffect(() => {
    if (!dirty) return;
    const b = dirty === true ? () => true : dirty;
    const unload = (e: BeforeUnloadEvent) => { if (b()) e.preventDefault(); };
    blockers.set(b, part);
    window.addEventListener('beforeunload', unload);
    return () => { blockers.delete(b); window.removeEventListener('beforeunload', unload); };
  }, [dirty, part]);
}
export function matchPath(pattern: string, path: string): Record<string, string> | null {
  const a = pattern.split('/').filter(Boolean);
  const b = path.split('/').filter(Boolean);
  if (a.length !== b.length) return null;
  const out: Record<string, string> = {};
  for (let i = 0; i < a.length; i++) {
    const p = a[i]!, v = b[i]!;
    if (p.startsWith(':')) {
      try { out[p.slice(1)] = decodeURIComponent(v); } catch { return null; }
    } else if (p !== v) return null;
  }
  return out;
}
export function Link({ href, onClick, ...rest }: AnchorHTMLAttributes<HTMLAnchorElement> & { href: string }) {
  const click = (e: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(e);
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || rest.target) return;
    e.preventDefault();
    navigate(href);
  };
  return <a href={href} onClick={click} {...rest} />;
}

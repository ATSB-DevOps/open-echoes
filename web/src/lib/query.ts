import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { ApiError, get, isHandedOver, isSignedOut } from './api';
import { onLeave } from './session';
import type { Page } from './types';

/** A small cache of GET results, in memory only. Nothing here is ever written to disk. */
interface Snap { data: unknown; error: ApiError | null; loading: boolean }
interface Entry extends Snap { stale: boolean; /** What it is waiting to load again for was not asked by a person. */ quiet: boolean; subs: Set<() => void>; snap: Snap; timer: number | null }
const cache = new Map<string, Entry>();
const EMPTY: Snap = { data: undefined, error: null, loading: false };
let generation = 0;
let quiet = false;
/** What is loaded inside was asked by the page itself, not by the person. The server then does not count it as use of the session. */
export function byItself(f: () => void) { quiet = true; try { f(); } finally { quiet = false; } }

function entry(path: string): Entry {
  let e = cache.get(path);
  if (!e) {
    e = { data: undefined, error: null, loading: false, stale: true, quiet: true, subs: new Set(), snap: { data: undefined, error: null, loading: true }, timer: null };
    cache.set(path, e);
  }
  return e;
}
function publish(e: Entry) {
  e.snap = { data: e.data, error: e.error, loading: e.loading };
  e.subs.forEach((f) => f());
}
async function load(path: string) {
  const e = entry(path);
  const own = quiet;
  if (e.loading) { e.quiet = own && (e.quiet || !e.stale); e.stale = true; return; }
  const mine = generation;
  e.loading = true;
  e.stale = false;
  publish(e);
  try {
    const data = await get<unknown>(path, undefined, own);
    if (mine !== generation) return;
    e.data = data;
    e.error = null;
  } catch (err) {
    if (mine !== generation) return;
    e.error = err instanceof ApiError ? err : new ApiError(0, 'unexpected', String(err));
  }
  e.loading = false;
  publish(e);
  if (e.stale && e.subs.size && !e.error) { if (e.quiet) byItself(() => void load(path)); else void load(path); }
}

export interface Query<T> { data: T | undefined; error: ApiError | null; loading: boolean; reload: () => void }

export function useGet<T>(path: string | null): Query<T> {
  const subscribe = useCallback((f: () => void) => {
    if (path === null) return () => {};
    const e = entry(path);
    if (e.timer !== null) { clearTimeout(e.timer); e.timer = null; }
    e.subs.add(f);
    if (!e.loading && (e.stale || e.subs.size === 1)) void load(path);
    return () => {
      e.subs.delete(f);
      if (!e.subs.size) e.timer = window.setTimeout(() => { if (!e.subs.size) cache.delete(path); }, 60_000);
    };
  }, [path]);
  const snap = useSyncExternalStore(subscribe, () => (path === null ? EMPTY : entry(path).snap));
  const reload = useCallback(() => { if (path !== null) void load(path); }, [path]);
  return { data: snap.data as T | undefined, error: snap.error, loading: snap.loading, reload };
}

/** Reloads everything on screen whose path starts with one of the prefixes; forgets the rest. */
export function invalidate(...prefixes: string[]) {
  for (const [path, e] of [...cache]) {
    if (!prefixes.some((p) => path.startsWith(p))) continue;
    if (e.subs.size) void load(path); else { if (e.timer !== null) clearTimeout(e.timer); cache.delete(path); }
  }
}
/** Reloads exactly these, where they are on screen. */
export function refresh(...paths: string[]) {
  for (const path of paths) { const e = cache.get(path); if (e) { if (e.subs.size) void load(path); else e.stale = true; } }
}
/** An answer that is still on its way is older than what was just saved, so it is asked for once more. */
export function outrun(path: string) { const e = cache.get(path); if (e?.loading) e.stale = true; }
/** Loads it again when what it was made from changes, by others or here. What is being typed lies elsewhere and stays. */
export function useFollows(path: string | null, version: number) {
  const was = useRef({ path, version });
  useEffect(() => {
    const before = was.current;
    was.current = { path, version };
    if (path !== null && before.path === path && before.version !== version) byItself(() => refresh(path));
  }, [path, version]);
}
export function setCached<T>(path: string, change: (old: T) => T) {
  const e = cache.get(path);
  if (!e || e.data === undefined) return;
  e.data = change(e.data as T);
  publish(e);
}
export function eachCached<T>(prefix: string, change: (old: T, path: string) => T) {
  for (const path of [...cache.keys()]) if (path.startsWith(prefix)) setCached<T>(path, (old) => change(old, path));
}
export function clearCache() {
  generation++;
  for (const e of cache.values()) if (e.timer !== null) clearTimeout(e.timer);
  cache.clear();
}
onLeave(clearCache);

/** A list that grows with "Show more". Starts again when the path changes or the first page reloads. */
export function usePaged<T>(path: string | null) {
  const first = useGet<Page<T>>(path);
  const [more, setMore] = useState<{ path: string | null; from: unknown; items: T[]; next: string | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const live = more && more.path === path && more.from === first.data ? more : null;
  const next = live ? live.next : first.data?.next ?? null;
  const items = first.data ? (live ? [...first.data.items, ...live.items] : first.data.items) : undefined;
  const loadMore = async () => {
    if (!path || !next) return;
    setBusy(true);
    try {
      const page = await get<Page<T>>(path + (path.includes('?') ? '&' : '?') + 'cursor=' + encodeURIComponent(next));
      setMore({ path, from: first.data, items: [...(live?.items ?? []), ...page.items], next: page.next });
    } finally { setBusy(false); }
  };
  return { items, next, loadMore, busy, error: first.error, loading: first.loading, reload: first.reload };
}

const waiting = new Set<() => void>();
/** The same person is back. "Sign in first" beside a button is no longer true. */
export function sessionBack() { waiting.forEach((f) => f()); }

/** Runs one action at a time and keeps its error for display beside the button. */
export function useAction<A extends unknown[]>(fn: (...a: A) => Promise<unknown>) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const ref = useRef(fn);
  useEffect(() => { ref.current = fn; });
  useEffect(() => { const f = () => setError((e: unknown) => (isSignedOut(e) || isHandedOver(e) ? null : e)); waiting.add(f); return () => { waiting.delete(f); }; }, []);
  const running = useRef(false);
  const run = useCallback(async (...a: A): Promise<boolean> => {
    if (running.current) return false;
    running.current = true;
    setBusy(true);
    setError(null);
    try { await ref.current(...a); return true; } catch (e) { setError(e); return false; } finally { running.current = false; setBusy(false); }
  }, []);
  const clear = useCallback(() => setError(null), []);
  return { run, busy, error, clear };
}

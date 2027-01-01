// What somebody types belongs to something on the page: a passage, an answer, a question in a dialog. Another person or the machine can take that
// away while they type. The words are then put here and shown at the top of the page, until they are dropped or the page is left. In memory only.
import { useSyncExternalStore } from 'react';
import { whoIsHere } from './owner';
import { pathNow } from './router';
import { onLeave } from './session';

export interface Words { label: string; text: string }
export interface Aside extends Words { id: number; /** What it was typed in. */ from: string; path: string }
/** Where and for whom something was opened. */
export interface Spot { path: string; owner: string | null }
export const spotNow = (): Spot => ({ path: pathNow(), owner: whoIsHere() });

let list: readonly Aside[] = [], last = 0;
const subs = new Set<() => void>();
const put = (next: readonly Aside[]) => { list = next; subs.forEach((f) => f()); };
/** Nothing is kept for somebody who has left the page: they were asked before. Nor for the next person. */
export function setAside(at: Spot, from: string, words: readonly Words[]) {
  const now = spotNow(), some = words.filter((w) => w.text.trim());
  if (some.length && at.path === now.path && at.owner === now.owner) put([...list, ...some.map((w) => ({ ...w, id: ++last, from, path: at.path }))]);
}
export const dropAside = (id: number) => put(list.filter((x) => x.id !== id));
/** The page is another one now. */
export const forgetAsideOf = (path: string) => { if (list.some((x) => x.path !== path)) put(list.filter((x) => x.path === path)); };
export const useAsides = () => useSyncExternalStore((f) => { subs.add(f); return () => { subs.delete(f); }; }, () => list);
onLeave(() => put([]));

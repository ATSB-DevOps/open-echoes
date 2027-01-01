// Nothing that somebody types while a request is on its way is lost. There are two ways. What can be saved again takes the typing on: the save
// counts only for what was sent, and the rest stays in its box as not saved. What goes on record with the request, or would be made twice, takes
// no typing until the answer is there.
import { useLayoutEffect, useRef, useState } from 'react';
import { useAction } from './query';

const same = (a: unknown, b: unknown) => Object.is(a, b) || JSON.stringify(a) === JSON.stringify(b);
/**
 * What is left of a draft after `sent` was stored: null when nothing was added since, and otherwise what stands there now, to be saved on top of
 * what the server has. A draft that was dropped or replaced meanwhile stays as it is.
 */
export function left<D extends object>(now: D | null, sent: D, typed: readonly (keyof D)[], stored: Partial<D>, is: (now: D) => boolean = () => true): D | null {
  if (!now || !is(now)) return now;
  const more = typed.filter((k) => !same(now[k], sent[k]));
  return more.length ? { ...now, ...stored, ...Object.fromEntries(more.map((k) => [k, now[k]])) } : null;
}
/** For a form that changes something and then closes. It stays open while it holds more than what was sent; `more` says so. */
export function useSave<V>(value: V, store: (v: V) => Promise<unknown>, done: () => void) {
  const now = useRef(value);
  useLayoutEffect(() => { now.current = value; });
  const [more, setMore] = useState(false);
  const act = useAction(async () => {
    const sent = now.current;
    setMore(false);
    await store(sent);
    if (same(now.current, sent)) done(); else setMore(true);
  });
  return { ...act, more };
}
/** Takes no typing and no choices in a form, but leaves the cursor where it is. Returns what opens it again. */
export function lockForm(form: HTMLFormElement): () => void {
  const texts = [...form.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>('input, textarea')].filter((x) => !x.readOnly);
  for (const x of texts) x.readOnly = true;
  // Boxes, choices and lists know no "read only".
  const stop = (e: Event) => {
    const at = e.target as HTMLElement;
    if (at.closest('.dialog-actions, .form-actions')) return;
    if (at.closest('select, label, input[type=checkbox], input[type=radio], input[type=file]') && !(e instanceof KeyboardEvent && e.key === 'Tab')) e.preventDefault();
  };
  const on = ['mousedown', 'click', 'keydown'] as const;
  for (const n of on) form.addEventListener(n, stop, true);
  return () => { for (const x of texts) x.readOnly = false; for (const n of on) form.removeEventListener(n, stop, true); };
}

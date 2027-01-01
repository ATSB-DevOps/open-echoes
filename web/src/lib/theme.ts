import { useSyncExternalStore } from 'react';

export type ThemeChoice = 'system' | 'light' | 'dark';
const KEY = 'echoes.theme';
const dark = matchMedia('(prefers-color-scheme: dark)');
const listeners = new Set<() => void>();

function read(): ThemeChoice {
  try {
    const v = localStorage.getItem(KEY);
    if (v === 'light' || v === 'dark') return v;
  } catch { /* fall through to the system setting */ }
  return 'system';
}
let choice = read();

function apply() {
  const shown = choice === 'system' ? (dark.matches ? 'dark' : 'light') : choice;
  document.documentElement.dataset.theme = shown;
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', shown === 'dark' ? '#14201e' : '#15463c');
  listeners.forEach((f) => f());
}
dark.addEventListener('change', apply);
apply();

export function setTheme(next: ThemeChoice) {
  choice = next;
  try {
    if (next === 'system') localStorage.removeItem(KEY); else localStorage.setItem(KEY, next);
  } catch { /* the choice lasts for this visit only */ }
  apply();
}
const sub = (f: () => void) => { listeners.add(f); return () => { listeners.delete(f); }; };
export const useThemeChoice = () => useSyncExternalStore(sub, () => choice);
/** The theme on screen now; canvases redraw when it changes. */
export const useShownTheme = () => useSyncExternalStore(sub, () => document.documentElement.dataset.theme ?? 'light');

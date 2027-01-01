import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react';

export type Lang = 'en' | 'ms';
const KEY = 'echoes.lang';

let current: Lang = 'en';
export const getLang = (): Lang => current;

/** Both languages sit side by side at the point of use, so a missing translation is a type error. */
export type T = (en: string, ms: string) => string;
/** For text built outside React (labels in tables of constants). */
export const say: T = (en, ms) => (current === 'ms' ? ms : en);

function initial(): Lang {
  try {
    const saved = localStorage.getItem(KEY);
    if (saved === 'en' || saved === 'ms') return saved;
  } catch { /* storage can be blocked; the browser language is a good default */ }
  return navigator.language.toLowerCase().startsWith('ms') ? 'ms' : 'en';
}

const Ctx = createContext<{ lang: Lang; setLang: (l: Lang) => void; t: T } | null>(null);

export function LangProvider({ children }: { children: ReactNode }) {
  const [lang, set] = useState<Lang>(() => (current = initial()));
  const setLang = useCallback((l: Lang) => {
    current = l;
    try { localStorage.setItem(KEY, l); } catch { /* the choice lasts for this visit only */ }
    set(l);
  }, []);
  useEffect(() => { document.documentElement.lang = lang; }, [lang]);
  const value = useMemo(() => ({ lang, setLang, t: (en: string, ms: string) => (lang === 'ms' ? ms : en) }), [lang, setLang]);
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useLang() {
  const v = useContext(Ctx);
  if (!v) throw new Error('LangProvider is missing');
  return v;
}
export const useT = (): T => useLang().t;

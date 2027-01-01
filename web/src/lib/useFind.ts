import { useEffect, useMemo, useState } from 'react';
import type { build } from './localIndex';

export function useFind(rows: readonly string[], open: boolean, query: string) {
  const [make, setMake] = useState<typeof build>();
  useEffect(() => {
    if (!open) return;
    let active = true;
    void import('./localIndex').then((m) => { if (active) setMake(() => m.build); });
    return () => { active = false; };
  }, [open]);
  const search = useMemo(() => open && make ? make(rows) : null, [open, make, rows]);
  return useMemo(() => search?.(query) ?? [], [search, query]);
}

export function useFilter<T>(rows: readonly T[] | undefined, query: string, read: (row: T) => string) {
  const active = !!query.trim();
  const texts = useMemo(() => active ? rows?.map(read) ?? [] : [], [rows, active, read]);
  const hits = useFind(texts, active, query);
  return active ? hits.map((h) => rows![h.index]!) : rows ?? [];
}

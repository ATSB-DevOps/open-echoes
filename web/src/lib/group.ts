/** Groups in order of first appearance. (Map.groupBy is missing from phones a few years old.) */
export function groupBy<T, K>(list: readonly T[], key: (x: T) => K): Map<K, T[]> {
  const out = new Map<K, T[]>();
  for (const x of list) { const k = key(x); const g = out.get(k); if (g) g.push(x); else out.set(k, [x]); }
  return out;
}

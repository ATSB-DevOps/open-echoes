import type { SignerRole } from './types';

/** Who was given this device to sign. It is kept in this tab over the reload that hands it over, a sign-in included, so that the officer is asked when it comes back without a signature. */
export interface Awaited { owner: string; id: string; version: number; role: SignerRole }
const KEY = 'echoes.awaited';
export const awaitSigner = (a: Awaited) => { try { sessionStorage.setItem(KEY, JSON.stringify(a)); } catch { /* the page then only says who has not signed */ } };
export const forgetSigner = () => { try { sessionStorage.removeItem(KEY); } catch { /* nothing was kept */ } };
/** Nothing of this kind stays for the next person. */
export function forgetSignerOfOthers(owner: string) { try { const a = JSON.parse(sessionStorage.getItem(KEY) ?? 'null') as Awaited | null; if (a?.owner !== owner) sessionStorage.removeItem(KEY); } catch { forgetSigner(); } }
export function awaitedSigner(owner: string, id: string): Awaited | null {
  try { const a = JSON.parse(sessionStorage.getItem(KEY) ?? 'null') as Awaited | null; return a && a.owner === owner && a.id === id ? a : null; } catch { return null; }
}

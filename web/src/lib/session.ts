import { createContext, useContext } from 'react';
import type { Me, Status } from './types';

export interface SessionValue { me: Me; status: Status; refresh: () => Promise<void>; signOut: () => Promise<void>; /** The device goes to a witness or an interpreter. */ handOver: () => void }
export const SessionCtx = createContext<SessionValue | null>(null);
export function useSession(): SessionValue {
  const v = useContext(SessionCtx);
  if (!v) throw new Error('No session');
  return v;
}
/**
 * How a session ended: the server said so, this page has counted it out by itself, or something that was allowed only until now has run out
 * and nobody can be asked.
 */
export type Ending = 'said' | 'idle' | 'apart';
const forgetters = new Set<() => void>();
/** What a module keeps in memory about one person's work is dropped when that person leaves. */
export const onLeave = (forget: () => void) => { forgetters.add(forget); };
export const forgetAll = () => { forgetters.forEach((f) => f()); };

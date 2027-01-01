// Whose this page is. Apart from the rest, because the worker that reads recordings needs it too.

/** Only the id of the last person signed in here, so that a recording made offline belongs to someone. */
export const OWNER = 'echoes.owner';
let here: string | null = null;
/** This page is open for this account now. */
export const rememberOwner = (id: string) => { here = id; try { localStorage.setItem(OWNER, id); } catch { /* offline recording is then not offered */ } };
/** Nobody is signed in any more. Who it was stays, for a recording without a network. */
export const ownerLeft = () => { here = null; };
export const lastOwner = () => { try { return localStorage.getItem(OWNER); } catch { return null; } };
export const whoIsHere = () => here;
/** Whether this account, and no other, is signed in: in this page, and by the word of the other tabs, which share the session. */
export function isHere(owner: string): boolean { const last = lastOwner(); return here === owner && (last === null || last === owner); }
/** Whether this page is open for somebody else. While nobody is signed in, it is not. */
export const isAnother = (owner: string) => here !== null && !isHere(owner);

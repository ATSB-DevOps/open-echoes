// The end of a session as this page can know it by itself. A session ends after half an hour without use. Without a network, or on a device that
// slept, no answer says so, and what was open would stay in sight for whoever comes by. So each page counts from the last answer that the server
// gave to something a person did, and closes itself.

/** The server notes use at most every 30 seconds, so its half hour may have begun that much before the answer. */
export const IDLE_MS = 30 * 60_000 - 30_000;
/** What a page may stay open that does not know when it was last used: long enough to ask. */
const UNKNOWN_MS = 60_000;
/** When the account of this device was last used, for the other tabs: they share the session. Only an id and a time. */
export const USED = 'echoes.used';
export interface Moment { /** By the clock on the wall, which goes on while the device sleeps. */ wall: number; /** By the browser's own, which nobody can set. */ own: number }
export const nowBoth = (): Moment => ({ wall: Date.now(), own: performance.now() });
const since = (m: Moment, now = nowBoth()) => Math.max(now.wall - m.wall, now.own - m.own);

let last: Moment | null = null;
let owner: string | null = null;
/** While a witness has the device only the signature counts as use, as on the server. */
let lent = false;
let written = 0;

function share(m: Moment) {
  if (!owner || Math.abs(m.wall - written) < 5000) return;
  written = m.wall;
  try { localStorage.setItem(USED, JSON.stringify({ owner, at: m.wall })); } catch { /* then each tab only knows about itself */ }
}
function shared(): number | null {
  try { const u = JSON.parse(localStorage.getItem(USED) ?? 'null') as { owner?: unknown; at?: unknown } | null; return u && u.owner === owner && typeof u.at === 'number' && u.at <= Date.now() ? u.at : null; } catch { return null; }
}
/** The server has answered something that counts as use. `asked` is when it was asked, not when the answer came. */
export function used(asked: Moment, path: string) {
  if (/^\/(status|setup|auth\/)/.test(path) || (lent && !path.endsWith('/sign'))) return;
  if (last && asked.own < last.own) return;
  last = asked;
  share(asked);
}
/** This page is open for this person, or for a witness who was given it by them. */
export function openFor(id: string | null, handed = false) {
  if (id && id !== owner) { owner = id; written = 0; }
  const now = nowBoth();
  if (handed) {
    // The server counts anew from the handover, and says when it ends. This is for when it cannot be asked, or the clock of the device is wrong.
    if (!lent || !last) last = now;
    lent = true;
    return;
  }
  lent = false;
  if (last && since(last, now) < IDLE_MS) share(last);
  else if (over()) last = { wall: now.wall - IDLE_MS + UNKNOWN_MS, own: now.own - IDLE_MS + UNKNOWN_MS };
}
/** The time is up: nobody has used this session for so long that it has ended, whether or not anybody could say so. */
export function over(): boolean {
  const now = nowBoth();
  if (last && since(last, now) < (lent ? IDLE_MS + UNKNOWN_MS : IDLE_MS)) return false;
  // Another tab may have been used meanwhile.
  const at = shared();
  if (at === null || now.wall - at >= IDLE_MS || (last && at <= last.wall)) return true;
  last = { wall: at, own: now.own - (now.wall - at) };
  return false;
}
/** Nobody is signed in any more, here and in the other tabs. */
export function closed() { last = null; owner = null; lent = false; written = 0; try { localStorage.removeItem(USED); } catch { /* nothing was kept */ } }

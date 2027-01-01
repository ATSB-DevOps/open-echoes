import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

/** One browser: the tabs share its storage, and each has its own copy of the module. */
const store = new Map<string, string>();
let wall = 0, own = 0;
const tab = async () => { vi.resetModules(); return import('../../src/lib/idle'); };
const MIN = 60_000;
const pass = (ms: number, asleep = false) => { wall += ms; if (!asleep) own += ms; };
beforeEach(() => {
  store.clear(); wall = Date.parse('2026-12-26T01:00:00Z'); own = 5000;
  vi.stubGlobal('localStorage', { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, x: string) => void store.set(k, x), removeItem: (k: string) => void store.delete(k) });
  vi.spyOn(Date, 'now').mockImplementation(() => wall); vi.spyOn(performance, 'now').mockImplementation(() => own);
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

describe('the end of a session that nobody can announce', () => {
  it('comes before the half hour of the server, counted from when it was asked', async () => {
    const t = await tab(), asked = t.nowBoth(); pass(20_000); t.used(asked, '/me'); t.openFor('a'); pass(29 * MIN); expect(t.over()).toBe(false); pass(10_000); expect(t.over()).toBe(true);
  });
  it('comes while the device sleeps, and also when its clock is set back', async () => {
    const t = await tab(); t.used(t.nowBoth(), '/me'); t.openFor('a'); pass(31 * MIN, true); expect(t.over()).toBe(true);
    const u = await tab(); store.clear(); u.used(u.nowBoth(), '/me'); u.openFor('a'); pass(31 * MIN); wall -= 600 * MIN; expect(u.over()).toBe(true);
  });
  it('is put off by use, but not by signing-in questions or by a slower answer to an older one', async () => {
    const t = await tab(); t.used(t.nowBoth(), '/me'); t.openFor('a'); pass(20 * MIN); const old = t.nowBoth(); pass(MIN); t.used(t.nowBoth(), '/items'); t.used(old, '/x'); pass(29 * MIN); expect(t.over()).toBe(false);
    t.used(t.nowBoth(), '/status'); t.used(t.nowBoth(), '/auth/login'); pass(MIN); expect(t.over()).toBe(true);
  });
  it('is put off by use in another tab of the same person, and of nobody else', async () => {
    const a = await tab(); a.used(a.nowBoth(), '/me'); a.openFor('a'); const b = await tab(); b.used(b.nowBoth(), '/me'); b.openFor('a'); pass(25 * MIN); b.used(b.nowBoth(), '/items'); pass(6 * MIN); expect(a.over()).toBe(false); expect(b.over()).toBe(false); pass(24 * MIN); expect(a.over()).toBe(true); expect(b.over()).toBe(true);
    const c = await tab(); c.used(c.nowBoth(), '/me'); c.openFor('c'); pass(MIN); expect(a.over()).toBe(true);
  });
  it('ignores a mark from the future', async () => { const t = await tab(); t.used(t.nowBoth(), '/me'); t.openFor('a'); pass(31 * MIN); store.set(t.USED, JSON.stringify({ owner: 'a', at: wall + 5 * MIN })); expect(t.over()).toBe(true); });
  it('leaves a page that does not know when it was last used a minute to ask', async () => { const t = await tab(); t.openFor('a'); expect(t.over()).toBe(false); pass(61_000); expect(t.over()).toBe(true); });
  it('is counted anew from a handover and from the signature, not from reading', async () => {
    const t = await tab(); t.used(t.nowBoth(), '/me'); t.openFor('a'); pass(20 * MIN); t.openFor(null, true); pass(29 * MIN); t.used(t.nowBoth(), '/statements/1'); expect(t.over()).toBe(false); t.openFor(null, true); pass(3 * MIN); expect(t.over()).toBe(true);
    t.used(t.nowBoth(), '/statements/1/sign'); expect(t.over()).toBe(false);
    pass(20 * MIN); const asked = t.nowBoth(); t.openFor('a'); t.used(asked, '/me'); pass(29 * MIN); expect(t.over()).toBe(false);
  });
  it('is over at once in every tab after signing out', async () => { const t = await tab(); t.used(t.nowBoth(), '/me'); t.openFor('a'); t.closed(); expect(store.has(t.USED)).toBe(false); expect(t.over()).toBe(true); });
});

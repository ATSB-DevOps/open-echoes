import { expect, it, vi } from 'vitest';
import { recorder, type RecorderSnap } from '../../src/lib/recorder';
import { troubles } from '../../src/lib/trouble';

vi.mock('../../src/lib/vault', async (real) => ({ ...(await real<object>()), noteGaps: () => Promise.resolve() }));
interface Inside { set(x: Partial<RecorderSnap>): void; since: number | null; clock: { now: () => number }; sound: { ms: number }; look: () => void }

it('announces a loss after one that was seen came after all', async () => {
  vi.stubGlobal('window', { addEventListener: () => {}, removeEventListener: () => {} }); vi.stubGlobal('document', { visibilityState: 'visible' }); vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => {}, removeItem: () => {} });
  const r = recorder as unknown as Inside; r.set({ state: 'recording', id: 'a' }); r.since = 0;
  const at = (now: number, sound: number) => { r.clock.now = () => now; r.sound.ms = sound; r.set({ saved_ms: sound }); r.look(); };
  at(1100, 1000); for (let i = 2; i <= 6; i++) at(i * 1000 + 1900, i * 1000);
  expect(troubles(recorder.get())).toEqual(['gap']); await recorder.seen(); expect(troubles(recorder.get())).toEqual([]);
  at(9900, 9800); expect(recorder.get().gaps).toEqual([]);
  for (let i = 1; i <= 4; i++) at(12_000 + i * 1000, 9800 + i * 1000);
  expect(recorder.get().gaps).toHaveLength(1); expect(troubles(recorder.get())).toEqual(['gap']);
});

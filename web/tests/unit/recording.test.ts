import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import type { RecorderSnap } from '../../src/lib/recorder';
import { opusMs, SoundLength } from '../../src/lib/sound';
import { troubles } from '../../src/lib/trouble';
import { Clock, less, Watch } from '../../src/lib/watch';

const fixture = (n: string) => new Uint8Array(readFileSync(new URL('./fixtures/' + n, import.meta.url)));
const noise = (n: number) => new Uint8Array(n).map((_, i) => (i * 97 + 13) & 255);
describe('how much sound is stored', () => {
  it('reads the length of an Opus packet', () => { expect(opusMs(0x78 | 0, 0)).toBe(20); expect(opusMs((31 << 3) | 0, 0)).toBe(20); expect(opusMs((3 << 3) | 1, 0)).toBe(120); expect(opusMs((28 << 3) | 3, 4)).toBe(10); });
  // Both files hold 3.2 seconds of a tone. The clock that is handed in says a minute for every piece, and is not believed.
  it.each(['tone.webm', 'tone.mp4'])('counts the sound in %s, wherever the pieces are cut', (name) => {
    const all = fixture(name);
    for (const size of [1, 7, 500, 4000, all.length]) { const l = new SoundLength(); for (let i = 0; i < all.length; i += size) l.add(all.slice(i, i + size), 60_000); expect(l.ms, size + ' bytes at a time').toBeGreaterThan(3150); expect(l.ms).toBeLessThan(3300); }
  });
  it('goes by the clock for a format it cannot read, but counts no gap as sound', () => {
    const l = new SoundLength(); for (let i = 0; i < 10; i++) l.add(noise(12_000), 1000); expect(l.ms).toBe(10_000);
    l.add(noise(12_000), 20_000); expect(l.ms).toBeLessThan(11_500); const before = l.ms; l.add(noise(60_000), 5000); expect(Math.round(l.ms - before)).toBeGreaterThan(4500);
  });
  it('goes on by the clock when a stream breaks off in the middle', () => { const l = new SoundLength(); l.add(fixture('tone.webm').slice(0, 3000), 1000); const had = l.ms; l.add(noise(3000), 1000); expect(l.ms).toBeGreaterThan(had + 900); });
});

/** A second of sound a second. `tick`: how often the page gets to look. */
function run(w: Watch, seconds: number, o: { tick?: number; sound?: (s: number) => number; store?: (ms: number) => number } = {}) {
  const said: { at: number; stalled: boolean; gap: number }[] = [], sound = o.sound ?? ((s) => s);
  for (let ms = 0; ms <= seconds * 1000; ms += o.tick ?? 250) { const got = Math.floor(sound(ms / 1000)) * 1000, r = w.look(ms, ms, got, o.store ? o.store(got) : got); if (r.stalled || r.gap) said.push({ at: ms / 1000, stalled: r.stalled, gap: r.gap?.ms ?? 0 }); }
  return said;
}
describe('the watch over the stored sound', () => {
  it('says nothing while all is well', () => expect(run(new Watch(), 60)).toEqual([]));
  it('speaks up soon after the sound stops, and keeps saying it', () => { const said = run(new Watch(), 30, { sound: (s) => Math.min(s, 10) }); expect(said[0]!.at).toBeGreaterThan(13); expect(said[0]!.at).toBeLessThan(14.5); expect(said.at(-1)).toMatchObject({ at: 30, stalled: true }); });
  it('speaks up when the sound comes but is not stored', () => expect(run(new Watch(), 20, { store: (got) => Math.min(got, 5000) })[0]!.at).toBeLessThan(10));
  it('says nothing when a hidden tab looks only once a minute, or was busy for ten seconds and then gets all of it', () => {
    expect(run(new Watch(), 600, { tick: 60_000 })).toEqual([]);
    const late = new Watch(); late.look(5000, 5000, 5000, 5000); for (let ms = 11_000; ms < 13_000; ms += 250) expect(late.look(ms, ms, 5000, 5000).stalled).toBe(false); expect(late.look(13_600, 13_600, 5000, 5000).stalled).toBe(true);
    const away = new Watch(); away.look(5000, 5000, 5000, 5000); away.look(65_000, 65_000, 5000, 5000); expect(away.look(125_000, 125_000, 5000, 5000).stalled).toBe(true);
    const w = new Watch(); w.look(0, 0, 0, 0); w.look(5000, 5000, 5000, 5000); expect(w.look(15_000, 15_000, 5000, 5000).stalled).toBe(false); expect(w.look(15_100, 15_100, 15_000, 15_000)).toEqual({ stalled: false, gap: null });
  });
  it('records a gap once the sound goes on, with its place and length, and is content afterwards', () => {
    const w = new Watch(), said = run(w, 60, { sound: (s) => (s < 10 ? s : s < 20 ? 10 : s - 10) }), gaps = said.filter((x) => x.gap); expect(gaps).toHaveLength(1); expect(gaps[0]!.gap).toBeGreaterThan(8500); expect(gaps[0]!.gap).toBeLessThan(10_500); expect(said.at(-1)!.at).toBeLessThan(24); expect(w.end(60_000, 50_000)).toBe(0);
  });
  it('adds up many short holes, and places them before the moment at which it noticed', () => {
    // A tenth of the sound is lost between 0:10 and 0:40, never more than a tenth of a second at once.
    const w = new Watch(), gaps: { ms: number; at_ms: number }[] = []; let lost = 0;
    for (let ms = 1000; ms <= 60_000; ms += 1000) { lost = Math.min(3000, Math.max(0, (ms - 10_000) / 10)); const r = w.look(ms + 80, ms + 80, ms - lost, ms - lost); expect(r.stalled).toBe(false); if (r.gap) gaps.push(r.gap); }
    const all = gaps.reduce((n, g) => n + g.ms, 0); expect(all).toBeGreaterThan(1500); expect(all).toBeLessThanOrEqual(3000); expect(gaps[0]!.at_ms).toBeGreaterThan(23_000); expect(gaps[0]!.at_ms).toBeLessThan(26_000);
  });
  it('notices a hole of two seconds, but not a page that is slow for a while', () => {
    expect(run(new Watch(), 30, { sound: (s) => (s < 10 ? s : Math.max(10, s - 2)) }).filter((x) => x.gap)).toHaveLength(1);
    const w = new Watch(), late = [80, 1560, 900, 80, 1700, 1560, 80, 80]; late.forEach((l, i) => expect(w.look((i + 1) * 1000 + l, (i + 1) * 1000 + l, (i + 1) * 1000, (i + 1) * 1000).gap).toBeNull());
  });
  it('allows the two clocks to drift apart for hours', () => { const w = new Watch(); for (let s = 1; s <= 4 * 3600; s++) expect(w.look(s * 1000 + 80, s * 1000 + 80, s * 999.91, s * 999.91).gap).toBeNull(); expect(w.end(4 * 3_600_000, 4 * 3_600_000 * 0.99991)).toBe(0); });
  it('takes back what came after all', () => {
    const w = new Watch(); let gap = 0, back = 0; for (let s = 1; s <= 30; s++) { const got = (s < 5 ? s : s < 20 ? s - 3 : s) * 1000, r = w.look(s * 1000 + 80, s * 1000 + 80, got, got); gap += r.gap?.ms ?? 0; back += r.back ?? 0; }
    expect(gap).toBeGreaterThan(2900); expect(back).toBeCloseTo(gap); expect(w.end(30_000, 30_000)).toBe(0);
    const at = (at_ms: number, ms: number) => ({ at_ms, ms, noticed: '', reason: 'storing_behind' as const }); expect(less([at(1, 4000), at(2, 1500)], 2000)).toEqual([at(1, 3500)]); expect(less([at(1, 4000)], 4000)).toEqual([]);
  });
  it('names what is missing at the end', () => { expect(new Watch().end(30_000, 29_200)).toBe(0); expect(new Watch().end(30_000, 28_000)).toBe(2000); expect(new Watch().end(30_000, 12_000)).toBe(18_000); });
  it('counts the time a device slept, whichever clock stood still, and no small correction of the clock', () => {
    let own = 0, wall = 1e12; const c = new Clock(() => own, () => wall); c.now(); own += 1000; wall += 1000; expect(c.now()).toBe(1000); own += 200; wall += 60_200; expect(c.now()).toBe(61_200); own += 1000; wall += 2500; expect(c.now()).toBe(62_200); own += 1000; wall -= 50_000; expect(c.now()).toBe(63_200);
  });
});
describe('what is said about a recording', () => {
  const r = (x: Partial<RecorderSnap>): RecorderSnap => ({ state: 'recording', id: 'a', channels: 1, problem: null, saved_ms: 0, slow: false, stalled: null, muted: null, quiet: false, gaps: [], gapsSeen: 0, stopped: null, ...x });
  const gap = { at_ms: 1, ms: 5000, noticed: '' }, stopped = { why: 'microphone' as const, at: '', seen: false, id: 'b', owner: 'me', kept_ms: 1 };
  it('names the worst first, and never forgets one that stopped by itself', () => {
    expect(troubles(r({}))).toEqual([]); expect(troubles(r({ quiet: true, muted: 'x', stalled: 'y' }))).toEqual(['stalled']); expect(troubles(r({ quiet: true, stopped }))).toEqual(['quiet', 'stopped']);
    expect(troubles(r({ gaps: [gap] }))).toEqual(['gap']); expect(troubles(r({ gaps: [gap], gapsSeen: 1 }))).toEqual([]); expect(troubles(r({ state: 'idle', stopped }))).toEqual(['stopped']); expect(troubles(r({ state: 'idle', problem: 'denied' }))).toEqual([]);
  });
});

import { describe, expect, it } from 'vitest';
import { captureOf, marksFor, missingIn, missingText, placed, shorten } from '../../src/lib/capture';
import type { Capture, Missing } from '../../src/lib/types';
import { spots, tell } from '../../src/lib/warnings';
import { Watch } from '../../src/lib/watch';

const gap = (at_ms: number, ms: number, reason: Missing['reason'] = 'storing_behind') => ({ at_ms, ms, reason, noticed: '2026-12-26T01:01:00.000Z' });
const rec = { created_at: '2026-12-26T01:00:00.000Z', ended_at: '2026-12-26T01:10:00.000Z', duration_ms: 60_000 };
describe('what this device reports about a recording', () => {
  it('sends an empty list when nothing is missing, and a reason only when nobody stopped it', () => {
    expect(captureOf(rec)).toEqual({ started_at: rec.created_at, ended_at: rec.ended_at, ended_by: 'person', missing: [] });
    const why = (w: 'microphone' | 'recorder' | 'error' | 'crashed') => captureOf({ ...rec, stopped: { why: w, at: rec.ended_at, seen: true } }); expect((['microphone', 'recorder', 'error', 'crashed'] as const).map((w) => why(w)!.reason)).toEqual(['microphone_lost', 'recorder_stopped', 'recorder_error', 'crashed']); expect(why('error')!.ended_by).toBe('itself');
  });
  it('counts as if nothing were missing, and finds the same places in the file as the server', () => {
    const list = missingIn({ duration_ms: 20_000, gaps: [gap(1000, 4000), gap(5000, 500, 'device_asleep')], mutes: [{ from: 6000, to: 7000 }] });
    expect(list).toEqual([{ start_ms: 1000, end_ms: 5000, reason: 'storing_behind' }, { start_ms: 6000, end_ms: 7000, reason: 'microphone_muted' }, { start_ms: 9000, end_ms: 9500, reason: 'device_asleep' }]); expect(placed(list).map((m) => m.at_ms)).toEqual([1000, 2000, 5000]);
  });
  it('never lets two stretches overlap: no silence is claimed where no sound was stored', () => {
    expect(missingIn({ duration_ms: 10_000, gaps: [gap(3000, 2000)], mutes: [{ from: 2000, to: 6000 }] })).toEqual([{ start_ms: 2000, end_ms: 3000, reason: 'microphone_muted' }, { start_ms: 3000, end_ms: 5000, reason: 'storing_behind' }, { start_ms: 5000, end_ms: 6000, reason: 'microphone_muted' }]);
    // Still muted when it ended, or when the browser died.
    expect(missingIn({ duration_ms: 10_000, mutes: [{ from: 1000, to: 1000 }, { from: 8000, to: null }] })).toEqual([{ start_ms: 8000, end_ms: 10_000, reason: 'microphone_muted' }]);
  });
  it('joins the closest neighbours when there are more than the server takes', () => {
    const many = Array.from({ length: 1500 }, (_, i) => gap(i * 100, 10)), c = captureOf({ ...rec, duration_ms: 160_000, gaps: many })!; expect(c.missing).toHaveLength(1000); c.missing.forEach((m, i) => { expect(m.end_ms).toBeGreaterThan(m.start_ms); if (i) expect(m.start_ms).toBeGreaterThanOrEqual(c.missing[i - 1]!.end_ms); });
    const at = (start_ms: number, end_ms: number, reason: Missing['reason'] = 'storing_behind') => ({ start_ms, end_ms, reason }); expect(shorten([at(0, 10), at(500, 510), at(520, 530, 'unknown'), at(531, 540, 'microphone_muted')], 3)).toEqual([at(0, 10), at(500, 530, 'unknown'), at(531, 540, 'microphone_muted')]);
  });
  it('is never refused because the clock of the device was set meanwhile', () => {
    const back = captureOf({ ...rec, ended_at: '2026-12-26T00:30:00.000Z' })!; expect(Date.parse(back.ended_at) - Date.parse(back.started_at)).toBe(60_000);
    const far = captureOf({ ...rec, created_at: '2021-01-01T00:00:00.000Z' })!; expect(far.started_at).toBe('2026-12-26T01:09:00.000Z');
  });
  it('says nothing about a recording from an earlier version of which nothing is known', () => { expect(captureOf({ created_at: rec.created_at, duration_ms: 5 })).toBeNull(); expect(captureOf({ created_at: rec.created_at, duration_ms: 5, gaps: [gap(1, 5000)] })!.missing).toHaveLength(1); });
  it('says how long it was paused, also 0, and leaves it out when nobody counted', () => {
    expect(captureOf({ ...rec, paused_ms: 0 })!.paused_ms).toBe(0); expect('paused_ms' in captureOf(rec)!).toBe(false);
    // Clock set back: the length that is taken instead holds the pause too, so that sound and pause together fit in.
    const back = captureOf({ ...rec, ended_at: '2026-12-26T00:30:00.000Z', paused_ms: 90_000 })!; expect(Date.parse(back.ended_at) - Date.parse(back.started_at)).toBe(150_000);
  });
  it('names a cause only when it knows one', () => {
    const lose = (more: { slept?: number; look?: boolean }) => { const w = new Watch(); let said; for (let ms = 0; ms <= 40_000; ms += 250) { if (more.look && ms > 10_000 && ms < 20_000) continue; const got = Math.floor(ms < 10_000 ? ms / 1000 : Math.max(10, ms / 1000 - 10)) * 1000; said ??= w.look(ms, ms, got, got, ms >= 20_000 ? more.slept ?? 0 : 0).gap; } return said?.reason; };
    expect(lose({})).toBe('storing_behind'); expect(lose({ slept: 10_000, look: true })).toBe('device_asleep'); expect(lose({ look: true })).toBe('unknown');
  });
});
describe('what a device reported, on the page of the item', () => {
  const c: Capture = { reported_by: 'device', started_at: '', ended_at: '', ended_by: 'itself', reason: 'microphone_lost', missing_ms: 0, missing: placed([{ start_ms: 0, end_ms: 100, reason: 'unknown' }, { start_ms: 5100, end_ms: 9100, reason: 'storing_behind' }, { start_ms: 12_100, end_ms: 14_100, reason: 'microphone_muted' }]) };
  it('stands where it belongs in the text', () => {
    const m = marksFor(c, [{ start_ms: 200 }, { start_ms: 4000 }, { start_ms: null }, { start_ms: 5000 }, { start_ms: 9000 }], false); expect([...m].map(([at, l]) => [at, l.length])).toEqual([[0, 1], [2, 1], [4, 1], [5, 1]]); expect(m.get(5)![0]!.text).toMatch(/ended by itself here.*unplugged/); expect(marksFor(c, [], false).size).toBe(0); expect(marksFor(null, [{ start_ms: 0 }], false).size).toBe(0);
  });
  it('says whether it is silent there or not in the recording at all', () => { expect(missingText(c.missing[1]!)).toBe('About 4 s of sound is missing. This was noticed at 0:05. The device could not keep up. It can be missing in short pieces, spread over the time before that.'); expect(missingText({ ...c.missing[1]!, at_ms: 30_000 }, false, [c.missing[1]!, c.missing[2]!])).toMatch(/noticed at 0:30\..* spread between 0:05 and 0:30\.$/); expect(missingText(c.missing[2]!)).toBe('The microphone was off for 2 s from 0:08. The recording is silent there.'); });
  it('warns with what the device said, and leads to the places', () => {
    const w = (params: Record<string, unknown>) => ({ code: 'recording_interrupted', params }); expect(tell(w({ missing: 2, missing_ms: 74_000, ended_by_itself: true })).what).toBe('The recording device reported: about 1 min 14 s of sound is missing or silent, noticed at 2 places, and the recording ended by itself.');
    expect(tell(w({ missing: 0, missing_ms: 0, ended_by_itself: true })).what).toBe('The recording device reported: the recording ended by itself.'); expect(tell(w({})).what).toBe('The recording device reported: the recording was interrupted.'); expect(spots(w({}), c)).toEqual([{ ms: 0 }, { ms: 5000 }, { ms: 8000 }]); expect(spots(w({}))).toEqual([]);
  });
});

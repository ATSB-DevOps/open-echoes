import { afterAll, beforeEach, describe, expect, it, vi } from 'vitest';

/** Every calendar day is the Malaysian one, or the one that was written, wherever the browser is. */
const home = process.env.TZ;
afterAll(() => { process.env.TZ = home; vi.useRealTimers(); });
describe.each(['Asia/Kuala_Lumpur', 'America/Los_Angeles', 'America/New_York', 'Europe/London', 'Pacific/Kiritimati', 'UTC'])('in %s', (tz) => {
  beforeEach(() => { process.env.TZ = tz; vi.resetModules(); vi.useRealTimers(); });
  it('has the time zone', () => { expect(new Intl.DateTimeFormat().resolvedOptions().timeZone).toBe(tz); });
  it('shows the days of a report', async () => {
    const { period } = await import('../../src/lib/format');
    expect(period('2026-12-25T16:00:00Z', '2026-12-26T16:00:00Z')).toMatch(/^26 Dec\w* 2026$/); expect(period('2026-12-01', '2026-12-26')).toMatch(/^1 Dec\w* 2026 - 26 Dec\w* 2026$/);
  });
  it('shows and stores the day until which something is kept', async () => {
    const { date, dayOf, endOfDay } = await import('../../src/lib/format');
    expect(date('2026-12-31')).toMatch(/^31 Dec\w* 2026$/); expect(date('2026-12-31T15:59:59Z')).toMatch(/^31 Dec\w* 2026$/); expect(date('2026-12-31T16:00:00Z')).toMatch(/^1 Jan\w* 2027$/);
    expect(endOfDay('2026-12-31')).toBe('2026-12-31T15:59:59.000Z'); for (const d of ['2026-01-01', '2026-03-29', '2026-11-01', '2028-02-29']) expect(dayOf(Date.parse(endOfDay(d)))).toBe(d);
  });
  it('counts a check of a log for two hours, and none that is still to come', async () => { const { isRecent } = await import('../../src/lib/format'), now = Date.parse('2026-12-26T12:00:00Z'); expect(['2026-12-26T11:59:00Z', '2026-12-26T10:00:00Z', '2026-12-26T09:59:59Z', '2026-12-26T12:06:00Z', 'nonsense'].map((x) => isRecent(x, now))).toEqual([true, true, false, false, false]); });
  it('counts back from the Malaysian today', async () => {
    vi.useFakeTimers({ toFake: ['Date'], now: Date.parse('2026-12-26T17:00:00Z') }); const { daysAgo } = await import('../../src/lib/format'); expect([daysAgo(0), daysAgo(1), daysAgo(30)]).toEqual(['2026-12-27', '2026-12-26', '2026-11-27']);
  });
});

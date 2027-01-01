import { beforeEach, describe, expect, it, vi } from 'vitest';
import { Activity } from '../../src/lib/active';

const MIN = 60_000;
describe('signs of life for the session', () => {
  beforeEach(() => { vi.useFakeTimers(); });
  it('tells the server at once, then at most every five minutes, and never without use', () => {
    const tell = vi.fn(() => Promise.resolve()), a = new Activity(tell);
    vi.advanceTimersByTime(20 * MIN); expect(tell).toHaveBeenCalledTimes(0);
    a.use(); a.use(); a.use(); expect(tell).toHaveBeenCalledTimes(1); vi.advanceTimersByTime(4 * MIN); expect(tell).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(2 * MIN); expect(tell).toHaveBeenCalledTimes(2); vi.advanceTimersByTime(60 * MIN); expect(tell).toHaveBeenCalledTimes(2);
  });
  it('tries again at the next use when the server could not be reached', async () => {
    const tell = vi.fn(() => Promise.reject(new Error('offline'))), a = new Activity(tell); a.use(); await vi.advanceTimersByTimeAsync(1); a.use(); expect(tell).toHaveBeenCalledTimes(2);
  });
  it('says nothing more once it is stopped', () => { const tell = vi.fn(() => Promise.resolve()), a = new Activity(tell); a.use(); a.use(); a.stop(); vi.advanceTimersByTime(60 * MIN); expect(tell).toHaveBeenCalledTimes(1); });
});

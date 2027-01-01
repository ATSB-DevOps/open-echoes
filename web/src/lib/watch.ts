import type { MissingReason } from './types';
import type { Gap } from './vault';

/** How far the stored sound may be behind the clock. A piece is a second long, and storing it takes a moment. */
export const BEHIND_MS = 3000;
/**
 * What counts as lost: so much less sound than time, at the moment a piece comes in. Measured, a piece is 0.06 to 0.1 s behind then, also on a
 * slow page and in a hidden tab. The clock of a microphone and that of the device also drift apart, by up to a ten-thousandth.
 */
export const LOST_MS = 1500, DRIFT = 1e-4;
/** For so much more sound it has to stay behind. A page that was busy has caught up by then. */
const LASTS = 2000;

/**
 * Compares the clock with the sound. A page that was busy, or a timer that a hidden tab slows down, is no fault: what was recorded meanwhile
 * arrives all at once. So it speaks up only when it looks twice and nothing has come in between. Sound that goes on again but stays behind
 * by the same length means that sound is missing for good: one stretch, or many short pieces that add up. Should it come after all, that is taken back.
 */
export class Watch {
  private lost = 0;
  private late: number | null = null;
  private wait = 0;
  private looked = 0;
  /** Since when the sound has been behind, and by how little at least. */
  private from: { got: number; behind: number } | null = null;
  private got = 0;
  /** How far behind a piece is when all is well. */
  private usual = 1000;
  private last = -1;
  private moved = 0;
  /** Since all was well: the longest time in which the page could not look, and how long the device had slept until then. */
  private longest = 0;
  private rested = 0;
  private slept = 0;
  /** All in milliseconds: the time now, how long it should have recorded, and how much sound came and was stored. */
  look(now: number, passed: number, got: number, stored: number, slept = 0): { stalled: boolean; /** What is missing for good, and how much sound there was when it was noticed. All of it was lost before that. */ gap: { ms: number; at_ms: number; reason: MissingReason } | null; /** So much of what was called missing came after all. */ back?: number } {
    const away = now - this.looked > 1500;
    this.longest = Math.max(this.longest, now - this.looked);
    this.slept = slept;
    this.looked = now;
    if (stored !== this.last) { this.last = stored; this.moved = now; }
    // Between two pieces nobody can tell: only when one comes in is it clear how much there is.
    if (got !== this.got) {
      this.got = got;
      const behind = passed - this.lost - got;
      if (this.lost && behind < this.usual - 300) { const back = Math.min(this.lost, this.usual - behind); this.lost -= back; this.from = null; return { stalled: false, gap: null, back }; }
      this.usual = Math.max(0, Math.min(this.usual, behind));
      if (behind <= LOST_MS + passed * DRIFT) { this.from = null; this.longest = 0; this.rested = slept; }
      else if (!this.from || behind < this.from.behind - 500) this.from = { got, behind };
      else {
        this.from.behind = Math.min(this.from.behind, behind);
        if (got - this.from.got >= LASTS) { const ms = this.from.behind - this.usual, at_ms = this.from.got, reason = this.cause(ms); this.lost += ms; this.late = null; this.from = null; this.longest = 0; this.rested = slept; return { stalled: false, gap: { ms, at_ms, reason } }; }
      }
    }
    if (passed - this.lost - stored <= BEHIND_MS) { this.late = null; return { stalled: false, gap: null }; }
    // After a page was away, its pieces come only with the next one that is due, a second later, and take their time to be stored.
    if (this.late === null) { this.late = now; this.wait = away ? 2500 : 700; }
    return { stalled: now - this.late >= this.wait && (now - this.moved >= 1500 || got - stored > BEHIND_MS), gap: null };
  }
  /** Why a stretch of this length is missing. A page that could not look for most of it cannot know. */
  cause(ms: number): MissingReason { return this.slept - this.rested >= ms / 2 ? 'device_asleep' : this.longest >= ms / 2 ? 'unknown' : 'storing_behind'; }
  /** What is missing at the end, once everything has come in. Less than 0: so much of what was called missing came after all. */
  end(passed: number, stored: number): number { const gap = passed - this.lost - stored; return gap > LOST_MS + passed * DRIFT ? gap : this.lost && gap < -300 ? Math.max(gap, -this.lost) : 0; }
}

/** The time that has passed, also while the device slept. Some browsers stop their own clock then, so the one on the wall is asked as well. */
export class Clock {
  /** How long the device has slept so far, as far as the two clocks can tell. */
  slept = 0;
  private at: { own: number; wall: number } | null = null;
  constructor(private own = () => performance.now(), private wall = () => Date.now()) {}
  now(): number {
    const own = this.own(), wall = this.wall();
    if (this.at) { const more = wall - this.at.wall - (own - this.at.own); if (more > BEHIND_MS) this.slept += more; }
    this.at = { own, wall };
    return own + this.slept;
  }
}

/** Sound that was called missing and came after all: it is taken from the last places first. */
export function less(gaps: readonly Gap[], back: number): Gap[] {
  const out: Gap[] = [];
  for (const g of [...gaps].reverse()) { const ms = Math.round(g.ms - back); back = Math.max(0, back - g.ms); if (ms > 0) out.unshift({ ...g, ms }); }
  return out;
}

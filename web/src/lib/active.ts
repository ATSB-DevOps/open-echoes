import { useEffect } from 'react';
import { post } from './api';
import { recorder } from './recorder';

const EVERY = 5 * 60_000;
/** Turns use of the page into a sign of life at most every five minutes. Without use the session ends as it should. */
export class Activity {
  private last = -Infinity;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private readonly tell: () => Promise<unknown>;
  constructor(tell: () => Promise<unknown>) { this.tell = tell; }
  use() {
    if (this.timer !== null) return;
    const wait = this.last + EVERY - Date.now();
    if (wait <= 0) this.send(); else this.timer = setTimeout(() => { this.timer = null; this.send(); }, wait);
  }
  private send() { this.last = Date.now(); this.tell().catch(() => { this.last = -Infinity; }); }
  stop() { if (this.timer !== null) clearTimeout(this.timer); this.timer = null; }
}

const INPUT = ['pointerdown', 'keydown', 'wheel'] as const;
/** Real input, playback and recording count as use. An open page alone does not. */
export function useActivity(on: boolean) {
  useEffect(() => {
    if (!on) return;
    const a = new Activity(() => post('/me/active'));
    const use = () => a.use();
    for (const e of INPUT) window.addEventListener(e, use, { passive: true, capture: true });
    const i = setInterval(() => { if (recorder.active || [...document.querySelectorAll<HTMLMediaElement>('audio, video')].some((m) => !m.paused)) use(); }, 60_000);
    return () => { a.stop(); clearInterval(i); for (const e of INPUT) window.removeEventListener(e, use, { capture: true }); };
  }, [on]);
}

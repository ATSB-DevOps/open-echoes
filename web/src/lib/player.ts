import { useSyncExternalStore } from 'react';

export interface PlayerSnap { ready: boolean; playing: boolean; time: number; duration: number; rate: number; failed: boolean }
export const RATES = [0.5, 0.75, 1, 1.25, 1.5, 2] as const;

/** Wraps one media element. Time is published on every frame while playing, so the lit word keeps up with the voice. */
export class Player {
  private el: HTMLMediaElement | null = null;
  private subs = new Set<() => void>();
  private snap: PlayerSnap;
  private stopAt: number | null = null;
  private frame = 0;
  constructor(durationMs: number) { this.snap = { ready: false, playing: false, time: 0, duration: durationMs, rate: 1, failed: false }; }

  subscribe = (f: () => void) => { this.subs.add(f); return () => { this.subs.delete(f); }; };
  get = () => this.snap;
  private set(change: Partial<PlayerSnap>) { this.snap = { ...this.snap, ...change }; this.subs.forEach((f) => f()); }

  attach = (el: HTMLMediaElement | null) => {
    if (el === this.el) return;
    cancelAnimationFrame(this.frame);
    // A media element that has left the page goes on sounding until it is told to stop.
    this.el?.pause();
    this.el = el;
    if (!el) return;
    el.playbackRate = this.snap.rate;
    el.onloadedmetadata = () => {
      if (this.snap.time && Math.abs(el.currentTime * 1000 - this.snap.time) > 200) el.currentTime = this.snap.time / 1000;
      this.set({ ready: true, duration: Number.isFinite(el.duration) ? el.duration * 1000 : this.snap.duration });
    };
    el.onplay = () => { this.set({ playing: true }); this.loop(); };
    el.onpause = () => { cancelAnimationFrame(this.frame); this.set({ playing: false, time: el.currentTime * 1000 }); };
    el.onseeked = () => this.set({ time: el.currentTime * 1000 });
    el.onerror = () => this.set({ failed: true, playing: false });
  };
  private loop = () => {
    cancelAnimationFrame(this.frame);
    const el = this.el;
    if (!el || el.paused) return;
    const time = el.currentTime * 1000;
    if (this.stopAt !== null && time >= this.stopAt) { this.stopAt = null; el.pause(); return; }
    this.set({ time });
    this.frame = requestAnimationFrame(this.loop);
  };
  play = () => { void this.el?.play().catch((e: unknown) => { if (!(e instanceof DOMException && e.name === 'AbortError')) this.set({ playing: false }); }); };
  pause = () => { this.stopAt = null; this.el?.pause(); };
  toggle = () => { if (this.snap.playing) this.pause(); else { this.stopAt = null; this.play(); } };
  seek = (ms: number) => {
    const t = Math.max(0, Math.min(ms, this.snap.duration || ms));
    this.stopAt = null;
    if (this.el) this.el.currentTime = t / 1000;
    this.set({ time: t });
  };
  back = (ms = 3000) => this.seek(this.snap.time - ms);
  playFrom = (ms: number) => { this.seek(ms); this.play(); };
  /** Plays one stretch and stops: used by the links from a summary or statement to its source. */
  playRange = (start: number, end: number) => { this.seek(start); this.stopAt = end; this.play(); };
  setRate = (rate: number) => { if (this.el) this.el.playbackRate = rate; this.set({ rate }); };
  stepRate = (by: 1 | -1) => {
    const i = RATES.indexOf(this.snap.rate as (typeof RATES)[number]);
    this.setRate(RATES[Math.max(0, Math.min(RATES.length - 1, i + by))]!);
  };
}
/** Re-renders only when the picked value changes, so a row can follow the time without the whole list doing so. */
export const usePlayer = <R,>(p: Player, pick: (s: PlayerSnap) => R): R => useSyncExternalStore(p.subscribe, () => pick(p.get()));
